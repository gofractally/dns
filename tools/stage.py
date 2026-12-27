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


def stage(base, host, dest):
    if dest.exists() or base.resolve() in dest.resolve().parents:
        raise ValueError("Use a new prefix separate from the existing installation")
    wasm = (host/"x-dns.wasm").read_bytes()
    config = (host/"x-dns.json").read_bytes()
    if json.loads(config)["schema"]["service"] != "x-dns":
        raise ValueError("Wrong service")
    (dest/"bin").mkdir(parents=True)
    for f in ["psinode-rs", "psibase"]:
        shutil.copy2(base/"bin"/f, dest/"bin"/f)
    folder = dest/"share/psibase/packages"
    shutil.copytree(base/"share/psibase", dest/"share/psibase")
    index = folder/"index.json"
    entries = json.loads(index.read_bytes())
    if any(row["name"] in ("XDns", "XDnsHost") for row in entries):
        raise ValueError("Start with a stock package directory")
    entries.extend([
        package(folder, "XDns", "Read DNS records from the network", ["XHttp", "XDb"],
                {"service/x-dns.json": config, "service/x-dns.wasm": wasm}),
        package(folder, "XDnsHost", "Stock node with authoritative DNS", ["XDefault","XDns"])
    ])
    index.write_bytes(encode(entries))


if __name__ == "__main__":
    if len(sys.argv)!=4:
        sys.exit("usage: stage.py ORIGINAL_PREFIX X_DNS_BUILD_DIR NEW_PREFIX")
    stage(*map(Path,sys.argv[1:]))
