"""Expose the verified units profile as a single compiler tree for the local service."""
import hashlib
import json
from pathlib import Path
import shutil
import sys

# gofractally/psisdk v0.2.0-preview, units.json
MANIFEST = "d23b000a906d0d10cdd501b9c4645e9da8036af82cc26aef7e56ddd287ce566f"


def materialize(sdk, manifest, target):
    data = manifest.read_bytes()
    if hashlib.sha256(data).hexdigest() != MANIFEST:
        raise ValueError("Expected units.json from psidk v0.2.0-preview")
    index = json.loads(data)
    units = sdk / "profiles" / index["archive"]["sha256"] / "ide/units"
    target.mkdir()
    try:
        (target / "package.json").write_text('{"type":"module","private":true}\n')
        for path, digest in index["files"].items():
            alias = index["aliases"].get(path)
            source = sdk / "ide" / alias if alias else units / path
            dest = target / path
            dest.parent.mkdir(exist_ok=True, parents=True)
            shutil.copyfile(source, dest)
            with dest.open("rb") as stream:
                h = hashlib.sha256()
                for chunk in iter(lambda: stream.read(1024 * 1024), b""):
                    h.update(chunk)
            if h.hexdigest() != digest:
                raise ValueError(f"SDK file mismatch at {path}")
    except BaseException:
        shutil.rmtree(target)
        raise
    print(f"Verified {len(index['files'])} inputs for the host service compiler")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit("usage: python3 tools/units.py SDK_ROOT UNITS_JSON NEW_DIRECTORY")
    materialize(*map(Path, sys.argv[1:]))
