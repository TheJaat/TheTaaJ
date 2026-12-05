#!/bin/sh
# build-rustc.sh - rustc 1.100.0 for TheTaaJ (J21, Era 9's R4): Rust's
# own compiler, from its source release, with TheTaaJ a target built
# into it (x86_64-unknown-taaj, aarch64-unknown-taaj), built by Rust's
# own bootstrap (x.py).
#
#   usage: build-rustc.sh [X.PY ARGUMENTS...]
#
#   build-rustc.sh                     the tree only: unpacked, patched
#   build-rustc.sh build --stage 1 library --target x86_64-unknown-taaj
#                                      and x.py run in it with these
#
# The tree is host-tools/rustc-1.100.0 (git ignores host-tools):
#   1. the source release, rustc-1.100.0-src.tar.xz, downloaded once
#      into host-tools and checked against its SHA-256 (the one
#      static.rust-lang.org publishes beside it), unpacked;
#   2. patched (ports/rustc/rustc-taaj.patch): TheTaaJ's targets in
#      rustc_target (Os::Taaj, base/taaj.rs - the same settings as
#      ports/rust/*.json), std's TheTaaJ (as ports/rust/std-taaj.patch
#      for the nightly), the two targets listed as new to bootstrap's
#      stage 0, and both workspaces given the libc crate below;
#   3. the libc crate the compiler and std use (0.2.189, the release's
#      vendored copy) patched (ports/rust/libc-taaj.patch) and given its
#      TheTaaJ module, written from libc/include by
#      tools/rust-libc-taaj.py, as std-1 does it (J15); and, for
#      rustc's build alone (ports/rustc/libc-rustc.patch), "taaj" among
#      the crate's own check-cfg names - the stage 0 compiler does not
#      know it - and upstream's unreachable_pub allowed, a lint cargo
#      caps for the registry's copy but not for one from a path;
#   4. ports/rustc/bootstrap.toml as its configuration, and taaj-bin/: C
#      and C++ for TheTaaJ, for the crates that build some, over this
#      checkout's LLVM 23 and C++ library (make cxx64 first);
#   5. the vendored crates the patch changed given their files' new
#      checksums (tools/rustc-vendor-checksums.py).
#
# Libraries for TheTaaJ are built with --warnings warn: std and
# rustc_driver are dylibs too, and a target without dynamic libraries
# says it drops that ("dropping unsupported crate type"), which the
# build's denied warnings would otherwise stop at. Any other warning in
# their log is a fault.
#
# The tree is made again only when one of its inputs changed (a stamp in
# host-tools/rustc-1.100.0/.taaj-stamp); x.py's own build/ goes with it,
# so a changed patch never meets objects built without it. x.py builds
# Rust's LLVM (src/llvm-project, the fork rustc 1.100.0 is built with):
# what TheTaaJ's rustc writes must be what the host's rustup 1.100.0
# writes, byte for byte (R4).
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VERSION=1.100.0
SHA256=90dab90b8084eb57c35ae2b1d0b70c8e5138ace6023b22c60a5a400f586f63b2
TARBALL=$ROOT/host-tools/rustc-$VERSION-src.tar.xz
DEST=$ROOT/host-tools/rustc-$VERSION
PORT=$ROOT/ports/rustc

mkdir -p "$ROOT/host-tools"
if [ ! -f "$TARBALL" ]; then
    echo "build-rustc: downloading rustc-$VERSION-src.tar.xz (260 MB)..."
    curl -sSfL -o "$TARBALL.part" "https://static.rust-lang.org/dist/rustc-$VERSION-src.tar.xz" \
        || { echo "build-rustc: the download failed" >&2; exit 1; }
    mv "$TARBALL.part" "$TARBALL"
fi
echo "$SHA256  $TARBALL" | sha256sum -c --quiet - \
    || { echo "build-rustc: $TARBALL is not rustc $VERSION's source (its SHA-256 differs); remove it to download again" >&2; exit 1; }

stamp=$(cat "$PORT/rustc-taaj.patch" "$PORT/bootstrap.toml" "$PORT/libc-rustc.patch" "$PORT"/*.in "$ROOT/ports/rust/libc-taaj.patch" \
            "$ROOT/tools/rustc-vendor-checksums.py" \
            "$ROOT/ports/rust/libc-taaj.manifest" "$ROOT/tools/rust-libc-taaj.py" "$0" \
            $(find "$ROOT/libc/include" -name '*.h' | sort) | sha256sum | cut -d' ' -f1)
if [ ! -f "$DEST/.taaj-stamp" ] || [ "$(cat "$DEST/.taaj-stamp")" != "$stamp" ]; then
    echo "build-rustc: making the tree in $DEST..."
    rm -rf "$DEST"
    mkdir -p "$DEST"
    tar -xJf "$TARBALL" -C "$DEST" --strip-components=1
    patch -p1 -s -d "$DEST" < "$PORT/rustc-taaj.patch"
    # The vendored crates the patch changed (vendor/<crate>/...): their
    # .cargo-checksum.json says the new files' SHA-256, or cargo refuses
    # them (the patch leaves those files out).
    python3 "$ROOT/tools/rustc-vendor-checksums.py" \
        $(sed -n 's|^+++ b/vendor/\([^/]*\)/.*|\1|p' "$PORT/rustc-taaj.patch" | sort -u | sed "s|^|$DEST/vendor/|") > /dev/null
    cp -a "$DEST/vendor/libc-0.2.189" "$DEST/taaj-libc"
    rm -f "$DEST/taaj-libc/.cargo-checksum.json"
    patch -p1 -s -d "$DEST/taaj-libc" < "$ROOT/ports/rust/libc-taaj.patch"
    patch -p1 -s -d "$DEST/taaj-libc" < "$PORT/libc-rustc.patch"
    mkdir -p "$DEST/taaj-libc/src/unix/taaj"
    python3 "$ROOT/tools/rust-libc-taaj.py" "$ROOT/ports/rust/libc-taaj.manifest" "$DEST/taaj-libc/src/unix/taaj/mod.rs"
    # C and C++ for TheTaaJ (the crates that build some), over this
    # checkout's own LLVM 23 and C++ library (make cxx64 builds them).
    mkdir -p "$DEST/taaj-bin"
    for tool in x86_64-taaj-cc x86_64-taaj-c++; do
        sed "s|@ROOT@|$ROOT|g" "$PORT/$tool.in" > "$DEST/taaj-bin/$tool"
        chmod +x "$DEST/taaj-bin/$tool"
    done
    sed -e "s|@ROOT@|$ROOT|g" -e "s|@DEST@|$DEST|g" "$PORT/bootstrap.toml" > "$DEST/bootstrap.toml"
    echo "$stamp" > "$DEST/.taaj-stamp"
fi

[ $# -eq 0 ] && exit 0
cd "$DEST"
exec ./x.py "$@"
