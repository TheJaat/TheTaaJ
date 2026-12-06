#!/usr/bin/env python3
"""rustc-vendor-checksums.py CRATE_DIR... - after TheTaaJ's patch changes
vendored crates in rustc's source (J21: ports/rustc/rustc-taaj.patch),
each crate's .cargo-checksum.json given the new SHA-256 of every file
that changed, and of every file the patch added (a vendored crate lists
all of its files), so that cargo takes it. The package's own checksum (of the
.crate it came from) is left as it is: the lock files name it.

Prints each file whose checksum it changed; fails if a crate has no
.cargo-checksum.json, or names a file that is not there."""
import hashlib
import json
import os
import sys


def main():
    if len(sys.argv) < 2:
        raise SystemExit("usage: rustc-vendor-checksums.py CRATE_DIR...")
    for crate in sys.argv[1:]:
        path = os.path.join(crate, ".cargo-checksum.json")
        if not os.path.exists(path):
            raise SystemExit(f"rustc-vendor-checksums: {crate} has no .cargo-checksum.json")
        sums = json.load(open(path))
        changed = 0
        for name, old in sorted(sums.get("files", {}).items()):
            file = os.path.join(crate, name)
            if not os.path.exists(file):
                raise SystemExit(f"rustc-vendor-checksums: {crate}: {name} is named but not there")
            new = hashlib.sha256(open(file, "rb").read()).hexdigest()
            if new != old:
                sums["files"][name] = new
                changed += 1
                print(f"{os.path.basename(crate)}/{name}")
        listed = set(sums.get("files", {}))
        for root, dirs, files in os.walk(crate):
            dirs.sort()
            for f in sorted(files):
                name = os.path.relpath(os.path.join(root, f), crate)
                if name != ".cargo-checksum.json" and name not in listed:
                    sums["files"][name] = hashlib.sha256(open(os.path.join(root, f), "rb").read()).hexdigest()
                    changed += 1
                    print(f"{os.path.basename(crate)}/{name} (new)")
        if changed:
            with open(path, "w") as out:
                json.dump(sums, out, separators=(",", ":"), sort_keys=True)


if __name__ == "__main__":
    main()
