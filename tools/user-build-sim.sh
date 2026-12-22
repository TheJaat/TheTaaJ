#!/bin/sh
# user-build-sim.sh - user/'s programs built on this machine the way
# TheTaaJ builds them (selfbuild-1, J97): from user-build-tree.sh's copy,
# at another place, with the mappings as rustflags and Rust's library in
# a sysroot of its own - everything user-build-test.sh puts on TheTaaJ's
# disk, built by this machine's cargo and rustc 1.100.0.
#
#   usage: user-build-sim.sh WORK PLACE OUT [as-taaj]
#
# WORK: made by user-build-tree.sh. PLACE: where the build is (removed
# first, so a directory of its own): PLACE/tree, PLACE/sysroot (Rust's
# library at lib/rustlib/src/rust/library, where it is in TheTaaJ's
# sysroot, "/"), PLACE/vendor, PLACE/home (CARGO_HOME: crates.io replaced
# by vendor/, offline). OUT: the programs (user/target/.../release's
# executables) are copied there.
#
# What the build is told, as TheTaaJ's is:
# - rustc's sysroot is PLACE/sysroot (a stand-in rustc answers
#   --print=sysroot so; it still finds its own host libraries where they
#   are). Cargo finds build-std's sources in the sysroot, and hashes their
#   crates' places relative to it (so that where rustc is installed does
#   not matter): lib/rustlib/src/rust/library/core, as make's build does
#   from rustup's sysroot.
# - with as-taaj, also TheTaaJ's host: `rustc -vV` says
#   x86_64-unknown-taaj, as TheTaaJ's rustc does. Cargo hashes that line
#   into every host unit's `-C metadata` - a build script's - and from
#   there into its crate's and every program's (the selfbuild-1 journal,
#   Bug 1). Since buildrs-1 the build has no host unit (user/'s and
#   crypto's build scripts gone, compiler_builtins's said by a `links`
#   override), so the programs are the same told either host: make's.
# The stamps (TAAJ_COMMIT, TAAJ_KERNEL_COMMIT, TAAJ_BUILD_DATE:
# user/src/machine.rs's option_env!) are make's, exported to this script.
# Programs are linked by LINKER if it is set (user-build-test.sh sets
# LLVM 23.1.5's ld.lld, as TheTaaJ's lld is), else as make's build links
# them (the target's rust-lld, rustup's).
# crypto's C is compiled first, by tools/crypto-c.sh's script for the
# place run with sh - as TheTaaJ runs it (user-build-test.sh) - into
# PLACE/tree/build/crypto-c/x86_64, where user/'s rustflags find it; by
# the clang and llvm-ar first on PATH (make puts host-tools' LLVM 23.1.5
# first).
# ARCH=aarch64 in the environment (selfbuild-a64-1): AArch64's programs
# (aarch64-unknown-none, crypto's C for aarch64), told aarch64-unknown-taaj
# with as-taaj, and BINS the programs cargo is asked for, as make's
# user-aarch64 asks (USER_A64_BINS: a few of user/'s are the PC's alone).
set -eu
[ $# -eq 3 ] || [ $# -eq 4 ] || { echo "usage: user-build-sim.sh WORK PLACE OUT [as-taaj]" >&2; exit 2; }
WORK=$1
PLACE=$2
OUT=$3
AS_TAAJ=${4:-}
HERE=$(cd "$(dirname "$0")" && pwd)
ARCH=${ARCH:-x86_64}
BINS=${BINS:-}
fail() {
    echo "user-build-sim: $1" >&2
    exit 1
}
case $ARCH in
x86_64) TARGET=x86_64-unknown-none-hardfloat CARGO_ARGS= ;;
aarch64)
    TARGET=aarch64-unknown-none
    [ -n "$BINS" ] || fail "ARCH=aarch64 needs BINS (make's USER_A64_BINS)"
    CARGO_ARGS="--target $TARGET"
    for name in $BINS; do CARGO_ARGS="$CARGO_ARGS --bin $name"; done
    ;;
*) fail "ARCH is x86_64 or aarch64, not $ARCH" ;;
esac
case $AS_TAAJ in
''|as-taaj) ;;
*) fail "the fourth word is as-taaj or nothing: $AS_TAAJ" ;;
esac
case $PLACE in
/*/*) ;;
*) fail "PLACE must be an absolute path two levels deep at least (it is removed): $PLACE" ;;
esac
for name in TAAJ_COMMIT TAAJ_KERNEL_COMMIT TAAJ_BUILD_DATE; do
    eval "value=\${$name:-}"
    [ -n "$value" ] || fail "$name is not set (make exports it)"
done
[ -d "$WORK/tree/user" ] && [ -d "$WORK/rust/library" ] && [ -d "$WORK/vendor" ] || fail "$WORK is not user-build-tree.sh's"
SYSROOT=$(rustup run 1.100.0 rustc --print sysroot) || fail "no host rustc 1.100.0"
REAL_RUSTC=$SYSROOT/bin/rustc
LINKER=${LINKER:-}
[ -z "$LINKER" ] || [ -x "$LINKER" ] || fail "no linker $LINKER"

rm -rf "$PLACE"
mkdir -p "$PLACE/sysroot/lib/rustlib/src" "$PLACE/home" "$OUT"
cp -r "$WORK/tree" "$PLACE/tree"
cp -r "$WORK/rust" "$PLACE/sysroot/lib/rustlib/src/rust"
cp -r "$WORK/vendor" "$PLACE/vendor"
cat > "$PLACE/home/config.toml" <<EOF
[source.crates-io]
replace-with = "release"
[source.release]
directory = "$PLACE/vendor"
EOF
HOST=$("$REAL_RUSTC" -vV | sed -n 's/^host: //p')
[ -n "$HOST" ] || fail "the host's rustc -vV has no host line"
[ "$AS_TAAJ" = as-taaj ] && HOST=$ARCH-unknown-taaj
# Build scripts run here, linked as this machine links them: [host] has
# no flags, and no linker is named.
mkdir -p "$PLACE/tree/.cargo"
TARGET=$TARGET "$HERE/user-build-config.sh" "$PLACE/tree" "$PLACE/sysroot/lib/rustlib/src/rust" "$PLACE/vendor" "$LINKER" "$HOST" "" "[]" \
    > "$PLACE/tree/.cargo/config.toml" || fail "no configuration"
cat > "$PLACE/rustc" <<EOF
#!/bin/sh
# Written by user-build-sim.sh: the host's rustc 1.100.0, its sysroot
# said to be $PLACE/sysroot${AS_TAAJ:+ and its host TheTaaJ's}.
if [ "\$*" = "-vV" ]; then
    "$REAL_RUSTC" -vV | sed 's/^host: .*/host: $HOST/'
    exit
fi
case " \$* " in
*" --print=sysroot "*)
    out=\$("$REAL_RUSTC" "\$@") || exit \$?
    printf '%s\\n' "\$out" | sed 's|^$SYSROOT\$|$PLACE/sysroot|'
    exit
    ;;
esac
exec "$REAL_RUSTC" "\$@"
EOF
chmod +x "$PLACE/rustc"
mkdir -p "$PLACE/tree/build/crypto-c/$ARCH"
"$HERE/crypto-c.sh" "$ARCH" "$PLACE/tree" "$PLACE/tree/build/crypto-c/$ARCH" > "$PLACE/tree/build/crypto-c/$ARCH/crypto-c.sh" \
    || fail "no crypto-c script for $PLACE/tree"
(cd "$PLACE/tree" && sh "build/crypto-c/$ARCH/crypto-c.sh") > "$PLACE/crypto-c.txt" 2>&1 \
    || fail "crypto's C did not build: $(grep 'crypto-c:' "$PLACE/crypto-c.txt" | tail -1) (log: $PLACE/crypto-c.txt)"
(cd "$PLACE/tree/user" && CARGO_HOME="$PLACE/home" RUSTC="$PLACE/rustc" RUSTC_BOOTSTRAP=1 rustup run 1.100.0 cargo build --release --offline $CARGO_ARGS) \
    > "$PLACE/build.txt" 2>&1 || fail "cargo did not build user/: $(grep -a '^error' "$PLACE/build.txt" | head -2 | tr '\n' ' ') (log: $PLACE/build.txt)"
for file in "$PLACE/tree/user/target/$TARGET/release"/*; do
    if [ -f "$file" ] && [ -x "$file" ]; then
        case $(basename "$file") in *.*) ;; *) cp "$file" "$OUT/" ;; esac
    fi
done
# COMPARE=DIR: every program in DIR must be the same bytes as this
# build's (make user-build-sim-test; user-build-test.sh's first step).
if [ -n "${COMPARE:-}" ]; then
    total=0
    differ=
    for file in "$COMPARE"/*; do
        [ -f "$file" ] && [ -x "$file" ] || continue
        case $(basename "$file") in *.*) continue ;; esac
        total=$((total + 1))
        cmp -s "$file" "$OUT/$(basename "$file")" || differ="$differ $(basename "$file")"
    done
    [ "$total" -gt 0 ] || fail "no programs in $COMPARE"
    [ -z "$differ" ] || fail "built as TheTaaJ builds, not the same bytes as $COMPARE's:$(echo $differ | cut -c1-200) ($(echo $differ | wc -w) of $total; this build's in $OUT)"
    echo "user-build-sim: all $total programs of $COMPARE built again the same bytes, as TheTaaJ builds them${AS_TAAJ:+ (told TheTaaJ's host)}"
fi
