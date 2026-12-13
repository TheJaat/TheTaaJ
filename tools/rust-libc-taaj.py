#!/usr/bin/env python3
"""rust-libc-taaj.py - the `libc` crate's module for TheTaaJ (J15),
written from TheTaaJ's own C headers, so that Rust's std and our C
library agree on every type, structure and number by construction.

    rust-libc-taaj.py MANIFEST OUT.rs

MANIFEST names what to write, a line each (# starts a comment):

    type NAME          a typedef: `pub type NAME = <its C type>;`
    struct NAME        a structure (struct NAME), field by field
    typestruct NAME    a structure known by its typedef (NAME, no `struct`)
    opaque NAME SIZE?  a type programs never look inside (pthread_mutex_t):
                       its bytes only, with its size and alignment
    const NAME TYPE    a number from a #define or an enum (TYPE: the Rust
                       type it has, c_int or mode_t, say)
    consts auto        every number the headers #define that the crate
                       knows by name, with the type the crate gives it
                       (not the initializers, pointers or the
                       int_least types, which are not numbers it has)
    check NAME [size]  a structure the crate defines elsewhere (its common
                       Unix part): only checked, as below - with "size",
                       its size and alignment only (its fields named
                       otherwise in C, as in6_addr's union)
    checktype NAME     a typedef the crate defines elsewhere: its size
                       checked against ours
    initializer NAME TYPE   a static initializer (PTHREAD_MUTEX_INITIALIZER)
                       of an opaque TYPE: its bytes, as C lays them out
    fn TEXT            an extern "C" declaration, written as given
    raw TEXT           a line of Rust, written as given

Everything is asked of clang, compiling with TheTaaJ's headers for each
CPU (x86_64 and AArch64): typedefs and fields from its AST, layouts from
its record dump, numbers from the assembly of a constant. Where the two
CPUs differ (c_char's sign, say), each gets its own, under #[cfg].

And every structure written or checked gets compile-time assertions -
its size, its alignment and each field's offset, as clang laid them out
- so a layout that ever differs from the headers is a compile error in
the crate, not memory read wrong.
"""
import os
import re
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
INCLUDE = os.path.join(ROOT, "libc/include")
ARCHES = {"x86_64": "x86_64-unknown-none-elf", "aarch64": "aarch64-unknown-none-elf"}
HEADERS = ["sys/types.h", "stdint.h", "stddef.h", "time.h", "signal.h", "pthread.h", "sys/socket.h",
           "netinet/in.h", "netinet/tcp.h", "arpa/inet.h", "poll.h", "dirent.h", "fcntl.h", "sys/stat.h",
           "unistd.h", "errno.h", "sys/wait.h", "netdb.h", "sys/mman.h", "sys/time.h", "sys/resource.h",
           "sys/uio.h", "sys/utsname.h", "pwd.h", "grp.h", "termios.h", "sys/ioctl.h", "sched.h", "limits.h",
           "stdio.h", "stdlib.h", "string.h", "locale.h", "spawn.h", "dlfcn.h", "sys/statvfs.h", "sys/un.h", "sys/file.h",
           "net/if.h", "langinfo.h", "sys/select.h", "elf.h", "link.h", "semaphore.h", "utime.h"]

C_TO_RUST = {
    "char": "c_char", "signed char": "c_schar", "unsigned char": "c_uchar",
    "short": "c_short", "unsigned short": "c_ushort", "int": "c_int", "unsigned int": "c_uint",
    "long": "c_long", "unsigned long": "c_ulong", "long long": "c_longlong", "unsigned long long": "c_ulonglong",
    "float": "c_float", "double": "c_double", "void": "c_void", "_Bool": "bool",
}


# The crate's own typedefs (src/unix/mod.rs, for every Unix): used by
# name, and their sizes checked (checktype).
COMMON = {"intmax_t", "uintmax_t", "size_t", "ptrdiff_t", "intptr_t", "uintptr_t", "ssize_t", "pid_t",
          "in_addr_t", "in_port_t", "sighandler_t", "cc_t", "uid_t", "gid_t", "locale_t"}


def clang():
    return os.environ.get("CLANG", "clang")


def headers_present():
    return [h for h in HEADERS if os.path.exists(os.path.join(INCLUDE, h))]


def compile_c(arch, body, args):
    with tempfile.NamedTemporaryFile("w", suffix=".c", delete=False) as f:
        for h in headers_present():
            f.write(f"#include <{h}>\n")
        f.write(body)
        name = f.name
    try:
        done = subprocess.run([clang(), f"--target={ARCHES[arch]}", "-ffreestanding", "-nostdlibinc",
                               "-isystem", INCLUDE, "-D_GNU_SOURCE", "-w"] + args + [name],
                              capture_output=True, text=True)
    finally:
        os.unlink(name)
    if done.returncode != 0:
        raise SystemExit(f"rust-libc-taaj: clang ({arch}) refused:\n{done.stderr[-3000:]}")
    return done.stdout + done.stderr


def rust_of(c, exported):
    """A C type (as clang spells it) in Rust, typedef names kept when the
    module exports them."""
    c = c.strip()
    array = re.match(r"^(.*)\[(\d+)\]$", c)
    if array:
        return f"[{rust_of(array.group(1), exported)}; {array.group(2)}]"
    if "(*)" in c:
        return "usize"  # a function pointer: an address, as the crate writes them
    if c.endswith("*"):
        inner = c[:-1].strip()
        const = inner.startswith("const ")
        inner = inner.removeprefix("const ").strip()
        target = rust_of(inner, exported) if inner not in ("void",) else "c_void"
        return f"*{'const' if const else 'mut'} {target}"
    c = c.removeprefix("const ").removeprefix("volatile ").strip()
    if c.startswith("struct ") or c.startswith("union "):
        return "crate::" + c.split(" ", 1)[1]
    if c in C_TO_RUST:
        return C_TO_RUST[c]
    if c in COMMON:
        return "crate::" + c
    # C's fixed-width integers are Rust's own: the crate's uint32_t and the
    # like are deprecated aliases (J21: warnings denied in rustc's build).
    fixed = re.match(r"^(u?)int(8|16|32|64)_t$", c)
    if fixed and c not in exported:
        return ("u" if fixed.group(1) else "i") + fixed.group(2)
    if c in exported or c in ("size_t", "ssize_t", "uintptr_t", "intptr_t"):
        return "crate::" + c
    raise SystemExit(f"rust-libc-taaj: no Rust for the C type {c!r}")


def canonical_types(arch, names):
    """Each typedef's canonical C type, from the AST of a probe."""
    body = "struct __taaj_probe {\n" + "".join(f"    {n} f_{n};\n" for n in names) + "};\nstruct __taaj_probe __taaj_probe_v;\n"
    out = compile_c(arch, body, ["-fsyntax-only", "-Xclang", "-ast-dump", "-Xclang", "-ast-dump-filter=__taaj_probe"])
    found = {}
    for line in out.splitlines():
        m = re.search(r"FieldDecl .* f_(\w+) '([^']*)'(?::'([^']*)')?", line)
        if m:
            found[m.group(1)] = (m.group(3) or m.group(2))
    return found


def layouts(arch, records):
    """Each record's fields (name, C type, offset), size and alignment."""
    body = "".join(f"{r} __taaj_l{i};\n" for i, r in enumerate(records))
    out = compile_c(arch, body, ["-S", "-o", "/dev/null", "-Xclang", "-fdump-record-layouts"])
    result = {}
    for block in out.split("*** Dumping AST Record Layout")[1:]:
        lines = block.strip().splitlines()
        head = re.match(r"\s*0 \| (.+)$", lines[0])
        if not head:
            continue
        name = head.group(1).strip()
        fields = []
        size = align = None
        for line in lines[1:]:
            m = re.match(r"\s*(\d+) \|   (\S.*?) (\w+)$", line)
            if m:
                # Direct fields only: two spaces in; nested ones have more.
                fields.append((m.group(3), m.group(2), int(m.group(1))))
                continue
            s = re.search(r"\[sizeof=(\d+),(?: dsize=\d+,)? align=(\d+)", line)
            if s:
                size, align = int(s.group(1)), int(s.group(2))
                break
        if name not in result and size is not None:
            result[name] = (fields, size, align)
    return result


def constants(arch, names, exprs=None):
    exprs = exprs or {}
    body = "".join(f"const long long __taaj_c_{n} = (long long)({exprs.get(n, n)});\n" for n in names)
    asm = compile_c(arch, body, ["-S", "-o", "-", "-O0"])
    values = {}
    current = None
    for line in asm.splitlines():
        m = re.match(r"^__taaj_c_(\w+):", line)
        if m:
            current = m.group(1)
            continue
        m = re.match(r"^\s*\.(?:quad|xword)\s+(-?\d+)", line)
        if m and current:
            values[current] = int(m.group(1))
            current = None
    missing = [n for n in names if n not in values]
    if missing:
        raise SystemExit(f"rust-libc-taaj: no value for {missing} ({arch})")
    return values


PRIMITIVE = {"i8", "i16", "i32", "i64", "i128", "u8", "u16", "u32", "u64", "u128", "isize", "usize", "bool"}
UNSIGNED = {"u8", "u16", "u32", "u64", "usize", "c_uchar", "c_ushort", "c_uint", "c_ulong", "c_ulonglong", "size_t"}


def rust_type(name):
    """A constant's type as the module can name it."""
    return name if name in PRIMITIVE or name.startswith("c_") else "crate::" + name


# The signed types whose width does not depend on the CPU, by bits.
SIGNED_BITS = {"i8": 8, "c_schar": 8, "i16": 16, "c_short": 16, "i32": 32, "c_int": 32,
               "i64": 64, "c_long": 64, "c_longlong": 64}


def literal(value, rust):
    """A value as Rust writes it for `rust`: a negative one given an
    unsigned type (RLIM_INFINITY's -1) as the cast C's conversion is; and
    one past a signed type's top (SA_RESETHAND's 0x80000000 in an int)
    as the bits C's conversion keeps."""
    bits = SIGNED_BITS.get(rust)
    if bits and value >= 1 << (bits - 1):
        return f"{value}_u{bits} as {rust_type(rust)}"
    if value < 0 and (rust in UNSIGNED or rust.endswith("_t") and rust not in ("off_t", "time_t", "ssize_t", "pid_t", "clockid_t", "nl_item", "id_t", "sig_atomic_t", "intptr_t", "ptrdiff_t", "intmax_t", "blkcnt_t", "blksize_t", "clock_t", "wchar_t")):
        return f"{value}_i64 as {rust_type(rust)}"
    return str(value)


def initializer_bytes(arch, inits):
    """The bytes each initializer gives its type, from the assembly of a
    constant of it: .byte/.short/.long/.quad/.zero directives."""
    body = "".join(f"const {t} __taaj_i_{n} = {n};\n" for n, t in inits)
    asm = compile_c(arch, body, ["-S", "-o", "-", "-O0"])
    sizes = {"byte": 1, "short": 2, "hword": 2, "2byte": 2, "long": 4, "word": 4, "4byte": 4, "quad": 8, "xword": 8, "8byte": 8}
    found, current = {}, None
    for line in asm.splitlines():
        m = re.match(r"^__taaj_i_(\w+):", line)
        if m:
            current = m.group(1)
            found[current] = []
            continue
        if current is None:
            continue
        m = re.match(r"^\s*\.(byte|short|hword|2byte|long|word|4byte|quad|xword|8byte)\s+(-?\d+)", line)
        if m:
            found[current] += list((int(m.group(2)) & ((1 << (8 * sizes[m.group(1)])) - 1)).to_bytes(sizes[m.group(1)], "little"))
            continue
        m = re.match(r"^\s*\.(zero|space)\s+(\d+)", line)
        if m:
            found[current] += [0] * int(m.group(2))
            continue
        if re.match(r"^\s*\.size\s+__taaj_i_", line) or line.startswith(("__taaj", ".L")) or not line.strip():
            if not line.strip().startswith(".size"):
                continue
            current = None
    return found


def auto_constants(crate, usable):
    """(name, type) of each #define of the headers the crate also has.
    `usable`: the types other than Rust's own and C's (c_*) that this
    module can name - its own, and the crate's root's."""
    out = compile_c("x86_64", "", ["-dM", "-E"])
    macros = {}
    for line in out.splitlines():
        m = re.match(r"#define (\w+) (.+)$", line)
        if m and (not m.group(1).startswith("_") or m.group(1).startswith(("_SC_", "_PC_"))):
            macros[m.group(1)] = m.group(2)
    # Each name's type is the one most of the crate's systems give it -
    # its Unix ones first (TheTaaJ is one), then any - ties broken by the
    # type's name. Not the first file found: os.walk goes in the order the
    # file system keeps a directory, which differs from machine to
    # machine, and teeos's `O_CLOEXEC: u32` came first on one (MaK-WSL,
    # the night test of 2026-12-04), where std wants the c_int that 36 of
    # the crate's 38 definitions have - std did not build there.
    unix_votes, votes = {}, {}
    # Names the crate gives a pointer type anywhere (MAP_FAILED's
    # `*mut c_void`): a number cannot say what they are, so they are left
    # to the manifest (J21: memmap2 compares MAP_FAILED with a pointer,
    # and its u64 here did not build).
    pointers = set()
    for root, dirs, files in os.walk(os.path.join(crate, "src")):
        dirs.sort()
        # Not this module's own files (src/unix/taaj, src/new/taaj): the
        # crate's other systems say which names and types it has.
        if os.path.basename(root) == "taaj" or os.sep + "taaj" + os.sep in os.path.relpath(root, crate) + os.sep:
            continue
        in_unix = (os.path.relpath(root, crate) + os.sep).startswith(os.path.join("src", "unix") + os.sep)
        for name in sorted(files):
            if name.endswith(".rs"):
                text = open(os.path.join(root, name), errors="replace").read()
                pointers |= set(re.findall(r"pub const (\w+): \*(?:mut|const) ", text))
                for m in re.finditer(r"pub const (\w+): ([\w:]+) =", text):
                    kind = m.group(2).replace("crate::", "")
                    for table in (unix_votes, votes) if in_unix else (votes,):
                        table.setdefault(m.group(1), {}).setdefault(kind, 0)
                        table[m.group(1)][kind] += 1
    # Only types TheTaaJ's module can name: Linux's `Ioctl` is the most
    # given type of TCGETS and its kin (shell-1's termios), and there is
    # no such type here.
    def nameable(kinds):
        return {k: n for k, n in kinds.items() if k in PRIMITIVE or k.startswith("c_") or k in usable}
    known = {}
    for name, kinds in votes.items():
        kinds = nameable(unix_votes.get(name, {})) or nameable(kinds)
        if kinds:
            known[name] = min(kinds, key=lambda kind: (-kinds[kind], kind))
    skip = ("pthread_", "sighandler_t", "sem_t", "locale_t", "DIR", "int_least", "int_fast", "uint_least", "uint_fast")
    return [(n, known[n]) for n in sorted(macros)
            if n in known and n not in pointers and not known[n].startswith(skip) and "INITIALIZER" not in n
            and not n.startswith(("IN6ADDR_", "INT_LEAST", "INT_FAST", "UINT_LEAST", "UINT_FAST"))]


def by_arch(per_arch, render):
    """`render(value)` once if the CPUs agree, else once per CPU."""
    values = list(per_arch.values())
    if all(v == values[0] for v in values):
        return [render(values[0])]
    out = []
    for arch, value in per_arch.items():
        out.append(f"#[cfg(target_arch = \"{arch}\")]")
        out.append(render(value))
    return out


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: rust-libc-taaj.py MANIFEST OUT.rs")
    items = []
    for line in open(sys.argv[1]):
        line = line.split("#", 1)[0].rstrip() if not line.lstrip().startswith(("fn ", "raw ")) else line.rstrip("\n")
        if line.strip():
            word, _, rest = line.strip().partition(" ")
            items.append((word, rest.strip()))
    types = [r for w, r in items if w == "type"]
    structs = [r for w, r in items if w == "struct"]
    typestructs = [r for w, r in items if w == "typestruct"]
    opaques = [r.split()[0] for w, r in items if w == "opaque"]
    checks = [r.split()[0] for w, r in items if w == "check"]
    size_only = {r.split()[0] for w, r in items if w == "check" and r.split()[1:] == ["size"]}
    checktypes = [r for w, r in items if w == "checktype"]
    consts = [(r.split()[0], r.split()[1]) for w, r in items if w == "const"]
    if ("consts", "auto") in items:
        # The crate: OUT is its src/unix/taaj/mod.rs.
        crate = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[2])))))
        given = {n for n, _ in consts}
        root = set()
        for name in ("lib.rs", "primitives.rs", "types.rs", os.path.join("unix", "mod.rs")):
            path = os.path.join(crate, "src", name)
            if os.path.exists(path):
                root |= set(re.findall(r"^\s*pub type (\w+)", open(path, errors="replace").read(), re.M))
        usable = root | set(types) | set(opaques) | set(typestructs)
        # What the crate's own shared modules already define for every Unix
        # (src/unix/mod.rs, src/new/common): checked against the headers,
        # not defined twice - two definitions are ambiguous re-exports, and
        # one of them never used (J21: warnings denied in rustc's build).
        shared = set()
        common = [os.path.join(crate, "src", "unix", "mod.rs")]
        for walk_root, _, walk_files in os.walk(os.path.join(crate, "src", "new", "common")):
            common += [os.path.join(walk_root, f) for f in sorted(walk_files) if f.endswith(".rs")]
        for path in common:
            if os.path.exists(path):
                shared |= set(re.findall(r"^\s*pub const (\w+):", open(path, errors="replace").read(), re.M))
        auto = [c for c in auto_constants(crate, usable) if c[0] not in given]
        consts += [c for c in auto if c[0] not in shared]
        checked_consts = [c for c in auto if c[0] in shared]
    else:
        checked_consts = []
    inits = [(r.split()[0], r.split()[1]) for w, r in items if w == "initializer"]
    exported = set(types) | set(opaques) | set(typestructs)

    canon = {a: canonical_types(a, types) for a in ARCHES}
    records = [f"struct {s}" for s in structs + checks] + typestructs + opaques
    lay = {a: layouts(a, records) for a in ARCHES}
    every = consts + checked_consts
    values = {a: constants(a, [c for c, _ in every]) for a in ARCHES} if every else {a: {} for a in ARCHES}
    sizes = {a: constants(a, [f"size_{t}" for t in checktypes], {f"size_{t}": f"sizeof({t})" for t in checktypes}) for a in ARCHES}

    out = ["// Written by tools/rust-libc-taaj.py from TheTaaJ's C headers (libc/include):",
           "// change those, or the manifest, and write it again - not this.",
           "",
           "use crate::prelude::*;",
           ""]
    for t in types:
        out += by_arch({a: canon[a][t] for a in ARCHES}, lambda c, t=t: f"pub type {t} = {rust_of(c, exported - {t})};")
    out.append("")
    for o in opaques:
        def opaque(layout, o=o):
            _, size, align = layout
            return (f"#[repr(C, align({align}))]\n#[derive(Copy, Clone)]\n#[allow(missing_debug_implementations)]\n"
                    f"pub struct {o} {{\n    size: [u8; {size}],\n}}")
        out += by_arch({a: lay[a][o] for a in ARCHES}, opaque)
        out.append("")
    for s in structs + typestructs:
        key = f"struct {s}" if s in structs else s
        def struct(layout, s=s):
            fields, _, _ = layout
            body = "".join(f"    pub {n}: {rust_of(c, exported)},\n" for n, c, _ in fields)
            return f"#[repr(C)]\n#[derive(Copy, Clone)]\n#[allow(missing_debug_implementations)]\npub struct {s} {{\n{body}}}"
        out += by_arch({a: lay[a][key] for a in ARCHES}, struct)
        out.append("")
    for name, rust in consts:
        out += by_arch({a: values[a][name] for a in ARCHES}, lambda v, n=name, r=rust: f"pub const {n}: {rust_type(r)} = {literal(v, r)};")
    out.append("")
    if inits:
        init_bytes = {a: initializer_bytes(a, inits) for a in ARCHES}
        for name, ty in inits:
            def init(data, name=name, ty=ty):
                return f"pub const {name}: {ty} = {ty} {{ size: {data!r} }};".replace("'", "")
            out += by_arch({a: init_bytes[a][name] for a in ARCHES}, init)
        out.append("")
    for w, r in items:
        if w in ("fn", "raw"):
            out.append(r.removeprefix("fn ").removeprefix("raw ") if w == "raw" else r)
    out.append("")
    # The checks: every structure's size, alignment and fields' offsets;
    # the crate's own typedefs' sizes.
    out.append("// The layouts clang gave, checked when the crate is built.")
    for name, rust in checked_consts:
        out += by_arch({a: values[a][name] for a in ARCHES},
                       lambda v, n=name, r=rust: f"const _: () = assert!(crate::{n} == {literal(v, r)});")
    for t in checktypes:
        for arch in ARCHES:
            out.append(f"#[cfg(target_arch = \"{arch}\")]")
            out.append(f"const _: () = assert!(core::mem::size_of::<crate::{t}>() == {sizes[arch][f'size_{t}']});")
    for record in records:
        rust_name = "crate::" + record.removeprefix("struct ")
        for arch in ARCHES:
            fields, size, align = lay[arch][record]
            out.append(f"#[cfg(target_arch = \"{arch}\")]")
            checks_text = [f"core::mem::size_of::<{rust_name}>() == {size}", f"core::mem::align_of::<{rust_name}>() == {align}"]
            if record not in opaques and record.removeprefix("struct ") not in size_only:
                checks_text += [f"core::mem::offset_of!({rust_name}, {n}) == {off}" for n, _, off in fields]
            out.append("const _: () = assert!(" + " && ".join(checks_text) + ");")
    open(sys.argv[2], "w").write("\n".join(out) + "\n")


if __name__ == "__main__":
    main()
