#!/bin/sh
# build-host-lldb-tblgen.sh - lldb-tblgen for the host (K262): it writes
# LLDB's options and properties tables, for TheTaaJ's LLDB
# (tools/build-llvm.py), as llvm-tblgen and clang-tblgen write LLVM's and
# Clang's. From the same LLVM 23.1.5 source as build-host-llvm.sh, in a
# build directory of its own: lldb among that build's projects means a new
# configuration there, after which its whole build was stale (tried: it
# began compiling all of LLVM again, hours) - on every machine that has it.
# Here only what lldb-tblgen is made of is built: LLVM's Support, Demangle
# and TableGen libraries and its own four files (about 190 compiles).
#
#   usage: tools/build-host-lldb-tblgen.sh [JOBS]
#
# Needs build-host-llvm.sh's source (host-tools/llvm-project-23.1.5.src).
# Does nothing if host-tools/llvm-23.1.5/bin/lldb-tblgen is there.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VERSION=23.1.5
HOST=$ROOT/host-tools
SOURCE=$HOST/llvm-project-$VERSION.src
BUILD=$HOST/build-lldb-tblgen-$VERSION
PREFIX=$HOST/llvm-$VERSION
JOBS=${1:-3}

if [ -x "$PREFIX/bin/lldb-tblgen" ]; then
    exit 0
fi
[ -f "$SOURCE/lldb/utils/TableGen/LLDBTableGen.cpp" ] || {
    echo "build-host-lldb-tblgen: no LLVM $VERSION source in $SOURCE (make host-llvm first)" >&2
    exit 1
}
command -v cmake > /dev/null || { echo "build-host-lldb-tblgen: cmake not found (sudo apt install cmake)" >&2; exit 1; }
echo "Building lldb-tblgen $VERSION for the host in $BUILD ($JOBS jobs)..."
# LLDB's configuration needs Clang's beside it; nothing of either is
# built but the one target. Everything optional of LLDB's is off.
cmake -G "Unix Makefiles" -S "$SOURCE/llvm" -B "$BUILD" \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_C_COMPILER="$(command -v clang-18 || command -v clang)" \
    -DCMAKE_CXX_COMPILER="$(command -v clang++-18 || command -v clang++)" \
    -DLLVM_USE_LINKER=lld \
    -DLLVM_ENABLE_PROJECTS="clang;lldb" \
    -DLLVM_TARGETS_TO_BUILD="X86" \
    -DLLVM_ENABLE_ASSERTIONS=OFF \
    -DLLVM_INCLUDE_TESTS=OFF -DLLVM_INCLUDE_EXAMPLES=OFF -DLLVM_INCLUDE_BENCHMARKS=OFF \
    -DCLANG_INCLUDE_TESTS=OFF -DLLDB_INCLUDE_TESTS=OFF \
    -DLLDB_ENABLE_PYTHON=OFF -DLLDB_ENABLE_LUA=OFF -DLLDB_ENABLE_LIBEDIT=OFF -DLLDB_ENABLE_CURSES=OFF \
    -DLLDB_ENABLE_LZMA=OFF -DLLDB_ENABLE_LIBXML2=OFF \
    -DLLVM_ENABLE_ZSTD=OFF -DLLVM_ENABLE_ZLIB=OFF -DLLVM_ENABLE_LIBXML2=OFF -DLLVM_ENABLE_TERMINFO=OFF \
    > "$HOST/cmake-lldb-tblgen-$VERSION.log"
cmake --build "$BUILD" -j "$JOBS" --target lldb-tblgen
mkdir -p "$PREFIX/bin"
cp -f "$BUILD/bin/lldb-tblgen" "$PREFIX/bin/"
echo "lldb-tblgen $VERSION for the host: $PREFIX/bin/lldb-tblgen"
