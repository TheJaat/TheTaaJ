#!/bin/sh
# rustc-remap-flags.sh - tools/rustc-remap.sh's path mappings, for this
# tree's copy built somewhere else: on TheTaaJ (selfbuild-1, J97), or at
# another place on this machine (tools/user-build-sim.sh).
#
#   usage: rustc-remap-flags.sh TREE RUST_SRC [VENDOR]
#
# Prints one line, a TOML array of rustc flags: `--remap-path-prefix`
# for each of the copy's places, mapped to the name rustc-remap.sh gives
# the same thing on this machine:
#   - TREE, where the copy of this tree is: "." (rustc-remap.sh's
#     "$ROOT=.");
#   - RUST_SRC, the copy's Rust sources (rust-src's `rust` directory, the
#     one holding library/): what rustc-remap.sh makes of this machine's
#     own, SYSROOT/lib/rustlib/src/rust of rustc 1.100.0 - with rustup,
#     "/rustup/toolchains/1.100.0-x86_64-unknown-linux-gnu/lib/rustlib/src/rust";
#   - VENDOR, if given, a directory of crates.io's crates, each in
#     NAME-VERSION (the standard library's own dependencies, for
#     build-std): what rustc-remap.sh makes of cargo's directory for
#     crates.io's sources, CARGO_HOME/registry/src/index.crates.io-1949cf8c6b5b557f
#     (cargo's name for crates.io since 1.85: a hash of its URL).
# A program built from the copy with these flags says the same paths as
# the one make builds here (its panic places; the kernel's debug lines),
# and is the same bytes (selfbuild-1's journal: 200 of 200 programs).
#
# Why flags, and not the wrapper itself: TheTaaJ does not run shell
# scripts as programs (no "#!"), and cargo runs a rustc-wrapper as one.
# Rustflags are seen by cargo, the wrapper's flags are not - cargo
# never puts rustflags in `-C metadata`, so the two ways give the same
# programs (user/'s are executables, named without a hash). But it does
# hash them, remapping ones too, into each crate's file name (`-C
# extra-filename`): a static library's members are named by it, and
# libc.a built with these flags was not make's (selfbuild-7, found by
# self-build-plan-test; the selfbuild-1 journal had said "left out of
# every hash"). So TheTaaJ's build of itself gives them to a wrapper
# program instead (tools/rustc-remap, RUSTC_WRAPPER), as lines:
#
#   FORMAT=lines rustc-remap-flags.sh TREE RUST_SRC [VENDOR]
#
# prints each mapping FROM=TO on a line of its own, no flag, no quotes.
#
# Order: rustc applies the last mapping that matches, so the most
# specific comes last. RUST_SRC and VENDOR may be inside TREE (they come
# after it); TREE may not be inside either.
set -eu
[ $# -eq 2 ] || [ $# -eq 3 ] || { echo "usage: rustc-remap-flags.sh TREE RUST_SRC [VENDOR]" >&2; exit 2; }
TREE=$1
RUST_SRC=$2
VENDOR=${3:-}
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SYSROOT=$(rustup run 1.100.0 rustc --print sysroot) || { echo "rustc-remap-flags: no host rustc 1.100.0" >&2; exit 1; }
for place in "$TREE" "$RUST_SRC" ${VENDOR:+"$VENDOR"}; do
    case $place in
    /*) ;;
    *) echo "rustc-remap-flags: not an absolute path: $place" >&2; exit 2 ;;
    esac
    # A TOML basic string: a quote or backslash would need escaping, and
    # an "=" would split the flag where rustc splits it (at the last one).
    case $place in
    *[\"\\=]*) echo "rustc-remap-flags: a path with a quote, backslash or '=': $place" >&2; exit 2 ;;
    esac
done

# mapped PATH: what rustc-remap.sh makes of PATH on this machine - its
# rules in its order, the last that matches winning, each matching a
# whole leading part of the path (rustc compares path components).
mapped() {
    out=$1
    for rule in "$HOME|~" "${RUSTUP_HOME:-$HOME/.rustup}|/rustup" "${CARGO_HOME:-$HOME/.cargo}|/cargo" "$ROOT|."; do
        from=${rule%|*}
        to=${rule##*|}
        case $1 in
        "$from") out=$to ;;
        "$from"/*) out=$to/${1#"$from"/} ;;
        esac
    done
    printf '%s\n' "$out"
}

flags="\"--remap-path-prefix=$TREE=.\""
flags="$flags, \"--remap-path-prefix=$RUST_SRC=$(mapped "$SYSROOT/lib/rustlib/src/rust")\""
if [ -n "$VENDOR" ]; then
    flags="$flags, \"--remap-path-prefix=$VENDOR=$(mapped "${CARGO_HOME:-$HOME/.cargo}/registry/src/index.crates.io-1949cf8c6b5b557f")\""
fi
if [ "${FORMAT:-}" = lines ]; then
    printf '%s=.\n' "$TREE"
    printf '%s=%s\n' "$RUST_SRC" "$(mapped "$SYSROOT/lib/rustlib/src/rust")"
    if [ -n "$VENDOR" ]; then
        printf '%s=%s\n' "$VENDOR" "$(mapped "${CARGO_HOME:-$HOME/.cargo}/registry/src/index.crates.io-1949cf8c6b5b557f")"
    fi
    exit 0
fi
printf '[%s]\n' "$flags"
