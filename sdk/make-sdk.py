#!/usr/bin/env python3
"""sdk/make-sdk.py - puts the SDK together from a built tree (sdk-1).

    make-sdk.py --root TREE --out DIR --iso ISO --disk DISK --pkgtool P --tfstool T
                --commit HASH --epoch SECONDS --os-version X.Y.Z

Run by `make sdk`, which builds everything first (docs/design/sdk.md says
what is in it and why). Writes DIR/taaj-sdk-VERSION-linux-x86_64.tar.xz and
prints its size. Stops, naming the cause, when:
  - gui/toolkit.lock names a module or a type the facade cannot export;
  - a file the SDK needs is missing (a licence too);
  - any file would carry this machine's paths (the tree's, $HOME).
The tarball is reproducible: files in name order, one time (the commit's),
owner 0, xz with one thread.
"""

import argparse
import hashlib
import os
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tomllib
from pathlib import Path

HOST = "linux-x86_64"
CPUS = ("x86_64", "aarch64")
# Where each CPU's C libraries are (the Makefile's C_BIN, C_A64_BIN).
# (--c-x86_64, --c-aarch64: the Makefile's C_BIN, C_A64_BIN.)

# The modules of gui/toolkit.lock and the crate paths they are re-exported
# from (gui/tests/toolkit_api.rs reads the same files: widgets, toolkit and
# text are gui's, app is user/src/app.rs, the `taaj` crate's).
LOCK_MODULES = {"app": "taaj::app", "widgets": "gui::widgets", "toolkit": "gui::toolkit", "text": "gui::text"}
# The types the lock's signatures use that the lock does not define, and
# where each is. A new one (widgets-1's next widget may bring one) stops
# make sdk until it is added here: the facade never silently lacks a
# type its stable functions take.
SUPPORT = {
    "Rect": "gfx::Rect",
    "Surface": "gfx::Surface",
    "Format": "gfx::Format",
    "Glyphs": "gui::glyphs::Glyphs",
    "Line": "gui::glyphs::Line",
    "Item": "gui::glyphs::Item",
    "Picture": "image::Picture",
    "Status": "gui::chooser::Status",
    "Window": "taaj::window::Window",
    "WindowError": "taaj::window::WindowError",
    "Handle": "taaj::Handle",
    "Error": "taaj::Error",
    "File": "taaj::files::File",
}
# Rust's own names, never exported by the facade.
RUST_NAMES = {"Option", "Some", "None", "Result", "Ok", "Err", "Vec", "String", "Box", "Self", "FnOnce", "FnMut", "Fn"}
# The runtime an app needs beyond the toolkit: SDK 1.0's own promise
# (docs/design/sdk.md, "Rust"). Macros first, then items.
RUNTIME_MACROS = ("program", "print", "println", "eprint", "eprintln")
RUNTIME_ITEMS = ("debug_write", "Buffer")
# The crates the facade itself names (for the support types).
FACADE_DEPS = ("user", "gui", "gfx", "image")

# The licences the tarball's contents come under (docs/design/sdk.md,
# "Licences"): the file in the tree, and its name in licenses/.
LICENCES = (
    ("LICENSE", "TheTaaJ.txt"),
    ("ports/monocypher/LICENCE.md", "Monocypher.md"),
    ("ports/bearssl/LICENSE.txt", "BearSSL.txt"),
    ("ports/mlkem-native/LICENSE", "mlkem-native.txt"),
    ("ports/mldsa-native/LICENSE", "mldsa-native.txt"),
    ("ports/hacl-blake2s/LICENSE", "HACL-BLAKE2s.txt"),
    ("libc/c/musl/COPYRIGHT", "musl.txt"),
    ("libc/c/libm/COPYRIGHT", "libm.txt"),
    ("fonts/LICENSE-DejaVu.txt", "DejaVu.txt"),
)
# Rust's own library, in libc.a, libtaajui.a, the tools and every Rust
# app: rust-src carries no licence file, so the notice is written here.
RUST_NOTICE = """Rust's standard library - core, alloc and compiler_builtins - is in libc.a,
libtaajui.a, bin/pkgtool, bin/tfstool and every Rust app this SDK builds.

It is the Rust Project's, under the MIT licence or the Apache License 2.0, at
your option; compiler_builtins' parts from LLVM's compiler-rt are under the
Apache License 2.0 with the LLVM exception. Copyright (c) The Rust Project
Contributors. The texts: https://github.com/rust-lang/rust (LICENSE-MIT,
LICENSE-APACHE); the Apache License 2.0's text is also in mlkem-native.txt here.

The MIT licence:

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
"""
# Directories of a crate not copied: builds, and what only its own tests use.
SKIP_DIRS = {"target", "tests", "testdata", "benches", "examples", "fuzz", ".cargo"}
# Directories of particular crates not copied: what only their tests,
# examples or tools use - crypto's scripts, tls's Mozilla roots (MPL-2.0,
# for its examples), imedict's dictionary (a test's; its licences with
# it). Left in, each would need its licence shipped (code review, 4).
SKIP_PATHS = {"crypto/tools", "tls/roots", "imedict/data"}
# The SPDX identifiers the shipped licences cover.
SPDX_KNOWN = {"MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "CC0-1.0"}


class Stop(Exception):
    pass


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        for block in iter(lambda: file.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def copy(source, target, mode=0o644):
    if not source.is_file():
        raise Stop(f"missing: {source}")
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, target)
    os.chmod(target, mode)


def copy_tree(source, target, skip=()):
    for path in sorted(source.rglob("*")):
        relative = path.relative_to(source)
        if any(part in skip for part in relative.parts):
            continue
        if path.is_file():
            copy(path, target / relative, 0o644)


# ---------------------------------------------------------------- the lock

def read_lock(root):
    """(version, {module: [(kind, name)]}, [signature bodies]) of gui/toolkit.lock."""
    version, items, bodies = None, {}, []
    top = re.compile(r"(?:#\[\w+\] )?pub (struct|enum|fn|const|trait|type|static|union) (\w+)")
    member = re.compile(r"(\w+)(?:\.|::)(?:pub (?:fn )?)?(\w+)(.*)$")
    for number, line in enumerate((root / "gui" / "toolkit.lock").read_text().splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        if line.startswith("version "):
            version = line.split()[1]
            continue
        module, colon, rest = line.partition(": ")
        if not colon:
            raise Stop(f"gui/toolkit.lock:{number}: not MODULE: ITEM")
        if module not in LOCK_MODULES:
            raise Stop(f"gui/toolkit.lock:{number}: module {module!r} - make-sdk.py's LOCK_MODULES does not know where it is")
        found = top.match(rest)
        if found:
            items.setdefault(module, []).append((found.group(1), found.group(2)))
            bodies.append((module, rest[found.end():]))
            continue
        found = member.match(rest)
        bodies.append((module, found.group(3) if found else rest))
    if not version or not re.fullmatch(r"\d+\.\d+", version):
        raise Stop("gui/toolkit.lock: no 'version MAJOR.MINOR' line")
    return version, items, bodies


def support_types(items, bodies):
    """The types the lock's signatures use and do not define. A qualified
    one (`crate::files::File`, `gui::chooser::Status`) must be where the
    table says: `crate::` is the module's own crate (taaj for app, gui for
    the rest)."""
    defined = {name for entries in items.values() for _, name in entries}
    wanted = set()
    for module, body in bodies:
        own = LOCK_MODULES[module].split("::")[0]
        for path, name in re.findall(r"((?:[a-z_]+::)*)\b([A-Z]\w*)", body):
            if name in defined or name in RUST_NAMES:
                continue
            wanted.add(name)
            if path and name in SUPPORT:
                full = (own + "::" + path[len("crate::"):] if path.startswith("crate::") else path) + name
                if full != SUPPORT[name]:
                    raise Stop(f"gui/toolkit.lock ({module}) names {path}{name}, which is {full}; SUPPORT says {SUPPORT[name]}")
    unknown = sorted(wanted - SUPPORT.keys())
    if unknown:
        raise Stop(f"gui/toolkit.lock's signatures use {', '.join(unknown)}, which the facade cannot export: "
                   "add each to SUPPORT in sdk/make-sdk.py (its crate path)")
    return sorted(wanted)


def toolkit_version_in_source(root):
    text = (root / "gui" / "src" / "toolkit.rs").read_text()
    found = re.search(r"pub const VERSION: \(u16, u16\) = \((\d+), (\d+)\);", text)
    if not found:
        raise Stop("gui/src/toolkit.rs: no `pub const VERSION: (u16, u16) = (M, N);`")
    return f"{found.group(1)}.{found.group(2)}"


def facade(items, support, sdk_version, toolkit_version):
    """rust/taaj-sdk/src/lib.rs: the lock's items and nothing of the tree's else."""
    lines = [
        "//! taaj-sdk - TheTaaJ's stable interface for apps (SDK " + sdk_version + ").",
        "//!",
        "//! Written by sdk/make-sdk.py from gui/toolkit.lock (toolkit " + toolkit_version + "); never by hand.",
        "//! Everything here is stable within the SDK's major version; the crates",
        "//! behind it (`taaj`, `gui`, ...) are not, and an app names only this one.",
        "//!",
        "//! - `app`, `widgets`, `toolkit`, `text`: the toolkit's stable items, as",
        "//!   docs/app-guide.md describes them (\"What is stable\").",
        "//! - `types`: the types their signatures take (a rectangle, a surface to",
        "//!   draw on, ...): stable as names and as the guide uses them.",
        "//! - `rt`: the runtime - the program's entry, printing, the log.",
        "",
        "#![no_std]",
        "",
        f'/// The SDK\'s version, (major, minor).',
        f"pub const VERSION: (u16, u16) = ({sdk_version.split('.')[0]}, {sdk_version.split('.')[1]});",
        "",
    ]
    for module in sorted(items):
        path = LOCK_MODULES[module]
        names = sorted({name for _, name in items[module]})
        lines.append(f"/// `{path}`'s stable items (gui/toolkit.lock).")
        lines.append(f"pub mod {module} {{")
        lines.append(f"    pub use {path}::{{{', '.join(names)}}};")
        lines.append("}")
        lines.append("")
    lines.append("/// The types the stable items' signatures use.")
    lines.append("pub mod types {")
    for name in support:
        lines.append(f"    pub use {SUPPORT[name]};")
    lines.append("}")
    lines.append("")
    lines.append("/// The runtime: `program!(main)` (the entry; `main` returns the exit code),")
    lines.append("/// `print!`/`println!` (standard output), `eprint!`/`eprintln!` (standard error),")
    lines.append("/// `debug_write` (a line in TheTaaJ's log: start it with `[name] `), `Buffer`")
    lines.append("/// (text formatted without the heap).")
    lines.append("pub mod rt {")
    lines.append(f"    pub use taaj::{{{', '.join(RUNTIME_ITEMS)}}};")
    lines.append("}")
    lines.append(f"pub use taaj::{{{', '.join(RUNTIME_MACROS)}}};")
    return "\n".join(lines) + "\n"


def facade_manifest(sdk_version):
    return f"""# The SDK's facade (sdk/make-sdk.py): the one crate an app names.
[package]
name = "taaj-sdk"
version = "{sdk_version}.0"
edition = "2021"
publish = false

[lib]
test = false

[dependencies]
taaj = {{ package = "user", path = "../crates/user" }}
gui = {{ path = "../crates/gui" }}
gfx = {{ path = "../crates/gfx" }}
image = {{ path = "../crates/image" }}
"""


# ---------------------------------------------------------------- the crates

def path_deps(root, crate):
    """{name: tree-relative directory} of a crate's path dependencies
    (not its dev-dependencies: only its own tests use those)."""
    data = tomllib.loads((root / crate / "Cargo.toml").read_text())
    tables = [data.get("dependencies", {})] + [table.get("dependencies", {}) for table in data.get("target", {}).values()]
    found = {}
    for table in tables:
        for name, spec in table.items():
            if isinstance(spec, dict) and "path" in spec:
                found[spec.get("package", name)] = os.path.normpath(os.path.join(crate, spec["path"]))
    return found


def library_deps(root):
    """The dependencies of user/'s library (`taaj`) that its code names -
    not those only its programs (src/bin) use - as (name, line) in
    user/Cargo.toml's order."""
    source = root / "user" / "src"
    text = "\n".join(path.read_text() for path in sorted(source.rglob("*.rs")) if path.relative_to(source).parts[0] != "bin")
    kept, section = [], None
    for line in (root / "user" / "Cargo.toml").read_text().splitlines():
        if line.startswith("["):
            section = line.strip()
            continue
        if section != "[dependencies]":
            continue
        found = re.match(r"^([a-z0-9_]+) = ", line)
        if found and re.search(rf"(?<![\w:]){found.group(1)}::|extern crate {found.group(1)}\b", text):
            kept.append((found.group(1), line))
    return kept


# Features user/ turns on only for its programs: wifi's and bluetooth's
# simulators (btsim, the simulated access point), which include the tls
# crate's test certificates and a test key - never shipped. make sdk
# stops if the library's own code uses either.
PROGRAM_ONLY_FEATURES = {"wifi": "sim", "bluetooth": "sim"}


def user_manifest(root, kept):
    data = tomllib.loads((root / "user" / "Cargo.toml").read_text())
    package = data["package"]
    lines = [
        "# user/'s library, `taaj` - TheTaaJ's runtime - without its programs: written",
        "# by sdk/make-sdk.py with only the dependencies the library's code names.",
        "[package]",
        f'name = "{package["name"]}"',
        f'version = "{package["version"]}"',
        f'edition = "{package["edition"]}"',
        "publish = false",
        "",
        "[lib]",
        'name = "taaj"',
        'path = "src/lib.rs"',
        "test = false",
        "",
        "[dependencies]",
    ]
    source = root / "user" / "src"
    library = "\n".join(path.read_text() for path in sorted(source.rglob("*.rs")) if path.relative_to(source).parts[0] != "bin")
    for name, line in kept:
        feature = PROGRAM_ONLY_FEATURES.get(name)
        if feature:
            if re.search(rf"\b{name}::{feature}\b", library):
                raise Stop(f"user/'s library uses {name}::{feature}, which the SDK leaves out (test keys)")
            line = re.sub(rf',?\s*features = \["{feature}"\]', "", line)
        lines.append(line)
    return "\n".join(lines) + "\n"


def includes_outside(root, crate):
    """Files a crate's code includes from outside its directory (ttf's
    fonts, user's linker script, the icons), as tree-relative paths -
    test data left out."""
    found = set()
    base = root / crate
    for source in sorted(base.rglob("*.rs")):
        relative = source.relative_to(base)
        if any(part in SKIP_DIRS for part in relative.parts) or (crate == "user" and relative.parts[:2] == ("src", "bin")):
            continue
        # Inside what is copied of the crate: for user/ only src/ is (its
        # linker script, user.ld, is one level up: bug 1).
        inside = crate + "/src/" if crate == "user" else crate + "/"
        for module in re.findall(r'#\[path\s*=\s*"([^"]+)"\]', source.read_text(errors="replace")):
            if not os.path.normpath(os.path.join(os.path.dirname(os.path.join(crate, str(relative))), module)).startswith(inside):
                raise Stop(f"{crate}/{relative}: #[path] reaches outside what is copied of the crate ({module})")
        for included in re.findall(r'include(?:_bytes|_str)?!\(\s*"([^"]+)"\s*\)', source.read_text(errors="replace")):
            target = os.path.normpath(os.path.join(os.path.dirname(os.path.join(crate, str(relative))), included))
            if (target.startswith(inside) and not any(target.startswith(path + "/") for path in SKIP_PATHS)) or target.startswith(".."):
                continue
            if "/tests/" in "/" + target or "testdata" in target:
                continue
            if any(target.startswith(path + "/") for path in SKIP_PATHS):
                # Left out of the SDK: only a test may include it.
                if "#[cfg(test)]" not in source.read_text(errors="replace"):
                    raise Stop(f"{crate}/{relative} includes {target}, which the SDK leaves out (SKIP_PATHS)")
                continue
            found.add(target)
    return found


def library_manifest(text, crate):
    """A crate's manifest for use as a library only: without [[example]],
    [[test]], [[bench]], its profiles and the dev-dependencies (cargo refuses a manifest
    naming an example whose file is not there; tests/ and examples/ are
    not copied). Sections are dropped whole, header to next header."""
    kept, dropping = [], False
    for line in text.splitlines():
        header = re.match(r"^\s*\[\[?([^\]]+)\]\]?\s*(#.*)?$", line)
        if header:
            name = header.group(1).strip()
            # [profile.*] too: cargo reads profiles only at the workspace's
            # root (the app's) and warns about a dependency's.
            dropping = (name in ("example", "test", "bench") or name == "dev-dependencies" or name.endswith(".dev-dependencies")
                        or name == "profile" or name.startswith("profile."))
        if not dropping:
            kept.append(line)
    result = "\n".join(kept) + "\n"
    try:
        tomllib.loads(result)
    except tomllib.TOMLDecodeError as error:
        raise Stop(f"{crate}/Cargo.toml, rewritten for the SDK, does not parse: {error}")
    return result


def copy_crates(root, out):
    """rust/crates/: user's library, the DDK's crate, and every crate they
    reach, by path, with the tree's layout (their manifests' paths stay
    right)."""
    kept = library_deps(root)
    crates, todo = {"user"}, [os.path.normpath(os.path.join("user", spec)) for spec in
                              [re.search(r'path = "([^"]+)"', line).group(1) for _, line in kept]]
    # The driver development kit (ddk-1): rust/crates/ddk, beside the
    # runtime it is built on, its manifest's paths as in the tree.
    todo.append("ddk")
    while todo:
        crate = todo.pop()
        if crate in crates:
            continue
        crates.add(crate)
        todo.extend(path_deps(root, crate).values())
    target = out / "rust" / "crates"
    extra = set()
    for crate in sorted(crates):
        if crate == "user":
            copy_tree(root / "user" / "src", target / "user" / "src", skip={"bin"})
            (target / "user" / "Cargo.toml").write_text(user_manifest(root, kept))
        else:
            copy_tree(root / crate, target / crate, skip=SKIP_DIRS | {"Cargo.lock", "rust-toolchain.toml", "Cargo.toml"})
            for path in SKIP_PATHS:
                if path.startswith(crate + "/") and (target / path).exists():
                    shutil.rmtree(target / path)
            (target / crate / "Cargo.toml").write_text(library_manifest((root / crate / "Cargo.toml").read_text(), crate))
        extra |= includes_outside(root, crate)
    for path in sorted(extra):
        copy(root / path, target / path, 0o644)
    return sorted(crates), kept


# ---------------------------------------------------------------- the rest

def grants(root):
    text = (root / "pkg" / "src" / "packaged.rs").read_text()
    found = re.search(r"pub const ALLOWED: \[&str; \d+\] = \[([^\]]*)\];", text)
    if not found:
        raise Stop("pkg/src/packaged.rs: no `pub const ALLOWED: [&str; N] = [...]`")
    names = re.findall(r'"([^"]+)"', found.group(1))
    most = re.search(r"pub const USES_MAX: usize = (\d+);", (root / "pkg" / "src" / "developer.rs").read_text())
    if not most:
        raise Stop("pkg/src/developer.rs: no `pub const USES_MAX: usize = N;`")
    return ("# What a package's manifest may ask for: pkg::packaged::ALLOWED, and at most\n"
            "# USES_MAX names (pkg::developer), read by make sdk.\n" + f"max {most.group(1)}\n" + "\n".join(names) + "\n")


def cargo_config(root):
    """share/cargo-config.toml: compiler_builtins' build-script output per
    CPU, as user/.cargo/config.toml says it ([target.T.compiler-rt]), so
    cargo neither builds nor runs the script - no host C linker needed."""
    data = tomllib.loads((root / "user" / ".cargo" / "config.toml").read_text())
    lines = ["# compiler_builtins' build-script output per target: user/.cargo/config.toml's",
             "# [target.T.compiler-rt], read by make sdk. taaj-sdk build passes it with --config."]
    for triple in ("x86_64-unknown-none-hardfloat", "aarch64-unknown-none"):
        cfgs = data.get("target", {}).get(triple, {}).get("compiler-rt", {}).get("rustc-cfg")
        if not cfgs:
            raise Stop(f"user/.cargo/config.toml: no [target.{triple}.compiler-rt] rustc-cfg")
        quoted = ", ".join("'" + cfg + "'" for cfg in cfgs)
        lines += ["", f"[target.{triple}.compiler-rt]", f"rustc-cfg = [{quoted}]"]
    text = "\n".join(lines) + "\n"
    tomllib.loads(text)
    return text


def reserved(root, tfstool, disk, programs):
    """share/reserved: names the shell takes for something else before an
    app's /system/bin/NAME - its built-ins (lineedit::complete::BUILT_IN),
    then anything in the image's / and /bin - and names a real machine's
    system may have: every program the tree builds for a disk (PROGRAMS,
    the Makefile's lists) and the menu's optional programs."""
    text = (root / "lineedit" / "src" / "complete.rs").read_text()
    found = re.search(r"pub const BUILT_IN: &\[\(&str, &str\)\] = &\[(.*?)\n\];", text, re.S)
    if not found:
        raise Stop("lineedit/src/complete.rs: no `pub const BUILT_IN` list")
    names = set(re.findall(r'^\s*\("([^"]+)",', found.group(1), re.M))
    for directory in ("", "bin"):
        listing = subprocess.run([tfstool, "ls", disk] + ([directory] if directory else []), capture_output=True, text=True, check=True).stdout
        # "  NAME   SIZE" or "  NAME/   dir" a line, then a count line
        # ("  7 directories, 3 files, ...") - code review, 1: the name is
        # the first word, not the last.
        for line in listing.splitlines():
            entry = re.match(r"^  (\S+?)/?\s+(?:dir|\d+)$", line)
            if entry:
                names.add(entry.group(1))
    names |= set(Path(programs).read_text().split())
    # The names no publisher's package may take (publishers-1:
    # pkg::publishers::RESERVED), which TheTaaJ refuses an app anyway.
    publishers = (root / "pkg" / "src" / "publishers.rs").read_text()
    found = re.search(r"pub const RESERVED: \[&str; \d+\] = \[(.*?)\];", publishers, re.S)
    if not found:
        raise Stop("pkg/src/publishers.rs: no `pub const RESERVED` list")
    names |= set(re.findall(r'"([^"]+)"', found.group(1)))
    for entry in sorted((root / "gui" / "apps").rglob("*.entry")):
        for line in entry.read_text().splitlines():
            if line.startswith("program "):
                names.add(line.split()[1])
    names = sorted(name for name in names if re.fullmatch(r"[A-Za-z0-9._+-]+", name))
    return "# Names an app may not have: the shell's built-ins, and the image's / and /bin (make sdk).\n" + "\n".join(names) + "\n"


def rustc_pin(root):
    data = tomllib.loads((root / "user" / "rust-toolchain.toml").read_text())
    return data["toolchain"]["channel"]


def ui_version(root):
    text = (root / "libc" / "include" / "taaj" / "ui.h").read_text()
    major = re.search(r"#define TAAJ_UI_VERSION_MAJOR (\d+)", text)
    minor = re.search(r"#define TAAJ_UI_VERSION_MINOR (\d+)", text)
    if not major or not minor:
        raise Stop("libc/include/taaj/ui.h: no TAAJ_UI_VERSION_MAJOR/MINOR")
    return f"{major.group(1)}.{minor.group(1)}"


def samples(root, sdk, values):
    """samples/: whole projects, the versions filled in as `new` fills a
    template's (x.in is x, gitignore .gitignore); the C one is libtaajui's
    own demo, taajui/c/notes.c (with notes_name.h)."""
    source = root / "sdk" / "samples"
    for path in sorted(source.rglob("*")):
        if not path.is_file():
            continue
        relative = path.relative_to(source)
        name = str(relative)[:-3] if path.suffix == ".in" else str(relative)
        if path.name == "gitignore":
            name = str(relative.parent / ".gitignore")
        text = path.read_text()
        for key, value in values.items():
            text = text.replace(key, value)
        (sdk / "samples" / name).parent.mkdir(parents=True, exist_ok=True)
        (sdk / "samples" / name).write_text(text)
    # notes.c and the header of its own it includes (bug 9).
    for name in ("notes.c", "notes_name.h"):
        copy(root / "taajui" / "c" / name, sdk / "samples" / "notes" / "src" / name)


def fp128_licence(root):
    """libc/c/fp128.c's licence (TCC's arm64 runtime): the comment that
    holds its notice, as it stands."""
    text = (root / "libc" / "c" / "fp128.c").read_text()
    at = text.find("Edmund Grimley Evans")
    start, end = text.rfind("/*", 0, at), text.find("*/", at)
    if at < 0 or start < 0 or end < 0:
        raise Stop("libc/c/fp128.c: no comment with its licence (Edmund Grimley Evans)")
    return "libc/c/fp128.c (AArch64's long double), in libc.a:\n\n" + text[start: end + 2] + "\n"


def holders_covered(root, sdk):
    """Every copyright holder named in the sources of what the SDK ships
    (the C library's C, the crates) must be named in a licence file it
    ships. A holder is the words after "Copyright", the sign and the
    years; checked by its last word."""
    licences = "\n".join(path.read_text(errors="replace") for path in sorted((sdk / "licenses").iterdir()))
    places = [root / "libc" / "c", root / "libc" / "include", sdk / "rust" / "crates"]
    holder = re.compile(r"Copyright\s*(?:\(c\)|\(C\)|\u00a9)?\s*(?:\d{4}(?:\s*[-,]\s*\d{4})*,?\s*)+(?:by\s+)?([A-Z][\w.\- ]*?)(?=\s*(?:<|,|\.\s|\.$| or\b| and licensed|All [Rr]ights|$))", re.M)
    missing = {}
    for place in places:
        for path in sorted(place.rglob("*")):
            if not path.is_file() or path.suffix not in (".c", ".h", ".rs", ".s", ".S"):
                continue
            for name in holder.findall(path.read_text(errors="replace")):
                last = name.split()[-1].rstrip(".")
                if last not in licences:
                    missing.setdefault(name, path)
    # SPDX lines: an identifier the shipped licences do not cover stops.
    spdx = re.compile(r"SPDX-License-Identifier:\s*([^\n*]+?)\s*(?:\*/)?$", re.M)
    for place in places:
        for path in sorted(place.rglob("*")):
            if path.is_file() and path.suffix in (".c", ".h", ".rs", ".s", ".S"):
                for expression in spdx.findall(path.read_text(errors="replace")):
                    # Covered if one OR alternative is, all of its AND parts
                    # known ("X WITH Y" known as a whole, or X alone).
                    def known(term):
                        term = term.strip("() ")
                        return term in SPDX_KNOWN or term.split(" WITH ")[0] in SPDX_KNOWN
                    # With parentheses, every term must be known (no
                    # precedence worked out).
                    terms = re.split(r"\s+(?:OR|AND)\s+", expression)
                    if ("(" in expression and not all(known(term) for term in terms)) or not any(
                            all(known(part) for part in alternative.split(" AND ")) for alternative in expression.split(" OR ")):
                        missing.setdefault(f"SPDX {expression}", path)
    # A licence file in a copied crate is data with terms of its own: each
    # must be one the SDK lists (none is, today).
    for path in sorted((sdk / "rust" / "crates").rglob("*")):
        if path.is_file() and re.match(r"(?i)(licen[cs]e|copying|notice)", path.name):
            missing.setdefault(f"a licence file, {path.name}", path)
    if missing:
        raise Stop("copyright holders or licences no shipped licence covers: " + "; ".join(f"{name} ({path})" for name, path in sorted(missing.items())[:10]))


def least_glibc(binaries):
    """The newest GLIBC_x.y symbol version the host tools ask for."""
    newest = (0, 0)
    for binary in binaries:
        data = Path(binary).read_bytes()
        for major, minor in re.findall(rb"GLIBC_(\d+)\.(\d+)", data):
            newest = max(newest, (int(major), int(minor)))
    return f"{newest[0]}.{newest[1]}"


def leaks(out, forbidden):
    """Files holding any of the forbidden byte strings (this machine's paths)."""
    found = []
    for path in sorted(out.rglob("*")):
        if path.is_file() and not path.is_symlink():
            data = path.read_bytes()
            for word in forbidden:
                if word in data:
                    shown = word.decode() if word.isascii() and word.decode().isprintable() else "the signing key's bytes"
                    found.append(f"{path.relative_to(out)}: {shown}")
    return found


def tarball(out, name, epoch, destination):
    """name/ under out, as a reproducible .tar.xz (streamed: the image is
    most of it, and nothing is held in memory whole)."""
    with tarfile.open(destination, mode="w:xz", format=tarfile.GNU_FORMAT, preset=9) as tar:
        paths = [out / name] + sorted(path for path in (out / name).rglob("*"))
        for path in paths:
            info = tar.gettarinfo(str(path), arcname=str(path.relative_to(out)))
            info.uid = info.gid = 0
            info.uname = info.gname = ""
            info.mtime = epoch
            if path.is_dir():
                info.mode = 0o755
                tar.addfile(info)
            else:
                info.mode = 0o755 if path.stat().st_mode & stat.S_IXUSR else 0o644
                with open(path, "rb") as file:
                    tar.addfile(info, file)


def ddk_version(root):
    """The DDK's 0.y: ddk/Cargo.toml's version, which must be
    abi::ddk's VERSION_MAJOR.VERSION_MINOR (the START message's)."""
    version = tomllib.loads((root / "ddk" / "Cargo.toml").read_text())["package"]["version"]
    major, minor = version.split(".")[:2]
    abi = (root / "kernel" / "abi" / "src" / "lib.rs").read_text()
    found = re.search(r"pub mod ddk \{.*?VERSION_MAJOR: u8 = (\d+);.*?VERSION_MINOR: u8 = (\d+);", abi, re.S)
    if not found or (found.group(1), found.group(2)) != (major, minor):
        raise Stop(f"ddk/Cargo.toml says {major}.{minor}, abi::ddk's VERSION another")
    return f"{major}.{minor}"


def main():
    parser = argparse.ArgumentParser()
    for option in ("root", "out", "iso", "disk", "pkgtool", "tfstool", "commit", "epoch", "os-version", "programs",
                   "signing-seed", "c-x86_64", "c-aarch64", "crypto-c"):
        parser.add_argument("--" + option, required=True)
    args = parser.parse_args()
    root = Path(args.root).resolve()
    sdk_version = (root / "sdk" / "VERSION").read_text().strip()
    if not re.fullmatch(r"\d+\.\d+", sdk_version):
        raise Stop("sdk/VERSION: MAJOR.MINOR")
    name = f"taaj-sdk-{sdk_version}-{HOST}"
    out_dir = Path(args.out).resolve()
    stage = out_dir / "stage"
    if stage.exists():
        shutil.rmtree(stage)
    sdk = stage / name
    sdk.mkdir(parents=True)

    # The lock first: nothing is put together from an interface that is
    # not what the sources say (make sdk ran toolkit_api's test before).
    toolkit, items, bodies = read_lock(root)
    if toolkit != toolkit_version_in_source(root):
        raise Stop(f"gui/toolkit.lock says {toolkit}, gui/src/toolkit.rs's VERSION {toolkit_version_in_source(root)}")
    support = support_types(items, bodies)
    taajui = ui_version(root)
    rustc = rustc_pin(root)

    (sdk / "VERSION").write_text(
        "# What this SDK is (docs/sdk.md): one 'key value' a line.\n"
        f"sdk {sdk_version}\nos {args.os_version}\ncommit {args.commit}\ntoolkit {toolkit}\ntaajui {taajui}\n"
        f"rustc {rustc}\nhost {HOST}\ncpus {' '.join(CPUS)}\nrun x86_64\nddk {ddk_version(root)}\n")

    # The tools.
    copy(root / "sdk" / "taaj-sdk", sdk / "bin" / "taaj-sdk", 0o755)
    for tool, source in (("pkgtool", args.pkgtool), ("tfstool", args.tfstool)):
        copy(Path(source), sdk / "bin" / tool, 0o755)
        subprocess.run(["strip", "--strip-all", str(sdk / "bin" / tool)], check=True)

    # The sysroots.
    for cpu in CPUS:
        sysroot = sdk / "sysroot" / cpu
        copy_tree(root / "libc" / "include", sysroot / "include")
        for library in ("libc.a", "libtaajui.a"):
            copy(Path(getattr(args, "c_" + cpu)).resolve() / library, sysroot / "lib" / library, 0o644)
        copy(root / "user" / "user.ld", sysroot / "lib" / "user.ld", 0o644)
        copy(Path(args.crypto_c).resolve() / cpu / "libtaaj_audited.a", sdk / "rust" / "native" / cpu / "libtaaj_audited.a", 0o644)

    # Rust: the target spec, the crates, the facade.
    copy(root / "targets" / "x86_64-unknown-none-hardfloat.json", sdk / "rust" / "targets" / "x86_64-unknown-none-hardfloat.json", 0o644)
    crates, kept = copy_crates(root, sdk)
    (sdk / "rust" / "taaj-sdk" / "src").mkdir(parents=True)
    (sdk / "rust" / "taaj-sdk" / "Cargo.toml").write_text(facade_manifest(sdk_version))
    (sdk / "rust" / "taaj-sdk" / "src" / "lib.rs").write_text(facade(items, support, sdk_version, toolkit))

    # share/: the grants, the templates, and app-template-1's generator
    # when the tree has it (the hook `new` will use: a TODO there).
    (sdk / "share").mkdir()
    (sdk / "share" / "grants").write_text(grants(root))
    (sdk / "share" / "cargo-config.toml").write_text(cargo_config(root))
    (sdk / "share" / "reserved").write_text(reserved(root, args.tfstool, args.disk, args.programs))
    copy_tree(root / "sdk" / "templates", sdk / "share" / "templates")
    if (root / "tools" / "new-app.py").is_file():
        copy(root / "tools" / "new-app.py", sdk / "share" / "new-app.py", 0o644)

    # The image.
    copy(Path(args.iso), sdk / "image" / "taaj.iso", 0o644)
    copy(Path(args.disk), sdk / "image" / "disk.img", 0o644)

    # Docs, samples, licences.
    copy(root / "docs" / "sdk.md", sdk / "docs" / "sdk.md", 0o644)
    copy(root / "docs" / "app-guide.md", sdk / "docs" / "app-guide.md", 0o644)
    copy(root / "docs" / "ddk.md", sdk / "docs" / "ddk.md", 0o644)
    samples(root, sdk, {"@SDK@": sdk_version, "@TOOLKIT@": toolkit, "@TAAJUI@": taajui, "@RUSTC@": rustc})
    for source, target in LICENCES:
        copy(root / source, sdk / "licenses" / target, 0o644)
    (sdk / "licenses" / "Rust.txt").write_text(RUST_NOTICE)
    (sdk / "licenses" / "fp128.txt").write_text(fp128_licence(root))
    holders_covered(root, sdk)
    with open(sdk / "VERSION", "a") as version:
        version.write(f"glibc {least_glibc([sdk / 'bin' / 'pkgtool', sdk / 'bin' / 'tfstool'])}\n")

    # No place of this machine in anything shipped.
    forbidden = [str(root).encode(), str(Path.home()).encode()]
    # The tree's private signing key, whose public half the image trusts:
    # never in the SDK (the design's promise, checked). Its Ed25519 seed
    # alone too (the first 32 bytes of a hybrid seed).
    seed = Path(args.signing_seed).read_bytes()
    forbidden += [seed, seed[:32]]
    found = leaks(sdk, forbidden)
    if found:
        raise Stop("this machine's paths, or its build key, are in the SDK:\n  " + "\n  ".join(found[:20]))

    # The manifest, then the tarball.
    files = sorted(path for path in sdk.rglob("*") if path.is_file())
    (sdk / "MANIFEST.sha256").write_text("".join(f"{sha256(path)}  {path.relative_to(sdk)}\n" for path in files))
    tar = out_dir / f"{name}.tar.xz"
    tarball(stage, name, int(args.epoch), tar)
    unpacked = sum(path.stat().st_size for path in sdk.rglob("*") if path.is_file())
    print(f"make-sdk: {tar}: {tar.stat().st_size} bytes ({unpacked} unpacked, {len(files) + 1} files); "
          f"toolkit {toolkit} ({sum(len(v) for v in items.values())} items, {len(support)} support types), libtaajui {taajui}, "
          f"rustc {rustc}; {len(crates)} crates ({len(kept)} of user's dependencies)")
    print(f"make-sdk: sha256 {sha256(tar)}")


if __name__ == "__main__":
    try:
        main()
    except Stop as why:
        print(f"make-sdk: {why}", file=sys.stderr)
        sys.exit(1)
