#!/bin/sh
# build-brotli.sh - Brotli (ports/brotli, webkit-1: the "br" content
# encoding, through libsoup, and WOFF2 fonts) as static libraries for
# TheTaaJ, and its boot test program.
#
#   usage: build-brotli.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release), OUT/testdata
#            (upstream's test files), OUT/build (CMake's tree, removed
#            once installed), and the results: OUT/include/brotli
#            (decode.h, encode.h, port.h, shared_dictionary.h, types.h),
#            OUT/lib/libbrotlicommon.a, libbrotlidec.a and libbrotlienc.a,
#            and OUT/brotli-test (ports/brotli/brotli-test.c)
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# The release and upstream's test files (ports/brotli/UPSTREAM) are
# downloaded once into host-tools/ and checked against their SHA-256
# every time; the release is built unchanged by its own CMake files with
# the host's CMake and Ninja and a toolchain file for TheTaaJ
# (tools/port-common.sh), at TheTaaJ's -O2. The switches:
#   BUILD_SHARED_LIBS=OFF      static only
#   BROTLI_BUILD_TOOLS=OFF     no brotli command
#   BROTLI_DISABLE_TESTS=ON    upstream's tests run that command; the boot
#                              test does what they do through the library
# The encoder is built too: the test compresses with it, and WebKit's
# WOFF2 code and libsoup link only the decoder (--gc-sections drops the
# rest).
set -eu
PORT_NAME=brotli
. "$(dirname "$0")/port-common.sh"
port_args "$@"

VERSION=1.2.1
SHA256=98d35d11a78dc453aebb7d10c3748f3f73ff78c8267c0dc697b8631f67bf7e8f
TARBALL=$PORT_ROOT/host-tools/brotli-$VERSION.tar.gz
port_fetch "$TARBALL" "https://github.com/google/brotli/archive/refs/tags/v$VERSION.tar.gz" "$SHA256" "Brotli $VERSION's source"
TESTDATA_SHA256=00a4375c03b7cf6bdb71ecb9ad6bec847f23affd52f27e75270efaf720219589
TESTDATA=$PORT_ROOT/host-tools/testdata-brotli-$VERSION.txz
port_fetch "$TESTDATA" "https://github.com/google/brotli/releases/download/v$VERSION/testdata.txz" "$TESTDATA_SHA256" "Brotli $VERSION's test files"
command -v xz > /dev/null || port_fail "no xz on the host (sudo apt install xz-utils)"
command -v cmake > /dev/null || port_fail "no cmake on the host (sudo apt install cmake)"
HOST_NINJA=$(command -v ninja) || port_fail "no ninja on the host (sudo apt install ninja-build)"
JOBS=${JOBS:-2}

SRC=$OUT/src
BUILD=$OUT/build
headers=$(find "$PORT_ROOT/libc/include" -name '*.h' | sort)
stamp=$( (echo "$VERSION $ARCH $CFLAGS $LDFLAGS $PORT_CC $TESTDATA_SHA256"; cat "$0" "$PORT_ROOT/tools/port-common.sh" $headers) | sha256sum | cut -d' ' -f1)
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ]; then
    echo "build-brotli: building Brotli $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$BUILD" "$OUT/testdata" "$OUT/include" "$OUT/lib" "$OUT/obj" "$OUT/.taaj-stamp"
    : > "$OUT/warnings.log"
    mkdir -p "$SRC" "$BUILD" "$OUT/testdata"
    tar -xzf "$TARBALL" -C "$SRC" --strip-components=1
    # Only the test files, nothing outside tests/testdata, and not the
    # two the test does not read (bb.binast is 12 MB).
    tar -xJf "$TESTDATA" -C "$OUT/testdata" --strip-components=2 \
        --exclude=tests/testdata/bb.binast --exclude=tests/testdata/random_chunks tests/testdata
    port_cmake_toolchain "$OUT/toolchain.cmake"
    (cd "$BUILD" && port_cmake -G Ninja -DCMAKE_MAKE_PROGRAM="$HOST_NINJA" \
        -DCMAKE_TOOLCHAIN_FILE="$OUT/toolchain.cmake" -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_FLAGS_RELEASE=-DNDEBUG \
        -DCMAKE_INSTALL_PREFIX="$OUT" -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_INSTALL_INCLUDEDIR=include \
        -DBUILD_SHARED_LIBS=OFF -DBROTLI_BUILD_TOOLS=OFF -DBROTLI_DISABLE_TESTS=ON \
        "$SRC" > "$OUT/configure.log" 2>&1) \
        || { grep -A8 'CMake Error' "$OUT/configure.log" | head -30 >&2; port_fail "CMake's configuration failed ($OUT/configure.log)"; }
    # Ninja would run CMake again by itself (outside port_cmake) only if
    # a CMakeLists.txt changed, and the tree is taken out fresh each time.
    nice "$HOST_NINJA" -C "$BUILD" -j"$JOBS" > "$OUT/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$OUT/build.log" | head -20 >&2; port_fail "the library did not build ($OUT/build.log)"; }
    grep -E 'warning:' "$OUT/build.log" >> "$OUT/warnings.log" || true
    port_cmake --install "$BUILD" > "$OUT/install.log" 2>&1 \
        || { tail -20 "$OUT/install.log" >&2; port_fail "the library did not install"; }
    # What is kept: the static libraries and the headers, not the
    # pkg-config files: the ports that use Brotli (FreeType, libsoup)
    # are given build/brotli/ARCH's include and lib directories.
    rm -rf "$BUILD" "$OUT/share" "$OUT/lib/pkgconfig" "$OUT/bin"
    for lib in libbrotlicommon libbrotlidec libbrotlienc; do
        [ -f "$OUT/lib/$lib.a" ] || port_fail "no $lib.a was installed"
    done
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

# The test, with every warning an error.
OBJ=$OUT/obj
mkdir -p "$OBJ"
TEST=$PORT_ROOT/ports/brotli/brotli-test.c
if [ ! -f "$OBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$OBJ/test.o")" ]; then
    echo "  CC      brotli-test.c ($ARCH)"
    clang $TEST_CFLAGS $MAP -I "$OUT/include" -I "$PORT_ROOT/tools" -c "$TEST" -o "$OBJ/test.o" \
        || port_fail "brotli-test.c did not compile"
fi
port_link "$OUT/brotli-test" "$OBJ/test.o" "$OUT/lib/libbrotlienc.a" "$OUT/lib/libbrotlidec.a" "$OUT/lib/libbrotlicommon.a"
echo "build-brotli: $OUT/lib/libbrotlidec.a ($(wc -c < "$OUT/lib/libbrotlidec.a") bytes), libbrotlicommon.a ($(wc -c < "$OUT/lib/libbrotlicommon.a")), libbrotlienc.a ($(wc -c < "$OUT/lib/libbrotlienc.a")), $OUT/brotli-test ($(wc -c < "$OUT/brotli-test") bytes)"
