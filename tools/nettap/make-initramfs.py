#!/usr/bin/env python3
"""make-initramfs.py OUT INIT [MODULE.ko ...] - a Linux initramfs (a
"newc" cpio archive, not compressed) for the Linux guest of K228's
measurement (tools/nettap/linux-guest.sh):

  /init        INIT (netbench-peer, built static)
  /dev/console the console, so that INIT has its output
  /m/1.ko ...  the modules, in the order given (INIT loads them so)
  /proc        for INIT to mount

Written here, not by cpio(1): no root is needed for /dev/console's
node, and this host has no cpio.
"""
import sys


def entry(out, ino, name, mode, data=b"", rdev=(0, 0)):
    name_bytes = name.encode() + b"\0"
    fields = [ino, mode, 0, 0, 1, 0, len(data), 0, 0, rdev[0], rdev[1], len(name_bytes), 0]
    out.write(b"070701" + b"".join(b"%08X" % f for f in fields))
    out.write(name_bytes)
    out.write(b"\0" * ((4 - (110 + len(name_bytes)) % 4) % 4))
    out.write(data)
    out.write(b"\0" * ((4 - len(data) % 4) % 4))


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    out_path, init, modules = sys.argv[1], sys.argv[2], sys.argv[3:]
    with open(out_path, "wb") as out:
        ino = 1
        for name, mode in (("dev", 0o040755), ("m", 0o040755), ("proc", 0o040755)):
            entry(out, ino, name, mode)
            ino += 1
        entry(out, ino, "dev/console", 0o020600, rdev=(5, 1))
        ino += 1
        for n, path in enumerate(modules, 1):
            with open(path, "rb") as f:
                entry(out, ino, "m/%d.ko" % n, 0o100644, f.read())
            ino += 1
        with open(init, "rb") as f:
            entry(out, ino, "init", 0o100755, f.read())
        entry(out, 0, "TRAILER!!!", 0)


if __name__ == "__main__":
    main()
