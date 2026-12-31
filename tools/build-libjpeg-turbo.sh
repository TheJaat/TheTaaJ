#!/bin/sh
# build-libjpeg-turbo.sh - libjpeg-turbo (ports/libjpeg-turbo, webkit-1:
# WebKit's JPEG decoder, and the encoder behind a canvas's image/jpeg)
# as a static library for TheTaaJ, and its boot test program.
#
#   usage: build-libjpeg-turbo.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release, with its test
#            images), OUT/build (CMake's tree, removed once installed),
#            and the results: OUT/include (jpeglib.h, jconfig.h,
#            jmorecfg.h, jerror.h), OUT/lib/libjpeg.a and
#            OUT/libjpeg-turbo-test (ports/libjpeg-turbo/libjpeg-turbo-test.c)
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# The release (ports/libjpeg-turbo/UPSTREAM) is downloaded once into
# host-tools/ and checked against its SHA-256 every time; it is built
# unchanged by its own CMake files with the host's CMake and Ninja and a
# toolchain file for TheTaaJ (tools/port-common.sh), at TheTaaJ's -O2
# (CMake's Release would add -O3). The switches:
#   ENABLE_SHARED=OFF          static only
#   WITH_SIMD=OFF              plain C first (docs/design/webkit.md): the
#                              x86-64 SIMD code needs NASM, the AArch64
#                              Neon code is a later step of its own
#   WITH_TURBOJPEG=OFF         WebKit uses the libjpeg API only; the
#                              TurboJPEG API and its file loaders are not
#                              built
#   WITH_ARITH_ENC=OFF         nothing here writes arithmetic-coded JPEG
#                              (decoding it stays on, as upstream's
#                              default, for images that use it)
#   WITH_TOOLS=OFF, WITH_TESTS=OFF, WITH_FUZZ=OFF
#                              no cjpeg, djpeg, jpegtran, test programs or
#                              fuzz targets; the boot test checks the
#                              library against upstream's known answers
set -eu
PORT_NAME=libjpeg-turbo
. "$(dirname "$0")/port-common.sh"
port_args "$@"

VERSION=3.2.2
SHA256=6d47c2b56790451c118a7a5d6a905c7a0f0ca51ba7adeaf5321f576d95ed385a
TARBALL=$PORT_ROOT/host-tools/libjpeg-turbo-$VERSION.tar.gz
port_fetch "$TARBALL" "https://github.com/libjpeg-turbo/libjpeg-turbo/releases/download/$VERSION/libjpeg-turbo-$VERSION.tar.gz" "$SHA256" "libjpeg-turbo $VERSION's source"
command -v cmake > /dev/null || port_fail "no cmake on the host (sudo apt install cmake)"
HOST_NINJA=$(command -v ninja) || port_fail "no ninja on the host (sudo apt install ninja-build)"
JOBS=${JOBS:-2}

SRC=$OUT/src
BUILD=$OUT/build
headers=$(find "$PORT_ROOT/libc/include" -name '*.h' | sort)
stamp=$( (echo "$VERSION $ARCH $CFLAGS $LDFLAGS $PORT_CC"; cat "$0" "$PORT_ROOT/tools/port-common.sh" $headers) | sha256sum | cut -d' ' -f1)
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ]; then
    echo "build-libjpeg-turbo: building libjpeg-turbo $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$BUILD" "$OUT/include" "$OUT/lib" "$OUT/obj" "$OUT/.taaj-stamp"
    : > "$OUT/warnings.log"
    mkdir -p "$SRC" "$BUILD"
    tar -xzf "$TARBALL" -C "$SRC" --strip-components=1
    port_cmake_toolchain "$OUT/toolchain.cmake"
    (cd "$BUILD" && port_cmake -G Ninja -DCMAKE_MAKE_PROGRAM="$HOST_NINJA" \
        -DCMAKE_TOOLCHAIN_FILE="$OUT/toolchain.cmake" -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_FLAGS_RELEASE=-DNDEBUG \
        -DCMAKE_INSTALL_PREFIX="$OUT" -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_INSTALL_INCLUDEDIR=include \
        -DENABLE_SHARED=OFF -DENABLE_STATIC=ON -DWITH_SIMD=OFF -DWITH_TURBOJPEG=OFF \
        -DWITH_ARITH_ENC=OFF -DWITH_ARITH_DEC=ON -DWITH_TOOLS=OFF -DWITH_TESTS=OFF -DWITH_FUZZ=OFF \
        "$SRC" > "$OUT/configure.log" 2>&1) \
        || { grep -A8 'CMake Error' "$OUT/configure.log" | head -30 >&2; port_fail "CMake's configuration failed ($OUT/configure.log)"; }
    # Ninja would run CMake again by itself (outside port_cmake) only if
    # a CMakeLists.txt changed, and the tree is taken out fresh each time.
    nice "$HOST_NINJA" -C "$BUILD" -j"$JOBS" > "$OUT/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$OUT/build.log" | head -20 >&2; port_fail "the library did not build ($OUT/build.log)"; }
    grep -E 'warning:' "$OUT/build.log" >> "$OUT/warnings.log" || true
    port_cmake --install "$BUILD" > "$OUT/install.log" 2>&1 \
        || { tail -20 "$OUT/install.log" >&2; port_fail "the library did not install"; }
    # What is kept: the static library and the headers. Not the docs,
    # the CMake package or pkg-config files (no program here uses them).
    rm -rf "$BUILD" "$OUT/share" "$OUT/lib/cmake" "$OUT/lib/pkgconfig" "$OUT/bin"
    [ -f "$OUT/lib/libjpeg.a" ] || port_fail "no libjpeg.a was installed"
    [ ! -e "$OUT/lib/libturbojpeg.a" ] || port_fail "the TurboJPEG library was built, against WITH_TURBOJPEG=OFF"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

# The test: upstream's example.c (the libjpeg API's sample, which its
# own tests check with known MD5 sums) built with its main renamed,
# then the test itself with every warning an error.
OBJ=$OUT/obj
mkdir -p "$OBJ"
port_compile "$SRC/src/example.c" "$OBJ/example.o" -I "$OUT/include" -Dmain=jpeg_example_main -w
TEST=$PORT_ROOT/ports/libjpeg-turbo/libjpeg-turbo-test.c
if [ ! -f "$OBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$PORT_ROOT/tools/port-md5.h" "$OUT/.taaj-stamp" -newer "$OBJ/test.o")" ]; then
    echo "  CC      libjpeg-turbo-test.c ($ARCH)"
    clang $TEST_CFLAGS $MAP -I "$OUT/include" -I "$PORT_ROOT/tools" -c "$TEST" -o "$OBJ/test.o" \
        || port_fail "libjpeg-turbo-test.c did not compile"
fi
port_link "$OUT/libjpeg-turbo-test" "$OBJ/test.o" "$OBJ/example.o" "$OUT/lib/libjpeg.a"
echo "build-libjpeg-turbo: $OUT/lib/libjpeg.a ($(wc -c < "$OUT/lib/libjpeg.a") bytes), $OUT/libjpeg-turbo-test ($(wc -c < "$OUT/libjpeg-turbo-test") bytes)"
