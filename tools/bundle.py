#!/usr/bin/env python3
"""Pair a verified psidk DNS build (including its source) with optional local packages."""
import hashlib
import json
from pathlib import Path
import re
import sys
try:
    import tomllib
except ModuleNotFoundError:  # Python 3.9 and 3.10
    import tomli as tomllib

sys.dont_write_bytecode = True
from stage import WASM_HEADER, archive, encode, host_packages, read_file


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def fingerprint(rows):
    """psidk sha256-file-list-v1 sorts by UTF-16 code units, including for source/."""
    return sha256(encode(sorted(rows, key=lambda row: row[0].encode("utf-16-be"))))


def application(root):
    if root.is_symlink() or not root.is_dir():
        raise ValueError("Expected the verified psidk app directory")
    files = {}
    for item in root.rglob("*"):
        name = item.relative_to(root).as_posix()
        if item.is_symlink() or "\\" in name or ":" in name:
            raise ValueError(f"Unsafe app entry: {name}")
        if not item.is_dir():
            files[name] = read_file(item)
    # psidk verify is the authority for the build. Check its identity and shape
    # here so the source folder or another app cannot be bundled by mistake.
    deployment = json.loads(files["psibase.json"])
    source = tomllib.loads(files["source/app.toml"].decode("utf-8"))
    if (deployment["account"] != "dns" or
            deployment["code"] != {"server/dns.wasm": "", "server/dns-query.wasm": "+1"} or
            source.get("account") != "dns" or
            not all(isinstance(source.get(role), dict) for role in ("service", "query", "plugin"))):
        raise ValueError("Expected the DNS app and its dns+1 query")
    for name in [*deployment["code"], "client/client-plugin.wasm"]:
        if not files[name].startswith(WASM_HEADER):
            raise ValueError(f"Missing Wasm in {name}")
    for path in ("site/index.html", "source/native/dns.rs",
                 "source/native/dns_manager.rs", "source/native/host_admin.rs",
                 "source/native/route.rs.inc", "source/native/admin.html",
                 "source/tools/stage.py", "source/rust/x-dns/src/lib.rs", "source/tools/x-dns.mts"):
        if not files.get(path):
            raise ValueError(f"Missing {path} in the DNS build")
    # Read the native build pin as data. No code from the build directory runs.
    pins = re.findall(rb'^PIN = "([a-f0-9]{40})"$', files["source/native/build.py"], re.M)
    if len(pins) != 1:
        raise ValueError("Missing or ambiguous native Psibase pin")
    hashes = [(name, sha256(data)) for name, data in files.items()]
    meta = dict(account="dns", path="app/", sdk=json.loads(files["source/pside.lock"])["sdk"],
                algorithm="sha256-file-list-v1", bundle=fingerprint(hashes),
                source=fingerprint((name[7:], h) for name, h in hashes if name.startswith("source/")),
                release=fingerprint((name, h) for name, h in hashes if not name.startswith("source/")))
    return files, meta, pins[0].decode()


def bundle(app, host, output):
    if any(root.resolve() in output.resolve().parents for root in (app, host)):
        raise ValueError("Write the archive outside both input directories")
    files, app_meta, pin = application(app)
    packages, entries = host_packages(host)
    packages["index.json"] = encode(entries)
    manifest = dict(
        format="app-with-host-v1", app=app_meta,
        host=dict(optional=True, enabledByDefault=False, service="x-dns", scope="local",
                  template="XDnsHost", package="XDns", capabilities=["udp.listen", "tcp.listen", "dns.read"],
                  endpointSetting="PSINODE_DNS_ADMIN", adminPath="/native/admin/apps/x-dns",
                  native=dict(required=True, included=False, program="psinode-rs",
                              psibase=pin, build="app/source/native/build.py"),
                  sha256={"host/" + name: sha256(data) for name, data in packages.items()}))
    data = archive({"manifest.json": encode(manifest) + b"\n",
                    **{"app/" + name: data for name, data in files.items()},
                    **{"host/" + name: data for name, data in packages.items()}})
    with output.open("xb") as out:
        out.write(data)
    print(f"{sha256(data)}  {output}")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit("usage: bundle.py APP_DIR HOST_DIR OUT.zip")
    try:
        bundle(*map(Path, sys.argv[1:]))
    except (KeyError, TypeError, ValueError, OSError) as error:
        sys.exit(f"Cannot bundle DNS: {error}")
