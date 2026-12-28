"""Compose the local-service package and a new, operator-selected node prefix."""
import base64
import hashlib
import json
import shutil
import sys
import zipfile
from pathlib import Path


def encode(data):
    return json.dumps(data, ensure_ascii=True, separators=(",", ":")).encode()


def package(folder, name, description, dependencies, artifacts=None):
    artifacts = artifacts or {}
    services = ["x-dns"] if artifacts else []
    meta = dict(name=name, version="0.29.0", scope="local", description=description,
                depends=[dict(name=n, version="*") for n in dependencies],
                accounts=services, services=services,
                exports=[dict(name=s, service=s) for s in services])
    dest = folder / (name + ".psi")
    with zipfile.ZipFile(dest, "x") as archive:
        for key, data in {"meta.json": encode(meta), **artifacts}.items():
            entry = zipfile.ZipInfo(key)
            archive.writestr(entry, data, compress_type=zipfile.ZIP_DEFLATED)
    digest = hashlib.sha256(dest.read_bytes()).digest()
    cid = base64.b32encode(bytes([1, 0x55, 0x12, 32]) + digest).decode().lower().rstrip("=")
    return dict(meta, file=dest.name, sha256=digest.hex(), ipfs="b"+cid)


def stage(base, node, host, dest):
    if dest.exists() or base.resolve() in dest.resolve().parents:
        raise ValueError("Use a new prefix separate from the existing installation")
    wasm = (host/"x-dns.wasm").read_bytes()
    config = (host/"x-dns.json").read_bytes()
    service = json.loads(config)
    schema = service["schema"]
    if (schema["service"] != "x-dns" or set(schema["actions"]) != {"answer"} or
            service["server"] is not None or service["flags"] != ["isPrivileged"]):
        raise ValueError("Expected the local, node-only x-dns service")
    if not node.is_file() or not wasm.startswith(b"\0asm"):
        raise ValueError("Missing native node or invalid x-dns Wasm")
    (dest/"bin").mkdir(parents=True)
    shutil.copy2(node, dest/"bin/psinode-rs")
    shutil.copy2(base/"bin/psibase", dest/"bin/psibase")
    folder = dest/"share/psibase/packages"
    shutil.copytree(base/"share/psibase", dest/"share/psibase")
    index = folder/"index.json"
    entries = json.loads(index.read_bytes())
    if any(row["name"] in ("XDns", "XDnsHost") for row in entries):
        raise ValueError("Start with a stock package directory")
    entries.extend([
        package(folder, "XDns", "Read DNS records from the network", ["XDb"],
                {"service/x-dns.json": config, "service/x-dns.wasm": wasm}),
        package(folder, "XDnsHost", "Stock node with authoritative DNS", ["XDefault","XDns"])
    ])
    index.write_bytes(encode(entries))


if __name__ == "__main__":
    if len(sys.argv) != 5:
        sys.exit("usage: stage.py ORIGINAL_PREFIX DNS_ENABLED_PSINODE X_DNS_BUILD_DIR NEW_PREFIX")
    stage(*map(Path, sys.argv[1:]))
