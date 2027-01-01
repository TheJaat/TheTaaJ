#!/bin/sh
# user-build-tree.sh - what TheTaaJ needs to build user/'s programs with
# cargo, copied out of this tree (selfbuild-1; user-build-1 before it):
# the tree's own sources, Rust's library, and the library's crates.io
# dependencies. tools/user-build-test.sh puts them on a disk;
# tools/user-build-sim.sh builds them on this machine the same way.
#
#   usage: user-build-tree.sh WORK
#
# Writes, in WORK (which must not exist yet, or be empty):
#   tree/    the workspace (repro-1's top Cargo.toml and Cargo.lock, and
#            every package of it, without build output), the files they
#            take from outside themselves (include_bytes! and #[path]:
#            fonts, tools/hosts.default, libc's own modules - libc is a
#            member, so all of it), what crypto's C is compiled from (tools/crypto-c.sh)
#            (ports/: Monocypher, BearSSL, mlkem-native, mldsa-native,
#            HACL's BLAKE2s; libc/include) and targets/. user/'s cargo
#            configuration without its rustc wrapper (rustc-remap.sh): a
#            shell script, which TheTaaJ cannot run as a program; its
#            mappings come as rustflags instead (rustc-remap-flags.sh).
#   rust/    rust-src's `rust` directory of rustc 1.100.0 (library/), for
#            build-std: a sysroot's lib/rustlib/src/rust.
#   vendor/  the library's crates.io dependencies (its Cargo.lock's), each
#            as NAME-VERSION, from the release's vendored crates
#            (host-tools/rustc-1.100.0/vendor, VENDOR to name another).
#
# The whole workspace, not only user/'s dependencies: the hashes cargo
# gives crates (and so every symbol's name and the code's order) take a
# path crate's place relative to the workspace's root - so the copy has
# the root make's build has, the tree's top, and cargo loads every member
# of it (kernel64, libc) to read the workspace.
set -eu
[ $# -eq 1 ] || { echo "usage: user-build-tree.sh WORK" >&2; exit 2; }
WORK=$1
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
VENDOR=${VENDOR:-$ROOT/host-tools/rustc-1.100.0/vendor}
fail() {
    echo "user-build-tree: $1" >&2
    exit 1
}
[ -d "$VENDOR" ] || fail "no $VENDOR (the release's vendored crates: make rustc64)"
SYSROOT=$(rustup run 1.100.0 rustc --print sysroot) || fail "no host rustc 1.100.0 (rustup toolchain install 1.100.0)"
LIBRARY=$SYSROOT/lib/rustlib/src/rust/library
[ -f "$LIBRARY/Cargo.lock" ] || fail "no Rust sources in $LIBRARY (rustup component add rust-src --toolchain 1.100.0)"
mkdir -p "$WORK"
[ -z "$(ls -A "$WORK")" ] || fail "$WORK is not empty"
mkdir -p "$WORK/tree" "$WORK/rust" "$WORK/vendor"

# The workspace's packages: cargo metadata's list, all of them path
# packages of this tree.
(cd "$ROOT/user" && RUSTC_BOOTSTRAP=1 rustup run 1.100.0 cargo metadata --offline --format-version 1) > "$WORK/metadata.json" 2> "$WORK/metadata.err" \
    || fail "cargo metadata failed in user/: $(tail -2 "$WORK/metadata.err")"
python3 -I -c '
import json, os, sys
root = os.path.realpath(sys.argv[1])
metadata = json.load(open(sys.argv[2]))
if os.path.realpath(metadata["workspace_root"]) != root:
    sys.exit("the workspace root is not the tree top: " + metadata["workspace_root"])
for package in metadata["packages"]:
    if package["source"]:
        sys.exit("not a path package: " + package["name"])
    print(os.path.relpath(os.path.dirname(os.path.realpath(package["manifest_path"])), root))
' "$ROOT" "$WORK/metadata.json" | sort -u > "$WORK/crates.txt" || fail "the workspace has a crate not in this tree, or its root is not the top"
(cd "$ROOT" && tar -cf - --exclude=target Cargo.toml Cargo.lock $(cat "$WORK/crates.txt") fonts targets tools/hosts.default libc/include \
    ports/monocypher ports/bearssl ports/mlkem-native ports/mldsa-native ports/hacl-blake2s) \
    | (cd "$WORK/tree" && tar -xf -) || fail "cannot copy the workspace's sources"
grep -v '^rustc-wrapper = ' "$ROOT/user/.cargo/config.toml" > "$WORK/tree/user/.cargo/config.toml"
grep -q '^ *rustc-wrapper *=' "$WORK/tree/user/.cargo/config.toml" && fail "user/'s configuration still names a wrapper"

(cd "$SYSROOT/lib/rustlib/src/rust" && tar -cf - library) | (cd "$WORK/rust" && tar -xf -) || fail "cannot copy Rust's library/"
# The library's dependencies: its Cargo.lock's crates.io packages, each
# a directory of the release's vendor/ (NAME-VERSION, or NAME for the one
# version vendored), copied as NAME-VERSION: the name of its directory in
# cargo's own registry, which rustc-remap-flags.sh maps this to.
python3 -I -c '
import os, re, sys
lock, vendor = open(sys.argv[1]).read(), sys.argv[2]
for name, version in re.findall(r"\[\[package\]\]\nname = \"([^\"]+)\"\nversion = \"([^\"]+)\"\nsource = \"registry", lock):
    for directory in (name + "-" + version, name):
        toml = os.path.join(vendor, directory, "Cargo.toml")
        if os.path.isfile(toml) and re.search(r"(?m)^version = \"%s\"" % re.escape(version), open(toml).read()):
            print(directory, name + "-" + version)
            break
    else:
        sys.exit("not vendored: %s %s" % (name, version))
' "$LIBRARY/Cargo.lock" "$VENDOR" > "$WORK/vendored.txt" || fail "the library needs a crate the release did not vendor"
while read -r directory name; do
    mkdir "$WORK/vendor/$name"
    (cd "$VENDOR/$directory" && tar -cf - .) | (cd "$WORK/vendor/$name" && tar -xf -) || fail "cannot copy $directory"
done < "$WORK/vendored.txt"
