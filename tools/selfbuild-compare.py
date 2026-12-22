#!/usr/bin/env python3
"""selfbuild-compare.py [--kinds K,K] OUTPUTS DIR_A DIR_B - two builds of
the C library compared, file by file, byte for byte (selfbuild-2), or of
the loaders (selfbuild-3), the kernels' signatures (selfbuild-4), the
images (selfbuild-6).

OUTPUTS is the list tools/selfbuild-libc.py or selfbuild-loaders.py
writes beside its script: a line a file, its kind and its path in the
tree -
  c-object        an object of libc/c          (build/c/lib/format.o)
  rust-half       cargo's libc.a               (libc/target/.../libc.a)
  whole           libc.a before thinning       (build/c/thin/whole.a)
  libc            libc.a                       (build/c/libc.a)
  program-object  a C program's object         (build/c/chello.o)
  program         a C program                  (build/c/chello)
  tool            a program for TheTaaJ a script builds and runs, and its
                  object (build/selfbuild/tools/revision): not make's
  header          a header the build writes    (bootloader/headers/revision.h)
  nasm-bin        a boot sector by NASM        (bootloader/build/stage1/mbr.bin)
  nasm-object     an object by NASM            (bootloader/build/stage2/stage2.o)
  loader-object   a loader's object            (bootloader/build/uefi/main.obj)
  loader          a loader                     (bootloader/build/uefi/BOOTX64.EFI)
  signature       a kernel's signature         (build/kernel64.elf.sig)
  image           an EFI partition or an ISO   (build/iso64/efiboot.img)
  crypto-c        crypto's audited C           (build/crypto-c/x86_64/libtaaj_audited.a)
  rust-program    a program of user/           (user/target/.../release/sh)
  kernel          the kernel, symbols filled   (kernel/kernel64/target/.../kernel64)
  kernel-image    the image's stripped kernel  (build/iso64/kernel/kernel.elf)
  disk            a TaajFS disk                (a test disk)
--kinds compares only those. Each file of DIR_A is compared with the same
path in DIR_B. For a file that differs: its sizes and the first offset
that does; for an archive, the first member that differs (or the
members' names, if they are not the same list) and the offset in it. A
line each; the exit status is 1 if any differs or is missing.
"""

import os
import sys

KINDS = ("c-object", "rust-half", "whole", "libc", "program-object", "program",
         "tool", "header", "nasm-bin", "nasm-object", "loader-object", "loader",
         "signature", "image",
         # self-build-7's driver (tools/selfbuild-driver.py) adds:
         "crypto-c", "rust-program", "kernel", "kernel-image", "disk")


def first_difference(a, b):
    for i, (x, y) in enumerate(zip(a, b)):
        if x != y:
            return i
    return min(len(a), len(b))


def members(data):
    """An ar archive's members, as [(name, offset of its data, data)]: GNU's
    format, as llvm-ar and ar write it - "/" the symbol table, "//" the long
    names, "/N" a name from those."""
    if not data.startswith(b"!<arch>\n"):
        return None
    out, names, at = [], b"", 8
    while at + 60 <= len(data):
        header = data[at:at + 60]
        name = header[:16].decode("latin-1").rstrip()
        size = int(header[48:58].decode("latin-1").strip() or "0")
        body = at + 60
        content = data[body:body + size]
        if name == "//":
            names = content
        elif name in ("/", "/SYM64/"):
            out.append(("(the symbol table)", body, content))
        else:
            if name.startswith("/") and name[1:].isdigit():
                start = int(name[1:])
                end = names.index(b"/\n", start)
                name = names[start:end].decode("latin-1")
            elif name.endswith("/"):
                name = name[:-1]
            out.append((name, body, content))
        at = body + size + (size & 1)
    return out


def describe(path, a, b):
    if len(a) == len(b):
        sizes = f"both {len(a)} bytes"
    else:
        sizes = f"{len(a)} and {len(b)} bytes"
    ma, mb = members(a), members(b)
    if ma is not None and mb is not None:
        na, nb = [m[0] for m in ma], [m[0] for m in mb]
        if na != nb:
            i = first_difference(na, nb)
            first = na[i] if i < len(na) else "(none)"
            second = nb[i] if i < len(nb) else "(none)"
            return (f"{path}: {sizes}; the members are not the same list ({len(na)} and {len(nb)}): "
                    f"number {i + 1} is {first} and {second}")
        for (name, at, x), (_, _, y) in zip(ma, mb):
            if x != y:
                return (f"{path}: {sizes}; the first member that differs is {name}, at offset "
                        f"{first_difference(x, y)} of it ({len(x)} and {len(y)} bytes)")
    return f"{path}: {sizes}; the first difference at offset {first_difference(a, b)}"


def main():
    args = sys.argv[1:]
    kinds = set(KINDS)
    if args[:1] == ["--kinds"]:
        kinds = set(args[1].split(","))
        if not kinds <= set(KINDS):
            sys.exit(f"selfbuild-compare: no such kind: {' '.join(sorted(kinds - set(KINDS)))}")
        args = args[2:]
    if len(args) != 3:
        sys.exit("usage: selfbuild-compare.py [--kinds K,K] OUTPUTS DIR_A DIR_B")
    outputs, dir_a, dir_b = args
    files = []
    with open(outputs) as f:
        for line in f:
            kind, path = line.split()
            if kind in kinds:
                files.append((kind, path))
    if not files:
        sys.exit(f"selfbuild-compare: {outputs} lists nothing of {','.join(sorted(kinds))}")
    bad = 0
    for kind, path in files:
        try:
            with open(os.path.join(dir_a, path), "rb") as f:
                a = f.read()
        except OSError:
            print(f"{path}: not in {dir_a}")
            bad += 1
            continue
        try:
            with open(os.path.join(dir_b, path), "rb") as f:
                b = f.read()
        except OSError:
            print(f"{path}: not in {dir_b}")
            bad += 1
            continue
        if a != b:
            print(describe(path, a, b))
            bad += 1
    counts = {k: sum(1 for kind, _ in files if kind == k) for k in KINDS if k in kinds}
    said = ", ".join(f"{n} {k}" for k, n in counts.items() if n)
    if bad:
        print(f"selfbuild-compare: {bad} of {len(files)} files differ ({said})")
        sys.exit(1)
    print(f"selfbuild-compare: {len(files)} file{'' if len(files) == 1 else 's'} the same, byte for byte ({said})")


if __name__ == "__main__":
    main()
