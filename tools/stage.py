"""Package the optional local service and stage an operator-selected node prefix."""
import base64
import hashlib
import io
import json
import shutil
import sys
import subprocess
import zipfile
from pathlib import Path

VERSION = "0.29.1"
RAW_LIMIT = 1 << 20  # The Files CID of one chunk is a raw block.
WASM_HEADER = b"\0asm\x01\0\0\0"


def encode(data):
    return json.dumps(data, ensure_ascii=False, separators=(",", ":")).encode()


def archive(files):
    """Use fixed timestamps, modes and stored bytes, independent of zlib and host OS."""
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as out:
        for name, data in sorted(files.items()):
            entry = zipfile.ZipInfo(name)
            entry.create_system = 3
            entry.external_attr = 0o100644 << 16
            out.writestr(entry, data)
    return buf.getvalue()


def package(name, description, dependencies, artifacts=None):
    services = ["x-dns"] if artifacts else []
    meta = dict(name=name, version=VERSION, scope="local", description=description,
                depends=[dict(name=n, version="*") for n in dependencies],
                accounts=services, services=services,
                exports=[dict(name=s, service=s) for s in services])
    data = archive({"meta.json": encode(meta), **(artifacts or {})})
    if len(data) > RAW_LIMIT:
        raise ValueError(f"{name} exceeds one Files chunk, use psibase files id for a multi-block CID")
    digest = hashlib.sha256(data).digest()
    cid = base64.b32encode(bytes([1, 0x55, 0x12, 32]) + digest).decode().lower().rstrip("=")
    return dict(meta, file=name + ".psi", sha256=digest.hex(), ipfs="b"+cid), data


def read_file(path):
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"Expected a regular file at {path}")
    return path.read_bytes()


def make_packages(config, wasm):
    service = json.loads(config)
    schema = service["schema"]
    if (not wasm.startswith(WASM_HEADER) or schema["service"] != "x-dns" or
            not isinstance(schema["actions"], dict) or set(schema["actions"]) != {"answer"} or
            not wasm.endswith(config) or service["flags"] != ["isPrivileged"] or
            service.keys() - {"schema", "flags"}):
        raise ValueError("Expected the local, node-only x-dns service")
    dns = package("XDns", "Authoritative DNS. Configure in Host components on a DNS-enabled node.",
                  ["XDb"], {"service/x-dns.json": config, "service/x-dns.wasm": wasm})
    template = package("XDnsHost", "Startup template for --database-template XDnsHost",
                       ["XDefault", "XDns"])
    return {info["file"]: data for info, data in (dns, template)}, [dns[0], template[0]]


def host_packages(host):
    """Both staging and the release archive use these exact local packages."""
    config = read_file(host/"x-dns.json")
    wasm = read_file(host/"x-dns.wasm")
    # The pinned SDK appends the sole schema as the final psibase.schemas
    # record. Reject accidentally mixing two build directories.
    return make_packages(config, wasm)


def load_packages(host):
    if not (host/"index.json").exists():
        return host_packages(host)
    # An operator can also point staging at the extracted host/ directory.
    # Only the two named packages enter the stock index. Never execute a
    # script, extract a zip entry to disk, or follow a path from the index.
    packed = read_file(host/"XDns.psi")
    if len(packed) > RAW_LIMIT:
        raise ValueError("Expected a single-block XDns package")
    with zipfile.ZipFile(io.BytesIO(packed)) as pkg:
        if any(entry.compress_type != zipfile.ZIP_STORED for entry in pkg.infolist()):
            raise ValueError("Expected the unchanged DNS release package")
        files, entries = make_packages(pkg.read("service/x-dns.json"), pkg.read("service/x-dns.wasm"))
    if (packed != files["XDns.psi"] or read_file(host/"XDnsHost.psi") != files["XDnsHost.psi"]
            or read_file(host/"index.json") != encode(entries)):
        raise ValueError("Local package files do not match the DNS release format and hashes")
    return files, entries


def add_admin_link(folder, entries, cli):
    """Optional operator build of XAdmin with a single fixed same-origin navigation link."""
    stock = next((row for row in entries if row["name"] == "XAdmin"), None)
    if stock is None:
        raise ValueError("XAdmin is required for the Host components link")
    path = folder / "XAdmin.psi"
    data = read_file(path)
    if stock["file"] != path.name or hashlib.sha256(data).hexdigest() != stock["sha256"]:
        raise ValueError("Stock XAdmin package differs from the operator's index")
    with zipfile.ZipFile(io.BytesIO(data)) as source:
        assets = {name: source.read(name) for name in source.namelist()}
    meta = json.loads(assets["meta.json"])
    if meta["name"] != "XAdmin" or meta["version"] != "0.29.0":
        raise ValueError("Expected the pinned XAdmin release")
    # Never read markup, code or URLs from a component package on the admin origin.
    key = "data/x-admin/index.html"
    anchor = b'<div id="root"></div>'
    if assets[key].count(anchor) != 1:
        raise ValueError("Unknown XAdmin page layout")
    link = (b'<nav aria-label="Host administration" style="padding:6px 18px;text-align:right;'
            b'font:600 14px system-ui;background:#102e39;color:white">'
            b'<a style="color:inherit" href="/native/admin/apps/">Host components</a></nav>')
    assets[key] = assets[key].replace(anchor, link + anchor)
    meta["version"] = VERSION
    meta["description"] = "Dashboard for node administrators with host components"
    assets["meta.json"] = encode(meta)
    data = archive(assets)
    path.write_bytes(data)
    cid = subprocess.check_output([cli, "files", "id", path], text=True).split()[0]
    stock.update(meta, sha256=hashlib.sha256(data).hexdigest(), ipfs=cid)


def stage(base, node, host, dest, admin_link=False):
    if dest.exists() or base.resolve() in dest.resolve().parents:
        raise ValueError("Use a new prefix separate from the existing installation")
    if not node.is_file():
        raise ValueError("Missing native node")
    files, additions = load_packages(host)
    src = base/"share/psibase"
    entries = json.loads(read_file(src/"packages/index.json"))
    if any(row["name"] in ("XDns", "XDnsHost") for row in entries):
        raise ValueError("Start with a stock package directory")
    (dest/"bin").mkdir(parents=True)
    shutil.copy2(node, dest/"bin/psinode-rs")
    shutil.copy2(base/"bin/psibase", dest/"bin/psibase")
    shutil.copytree(src, dest/"share/psibase")
    folder = dest/"share/psibase/packages"
    if admin_link:
        add_admin_link(folder, entries, dest/"bin/psibase")
    for name, data in files.items():
        with (folder/name).open("xb") as out:
            out.write(data)
    (folder/"index.json").write_bytes(encode(entries + additions))


if __name__ == "__main__":
    admin_link = sys.argv[1:2] == ["--admin-link"]
    args = sys.argv[2:] if admin_link else sys.argv[1:]
    if len(args) != 4:
        sys.exit("usage: stage.py [--admin-link] ORIGINAL_PREFIX DNS_ENABLED_PSINODE HOST_BUILD_OR_BUNDLE_DIR NEW_PREFIX")
    try:
        stage(*map(Path, args), admin_link=admin_link)
    except (KeyError, TypeError, ValueError, OSError, zipfile.BadZipFile) as error:
        sys.exit(f"Cannot stage DNS: {error}")
