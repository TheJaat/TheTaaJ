#!/bin/sh
# user-build-config.sh - the cargo configuration for a copy of this tree
# (tools/user-build-tree.sh) built away from it: on TheTaaJ
# (tools/user-build-test.sh), or at another place here
# (tools/user-build-sim.sh). One file, so that both builds have the same
# keys: their presence is part of what cargo hashes.
#
#   usage: user-build-config.sh TREE RUST_SRC VENDOR TARGET_LINKER HOST_TRIPLE HOST_LINKER HOST_RUSTFLAGS
#
# TARGET in the environment: the programs' target, whose section the
# linker and mappings go in (x86_64-unknown-none-hardfloat if not given;
# aarch64-unknown-none for AArch64's: selfbuild-a64-1).
#
# Prints it; it goes in TREE/.cargo/config.toml, above user/'s own (cargo
# reads both, and joins their rustflags). TREE, RUST_SRC, VENDOR: where
# the copy's tree, Rust sources and crates.io crates are
# (rustc-remap-flags.sh). TARGET_LINKER links the programs (empty: the
# target's own, rust-lld, as make's build). HOST_TRIPLE,
# HOST_LINKER and HOST_RUSTFLAGS (a TOML array) are for the build scripts,
# which run where the build does; HOST_LINKER may be empty (the default).
# Since buildrs-1 the build has none: user/'s and crypto's went, and
# compiler_builtins's (Rust's library, build-std) is overridden by its
# `links` key in user/'s configuration. [host] is kept for a build script
# that comes back (and the check below of what cargo would hash then).
#
# - The programs' rustflags: rustc-remap-flags.sh's mappings. make's own
#   build has none here: the wrapper adds them, unseen by cargo. Cargo
#   hashes no rustflags into a crate's `-C metadata`, and none at all
#   when they remap a path, so this changes no crate (proved: 200 of 200
#   programs the same, the selfbuild-1 journal).
# - The build scripts' flags come from [host] (on TheTaaJ: its C library
#   and linker script, cargo-test.sh's). Cargo gives a host unit of a
#   cross build (user/ sets build.target) no target's rustflags, only
#   [host]'s - unstable in cargo 1.100.0, so `-Zhost-config` with
#   `-Ztarget-applies-to-host`, turned on in [unstable] (RUSTC_BOOTSTRAP=1).
#   And `target-applies-to-host = true`, the default without them, said
#   at the top: with it false (the default with -Zhost-config) cargo
#   hashes whether the host's flags differ into every build script's
#   `-C metadata` - and so into its crate's, every program's
#   (kernel-build-1 and user-build-1 had it false on both sides, so it
#   matched there; make's build has it true). [host]'s flags themselves
#   are not hashed. The build scripts' linker, with it true, is
#   [target.HOST_TRIPLE]'s.
set -eu
[ $# -eq 7 ] || { echo "usage: user-build-config.sh TREE RUST_SRC VENDOR TARGET_LINKER HOST_TRIPLE HOST_LINKER HOST_RUSTFLAGS" >&2; exit 2; }
HERE=$(cd "$(dirname "$0")" && pwd)
remaps=$("$HERE/rustc-remap-flags.sh" "$1" "$2" "$3")
cat <<EOF
# Written by tools/user-build-config.sh (selfbuild-1).
target-applies-to-host = true
[unstable]
host-config = true
target-applies-to-host = true
[host]
rustflags = $7
EOF
if [ -n "$6" ]; then
    printf '[target.%s]\nlinker = "%s"\n' "$5" "$6"
fi
echo "[target.${TARGET:-x86_64-unknown-none-hardfloat}]"
if [ -n "$4" ]; then
    printf 'linker = "%s"\n' "$4"
fi
echo "rustflags = $remaps"
