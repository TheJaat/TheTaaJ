#!/bin/sh
# self-build-config.sh - the cargo configuration of TheTaaJ's own build
# of itself (selfbuild-7, J97/J25): CARGO_HOME/config.toml at the place
# the copy of the tree is built (tools/self-build-tree.sh puts it there).
#
#   usage: self-build-config.sh PLACE RUST_SRC LINKER REMAP [A64_LINKER]
#
# PLACE: where the copy is - PLACE/tree the tree, PLACE/vendor Rust
# library's crates.io crates (NAME-VERSION), PLACE/home this file's
# directory. RUST_SRC: where the rustc that builds it has Rust's sources
# (its sysroot's lib/rustlib/src/rust: /lib/rustlib/src/rust on
# TheTaaJ). LINKER: the lld that links the programs and the kernel
# (TheTaaJ's: /lib/rustlib/x86_64-unknown-taaj/bin/rust-lld; on the host,
# LLVM 23.1.5's ld.lld, the same release). A64_LINKER: AArch64's
# (selfbuild-a64-1: /lib/rustlib/aarch64-unknown-taaj/bin/rust-lld on an
# AArch64 TheTaaJ), for the AArch64 targets; LINKER if not given. Each
# names the linker of its own CPU's targets: TheTaaJ on a CPU builds
# that CPU's image (self-build-ARCH.sh), so one file serves both.
#
# In CARGO_HOME, not in the tree: the tree is git archive's, untouched
# (self-build-tree.sh), and cargo reads CARGO_HOME's configuration last,
# below the crates' own (user/, libc/ and kernel64's .cargo/config.toml).
# - crates.io replaced by the vendored crates (offline, as cargo64-test).
# - The linker of the programs, libc and the kernel: TheTaaJ's lld.
# - The path mappings make's builds get from their rustc wrappers
#   (tools/rustc-remap.sh, kernel64's scripts/rustc-remap.sh: the same
#   four rules) are not here as rustflags, as selfbuild-1 gave them:
#   cargo hashes rustflags into every crate's file name, and libc.a's
#   members are named by it (selfbuild-7). They go, a FROM=TO a line, to
#   REMAP, which the wrapper program tools/rustc-remap reads
#   (TAAJ_RUSTC_REMAP; the driver names it in RUSTC_WRAPPER, which
#   overrides the crates' rustc-remap.sh). tools/rustc-remap-flags.sh
#   writes them by the shell wrapper's rules.
# - No [host] and no -Zhost-config: nothing in the build runs on the
#   builder (no build script since buildrs-1, compiler_builtins's said by
#   a `links` override), so the builder's name is in no hash; with them
#   absent the defaults are make's.
set -eu
[ $# -eq 4 ] || [ $# -eq 5 ] || { echo "usage: self-build-config.sh PLACE RUST_SRC LINKER REMAP [A64_LINKER]" >&2; exit 2; }
PLACE=$1
RUST_SRC=$2
LINKER=$3
REMAP=$4
A64_LINKER=${5:-$3}
HERE=$(cd "$(dirname "$0")" && pwd)
for linker in "$LINKER" "$A64_LINKER"; do
    case $linker in
    /*) ;;
    *) echo "self-build-config: a linker is not an absolute path: $linker" >&2; exit 2 ;;
    esac
done
FORMAT=lines "$HERE/rustc-remap-flags.sh" "$PLACE/tree" "$RUST_SRC" "$PLACE/vendor" > "$REMAP"
cat <<EOF
# Written by tools/self-build-config.sh (selfbuild-7) for a copy of
# TheTaaJ's tree at $PLACE/tree.
[source.crates-io]
replace-with = "release"
[source.release]
directory = "$PLACE/vendor"
# The programs and libc (user/ and libc/'s target).
[target.x86_64-unknown-none-hardfloat]
linker = "$LINKER"
# The kernel.
[target.x86_64-unknown-none]
linker = "$LINKER"
# AArch64's programs and libc, and its kernel (selfbuild-a64-1).
[target.aarch64-unknown-none]
linker = "$A64_LINKER"
[target.aarch64-unknown-none-softfloat]
linker = "$A64_LINKER"
EOF
