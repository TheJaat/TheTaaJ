#!/usr/bin/env python3
"""selfbuild-sign.py SPEC SCRIPT OUTPUTS - writes the kernel's signing as a
script for TheTaaJ's sh (selfbuild-4, J97 step 4).

What make does with tools/kernel-sign.c (K107), written out as plain
commands for TheTaaJ:

  1. kernel-sign, compiled and linked for TheTaaJ as the C programs are
     (TAAJ_CFLAGS, TAAJ_LDFLAGS, libc.a) into build/selfbuild/tools. The
     host builds it from kernel-sign.c and Monocypher's two files; on
     TheTaaJ, Monocypher is in libc.a already (the crypto crate's C,
     from the same ports/monocypher), so only kernel-sign.c is compiled -
     a second copy would be the same functions twice at the link.
  2. kernel-key.h: `kernel-sign header KEY build/keys/kernel-key.h`, as
     make's kernel-key target - the public key the UEFI loaders are
     built with (selfbuild-3's script reads it there).
  3. The kernels' signatures: `kernel-sign sign KEY FILE`, as iso64 signs
     the PC's stripped kernel (then moved to build/kernel64.elf.sig, as
     iso64 moves it) and aarch64-esp the AArch64 kernel's image
     (build/aarch64/Image.sig). Ed25519 signs deterministically (RFC
     8032): one key and one file give one signature, wherever made.

KEY is the key's file: build/keys/kernel.key if not given (make's
KERNEL_KEY). It is never made here: TheTaaJ has the installation's key
given (a test's own on its disk), as make is given KERNEL_KEY; keygen
reads /dev/urandom and stays the host's.

SPEC: TAAJ_CFLAGS, TAAJ_LDFLAGS and the C library for the CPU the script
runs on, Monocypher's directory, and the two kernels' paths (the
Makefile's, from the top). OUTPUTS: as tools/selfbuild-loaders.py's
(kinds tool, header, signature).

The script runs from the top of the tree; KERNEL_SIGN names the
kernel-sign it runs (the one it builds if not given: the host's test
gives the host's, as a program for TheTaaJ does not run on the host).
"""

import os
import shlex
import sys

SECTIONS = ("taaj-cflags", "taaj-ldflags", "libc", "monocypher", "kernel", "kernel-sig", "kernel-aarch64")
OUT = "build/selfbuild"


def fail(message):
    sys.exit(f"selfbuild-sign: {message}")


def main():
    if len(sys.argv) != 4:
        fail("usage: selfbuild-sign.py SPEC SCRIPT OUTPUTS")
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
                    fail("a word before the first section")
                spec[section].append(line)
    for name in SECTIONS:
        if name not in spec:
            fail(f"no section {name}")
    # One CPU's kernel may be left out: the self-build's drivers
    # (selfbuild-7, make self-build-scripts) each build and sign one -
    # the PC's script the PC's kernel (kernel-aarch64 empty), AArch64's
    # the Image (kernel and kernel-sig empty; selfbuild-a64-1). The steps'
    # own script (make selfbuild-sign-scripts) signs both.
    for name in ("kernel", "kernel-sig", "kernel-aarch64"):
        if not spec[name]:
            spec[name] = [None]
    if (spec["kernel"] == [None]) != (spec["kernel-sig"] == [None]):
        fail("kernel and kernel-sig are given together, or neither")
    if spec["kernel"] == [None] and spec["kernel-aarch64"] == [None]:
        fail("no kernel to sign: kernel, kernel-aarch64 or both")
    for name in SECTIONS[2:]:
        if spec[name] == [None]:
            continue
        if len(spec[name]) != 1 or os.path.isabs(spec[name][0]) or ".." in spec[name][0].split("/"):
            fail(f"{name} must be one path in the tree, relative: {spec[name]}")
    libc, mono = spec["libc"][0], spec["monocypher"][0]
    kernel, kernel_sig, a64 = spec["kernel"][0], spec["kernel-sig"][0], spec["kernel-aarch64"][0]
    q = lambda words: " ".join(shlex.quote(w) for w in words)

    lines = []
    say = lines.append
    say("#!/bin/sh")
    say("# sign-build.sh - the kernel's signing, as make does it (selfbuild-4):")
    say("# kernel-sign built for TheTaaJ, the loaders' kernel-key.h, the PC's and")
    say("# AArch64's kernels signed. Written by tools/selfbuild-sign.py from the")
    say("# Makefile (make selfbuild-sign-scripts): not to be edited. Run from the")
    say("# top of the tree: sh sign-build.sh")
    say("set -e")
    say("CLANG=${CLANG:-clang}")
    say("LLD=${LLD:-ld.lld}")
    say(f"KERNEL_SIGN=${{KERNEL_SIGN:-{OUT}/tools/kernel-sign}}")
    say("KEY=${KEY:-build/keys/kernel.key}")
    say('md() { [ -d "$1" ] || mkdir "$1"; }')
    say("")
    say("echo '== sign-build: kernel-sign =='")
    for d in ("build", OUT, f"{OUT}/tools"):
        say(f"md {d}")
    obj, tool = f"{OUT}/tools/kernel-sign.o", f"{OUT}/tools/kernel-sign"
    # No .comment naming the compiler in the object: TAAJ_CFLAGS has
    # -fno-ident since selfbuild-2 (said here too until selfbuild-7).
    if "-fno-ident" not in spec["taaj-cflags"]:
        fail("TAAJ_CFLAGS has no -fno-ident: TheTaaJ's clang would name itself in the object (selfbuild-2)")
    say(f"$CLANG {q(spec['taaj-cflags'])} -I{mono} -I{mono}/optional -c tools/kernel-sign.c -o {obj}")
    say(f"$LLD {q(spec['taaj-ldflags'])} {obj} {shlex.quote(libc)} -o {tool}")
    say("")
    say("echo '== sign-build: kernel-key.h =='")
    say("md build/keys")
    say("$KERNEL_SIGN header $KEY build/keys/kernel-key.h")
    say("")
    say("echo '== sign-build: the kernels =='")
    if kernel:
        say(f"$KERNEL_SIGN sign $KEY {kernel}")
        say(f"mv {kernel}.sig {kernel_sig}")
    if a64:
        say(f"$KERNEL_SIGN sign $KEY {a64}")
    say("")
    say(f"echo '== sign-build: done: kernel-sign, kernel-key.h, {'two signatures' if kernel and a64 else 'the signature'} =='")
    outputs = [("tool", obj), ("tool", tool), ("header", "build/keys/kernel-key.h")]
    outputs += ([("signature", kernel_sig)] if kernel else []) + ([("signature", a64 + ".sig")] if a64 else [])
    with open(sys.argv[2] + ".tmp", "w") as f:
        f.write("\n".join(lines) + "\n")
    os.replace(sys.argv[2] + ".tmp", sys.argv[2])
    with open(sys.argv[3] + ".tmp", "w") as f:
        f.write("".join(f"{kind} {path}\n" for kind, path in outputs))
    os.replace(sys.argv[3] + ".tmp", sys.argv[3])


if __name__ == "__main__":
    main()
