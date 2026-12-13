#!/bin/sh
# build-cmake.sh - CMake 4.2.3 (ports/cmake, K263) for TheTaaJ: cmake,
# ctest and cpack, built from CMake's own CMakeLists (cmake-2).
#
#   usage: build-cmake.sh ARCH OUT CFLAGS CXXFLAGS LDFLAGS LIBCXX_A LIBC_A
#
#   ARCH      x86_64 or aarch64
#   OUT       where this CPU's programs are built (OUT/cmake, OUT/ctest,
#             OUT/cpack; OUT/build is CMake's build tree); the source and
#             the host's half are kept beside it, in OUT/..
#   CFLAGS    the Makefile's TAAJ_CFLAGS or TAAJ_A64_CFLAGS
#   CXXFLAGS  its TAAJ_CXXFLAGS or TAAJ_A64_CXXFLAGS
#   LDFLAGS   its TAAJ_CXX_LDFLAGS or TAAJ_A64_CXX_LDFLAGS (for ld.lld)
#   LIBCXX_A  the C++ port's libc++.a for ARCH, LIBC_A the C library
#
# CMake builds itself the way it always does - a first, small cmake made
# by its bootstrap script builds the whole of CMake with CMake's own
# CMakeLists - only here the first cmake runs on the host, and the whole
# CMake is for TheTaaJ (cross-compiled):
#
#   1. The release, downloaded once into host-tools/ (git ignores it) and
#      checked against its SHA-256, is unpacked into OUT/.. and changed by
#      ports/cmake/cmake-taaj.patch.
#   2. CMake's bootstrap script, cut before it compiles anything, runs on
#      the host with the host's clang: it writes a build.ninja of the
#      bootstrap's cmake, which a host ninja (built from ports/ninja)
#      builds. That cmake is the host's, and only builds what follows.
#   3. It configures CMake's CMakeLists for TheTaaJ - OUT/toolchain.cmake:
#      CMAKE_SYSTEM_NAME TheTaaJ (so the patch's Platform/TheTaaJ.cmake),
#      TheTaaJ's compilers and flags, ld.lld with libc++ and the C
#      library, the host's llvm-ar - with what CMake bundles: libuv with
#      its threads, curl (without TLS: CMAKE_USE_OPENSSL off), libarchive,
#      zlib, zstd, liblzma, bzip2, expat, nghttp2, jsoncpp, librhash and
#      cppdap, and nothing of the host's (each CMAKE_USE_SYSTEM_* off,
#      CMake's default); no tests, no Qt or curses dialog. Ninja builds
#      cmake, ctest and cpack, which are copied to OUT.
#
# A new patch, or a change to this script, unpacks the release again; a
# newer C library, or other flags, configures CMake again.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
absolute() { # the Makefile's relative -isystem and -T paths, from ROOT
    after=
    for word in $1; do
        case $after$word in
            option/*) printf '%s ' "$word" ;;
            option*) printf '%s ' "$ROOT/$word" ;;
            *) printf '%s ' "$word" ;;
        esac
        case $word in -T | -I | -isystem) after=option ;; *) after= ;; esac
    done
}
plain() { # flags without -std= and -Werror: CMake chooses each target's standard
    for word in $1; do
        case $word in -std=* | -Werror) ;; *) printf '%s ' "$word" ;; esac
    done
}
ARCH=$1
OUT=$2
CFLAGS=$(absolute "$3")
CXXFLAGS=$(absolute "$4")
LDFLAGS=$(absolute "$5")
LIBCXX_A=$(cd "$(dirname "$6")" && pwd)/$(basename "$6")
LIBC_A=$(cd "$(dirname "$7")" && pwd)/$(basename "$7")
PORT=$ROOT/ports/cmake
VERSION=4.2.3
SHA256=7efaccde8c5a6b2968bad6ce0fe60e19b6e10701a12fce948c2bf79bac8a11e9
TARBALL=$ROOT/host-tools/cmake-$VERSION.tar.gz

case $ARCH in
    x86_64 | aarch64) ;;
    *) echo "build-cmake: no such machine: $ARCH (x86_64 or aarch64)" >&2; exit 2 ;;
esac
LLVM_AR=$(command -v llvm-ar) || { echo "build-cmake: no llvm-ar on the host (sudo apt install llvm)" >&2; exit 1; }
LLVM_RANLIB=$(command -v llvm-ranlib) || { echo "build-cmake: no llvm-ranlib on the host (sudo apt install llvm)" >&2; exit 1; }

mkdir -p "$ROOT/host-tools" "$OUT"
OUT=$(cd "$OUT" && pwd)
TOP=$(dirname "$OUT")
SRC=$TOP/cmake-$VERSION
# Steps 1 and 2 are both CPUs' (the tarball, the tree, the host's ninja
# and configuration), and make -j runs this for both at once: one at a
# time, the second finding them made. Without this the first mv took the
# download from under the second, and the next time the two would have
# unpacked into one tree (cmake64 and cmake-aarch64, night-b7).
exec 9> "$TARBALL.lock"
flock 9
if [ ! -f "$TARBALL" ]; then
    echo "build-cmake: downloading cmake-$VERSION.tar.gz (12 MB)..."
    curl -sSfL -o "$TARBALL.part" "https://github.com/Kitware/CMake/releases/download/v$VERSION/cmake-$VERSION.tar.gz" \
        || { echo "build-cmake: the download failed" >&2; exit 1; }
    mv "$TARBALL.part" "$TARBALL"
fi
echo "$SHA256  $TARBALL" | sha256sum -c --quiet - \
    || { echo "build-cmake: $TARBALL is not CMake $VERSION's source (its SHA-256 differs); remove it to download again" >&2; exit 1; }

# 1. The source, changed for TheTaaJ.
stamp=$(cat "$PORT/cmake-taaj.patch" "$0" | sha256sum | cut -d' ' -f1)
if [ ! -f "$SRC/.taaj-stamp" ] || [ "$(cat "$SRC/.taaj-stamp")" != "$stamp" ]; then
    echo "build-cmake: making the tree in $SRC..."
    rm -rf "$SRC" "$TOP/host"
    mkdir -p "$SRC"
    tar -xzf "$TARBALL" -C "$SRC" --strip-components=1
    patch -p1 -s -d "$SRC" < "$PORT/cmake-taaj.patch"
    echo "$stamp" > "$SRC/.taaj-stamp"
fi

# 2. The bootstrap's cmake, for the host, built with a host ninja.
HOST_NINJA=$TOP/host-ninja
if [ ! -x "$HOST_NINJA/ninja" ]; then
    echo "  NINJA   ninja for the host (ports/ninja)"
    mkdir -p "$HOST_NINJA"
    for source in "$ROOT"/ports/ninja/*.cc; do
        clang++ -std=c++17 -O1 -DUSE_PPOLL -DNINJA_PYTHON=\"python3\" -w -c "$source" \
            -o "$HOST_NINJA/$(basename "$source" .cc).o" || exit 1
    done
    clang++ "$HOST_NINJA"/*.o -o "$HOST_NINJA/ninja"
    rm -f "$HOST_NINJA"/*.o
fi
HOST=$TOP/host
if [ ! -f "$HOST/Bootstrap.cmk/build.ninja" ]; then
    echo "  CMAKE   the bootstrap's configuration, on the host"
    line=$(grep -n '^# Run make to build bootstrap cmake' "$SRC/bootstrap" | cut -d: -f1)
    [ -n "$line" ] || { echo "build-cmake: the bootstrap script has changed: no build step found" >&2; exit 1; }
    head -n $((line - 1)) "$SRC/bootstrap" > "$SRC/bootstrap-configure"
    echo 'exit 0' >> "$SRC/bootstrap-configure"
    chmod +x "$SRC/bootstrap-configure"
    rm -rf "$HOST"
    mkdir -p "$HOST"
    # MAKE said: the bootstrap takes the caller's over the ninja it finds on
    # PATH, and make test64 has MAKE=/usr/bin/make in its environment ("Cannot
    # find appropriate Ninja processor": cmake-aarch64, night-b7).
    (cd "$HOST" && PATH="$HOST_NINJA:$PATH" MAKE="$HOST_NINJA/ninja" CC=clang CXX=clang++ "$SRC/bootstrap-configure" --generator=Ninja > configure.log 2>&1) \
        || { tail -20 "$HOST/configure.log" >&2; echo "build-cmake: the bootstrap's configuration failed ($HOST/configure.log)" >&2; exit 1; }
fi
HOST_CMAKE=$HOST/Bootstrap.cmk/cmake
if [ ! -x "$HOST_CMAKE" ]; then
    echo "  CMAKE   the bootstrap's cmake, for the host"
    "$HOST_NINJA/ninja" -C "$HOST/Bootstrap.cmk" -j"${JOBS:-4}" cmake > "$HOST/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$HOST/build.log" | head -20 >&2; echo "build-cmake: the host's cmake did not build ($HOST/build.log)" >&2; exit 1; }
fi
# What both CPUs' builds share is made: the lock let go.
exec 9>&-

# 3. CMake for TheTaaJ, built by that cmake with CMake's own CMakeLists.
{
    echo "# TheTaaJ ($ARCH), for CMake's own build: tools/build-cmake.sh writes this."
    echo "set(CMAKE_SYSTEM_NAME TheTaaJ)"
    echo "set(CMAKE_SYSTEM_PROCESSOR $ARCH)"
    echo "set(CMAKE_C_COMPILER clang)"
    echo "set(CMAKE_CXX_COMPILER clang++)"
    echo "set(CMAKE_C_FLAGS_INIT \"$(plain "$CFLAGS")-D__TAAJ__ -w\")"
    echo "set(CMAKE_CXX_FLAGS_INIT \"$(plain "$CXXFLAGS")-w\")"
    echo "set(CMAKE_AR $LLVM_AR)"
    echo "set(CMAKE_RANLIB $LLVM_RANLIB)"
    echo "set(CMAKE_C_LINK_EXECUTABLE \"ld.lld ${LDFLAGS}<LINK_FLAGS> <OBJECTS> -o <TARGET> <LINK_LIBRARIES> $LIBCXX_A $LIBC_A\")"
    echo "set(CMAKE_CXX_LINK_EXECUTABLE \"\${CMAKE_C_LINK_EXECUTABLE}\")"
    echo "# Nothing of the host's: no library, header or package is looked for"
    echo "# but in a root that does not exist. Programs (the host's tools) are."
    echo "set(CMAKE_FIND_ROOT_PATH $OUT/no-root)"
    echo "set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)"
    echo "set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)"
    echo "set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)"
    echo "set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE ONLY)"
} > "$OUT/toolchain.cmake.new"
BUILD=$OUT/build
# What CMake's checks find depends on the C library's headers: a newer
# libc.a, or another toolchain, configures afresh.
if ! cmp -s "$OUT/toolchain.cmake.new" "$OUT/toolchain.cmake" || [ ! -f "$BUILD/build.ninja" ] || [ "$LIBC_A" -nt "$BUILD/build.ninja" ]; then
    mv "$OUT/toolchain.cmake.new" "$OUT/toolchain.cmake"
    echo "  CMAKE   configuring CMake $VERSION for TheTaaJ ($ARCH)"
    rm -rf "$BUILD"
    mkdir -p "$BUILD"
    (cd "$BUILD" && "$HOST_CMAKE" -G Ninja -DCMAKE_MAKE_PROGRAM="$HOST_NINJA/ninja" \
        -DCMAKE_TOOLCHAIN_FILE="$OUT/toolchain.cmake" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/ \
        -DCMAKE_USE_OPENSSL=OFF -DBUILD_TESTING=OFF -DBUILD_CursesDialog=OFF -DBUILD_QtDialog=OFF \
        "$SRC" > configure.log 2>&1) \
        || { grep -A8 'CMake Error' "$BUILD/configure.log" | head -30 >&2; echo "build-cmake: CMake's configuration failed ($BUILD/configure.log)" >&2; exit 1; }
else
    rm -f "$OUT/toolchain.cmake.new"
fi
echo "  CMAKE   cmake, ctest and cpack $VERSION ($ARCH)"
"$HOST_NINJA/ninja" -C "$BUILD" -j"${JOBS:-4}" cmake ctest cpack > "$OUT/build.log" 2>&1 \
    || { grep -E 'error|FAILED' "$OUT/build.log" | head -30 >&2; echo "build-cmake: CMake did not build (all of it: $OUT/build.log)" >&2; exit 1; }
for program in cmake ctest cpack; do
    cmp -s "$BUILD/bin/$program" "$OUT/$program" || cp "$BUILD/bin/$program" "$OUT/$program"
done
echo "  CMAKE   $OUT/cmake, ctest, cpack ($(wc -c < "$OUT/cmake") bytes, and about as much each)"
