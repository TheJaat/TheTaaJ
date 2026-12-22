#!/usr/bin/env python3
"""selfbuild-loaders.py SPEC SCRIPT OUTPUTS - writes the loaders' build as a
script for TheTaaJ's sh (selfbuild-3, J97 step 3).

What make builds of TheBootloader (build-bootloader, uefi-loader and
aarch64-esp's loader), written out as plain commands that TheTaaJ's own
tools can run:

  1. The revision tool (bootloader/tools/revision/revision.c), compiled
     and linked for TheTaaJ as the C programs are (TAAJ_CFLAGS,
     TAAJ_LDFLAGS, libc.a), into build/selfbuild/tools/revision.
  2. revision.h: that tool run in bootloader/ as make's increase-build
     runs it ("build gcc"), with SOURCE_DATE_EPOCH from the stamps
     (build/selfbuild/stamps, copied into the script's first lines):
     TheTaaJ has no .git to ask the commit's time of, so the host writes
     it with the tree. With it the tool writes that time (UTC) and does
     not count up (repro-1).
  3. Stage 1, the MBR and the disk boot sector by NASM (-f bin), stage 2's
     two assembly files (-f elf32), each in its own directory and named
     as its Makefile names it (./stage1.asm: NASM writes the name into an
     ELF object's file symbol).
  4. Stage 2's C files by clang for i686 (GCC_FLAGS), then stage2.bin by
     ld.lld -O0 with stage2.ld. make links with GNU ld; ld.lld gives the
     same bytes only without its string merging (-O0: GNU ld merges none
     here) and with stage2.ld's fill for the gaps in .text (TheBootloader,
     selfbuild-3).
  5. BOOTX64.EFI and BOOTAA64.EFI: main.c, aarch64.c and Monocypher by
     clang for Windows' targets, linked by lld-link (-Brepro). The
     kernel's public key is build/keys/kernel-key.h, in the tree.

With a section "loaders" in SPEC (selfbuild-a64-1), only the loaders it
names are built: "BOOTAA64.EFI" alone is what AArch64's image needs
(aarch64-esp), and the self-build's AArch64 driver builds only that -
no revision tool and no revision.h (aarch64.c does not include it), no
BIOS loader, no BOOTX64.EFI. Without the section, everything above.

SPEC is written by make selfbuild-loader-scripts: TheBootloader's three
Makefiles' variables (tools/selfbuild-loader-vars.mk prints them, a
section "DIR:NAME" each), TAAJ_CFLAGS, TAAJ_LDFLAGS and the C library
for the CPU the script runs on, and where TheBootloader is (its absolute
path, which its Makefiles put in front of every -I: here each is made
relative to the directory the command runs in).

OUTPUTS is every file the script makes, a line each: its kind and its
path in the tree (tools/selfbuild-compare.py reads it). The kinds:
  tool            a program for TheTaaJ the script builds and runs (the
                  revision tool and its object): not make's, compared
                  only with another run of the script
  header          revision.h
  nasm-bin        stage1.bin, mbr.bin, diskboot.bin
  nasm-object     stage2.o, longmode.o
  loader-object   stage 2's C objects (.elf), the UEFI loaders' (.obj)
  loader          stage2.bin, BOOTX64.EFI, BOOTAA64.EFI

The script runs from the top of the tree (`sh SCRIPT`) and writes where
make does (bootloader/build/...). The programs it runs are named by
CLANG, LLD, LLD_LINK and NASM (clang, ld.lld, lld-link, nasm if not
given) and REVISION (the tool it builds, if not given - the host's test
gives the host's own build of the same source, since a program for
TheTaaJ does not run on the host; a path from bootloader/, or absolute).
What TheTaaJ's sh has shaped it: no mkdir -p (each directory made if it
is not there), no $(...) in it (the host runs it with TheTaaJ's own shell
language, tools/taaj-sh-host.rs, which refuses one).
"""

import os
import re
import shlex
import sys

TOP_SECTIONS = ("taaj-cflags", "taaj-ldflags", "libc", "bootloader")
DIRS = ("stage1", "stage2", "uefi")
DIR_PATHS = {"stage1": "bootloader/src/boot/stage1", "stage2": "bootloader/src/boot/stage2",
             "uefi": "bootloader/src/boot/uefi"}
# Where the commands put what they make, and what they read, from the top.
MONOCYPHER = "ports/monocypher/src"
KEYS = "build/keys"
OUT = "build/selfbuild"


def fail(message):
    sys.exit(f"selfbuild-loaders: {message}")


def read_spec(path):
    spec, section = {}, None
    with open(path) as f:
        for line in f:
            line = line.rstrip("\n")
            if line.startswith("== "):
                section = line[3:]
                spec.setdefault(section, [])
            elif line:
                if section is None:
                    fail(f"{path}: a word before the first section")
                spec[section].append(line)
    for name in TOP_SECTIONS:
        if name not in spec:
            fail(f"{path}: no section {name}")
    for one in ("libc", "bootloader"):
        if len(spec[one]) != 1:
            fail(f"{path}: {one} must be one word")
    return spec


def q(words):
    return " ".join(shlex.quote(w) for w in words)


def back(directory):
    """The way from `directory` (a path from the top) back to the top."""
    return "/".join([".."] * len(directory.split("/")))


def to_bootloader(directory):
    """The way from one of TheBootloader's directories to its top, as its
    Makefiles' ROOT_DIR (bootloader/src/boot/stage1: ../../..)."""
    return back(directory[len("bootloader/"):])


def main():
    if len(sys.argv) != 4:
        fail("usage: selfbuild-loaders.py SPEC SCRIPT OUTPUTS")
    spec = read_spec(sys.argv[1])
    bootloader = spec["bootloader"][0].rstrip("/")
    if not os.path.isabs(bootloader):
        fail(f"bootloader must be its absolute path (its Makefiles' ROOT_DIR): {bootloader}")
    libc = spec["libc"][0]
    stamps = [w for w in spec.get("stamps", []) if not w.startswith("#")]
    if not any(w.startswith("export SOURCE_DATE_EPOCH=") for w in stamps):
        fail("the stamps have no SOURCE_DATE_EPOCH (make selfbuild-stamps)")
    for w in stamps:
        if not re.fullmatch(r"export [A-Z_]+=[A-Za-z0-9._-]+", w):
            fail(f"a line of the stamps is not export NAME=WORD: {w}")
    if os.path.isabs(libc) or ".." in libc.split("/"):
        fail(f"the C library must be the tree's own, relative: {libc}")

    def var(directory, name):
        return spec.get(f"{directory}:{name}", [])

    def one(directory, name):
        words = var(directory, name)
        if len(words) != 1:
            fail(f"{directory}'s {name} is not one word: {words}")
        return words[0]

    def relative(directory, words):
        """Words of a Makefile's: -I with TheBootloader's absolute path (in
        one word or after -I) made relative to `directory`."""
        bl = to_bootloader(directory)
        out = []
        for w in words:
            for prefix in ("-I", ""):
                if w.startswith(prefix + bootloader + "/") or w == prefix + bootloader:
                    w = prefix + bl + w[len(prefix + bootloader):]
                    break
            if bootloader in w:
                fail(f"{directory}: a word with TheBootloader's path left in it: {w}")
            out.append(w)
        return out

    # What the commands are made of: each Makefile's own variables.
    for d in DIRS:
        if one(d, "CC") != "clang":
            fail(f"{d}'s CC is {one(d, 'CC')}: the script builds with clang (BOOT_CC=gcc is not TheTaaJ's)")
    if one("stage1", "ASM") != "nasm" or one("stage2", "ASM") != "nasm":
        fail("the BIOS loader is not assembled by nasm")
    if one("uefi", "LINK") != "lld-link":
        fail(f"the UEFI loaders are not linked by lld-link: {one('uefi', 'LINK')}")
    if var("stage2", "LDFLAGS") != ["-m", "elf_i386"]:
        fail(f"stage 2's LDFLAGS are {var('stage2', 'LDFLAGS')}: its recipe links -m elf_i386, which the script says")
    # The sources as the recipes name them ($<): GNU make takes the "./"
    # off the Makefiles' $(SRC_DIR)/x.asm. NASM writes the name it is
    # given into an ELF object's file symbol, so "./longmode.asm" made
    # another longmode.o (2 bytes longer) than make's "longmode.asm".
    def as_make_names(words):
        return [w[2:] if w.startswith("./") else w for w in words]
    stage1_sources = as_make_names(var("stage1", "SRC"))
    stage2_asm = as_make_names(var("stage2", "ASM_SRC"))
    stage2_c = as_make_names(var("stage2", "C_SRC"))
    if not stage1_sources or not stage2_asm or not stage2_c or stage2_asm[0] != "stage2.asm":
        fail("the BIOS loader's sources are not what its Makefiles list (stage2.asm first)")
    if var("uefi", "SOURCES") != ["main.c"]:
        fail(f"the PC's UEFI loader is {var('uefi', 'SOURCES')}, not main.c: say so here")

    # Which loaders (the optional section "loaders"): all by default.
    ALL = ("bios", "BOOTX64.EFI", "BOOTAA64.EFI")
    wanted = spec.get("loaders") or list(ALL)
    for w in wanted:
        if w not in ALL:
            fail(f"not a loader the script can build: {w} (one of {' '.join(ALL)})")
    bios = "bios" in wanted

    lines = []
    say = lines.append
    outputs = []
    made = []

    def directory(path):
        parts = path.split("/")
        for i in range(1, len(parts) + 1):
            d = "/".join(parts[:i])
            if d not in made:
                made.append(d)
                say(f"md {shlex.quote(d)}")

    say("#!/bin/sh")
    say("# loaders-build.sh - TheTaaJ's loaders, as make builds them (selfbuild-3):")
    say("# the revision tool and revision.h, stage 1, the MBR, the disk boot")
    say("# sector and stage 2 (NASM, clang, ld.lld), BOOTX64.EFI and BOOTAA64.EFI")
    say("# (clang, lld-link). Written by tools/selfbuild-loaders.py from")
    say("# TheBootloader's Makefiles (make selfbuild-loader-scripts): not to be")
    say("# edited. Run from the top of the tree: sh loaders-build.sh")
    if list(wanted) != list(ALL):
        say(f"# This one builds only {' and '.join(wanted)} (its spec's \"loaders\").")
    say("set -e")
    for name, default in (("CLANG", "clang"), ("LLD", "ld.lld"), ("LLD_LINK", "lld-link"), ("NASM", "nasm"),
                          ("REVISION", f"../{OUT}/tools/revision")):
        say(f"{name}=${{{name}:-{default}}}")
    # Each directory made in turn, parents first: TheTaaJ's mkdir has no -p.
    say('md() { [ -d "$1" ] || mkdir "$1"; }')
    say("# The tree's stamps (build/selfbuild/stamps, as make selfbuild-stamps")
    say("# wrote them): the commit's time, which a build on the host asks git")
    say("# for (the Makefile's SOURCE_DATE_EPOCH), and the commits. Without it")
    say("# revision.h would say the time the script ran, and count up. Copied")
    say("# in, not read with `.`: the sh program on TheTaaJ (libc's) cannot read")
    say("# a script into itself yet - only the interactive shell can.")
    for line in stamps:
        say(line)

    # The revision tool and revision.h are the BIOS loader's (stage 2
    # prints the build): the UEFI loaders include neither.
    if bios:
        say("")
        say("echo '== loaders-build: the revision tool =='")
        directory(f"{OUT}/tools")
        tool_obj, tool = f"{OUT}/tools/revision.o", f"{OUT}/tools/revision"
        # No .comment naming the compiler in the object: TAAJ_CFLAGS has
        # -fno-ident since selfbuild-2 (this script said it itself until the
        # two met in selfbuild-7: twice on one line).
        if "-fno-ident" not in spec["taaj-cflags"]:
            fail("TAAJ_CFLAGS has no -fno-ident: TheTaaJ's clang would name itself in the object (selfbuild-2)")
        say(f"$CLANG {q(spec['taaj-cflags'])} -c bootloader/tools/revision/revision.c -o {tool_obj}")
        say(f"$LLD {q(spec['taaj-ldflags'])} {tool_obj} {shlex.quote(libc)} -o {tool}")
        outputs += [("tool", tool_obj), ("tool", tool)]

        say("")
        say("echo '== loaders-build: revision.h =='")
        say("cd bootloader")
        say("$REVISION build gcc")
        say("cd ..")
        outputs.append(("header", "bootloader/headers/revision.h"))

        say("")
        say("echo '== loaders-build: stage 1, the MBR, the disk boot sector =='")
        d = DIR_PATHS["stage1"]
        to_top, bl = back(d), to_bootloader(d)
        build = f"{bl}/build/stage1"
        directory("bootloader/build/stage1")
        say(f"cd {d}")
        inc1 = f"{bl}/{one('stage1', 'BOOT_STAGE1_INCLUDE')}"
        inc0 = f"{bl}/{one('stage1', 'BOOT_COMMON_INCLUDE')}"
        for source in stage1_sources:
            name = os.path.basename(source)[:-len(".asm")]
            # The listing as make writes it (-Lm -Ls -l): its time is
            # NASM's __?TIME?__, in the listing only, not compared.
            say(f"echo '  NASM    {name}.asm'")
            say(f"$NASM {q(var('stage1', 'STAGE1_ASFLAGS'))} -I {inc1} -Lm -Ls -l {build}/{name}.lst "
                f"-dARCH={one('stage1', 'ARCH')} -I {inc0} {source} -o {build}/{name}.bin")
            outputs.append(("nasm-bin", f"bootloader/build/stage1/{name}.bin"))
        say(f"cd {to_top}")

        say("")
        say("echo '== loaders-build: stage 2 =='")
        d = DIR_PATHS["stage2"]
        to_top, bl = back(d), to_bootloader(d)
        build = f"{bl}/build/stage2"
        directory("bootloader/build/stage2")
        say(f"cd {d}")
        objects = []
        for source in stage2_asm:
            name = os.path.basename(source)[:-len(".asm")]
            say(f"echo '  NASM    {name}.asm'")
            say(f"$NASM {q(var('stage2', 'STAGE2_ASFLAGS'))} -I {bl}/{one('stage2', 'BOOT_COMMON_INCLUDE')} "
                f"-I {bl}/{one('stage2', 'BOOT_STAGE2_ASM_INCLUDE')} {source} -o {build}/{name}.o")
            objects.append(f"{build}/{name}.o")
            outputs.append(("nasm-object", f"bootloader/build/stage2/{name}.o"))
        includes = [f"-I {bl}/{one('stage2', n)}"
                    for n in ("BOOT_STAGE2_C_INCLUDE", "BOOT_STAGE2_C_STD_INCLUDE", "HEADERS")]
        for source in stage2_c:
            name = os.path.basename(source)[:-len(".c")]
            say(f"echo '  CC      {name}.c'")
            say(f"$CLANG {q(var('stage2', 'GCC_FLAGS'))} {' '.join(includes)} -c {source} -o {build}/{name}.elf")
            objects.append(f"{build}/{name}.elf")
            outputs.append(("loader-object", f"bootloader/build/stage2/{name}.elf"))
        say("echo '  LD      stage2.bin'")
        say(f"$LLD -O0 -m elf_i386 -T stage2.ld --oformat binary -o {build}/stage2.bin {' '.join(objects)}")
        outputs.append(("loader", "bootloader/build/stage2/stage2.bin"))
        say(f"cd {to_top}")

    d = DIR_PATHS["uefi"]
    to_top, bl = back(d), to_bootloader(d)
    build = f"{bl}/build/uefi"
    mono = f"{to_top}/{MONOCYPHER}"
    keys = f"{to_top}/{KEYS}"
    cflags = relative(d, var("uefi", "CFLAGS"))
    a64 = relative(d, var("uefi", "A64_CFLAGS"))
    ldflags = var("uefi", "LDFLAGS")
    for name, flags, prefix, main_c, main_flags, target in (
            ("BOOTX64.EFI", cflags, "", "main.c", [f"-I{mono}", f"-I{mono}/optional", f"-I{keys}"], "the PC"),
            ("BOOTAA64.EFI", a64, "aarch64-", "aarch64.c",
             [f"-I{bl}/headers/boot", f"-I{mono}", f"-I{mono}/optional", f"-I{keys}"], "AArch64")):
        if name not in wanted:
            continue
        say("")
        say(f"echo '== loaders-build: {name} ({target}) =='")
        directory("bootloader/build/uefi")
        say(f"cd {d}")
        main_obj = f"{main_c[:-2]}.obj"
        # The Makefile's own rules: the loader with the key, Monocypher
        # as it is (its warnings are its authors', -Wno-error).
        say(f"echo '  CC      {main_c}'")
        say(f"$CLANG {q(flags + main_flags)} -c {main_c} -o {build}/{main_obj}")
        say("echo '  CC      monocypher.c'")
        say(f"$CLANG {q(flags)} -Wno-error -I{mono} -c {mono}/monocypher.c -o {build}/{prefix}monocypher.obj")
        say("echo '  CC      monocypher-ed25519.c'")
        say(f"$CLANG {q(flags)} -Wno-error -I{mono} -I{mono}/optional -c {mono}/optional/monocypher-ed25519.c "
            f"-o {build}/{prefix}monocypher-ed25519.obj")
        objs = [f"{build}/{main_obj}", f"{build}/{prefix}monocypher.obj", f"{build}/{prefix}monocypher-ed25519.obj"]
        say(f"echo '  LINK    {name}'")
        say(f"$LLD_LINK {q(ldflags)} -out:{build}/{name} {' '.join(objs)}")
        say(f"cd {to_top}")
        outputs += [("loader-object", "bootloader/build/uefi/" + os.path.basename(o)) for o in objs]
        outputs.append(("loader", f"bootloader/build/uefi/{name}"))

    say("")
    built = ([f"the revision tool, revision.h, {len(stage1_sources)} boot sectors, stage2.bin"] if bios else []) + \
        [w for w in ALL[1:] if w in wanted]
    say(f"echo '== loaders-build: done: {', '.join(built)} =='")

    text = "\n".join(lines) + "\n"
    if bootloader in text:
        fail("a path of this machine's is left in the script")
    with open(sys.argv[2] + ".tmp", "w") as f:
        f.write(text)
    os.replace(sys.argv[2] + ".tmp", sys.argv[2])
    with open(sys.argv[3] + ".tmp", "w") as f:
        f.write("".join(f"{kind} {path}\n" for kind, path in outputs))
    os.replace(sys.argv[3] + ".tmp", sys.argv[3])


if __name__ == "__main__":
    main()
