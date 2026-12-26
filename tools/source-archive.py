#!/usr/bin/env python3
"""source-archive.py - a source archive checked by what is in it, not by
its bytes (k230-llvmpipe-1, for tools/build-host-glslang.sh).

    usage: source-archive.py hash ARCHIVE
           source-archive.py extract ARCHIVE DEST PIN

GitHub makes a tag's archive afresh, and its compression may change while
the files do not, so its bytes' SHA-256 can stop matching. This reads the
archive (tarfile, nothing written) and requires:

  - only regular files and directories (no links, devices, FIFOs);
  - no absolute name, no "..", no NUL or newline in a name;
  - one top-level directory, and no two members with the same name once
    it is taken off (tar's --strip-components=1);

then hashes one record per member, sorted by name -
"TYPE\\0MODE\\0NAME\\0SIZE\\0SHA256\\n", TYPE f or d, MODE its mode & 0o755,
NAME without the top directory, SIZE and SHA256 its bytes' (0 and "-" for
a directory) - and says that SHA-256 (hash), or (extract), if it is PIN,
extracts it into DEST, the top directory taken off, with tarfile's "data"
filter. Run it with python3 -I. Exits 1 with the reason otherwise.
"""

import hashlib
import os
import sys
import tarfile


def fail(message):
    sys.exit(f"source-archive: {message}")


def check(archive):
    """The members, each with its name without the top directory, and the
    records' SHA-256."""
    try:
        tar = tarfile.open(archive, "r:*")
    except (tarfile.TarError, OSError) as error:
        fail(f"{archive}: not a tar archive ({error})")
    records = []
    members = []
    tops = set()
    seen = set()
    for member in tar:
        name = member.name
        if "\0" in name or "\n" in name:
            fail(f"a name with NUL or a newline: {name!r}")
        if name.startswith("/"):
            fail(f"an absolute name: {name}")
        parts = [part for part in name.split("/") if part not in ("", ".")]
        if ".." in parts:
            fail(f"a name with ..: {name}")
        if not parts:
            fail(f"an empty name: {name!r}")
        if member.isfile():
            kind = "f"
        elif member.isdir():
            kind = "d"
        else:
            fail(f"not a file or a directory: {name} (type {member.type!r})")
        tops.add(parts[0])
        rest = "/".join(parts[1:])
        if not rest:
            if kind != "d":
                fail(f"a file at the top: {name}")
            continue
        if rest in seen:
            fail(f"two members named {rest}")
        seen.add(rest)
        if kind == "f":
            data = tar.extractfile(member).read()
            size, digest = len(data), hashlib.sha256(data).hexdigest()
        else:
            size, digest = 0, "-"
        records.append(f"{kind}\0{member.mode & 0o755:o}\0{rest}\0{size}\0{digest}\n")
        members.append((member, rest))
    if len(tops) != 1:
        fail(f"{len(tops)} top-level names, not one: {sorted(tops)[:5]}")
    tar.close()
    records.sort()
    return members, hashlib.sha256("".join(records).encode()).hexdigest()


def main():
    if len(sys.argv) == 3 and sys.argv[1] == "hash":
        print(check(sys.argv[2])[1])
    elif len(sys.argv) == 5 and sys.argv[1] == "extract":
        archive, dest, pin = sys.argv[2:]
        _, digest = check(archive)
        if digest != pin:
            fail(f"{archive}: its files' SHA-256 is {digest}, not {pin}")
        os.makedirs(dest, exist_ok=True)
        with tarfile.open(archive, "r:*") as tar:
            chosen = []
            for member in tar:
                parts = [part for part in member.name.split("/") if part not in ("", ".")]
                if len(parts) < 2:
                    continue
                member.name = "/".join(parts[1:])
                chosen.append(member)
            tar.extractall(dest, members=chosen, filter="data")
        print(digest)
    else:
        fail("usage: source-archive.py hash ARCHIVE | extract ARCHIVE DEST PIN")


if __name__ == "__main__":
    main()
