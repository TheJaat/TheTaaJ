#!/bin/sh
# build-cargo.sh - cargo for TheTaaJ (ports/cargo, K261): the cargo of
# Rust 1.100.0 - the release tools/build-rustc.sh builds rustc from - for
# x86_64 or AArch64 TheTaaJ, cross-compiled on the host.
#
#   usage: build-cargo.sh OUT [ARCH]     ARCH: x86_64 (the default) or
#                                        aarch64 (rustc-aarch64-1)
#
# What it needs, as rustc64-test does: tools/build-rustc.sh ARCH done
# (host-tools/rustc-1.100.0: its stage 1 compiler on the host, std for
# ARCH-unknown-taaj, and the release's vendored crates), the host's
# rustup 1.100.0 (its cargo drives the build), TheTaaJ's C library and
# libc++ for ARCH (make libc64 cxx64, or cprogs-aarch64 cxx-aarch64). Nothing is downloaded: cargo's sources and
# every crate it uses are the release's own (src/tools/cargo, vendor/,
# pinned by its Cargo.lock and checked by their .cargo-checksum.json).
#
#   OUT/src         cargo's workspace, copied from the release (its tests
#                   left out), changed by ports/cargo/cargo-taaj.patch
#   OUT/patched/    the vendored crates the patch changes, copied the same
#   OUT/taaj-libc   the libc crate for TheTaaJ, made as build-rustc.sh
#                   makes rustc's (ports/rust, tools/rust-libc-taaj.py)
#   OUT/cargo       the program, stripped
#
# A new patch, or a change to this script or the libc crate's manifest,
# makes the tree again.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=$1
ARCH=${2:-x86_64}
case $ARCH in
x86_64) LIBC=$ROOT/build/c/libc.a; MAKES="libc64 cxx64" ;;
aarch64) LIBC=$ROOT/build/c-aarch64/libc.a; MAKES="cprogs-aarch64 cxx-aarch64" ;;
*) echo "usage: build-cargo.sh OUT [x86_64 | aarch64]" >&2; exit 2 ;;
esac
CXX_DIR=$ROOT/build/cxx/$ARCH
# Cargo's and cc-rs's names for the target in the environment.
ENV_TARGET=${ARCH}_unknown_taaj
ENV_TARGET_UPPER=$(echo "$ENV_TARGET" | tr a-z A-Z)
RELEASE=$ROOT/host-tools/rustc-1.100.0
STAGE1=$RELEASE/build/x86_64-unknown-linux-gnu/stage1
TARGET=$ARCH-unknown-taaj
LLVM=$ROOT/host-tools/llvm-23.1.5/bin
CRATES="tempfile-3.27.0 gix-index-0.53.0 getrandom-0.3.4 getrandom-0.2.17 filetime-0.2.29 curl-sys-0.4.90+curl-8.21.0 socket2-0.6.4 gix-prompt-0.15.1 jobserver-0.1.34 git2-curl-0.22.0"

# std for TARGET as build-rustc.sh keeps it (not x.py's stage 1 sysroot,
# which loses one target's std when another is built), given to the
# target's crates alone: build scripts run on the host, with its std.
STD_SYSROOT=$RELEASE/build/taaj-sysroot/$TARGET
[ -x "$STAGE1/bin/rustc" ] && [ -d "$STD_SYSROOT/lib/rustlib/$TARGET/lib" ] \
    || { echo "build-cargo: no rustc 1.100.0 with std for $TARGET in $RELEASE (tools/build-rustc.sh $ARCH)" >&2; exit 1; }
rustup run 1.100.0 cargo -V > /dev/null 2>&1 \
    || { echo "build-cargo: the host's cargo 1.100.0 drives the build (rustup toolchain install 1.100.0 --profile minimal)" >&2; exit 1; }
[ -f "$LIBC" ] && [ -f "$CXX_DIR/libc++.a" ] \
    || { echo "build-cargo: TheTaaJ's C library and libc++ for $ARCH first (make $MAKES)" >&2; exit 1; }

mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)

# 1. The tree: cargo, the crates the patch changes, the libc crate.
stamp=$(cat "$ROOT/ports/cargo/cargo-taaj.patch" "$ROOT/ports/cargo/curl-taaj-tls.c" "$0" "$ROOT/ports/rust/libc-taaj.manifest" \
    "$ROOT/ports/rust/libc-taaj.patch" "$ROOT/ports/rustc/libc-rustc.patch" | sha256sum | cut -d' ' -f1)
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ]; then
    echo "build-cargo: making the tree in $OUT..."
    rm -rf "$OUT/src" "$OUT/patched" "$OUT/taaj-libc"
    mkdir -p "$OUT/src" "$OUT/patched"
    (cd "$RELEASE/src/tools/cargo" && tar -cf - --exclude=./tests .) | tar -xf - -C "$OUT/src"
    for crate in $CRATES; do
        cp -a "$RELEASE/vendor/$crate" "$OUT/patched/"
        rm -f "$OUT/patched/$crate/.cargo-checksum.json"
    done
    patch -p1 -s -d "$OUT" < "$ROOT/ports/cargo/cargo-taaj.patch"
    # curl's TLS on TheTaaJ (k261-tls-1): the C library's taaj/tls.h
    # behind curl's vtls, compiled by the patched build script.
    cp "$ROOT/ports/cargo/curl-taaj-tls.c" "$OUT/patched/curl-sys-0.4.90+curl-8.21.0/curl/lib/vtls/taaj.c"
    cp -a "$RELEASE/vendor/libc-0.2.189" "$OUT/taaj-libc"
    rm -f "$OUT/taaj-libc/.cargo-checksum.json"
    patch -p1 -s -d "$OUT/taaj-libc" < "$ROOT/ports/rust/libc-taaj.patch"
    patch -p1 -s -d "$OUT/taaj-libc" < "$ROOT/ports/rustc/libc-rustc.patch"
    mkdir -p "$OUT/taaj-libc/src/unix/taaj"
    python3 "$ROOT/tools/rust-libc-taaj.py" "$ROOT/ports/rust/libc-taaj.manifest" "$OUT/taaj-libc/src/unix/taaj/mod.rs"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

# 2. What the crates' C is compiled with (cc-rs), and what cargo is linked
#    with: TheTaaJ's C library (libm, librt and libpthread are in it: the
#    libc crate asks for them, empty), libunwind, the C++ linker script.
mkdir -p "$OUT/bin" "$OUT/lib" "$OUT/home"
for tool in $ARCH-taaj-cc $ARCH-taaj-c++; do
    sed "s|@ROOT@|$ROOT|g" "$ROOT/ports/rustc/$tool.in" > "$OUT/bin/$tool"
    chmod +x "$OUT/bin/$tool"
done
cp "$LIBC" "$ROOT/user/cxx.ld" "$OUT/lib/"
rm -f "$OUT/lib/libunwind.a"
"$LLVM/llvm-ar" rcs "$OUT/lib/libunwind.a" "$CXX_DIR"/obj/unwind/*.o
for l in m rt pthread; do rm -f "$OUT/lib/lib$l.a"; "$LLVM/llvm-ar" rc "$OUT/lib/lib$l.a"; done
# cargo tracks its sources, not the libraries it is linked with: a new C
# library makes it link again. The program cargo makes is in its build
# directory (build/cargo/HASH/out/cargo); target/.../cargo is a hard link
# to it, which cargo would only make again: every link of it goes.
BUILT=$OUT/target/$TARGET/release/cargo
if [ -f "$BUILT" ] && [ "$LIBC" -nt "$BUILT" ]; then
    find "$OUT/target/$TARGET/release" -samefile "$BUILT" -delete
fi
# Nor does cargo track the std it is given (--sysroot): a std built again
# (tools/build-rustc.sh, which x.py's steps make build it again - in
# full-1220's night run rustc64-test did, at 22:05, mid-test64) left
# every crate built for TARGET against the old one, and rustc refused
# them ("found possibly newer version of crate `std`", E0460). So the
# std's files, by name, size and time, are written down; when they
# change, what was built for TARGET goes - and when none was written down
# (a tree built before this), as that std is not known. The host's build
# scripts, built with the host's std, stay.
std_stamp=$(ls -l --time-style=+%s "$STD_SYSROOT/lib/rustlib/$TARGET/lib" | sha256sum | cut -d' ' -f1)
if [ -d "$OUT/target/$TARGET" ] && [ "$(cat "$OUT/.std-stamp" 2>/dev/null)" != "$std_stamp" ] && [ -n "$TARGET" ]; then
    echo "build-cargo: std for $TARGET was built again: its crates too"
    rm -rf "$OUT/target/$TARGET"
fi
echo "$std_stamp" > "$OUT/.std-stamp"
# The release's vendored crates, and nothing from the network.
cat > "$OUT/home/config.toml" <<EOF
[source.crates-io]
replace-with = "vendored"
[source.vendored]
directory = "$RELEASE/vendor"
[net]
offline = true
EOF

# 3. cargo, for TheTaaJ: curl's TLS TheTaaJ's own (k261-tls-1), no SSH or
#    HTTP/2 there (the patch), and gix without an HTTP transport
#    (http-transport-none).
echo "  CARGO   cargo 1.100.0 ($TARGET)"
(
    cd "$OUT/src"
    export CARGO_HOME="$OUT/home" RUSTC="$STAGE1/bin/rustc" CARGO_TARGET_DIR="$OUT/target"
    export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
    export "CC_$ENV_TARGET=$OUT/bin/$ARCH-taaj-cc" "CXX_$ENV_TARGET=$OUT/bin/$ARCH-taaj-c++"
    export "AR_$ENV_TARGET=$LLVM/llvm-ar" "CARGO_TARGET_${ENV_TARGET_UPPER}_LINKER=$LLVM/lld"
    export "CARGO_TARGET_${ENV_TARGET_UPPER}_RUSTFLAGS=--sysroot=$STD_SYSROOT -Clink-arg=-L$OUT/lib -Clink-arg=-T$OUT/lib/cxx.ld"
    rustup run 1.100.0 cargo build --frozen --release --target "$TARGET" \
        --no-default-features --features http-transport-none --bin cargo > "$OUT/build.log" 2>&1
) || { grep -E '^error|error:' "$OUT/build.log" | head -20 >&2; echo "build-cargo: cargo did not build (all of it: $OUT/build.log)" >&2; exit 1; }
"$LLVM/llvm-strip" -o "$OUT/cargo" "$OUT/target/$TARGET/release/cargo"
echo "  CARGO   $OUT/cargo ($(wc -c < "$OUT/cargo") bytes)"
