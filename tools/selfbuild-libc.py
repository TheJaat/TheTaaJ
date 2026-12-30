#!/usr/bin/env python3
"""selfbuild-libc.py SPEC SCRIPT OUTPUTS - writes the C library's build as a
script for TheTaaJ's sh (selfbuild-2, J97 step 2).

TheTaaJ's make is pdpmake, and the Makefile is GNU make's. So the host
writes the build out as plain commands, from the Makefile's own
variables (make selfbuild-libc-scripts writes SPEC: TAAJ_CFLAGS, the
parts of libc/c, LIBC_RUST_PRIVATE (x86-64's _X86), TAAJ_LDFLAGS, C_PROGRAMS, each word
as the recipe's shell sees it), so the script says what libc64 and
cprogs64 do, and cannot drift from them:

  1. The Rust half: cargo build --release in libc/ (the tree's own
     .cargo/config.toml: build-std, the target).
  2. The C half: each file of libc/c by clang, with TAAJ_CFLAGS and the
     part's options (LIBC_PART_FLAGS, and LIBC_MUSL_FLAGS or
     LIBC_LD128_FLAGS by its directory), in the Makefile's order.
  3. libc.a: the Rust half copied, its private names made local
     (llvm-objcopy --strip-debug LIBC_RUST_PRIVATE), the C half added
     (llvm-ar rs, the Makefile's `ar rs`), then thinned as
     tools/thin-archive.py does - by tools/thin-archive.awk, with the
     symbols from llvm-nm, since TheTaaJ has no Python - and written
     again by llvm-ar rcs from the members, in their order.
  4. The C programs: each compiled and linked with ld.lld, TAAJ_LDFLAGS
     and that libc.a.

OUTPUTS is every file the script makes that the host compares, a line
each: its kind and its path (tools/selfbuild-compare.py reads it).

The script is run from the top of the tree (`sh SCRIPT`), and writes
where the Makefile does (build/c, or build/c-aarch64). The programs it
runs are named by CLANG, LLD, AR, OBJCOPY, NM, CARGO and AWK in the
environment (clang, ld.lld, llvm-ar, llvm-objcopy, llvm-nm, cargo, awk
if not given); CARGO_FLAGS is added to cargo's (--offline, on TheTaaJ).
Nothing in it is TheTaaJ's own: the host runs it too (make
libc-build-host-test), which is what shows that it is the Makefile's
build.

What TheTaaJ's sh and programs have shaped it: mkdir has no -p (each
directory made if it is not there), and a program's arguments travel in
one message of 16 KiB, so the archive's long lists go to llvm-ar as
response files, written by echo (a builtin).
"""

import importlib.util
import os
import shlex
import sys

SECTIONS = ("arch", "out", "rust-archive", "cargo-args", "cflags", "part-flags", "musl-flags", "ld128-flags",
            "parts", "objcopy", "ldflags", "programs")
# tools/thin-archive.py's SUPPORT, which thin-archive.awk writes without
# an interval ({16}): POSIX's, but not every awk's.
SUPPORT = r"^(compiler_builtins|[0-9a-f]{16}-)"


def fail(message):
    sys.exit(f"selfbuild-libc: {message}")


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
    for one in ("arch", "out", "rust-archive"):
        if len(spec[one]) != 1:
            fail(f"{path}: {one} must be one word")
    return spec


def thin_archive():
    """tools/thin-archive.py itself: its ALWAYS, and its SUPPORT as checked."""
    here = os.path.dirname(os.path.abspath(__file__))
    loader = importlib.util.spec_from_file_location("thin_archive", os.path.join(here, "thin-archive.py"))
    module = importlib.util.module_from_spec(loader)
    loader.loader.exec_module(module)
    if module.SUPPORT.pattern != SUPPORT:
        fail(f"thin-archive.py's SUPPORT is {module.SUPPORT.pattern}, which thin-archive.awk does not say: change both")
    return sorted(module.ALWAYS)


def q(words):
    return " ".join(shlex.quote(w) for w in words)


def main():
    if len(sys.argv) != 4:
        fail("usage: selfbuild-libc.py SPEC SCRIPT OUTPUTS")
    spec = read_spec(sys.argv[1])
    arch, out, rust_a = spec["arch"][0], spec["out"][0], spec["rust-archive"][0]
    if os.path.isabs(out) or ".." in out.split("/") or os.path.isabs(rust_a):
        fail(f"the build's directories must be the tree's own, relative: {out} {rust_a}")
    always = thin_archive()
    parts = spec["parts"]
    if len(set(parts)) != len(parts):
        fail("a part of libc/c is named twice")
    # One archive member per object, named by its file: two parts of one
    # name in two directories would be one member (thin-archive.py stops).
    bases = [p.rsplit("/", 1)[-1] for p in parts]
    if len(set(bases)) != len(bases):
        fail("two parts of libc/c have one file name: they would be one member of libc.a")

    lines = []
    say = lines.append
    say("#!/bin/sh")
    say(f"# libc-build-{arch}.sh - the C library and the C programs for {arch}, as")
    say("# make libc64 and cprogs64 build them (selfbuild-2). Written by")
    say("# tools/selfbuild-libc.py from the Makefile (make selfbuild-libc-scripts):")
    say("# not to be edited. Run from the top of the tree: sh libc-build-ARCH.sh")
    say("set -e")
    for name, default in (("CLANG", "clang"), ("LLD", "ld.lld"), ("AR", "llvm-ar"), ("OBJCOPY", "llvm-objcopy"),
                          ("NM", "llvm-nm"), ("CARGO", "cargo"), ("AWK", "awk")):
        say(f"{name}=${{{name}:-{default}}}")
    # Each directory made in turn, parents first: TheTaaJ's mkdir has no -p.
    say('md() { [ -d "$1" ] || mkdir "$1"; }')
    made = []

    def directory(path):
        parts_of = path.split("/")
        for i in range(1, len(parts_of) + 1):
            d = "/".join(parts_of[:i])
            if d not in made:
                made.append(d)
                say(f"md {shlex.quote(d)}")

    say("")
    say("echo '== libc-build: the Rust half =='")
    say("export RUSTC_BOOTSTRAP=1")
    say("cd libc")
    say(" ".join(["$CARGO build --release", *(shlex.quote(w) for w in spec["cargo-args"]), "$CARGO_FLAGS"]))
    say("cd ..")

    say("")
    say("echo '== libc-build: the C half =='")
    directory(out + "/lib")
    for d in sorted({os.path.dirname(p) for p in parts if "/" in p}):
        directory(f"{out}/lib/{d}")
    objects = []
    made_files = [("rust-half", rust_a)]
    for part in parts:
        extra = []
        if part.startswith("musl/"):
            extra = spec["musl-flags"]
        elif part.startswith("libm/ld128/"):
            extra = spec["ld128-flags"]
        elif part == "mem":
            # x86-64's memcpy family (LIBC_MEM_X86): its loops must not be
            # made calls to themselves, as libc64 compiles it.
            extra = ["-fno-builtin"]
        obj = f"{out}/lib/{part}.o"
        objects.append(obj)
        made_files.append(("c-object", obj))
        say(f"echo '  CC      libc/c/{part}.c'")
        say(f"$CLANG {q(spec['cflags'] + spec['part-flags'] + extra)} -c {shlex.quote(f'libc/c/{part}.c')} "
            f"-o {shlex.quote(obj)}")

    say("")
    say("echo '== libc-build: libc.a =='")
    new = f"{out}/libc.a.new"
    say(f"cp {shlex.quote(rust_a)} {shlex.quote(new)}")
    say(f"$OBJCOPY --strip-debug {q(spec['objcopy'])} {shlex.quote(new)}")
    listing = f"{out}/c-objects"
    say(f": > {shlex.quote(listing)}")
    for obj in objects:
        say(f"echo {shlex.quote(obj)} >> {shlex.quote(listing)}")
    say(f"$AR rs {shlex.quote(new)} @{shlex.quote(listing)}")
    # thin-archive.py, the same steps: the members' names in order, each
    # one's defined global and undefined symbols (llvm-nm -A: one line a
    # symbol, after ARCHIVE:MEMBER:), the members kept, and the archive
    # written again from them, in a directory of their own.
    thin = f"{out}/thin"
    say(f"rm -rf {shlex.quote(thin)}")
    directory(thin)
    directory(thin + "/members")
    say(f"$AR t {shlex.quote(new)} > {shlex.quote(thin + '/names')}")
    say(f"$NM --defined-only -g -A {shlex.quote(new)} > {shlex.quote(thin + '/defined')}")
    say(f"$NM -u -A {shlex.quote(new)} > {shlex.quote(thin + '/undefined')}")
    say(f"$AWK -v archive={shlex.quote(new)} -v always={shlex.quote(' '.join(always))} -f tools/thin-archive.awk "
        f"{shlex.quote(thin + '/names')} {shlex.quote(thin + '/defined')} {shlex.quote(thin + '/undefined')} "
        f"> {shlex.quote(thin + '/kept')}")
    back = "/".join([".."] * len((thin + "/members").split("/")))
    say(f"cd {shlex.quote(thin + '/members')}")
    say(f"$AR x {shlex.quote(back + '/' + new)}")
    say("$AR rcs ../thin.a @../kept")
    say(f"cd {back}")
    say(f"cp {shlex.quote(thin + '/thin.a')} {shlex.quote(out + '/libc.a')}")
    # The archive before thinning, kept for the comparison (a boot
    # test's report says which step differs first).
    say(f"mv {shlex.quote(new)} {shlex.quote(thin + '/whole.a')}")
    made_files += [("whole", thin + "/whole.a"), ("libc", out + "/libc.a")]

    say("")
    say("echo '== libc-build: the C programs =='")
    for program in spec["programs"]:
        obj, exe = f"{out}/{program}.o", f"{out}/{program}"
        made_files += [("program-object", obj), ("program", exe)]
        say(f"echo '  CC      {program}.c'")
        say(f"$CLANG {q(spec['cflags'])} -c {shlex.quote(f'libc/programs/{program}.c')} -o {shlex.quote(obj)}")
        say(f"$LLD {q(spec['ldflags'])} {shlex.quote(obj)} {shlex.quote(out + '/libc.a')} -o {shlex.quote(exe)}")
    say("")
    say(f"echo '== libc-build: done: libc.a, {len(parts)} parts of libc/c, {len(spec['programs'])} programs =='")

    text = "\n".join(lines) + "\n"
    tmp = sys.argv[2] + ".tmp"
    with open(tmp, "w") as f:
        f.write(text)
    os.replace(tmp, sys.argv[2])
    with open(sys.argv[3] + ".tmp", "w") as f:
        f.write("".join(f"{kind} {path}\n" for kind, path in made_files))
    os.replace(sys.argv[3] + ".tmp", sys.argv[3])


if __name__ == "__main__":
    main()
