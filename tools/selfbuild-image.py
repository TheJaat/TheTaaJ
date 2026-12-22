#!/usr/bin/env python3
"""selfbuild-image.py SPEC SCRIPT OUTPUTS - writes the making of the
images' EFI partitions and of the PC's ISO as a script for TheTaaJ's sh
(selfbuild-6, J97/J25 step 6).

What make's iso64 and aarch64-esp do once the loaders are built and the
kernels signed, written out as plain commands for TheTaaJ:

  1. Each EFI partition by tools/esptool - TheTaaJ's FAT code making
     what `mkfs.fat -C -n LABEL IMAGE KIB`, `mmd` and `mcopy` make, byte
     for byte: the PC's build/iso64/efiboot.img (16 MiB) and AArch64's
     build/aarch64/esp.img (32 MiB).
  2. The PC's ISO by tools/mkiso, with the same options as iso64's
     hybrid64: the MBR, stage 1 for the BIOS, the EFI partition for
     UEFI and as partition 2 of the stick.

SOURCE_DATE_EPOCH (the commit's time) is the volume id, every FAT date,
every ISO date and the ISO's disk signature: the Makefile's stamps are
copied into the script as `export` lines - TheTaaJ's sh program cannot
read a script into itself (`.`) yet - so the same commit gives the same
images anywhere.

SPEC, written by the Makefile (make selfbuild-image-scripts):
  == stamps   the stamps file's lines (export NAME=VALUE, and comments)
  == esp      a line an EFI partition: IMAGE KIB LABEL ITEM..., ITEM
              DIR/ for an `mmd`, FILE=PATH for an `mcopy` (esptool's own
              arguments)
  == iso      mkiso's arguments, in a line (none: no ISO, as AArch64's)
Every path in the tree, relative to its top. OUTPUTS: as
tools/selfbuild-loaders.py's, every file of kind image.

The script runs from the top of the tree; ESPTOOL and MKISO name the
tools it runs (esptool and mkiso, by PATH, if not given).
"""

import os
import re
import shlex
import sys

SECTIONS = ("stamps", "esp", "iso")


def fail(message):
    sys.exit(f"selfbuild-image: {message}")


def in_tree(path):
    if not path or os.path.isabs(path) or ".." in path.split("/"):
        fail(f"not a path in the tree, relative to its top: {path!r}")
    return path


def main():
    if len(sys.argv) != 4:
        fail("usage: selfbuild-image.py SPEC SCRIPT OUTPUTS")
    spec, section = {}, None
    with open(sys.argv[1]) as f:
        for line in f:
            line = line.rstrip("\n")
            if line.startswith("== "):
                section = line[3:]
                if section not in SECTIONS:
                    fail(f"no such section: {section}")
                spec[section] = []
            elif line:
                if section is None:
                    fail("a line before the first section")
                spec[section].append(line)
    for name in SECTIONS:
        if name not in spec:
            fail(f"no section {name}")
    # The iso section may be empty: AArch64 has no ISO (its image is the
    # EFI partition alone: aarch64-esp), and the self-build's AArch64
    # script makes only that (selfbuild-a64-1).
    for name in ("stamps", "esp"):
        if not spec[name]:
            fail(f"nothing in section {name}")
    stamps = [line for line in spec["stamps"] if not line.startswith("#")]
    for line in stamps:
        if not re.fullmatch(r"export [A-Z_]+=[A-Za-z0-9._-]+", line):
            fail(f"not a stamp: {line!r}")
    if not any(line.startswith("export SOURCE_DATE_EPOCH=") for line in stamps):
        fail("no SOURCE_DATE_EPOCH in the stamps: the images would have no dates and a random id")
    q = lambda words: " ".join(shlex.quote(w) for w in words)

    lines, outputs = [], []
    say = lines.append
    say("#!/bin/sh")
    say("# image-build.sh - the images' EFI partitions and the PC's ISO, as make")
    say("# makes them (selfbuild-6). Written by tools/selfbuild-image.py from the")
    say("# Makefile (make selfbuild-image-scripts): not to be edited. Run from")
    say("# the top of the tree, the loaders built and the kernels signed there:")
    say("# sh image-build.sh")
    say("set -e")
    say("ESPTOOL=${ESPTOOL:-esptool}")
    say("MKISO=${MKISO:-mkiso}")
    say("")
    say("# The commit's stamps: SOURCE_DATE_EPOCH is the volume ids, the dates")
    say("# and the ISO's disk signature. Copied in: TheTaaJ's sh program cannot")
    say("# read a script into itself (`.`) yet.")
    for line in stamps:
        say(line)

    for esp in spec["esp"]:
        words = shlex.split(esp)
        if len(words) < 4 or not words[1].isdigit():
            fail(f"not IMAGE KIB LABEL ITEM...: {esp!r}")
        image = in_tree(words[0])
        for item in words[3:]:
            if item.endswith("/"):
                continue
            source, sep, _ = item.partition("=")
            if not sep:
                fail(f"an item is DIR/ or FILE=PATH: {item!r}")
            in_tree(source)
        say("")
        say(f"echo '== image-build: {image} =='")
        say(f"$ESPTOOL {q(words)}")
        outputs.append(("image", image))

    if spec["iso"]:
        iso = shlex.split(spec["iso"][0])
        if len(spec["iso"]) != 1 or "-o" not in iso or iso.index("-o") + 1 >= len(iso):
            fail("the iso section is one line of mkiso's arguments, with -o OUT")
        out = in_tree(iso[iso.index("-o") + 1])
        in_tree(iso[-1])
        say("")
        say(f"echo '== image-build: {out} =='")
        say(f"$MKISO {q(iso)}")
        outputs.append(("image", out))
    say("")
    say(f"echo '== image-build: done: {len(outputs)} image{'' if len(outputs) == 1 else 's'} =='")

    with open(sys.argv[2] + ".tmp", "w") as f:
        f.write("\n".join(lines) + "\n")
    os.replace(sys.argv[2] + ".tmp", sys.argv[2])
    with open(sys.argv[3] + ".tmp", "w") as f:
        f.write("".join(f"{kind} {path}\n" for kind, path in outputs))
    os.replace(sys.argv[3] + ".tmp", sys.argv[3])


if __name__ == "__main__":
    main()
