#!/usr/bin/env python3
"""selfbuild-driver.py SPEC SCRIPT OUTPUTS - writes self-build step 7's
driver (J97/J25): one script for TheTaaJ's sh that builds everything make
builds for one CPU's image - and a test disk - from a copy of the tree,
by running the steps' own generated scripts in make's order, then gathers
every product under out/ with make's names. One script a CPU (SPEC's
"arch"): self-build-x86_64.sh for the PC's image (selfbuild-7),
self-build-aarch64.sh for AArch64's (selfbuild-a64-1) - each run by a
TheTaaJ of that CPU, as make's build of that image is on the host.

Why generated (docs/design/self-build.md): TheTaaJ's make is pdpmake and
the Makefile is GNU make's. The steps' scripts are written from the
Makefile's variables already (selfbuild-libc.py, -loaders.py, -sign.py,
-image.py, tools/crypto-c.sh, tools/diskbuild-plan.sh); this one writes
what is left - the cargo builds of user/ and the kernel, the kernel's
symbols, its stripping, the ISO's directory, the test disk's programs -
from the Makefile's variables too (make self-build-scripts writes SPEC),
and the order. A flag changed in the Makefile changes the script, and
self-build-plan-test fails if the script's build and make's differ.

The order is make's for iso64, with one change from the design's list:
the kernel is signed before the loaders are built, because the UEFI
loaders are compiled with the public key (build/keys/kernel-key.h),
which the signing step writes - make's uefi-loader depends on
kernel-key for the same reason. So:

  1. crypto's audited C (tools/crypto-c.sh's script, buildrs-1);
  2. user/'s Rust programs (cargo, as make user64; the kernel holds 70);
  3. libc.a and the C programs (selfbuild-2's script);
  4. the kernel (cargo, as make kernel64) - on the PC its programs
     packed first (tools/lz4pack.c, built here for TheTaaJ, as make's
     user64 packs them; boot-fast-2) - and its symbols written into
     it - tools/fill-symbols.c, built here first for TheTaaJ, reading
     llvm-nm's listing (make runs kernel64/scripts/fill-symbols.py);
  5. the image's kernel: llvm-objcopy --strip-debug (image-strip-1),
     then kernel-sign's script (selfbuild-4): kernel-key.h and the
     signature;
  6. the loaders (selfbuild-3's script: stage 1, the MBR, stage 2,
     BOOTX64.EFI, BOOTAA64.EFI);
  7. the ISO's directory, then the EFI partition and the ISO
     (selfbuild-6's script);
  8. the test disk (selfbuild-5's plan: make-disk.sh), with this build's
     programs (and its `broken`, the first 300 bytes of this build's
     primes);
  9. every product copied to out/PATH, PATH its name in make's tree.

AArch64's (make's kernel-aarch64, aarch64-esp and aarch64-test-disk) is
the same list with that CPU's variables, and three differences, each
the Makefile's: the image's kernel is `llvm-objcopy -O binary` of the
ELF (build/aarch64/Image: QEMU's and the UEFI loader's format), not a
stripped ELF; the loaders' script builds BOOTAA64.EFI alone (no BIOS,
no revision.h: SPEC's loaders-script is that one); and there is no ISO
- its image is the EFI partition (iso-dir and iso-files empty), made
by the image script for AArch64 alone. user/ is built with the
Makefile's --bin list (USER_A64_BINS: a few programs are the PC's).

What TheTaaJ's sh has shaped it: no `.` (the stamps are export lines,
copied in), no `mkdir -p` (each directory made in turn, `md`), no
$(...), pipelines or wildcards (the host runs it with tools/taaj-sh-host
first, which refuses them), arguments in one 16 KiB message (each long
list a response file or one command a file). The steps' scripts run as
`sh FILE`: TheTaaJ's sh program, or on the host, the sh first on PATH -
self-build-plan-test puts taaj-sh-host there.

The programs it runs are named as each step's script names them (clang,
ld.lld, llvm-ar, llvm-objcopy, llvm-nm, cargo, awk, nasm, lld-link,
esptool, mkiso, tfstool, pkgtool by PATH; CLANG, LLD, ... in the
environment to name others). KERNEL_SIGN, REVISION and FILL_SYMBOLS name
the three programs the build makes for TheTaaJ and runs: on the host,
where those do not run, the host's builds of the same sources.

SPEC: sections "== NAME", a word a line (each as the Makefile's recipe
sees it). OUTPUTS: what self-build-plan-test and self-build-test compare,
a line a file: its kind (tools/selfbuild-compare.py's) and its path.
"""

import os
import re
import shlex
import sys

SECTIONS = ("arch", "kernel-objcopy", "stamps", "place", "cargo-home", "remap-file", "user-cargo", "user-bin", "user-programs", "kernel-dir", "kernel-cargo",
            "kernel-elf", "taaj-cflags", "taaj-ldflags", "libc", "crypto-script", "crypto-archive", "libc-script",
            "libc-outputs", "sign-script", "sign-outputs", "loaders-script", "loaders-outputs", "image-script",
            "image-outputs", "iso-dir", "iso-files", "kernel-image", "disk-dir", "disk-programs", "disk-c-programs",
            "c-bin", "packed-dir", "packed-names")
# Sections that may be empty: AArch64 has no ISO, and carries its
# programs as built (no packed-dir, packed-names).
MAY_BE_EMPTY = ("iso-dir", "iso-files", "packed-dir", "packed-names")
ARCHES = ("x86_64", "aarch64")
OUT = "out"
TOOLS = "build/selfbuild/tools"


def fail(message):
    sys.exit(f"selfbuild-driver: {message}")


def in_tree(path):
    if not path or os.path.isabs(path) or ".." in path.split("/") or not re.fullmatch(r"[A-Za-z0-9_./+-]+", path):
        fail(f"not a path in the tree, relative to its top, the script can hold: {path!r}")
    return path


def read_spec(path):
    spec, section = {}, None
    with open(path) as f:
        for line in f:
            line = line.rstrip("\n")
            if line.startswith("== "):
                section = line[3:]
                if section not in SECTIONS:
                    fail(f"{path}: no such section: {section}")
                spec[section] = []
            elif line:
                if section is None:
                    fail(f"{path}: a word before the first section")
                spec[section].append(line)
    missing = [s for s in SECTIONS if s not in spec]
    if missing:
        fail(f"{path}: missing {' '.join(missing)}")
    empty = [s for s in SECTIONS if not spec[s] and s not in MAY_BE_EMPTY]
    if empty:
        fail(f"{path}: nothing in {' '.join(empty)}")
    return spec


def one(spec, name):
    if len(spec[name]) != 1:
        fail(f"{name} must be one word: {spec[name]}")
    return spec[name][0]


def outputs_of(path, kinds):
    """The (kind, path) lines of a step's OUTPUTS file, those of KINDS."""
    found = []
    with open(path) as f:
        for line in f:
            kind, file = line.split()
            if kind in kinds:
                found.append((kind, in_tree(file)))
    return found


def main():
    if len(sys.argv) != 4:
        fail("usage: selfbuild-driver.py SPEC SCRIPT OUTPUTS")
    spec = read_spec(sys.argv[1])
    arch = one(spec, "arch")
    if arch not in ARCHES:
        fail(f"not a CPU the driver is written for: {arch}")
    script_name = f"self-build-{arch}.sh"
    if os.path.basename(sys.argv[2]) != script_name:
        fail(f"the {arch} driver is {script_name}, not {os.path.basename(sys.argv[2])}: the copy runs it by that name")
    stamps = [line for line in spec["stamps"] if not line.startswith("#")]
    for line in stamps:
        if not re.fullmatch(r"export [A-Z_]+=[A-Za-z0-9._-]+", line):
            fail(f"not a stamp: {line!r}")
    names = {line.split("=")[0][7:] for line in stamps}
    for need in ("SOURCE_DATE_EPOCH", "TAAJ_COMMIT", "TAAJ_KERNEL_COMMIT", "TAAJ_BUILD_DATE"):
        if need not in names:
            fail(f"no {need} in the stamps: the build would not be make's")
    place, home, remap = one(spec, "place"), one(spec, "cargo-home"), one(spec, "remap-file")
    for p in (place, home, remap):
        if not os.path.isabs(p) or not re.fullmatch(r"[A-Za-z0-9_./+-]+", p):
            fail(f"not an absolute path the script can hold: {p}")
    user_bin, kernel_dir, kernel_elf = (in_tree(one(spec, n)) for n in ("user-bin", "kernel-dir", "kernel-elf"))
    libc, crypto_script, crypto_archive = (in_tree(one(spec, n)) for n in ("libc", "crypto-script", "crypto-archive"))
    kernel_image, disk_dir, c_bin = (in_tree(one(spec, n)) for n in ("kernel-image", "disk-dir", "c-bin"))
    # The ISO's directory: the PC's alone (the stage 1 and 2 copied in,
    # the kernel image in it); AArch64's kernel image is a file of its own.
    iso_dir = in_tree(one(spec, "iso-dir")) if spec["iso-dir"] else None
    if bool(iso_dir) != bool(spec["iso-files"]):
        fail("iso-dir and iso-files are given together (the PC's ISO) or neither (AArch64)")
    # The PC's programs packed for its kernel (boot-fast-2): where, and
    # programs.rs's names; both or neither.
    packed_dir = in_tree(one(spec, "packed-dir")) if spec["packed-dir"] else None
    if bool(packed_dir) != bool(spec["packed-names"]):
        fail("packed-dir and packed-names are given together (the PC's kernel) or neither (AArch64)")
    for name in spec["packed-names"]:
        if not re.fullmatch(r"[A-Za-z0-9_+-]+", name):
            fail(f"not a program's name: {name!r}")
    for flag in spec["kernel-objcopy"]:
        if not re.fullmatch(r"-[-A-Za-z0-9=]+|binary", flag):
            fail(f"not an llvm-objcopy flag the driver expects: {flag!r}")
    scripts = {n: in_tree(one(spec, f"{n}-script")) for n in ("libc", "sign", "loaders", "image")}
    for program in spec["user-programs"] + spec["disk-programs"] + spec["disk-c-programs"]:
        if not re.fullmatch(r"[A-Za-z0-9_+-]+", program):
            fail(f"not a program's name: {program!r}")
    if not kernel_elf.startswith(kernel_dir + "/"):
        fail(f"the kernel {kernel_elf} is not in {kernel_dir}")
    if iso_dir and not kernel_image.startswith(iso_dir + "/"):
        fail(f"the image's kernel {kernel_image} is not in {iso_dir}")
    if "-fno-ident" not in spec["taaj-cflags"]:
        fail("TAAJ_CFLAGS has no -fno-ident: TheTaaJ's clang would name itself in fill-symbols' object")
    for program in spec["disk-programs"]:
        if program not in spec["user-programs"]:
            fail(f"the test disk's {program} is not one of user/'s programs")
    q = lambda words: " ".join(shlex.quote(w) for w in words)
    up = lambda d: "/".join([".."] * len(d.split("/")))

    lines = []
    say = lines.append
    made = []

    def directory(path):
        parts = path.split("/")
        for i in range(1, len(parts) + 1):
            d = "/".join(parts[:i])
            if d not in made:
                made.append(d)
                say(f"md {shlex.quote(d)}")

    image = {"x86_64": "PC image", "aarch64": "AArch64 image (Image, EFI partition)"}[arch]
    say("#!/bin/sh")
    say(f"# {script_name} - TheTaaJ builds its {image} and a test disk,")
    say("# as make does (selfbuild-7, selfbuild-a64-1; J97/J25). Written by")
    say("# tools/selfbuild-driver.py from the Makefile (make self-build-scripts):")
    say(f"# not to be edited. Run from the top of the tree, which is at {place}:")
    say(f"# sh build/selfbuild/self-build/{script_name}")
    say("# Every product ends in out/, under make's names.")
    say("set -e")
    say("OBJCOPY=${OBJCOPY:-llvm-objcopy}")
    say("NM=${NM:-llvm-nm}")
    say("CLANG=${CLANG:-clang}")
    say("LLD=${LLD:-ld.lld}")
    say("CARGO=${CARGO:-cargo}")
    say("TFSTOOL=${TFSTOOL:-tfstool}")
    say("PKGTOOL=${PKGTOOL:-pkgtool}")
    say(f"FILL_SYMBOLS=${{FILL_SYMBOLS:-{TOOLS}/fill-symbols}}")
    if packed_dir:
        say(f"LZ4PACK=${{LZ4PACK:-{TOOLS}/lz4pack}}")
    say('md() { [ -d "$1" ] || mkdir "$1"; }')
    say("")
    say("# The tree's stamps (make selfbuild-stamps): what make asks git for -")
    say("# TheTaaJ has no .git - and the time every date is. Copied in: TheTaaJ's")
    say("# sh program cannot read a script into itself (`.`).")
    for line in stamps:
        say(line)
    say("# cargo as make runs it (RUSTC_BOOTSTRAP=1: USER_CARGO), offline, its")
    say("# crates.io replaced by the copy's vendored crates (CARGO_HOME's")
    say("# config.toml, tools/self-build-config.sh); rustc run by rustc-remap,")
    say("# which adds the place's path mappings as make's rustc-remap.sh adds")
    say("# its own - a wrapper, which cargo hashes into nothing, where rustflags")
    say("# would rename every crate's objects (tools/rustc-remap); tfstool and")
    say("# pkgtool in their reproducible mode (REPRO_DISKS=yes).")
    say("export RUSTC_BOOTSTRAP=1")
    say(f"export CARGO_HOME={home}")
    say("export RUSTC_WRAPPER=${RUSTC_WRAPPER:-rustc-remap}")
    say(f"export TAAJ_RUSTC_REMAP={remap}")
    say("export CARGO_FLAGS=--offline")
    say("export TAAJ_REPRODUCIBLE=1")

    say("")
    say("echo '== self-build: 1 crypto-c =='")
    directory(os.path.dirname(crypto_archive))
    say(f"sh {crypto_script}")

    say("")
    say("echo '== self-build: 2 user =='")
    say("cd user")
    say(f"$CARGO {q(spec['user-cargo'])} $CARGO_FLAGS")
    say("cd ..")

    say("")
    say("echo '== self-build: 3 libc =='")
    say(f"sh {scripts['libc']}")

    say("")
    say("echo '== self-build: 4 kernel =='")
    directory(TOOLS)
    if packed_dir:
        # The programs packed for it, as make's user64 does (boot-fast-2):
        # tools/lz4pack.c built for TheTaaJ, as fill-symbols is below.
        say(f"$CLANG {q(spec['taaj-cflags'])} -c tools/lz4pack.c -o {TOOLS}/lz4pack.o")
        say(f"$LLD {q(spec['taaj-ldflags'])} {TOOLS}/lz4pack.o {shlex.quote(libc)} -o {TOOLS}/lz4pack")
        directory(packed_dir)
        say(f"$LZ4PACK {packed_dir} {user_bin} {q(spec['packed-names'])}")
    say(f"cd {kernel_dir}")
    say(f"$CARGO {q(spec['kernel-cargo'])} $CARGO_FLAGS")
    say(f"cd {up(kernel_dir)}")
    # fill-symbols for TheTaaJ, as the C programs are built (cprogs64).
    say(f"$CLANG {q(spec['taaj-cflags'])} -c tools/fill-symbols.c -o {TOOLS}/fill-symbols.o")
    say(f"$LLD {q(spec['taaj-ldflags'])} {TOOLS}/fill-symbols.o {shlex.quote(libc)} -o {TOOLS}/fill-symbols")
    say(f"$NM -C --defined-only -n {kernel_elf} > build/selfbuild/kernel64.nm")
    say(f"$FILL_SYMBOLS build/selfbuild/kernel64.nm {kernel_elf}")

    say("")
    say("echo '== self-build: 5 the image kernel, signed =='")
    directory(os.path.dirname(kernel_image))
    # make's: --strip-debug for the PC's ISO (image-strip-1), -O binary
    # for AArch64's Image (kernel-aarch64).
    say(f"$OBJCOPY {q(spec['kernel-objcopy'])} {kernel_elf} {kernel_image}")
    say(f"sh {scripts['sign']}")

    say("")
    say("echo '== self-build: 6 loaders =='")
    say(f"sh {scripts['loaders']}")

    say("")
    say(f"echo '== self-build: 7 {'the ISO' if iso_dir else 'the EFI partition'} =='")
    for item in spec["iso-files"]:
        say(f"cp {in_tree(item)} {iso_dir}/")
    say(f"sh {scripts['image']}")

    say("")
    say("echo '== self-build: 8 the test disk =='")
    for sub in ("user", "c"):
        directory(f"{disk_dir}/{sub}")
    for program in spec["disk-programs"]:
        say(f"cp {user_bin}/{program} {disk_dir}/user/{program}")
    for program in spec["disk-c-programs"]:
        say(f"cp {c_bin}/{program} {disk_dir}/c/{program}")
    # make-test-disk-from's `broken`: the first 300 bytes of the disk's
    # primes - this build's (head is one of TheTaaJ's C tools).
    if "primes" not in spec["disk-programs"]:
        fail("the test disk has no primes, which its broken file is made of")
    say(f"head -c 300 {user_bin}/primes > {disk_dir}/broken")
    say(f"cd {disk_dir}")
    say("sh make-disk.sh")
    say(f"cd {up(disk_dir)}")

    # What is compared: every product, not the intermediate objects (the
    # steps' host checks compare those).
    products = [("crypto-c", crypto_archive)]
    products += [("rust-program", f"{user_bin}/{p}") for p in spec["user-programs"]]
    products += outputs_of(one(spec, "libc-outputs"), {"rust-half", "libc", "program"})
    products += [("kernel", kernel_elf), ("kernel-image", kernel_image)]
    products += outputs_of(one(spec, "sign-outputs"), {"header", "signature"})
    products += outputs_of(one(spec, "loaders-outputs"), {"header", "nasm-bin", "loader"})
    products += outputs_of(one(spec, "image-outputs"), {"image"})
    products += [("disk", f"{disk_dir}/test.disk")]
    paths = [p for _, p in products]
    if len(set(paths)) != len(paths):
        fail("a product is named twice")

    say("")
    say(f"echo '== self-build: 9 out ({len(products)} files) =='")
    directory(OUT)
    for _, path in products:
        directory(f"{OUT}/{os.path.dirname(path)}")
        say(f"cp {path} {OUT}/{path}")
    say("echo '== self-build: done =='")

    with open(sys.argv[2] + ".tmp", "w") as f:
        f.write("\n".join(lines) + "\n")
    os.replace(sys.argv[2] + ".tmp", sys.argv[2])
    with open(sys.argv[3] + ".tmp", "w") as f:
        f.write("".join(f"{kind} {path}\n" for kind, path in products))
    os.replace(sys.argv[3] + ".tmp", sys.argv[3])


if __name__ == "__main__":
    main()
