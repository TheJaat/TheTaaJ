#!/bin/sh
# build-host-llvm.sh - the host's own LLVM 23.1.5: the clang, lld,
# llvm-tblgen, clang-tblgen and binutils that build TheTaaJ.
#
#   usage: build-host-llvm.sh [JOBS]
#
# Two builds of the same release, by HOST_LLVM_NAME (the Makefile
# passes its own): llvm-23.1.5, the one in use, for X86 and AArch64
# only; and llvm-23.1.5-all (K166), for every Tier 1-3 CPU of
# docs/port-contract.md - X86 (x86_64, i686), AArch64, ARM (ARMv7-A),
# RISCV (64 and 32), LoongArch, PowerPC (64 LE and BE), SystemZ
# (s390x), Mips (MIPS64) and Sparc (SPARC64). Each has its own build
# and installed directory, so building one leaves the other alone; the
# Makefile switches by its HOST_LLVM_NAME.
# LLVM_SOURCE in the environment is an unpacked llvm-project-23.1.5.src
# to build from (another checkout's host-tools/), read only: the build
# is out of tree. Without it the tarball is fetched and unpacked here.
#
# Why the host needs its own (journal entry 104): TheTaaJ's LLVM port
# is 23.1.5, the release rustc 1.100 is built on. libc++ 23's headers
# need a clang of 21 or later, and the byte-for-byte checks (clang on
# TheTaaJ against the clang that built everything else) need the host's
# clang to be the same release as the port. Ubuntu 24.04 has clang 18.
#
# The source is llvm-project-23.1.5.src.tar.xz from the release on
# GitHub, its SHA-256 checked against the one below. Everything is in
# host-tools/ (git ignores it, and `make clean` leaves it alone): the
# tarball, the source, the build, and the installed tools in
# host-tools/llvm-23.1.5/bin, which the Makefile puts first on PATH.
#
# Needs cmake (3.20 or later), ninja, and a C++17 compiler (the host's
# clang 18). Takes one to two hours on 16 CPUs; run again, it builds
# only what changed, and does nothing if everything is installed.

set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VERSION=23.1.5
SHA256=fb50b1eac93ddeb3aa8dab4cfe324dff74f4a9c2bdee6160c9e36188f8d06a6e
HOST=$ROOT/host-tools
TARBALL=$HOST/llvm-project-$VERSION.src.tar.xz
SOURCE=${LLVM_SOURCE:-$HOST/llvm-project-$VERSION.src}
NAME=${HOST_LLVM_NAME:-llvm-$VERSION}
case $NAME in
    llvm-$VERSION) TARGETS="X86;AArch64" ;;
    llvm-$VERSION-all) TARGETS="X86;AArch64;ARM;RISCV;LoongArch;PowerPC;SystemZ;Mips;Sparc" ;;
    *) echo "build-host-llvm: HOST_LLVM_NAME is llvm-$VERSION or llvm-$VERSION-all, not $NAME" >&2; exit 1 ;;
esac
BUILD=$HOST/build-$NAME
PREFIX=$HOST/$NAME
JOBS=${1:-$(nproc)}
# Linking LLVM's tools takes a few GB each: two at a time fit in 15 GB.
LINK_JOBS=${LINK_JOBS:-2}

TOOLS="clang lld llvm-tblgen clang-tblgen llc llvm-mc llvm-ar llvm-ranlib llvm-objcopy llvm-strip llvm-nm llvm-readelf llvm-objdump llvm-config"
done_already() {
    # A directory installed before K166 has no targets file: X86 and
    # AArch64, the list it was built with.
    built="X86;AArch64"
    [ ! -f "$PREFIX/targets" ] || built=$(cat "$PREFIX/targets")
    [ "$built" = "$TARGETS" ] || return 1
    for tool in clang ld.lld llvm-tblgen clang-tblgen llc llvm-mc llvm-ar llvm-objcopy; do
        [ -x "$PREFIX/bin/$tool" ] || return 1
    done
    "$PREFIX/bin/clang" --version | grep -q "^clang version $VERSION\$"
}
if done_already; then
    exit 0
fi

command -v cmake > /dev/null || { echo "build-host-llvm: cmake not found (sudo apt install cmake)" >&2; exit 1; }
# Ninja if the host has it; else CMake's own Makefiles (a machine without
# root, where ninja-build cannot be installed: TheJat-WSL, 2026-12-04).
# Make has no separate pool for LLVM's links, which take a few GB each:
# then at most 8 jobs, so that 15 GB is not run out of.
if command -v ninja > /dev/null; then
    GENERATOR=Ninja
else
    GENERATOR="Unix Makefiles"
    if [ "$JOBS" -gt 8 ]; then JOBS=8; fi
    echo "build-host-llvm: no ninja - CMake's Makefiles, $JOBS jobs"
fi
mkdir -p "$HOST"
if [ ! -d "$SOURCE" ]; then
    if [ ! -f "$TARBALL" ]; then
        echo "Downloading LLVM $VERSION's source..."
        curl -sSL -o "$TARBALL.part" \
            "https://github.com/llvm/llvm-project/releases/download/llvmorg-$VERSION/llvm-project-$VERSION.src.tar.xz"
        mv "$TARBALL.part" "$TARBALL"
    fi
    echo "$SHA256  $TARBALL" | sha256sum -c - > /dev/null \
        || { echo "build-host-llvm: $TARBALL is not the release (SHA-256 differs)" >&2; exit 1; }
    echo "Unpacking..."
    tar xJf "$TARBALL" -C "$HOST"
fi

# Release, no assertions, the targets of $NAME (above); clang and
# lld. The host's own clang and lld build it. LLVM_APPEND_VC_REV off:
# host-tools/ is inside TheTaaJ's checkout, and CMake would otherwise
# take TheTaaJ's git URL and commit for LLVM's and put them in every
# --version ("clang version 23.1.5 (git@github.com:...)").
echo "Building LLVM $VERSION for the host ($TARGETS) in $BUILD ($JOBS jobs; this takes a while)..."
cmake -G "$GENERATOR" -S "$SOURCE/llvm" -B "$BUILD" \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_INSTALL_PREFIX="$PREFIX" \
    -DCMAKE_C_COMPILER="$(command -v clang-18 || command -v clang)" \
    -DCMAKE_CXX_COMPILER="$(command -v clang++-18 || command -v clang++)" \
    -DLLVM_USE_LINKER=lld \
    -DLLVM_ENABLE_PROJECTS="clang;lld" \
    -DLLVM_TARGETS_TO_BUILD="$TARGETS" \
    -DLLVM_ENABLE_ASSERTIONS=OFF \
    -DLLVM_INCLUDE_TESTS=OFF -DLLVM_INCLUDE_EXAMPLES=OFF -DLLVM_INCLUDE_BENCHMARKS=OFF \
    -DCLANG_INCLUDE_TESTS=OFF \
    -DLLVM_ENABLE_ZSTD=OFF -DLLVM_ENABLE_ZLIB=OFF -DLLVM_ENABLE_LIBXML2=OFF -DLLVM_ENABLE_TERMINFO=OFF \
    -DLLVM_PARALLEL_LINK_JOBS="$LINK_JOBS" \
    -DLLVM_INSTALL_UTILS=ON \
    -DLLVM_APPEND_VC_REV=OFF \
    -DLLVM_BUILD_UTILS=ON \
    > "$HOST/cmake-$NAME.log"
cmake --build "$BUILD" -j "$JOBS" --target $TOOLS
# Installed: the tools (llc and llvm-mc are what the byte-for-byte
# checks compare TheTaaJ's with), clang's own headers (stddef.h, the intrinsics),
# and the two tblgens, which LLVM installs only on request.
cmake --build "$BUILD" -j "$JOBS" --target install-clang install-clang-resource-headers install-lld install-llc install-llvm-mc \
    install-llvm-ar install-llvm-ranlib install-llvm-objcopy install-llvm-strip \
    install-llvm-nm install-llvm-readelf install-llvm-objdump install-llvm-config
mkdir -p "$PREFIX/bin"
cp -f "$BUILD/bin/clang-tblgen" "$BUILD/bin/llvm-tblgen" "$PREFIX/bin/"
for alias in clang++ clang-cpp; do
    [ -e "$PREFIX/bin/$alias" ] || ln -sf clang "$PREFIX/bin/$alias"
done
# Which targets this directory has: done_already reads it, so a
# directory built with another list is built again, not taken.
echo "$TARGETS" > "$PREFIX/targets"
done_already || { echo "build-host-llvm: built, but $PREFIX/bin is not complete" >&2; exit 1; }
echo "LLVM $VERSION for the host: $PREFIX/bin"
