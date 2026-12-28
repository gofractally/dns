"""Expose the verified units profile as a single compiler tree for the local service."""
import hashlib
import json
from pathlib import Path
import shutil
import sys

# The installed profile includes its complete inventory and shared aliases.
# Pin this before following paths into the installed SDK. The Rust compiler
# independently checks the application lock before compiling.
MANIFEST = "551d44717166a315658f13c72aadb3e4569a95e7b3db540c331faaba053bc1ba"


def materialize(sdk, target):
    lock = json.loads((Path(__file__).resolve().parents[1]/"pside.lock").read_bytes())
    for manifest in sdk.glob("profiles/*/ide/units/network/sdk/unit-inventory.json"):
        data = manifest.read_bytes()
        if hashlib.sha256(data).hexdigest() == MANIFEST:
            break
    else:
        raise ValueError("Install the units profile pinned for this DNS checkout")
    index = json.loads(data)
    if (index["profile"] != "pside-units" or index["sdk"] != lock["sdk"] or
            lock["profile"] != index["profile"]):
        raise ValueError("The installed units inventory does not match pside.lock")
    units = manifest.parents[2]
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
    if len(sys.argv) != 3:
        sys.exit("usage: python3 tools/units.py SDK_ROOT NEW_DIRECTORY")
    materialize(*map(Path, sys.argv[1:]))
