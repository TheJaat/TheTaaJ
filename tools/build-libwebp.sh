#!/bin/sh
# build-libwebp.sh - libwebp (ports/libwebp, webkit-1: WebKit's WebP
# image decoder, still and animated, and Skia's WebP encoder behind a
# canvas's image/webp) as static libraries for TheTaaJ, and its boot
# test program.
#
#   usage: build-libwebp.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release, with its test
#            image), OUT/build (CMake's tree, removed once installed),
#            and the results: OUT/include/webp (decode.h, encode.h,
#            types.h, demux.h, mux.h, mux_types.h, sharpyuv/),
#            OUT/lib/libwebp.a (with libsharpyuv's objects in it too),
#            libwebpdemux.a, libwebpmux.a and libsharpyuv.a, and
#            OUT/libwebp-test
#            (ports/libwebp/libwebp-test.c)
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# The release (ports/libwebp/UPSTREAM) is downloaded once into
# host-tools/ and checked against its SHA-256 every time; it is built
# unchanged by its own CMake files with the host's CMake and Ninja and a
# toolchain file for TheTaaJ (tools/port-common.sh), at TheTaaJ's -O2
# (CMake's Release would add -O3). The switches:
#   BUILD_SHARED_LIBS=OFF      static only
#   WEBP_ENABLE_SIMD=ON        upstream's default: its SIMD code is C
#                              with intrinsics, no assembler. On x86-64
#                              SSE2 always, SSE4.1 and AVX2 where the
#                              CPU has them (cpuid, and xgetbv for the
#                              AVX state the kernel turned on); Neon
#                              always on AArch64
#   WEBP_USE_THREAD=ON         upstream's default: a lossy image's
#                              filtering on a second thread when asked
#                              (WebKit and Skia do not ask; the test does)
#   WEBP_BUILD_LIBWEBPMUX=ON   Skia's encoder (USE_SKIA_ENCODERS, on in
#                              WPE) links WebP::mux: WebPMux puts in the
#                              ICC profile (WebPAnimEncoder is linked by
#                              Skia, not called by WebKit)
#   WEBP_BUILD_ANIM_UTILS, _CWEBP, _DWEBP, _GIF2WEBP, _IMG2WEBP, _VWEBP,
#   _WEBPINFO, _WEBPMUX, _EXTRAS=OFF
#                              no tools or extras (they would look for
#                              the host's image libraries)
# libwebp.a holds the decoder and the encoder (one library upstream);
# a program that calls only one links only that (--gc-sections).
set -eu
PORT_NAME=libwebp
. "$(dirname "$0")/port-common.sh"
port_args "$@"

VERSION=1.6.0
SHA256=e4ab7009bf0629fd11982d4c2aa83964cf244cffba7347ecd39019a9e38c4564
TARBALL=$PORT_ROOT/host-tools/libwebp-$VERSION.tar.gz
port_fetch "$TARBALL" "https://storage.googleapis.com/downloads.webmproject.org/releases/webp/libwebp-$VERSION.tar.gz" "$SHA256" "libwebp $VERSION's source"
command -v cmake > /dev/null || port_fail "no cmake on the host (sudo apt install cmake)"
HOST_NINJA=$(command -v ninja) || port_fail "no ninja on the host (sudo apt install ninja-build)"
JOBS=${JOBS:-2}

SRC=$OUT/src
BUILD=$OUT/build
headers=$(find "$PORT_ROOT/libc/include" -name '*.h' | sort)
stamp=$( (echo "$VERSION $ARCH $CFLAGS $LDFLAGS $PORT_CC"; cat "$0" "$PORT_ROOT/tools/port-common.sh" $headers) | sha256sum | cut -d' ' -f1)
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ]; then
    echo "build-libwebp: building libwebp $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$BUILD" "$OUT/include" "$OUT/lib" "$OUT/obj" "$OUT/.taaj-stamp"
    : > "$OUT/warnings.log"
    mkdir -p "$SRC" "$BUILD"
    tar -xzf "$TARBALL" -C "$SRC" --strip-components=1
    port_cmake_toolchain "$OUT/toolchain.cmake"
    (cd "$BUILD" && port_cmake -G Ninja -DCMAKE_MAKE_PROGRAM="$HOST_NINJA" \
        -DCMAKE_TOOLCHAIN_FILE="$OUT/toolchain.cmake" -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_FLAGS_RELEASE=-DNDEBUG \
        -DCMAKE_INSTALL_PREFIX="$OUT" -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_INSTALL_INCLUDEDIR=include \
        -DBUILD_SHARED_LIBS=OFF -DWEBP_ENABLE_SIMD=ON -DWEBP_USE_THREAD=ON \
        -DWEBP_BUILD_LIBWEBPMUX=ON -DWEBP_BUILD_ANIM_UTILS=OFF -DWEBP_BUILD_CWEBP=OFF -DWEBP_BUILD_DWEBP=OFF \
        -DWEBP_BUILD_GIF2WEBP=OFF -DWEBP_BUILD_IMG2WEBP=OFF -DWEBP_BUILD_VWEBP=OFF -DWEBP_BUILD_WEBPINFO=OFF \
        -DWEBP_BUILD_WEBPMUX=OFF -DWEBP_BUILD_EXTRAS=OFF -DWEBP_BUILD_WEBP_JS=OFF -DWEBP_BUILD_FUZZTEST=OFF \
        "$SRC" > "$OUT/configure.log" 2>&1) \
        || { grep -A8 'CMake Error' "$OUT/configure.log" | head -30 >&2; port_fail "CMake's configuration failed ($OUT/configure.log)"; }
    # What CMake found must be what is described above (its config.h,
    # where WEBP_HAVE_NEON is defined empty, the others as 1):
    # threads (else WEBP_USE_THREAD is quietly turned off) and the SIMD
    # of the ARCH.
    case $ARCH in
        x86_64) want="WEBP_USE_THREAD WEBP_HAVE_SSE2 WEBP_HAVE_SSE41 WEBP_HAVE_AVX2" ;;
        aarch64) want="WEBP_USE_THREAD WEBP_HAVE_NEON" ;;
    esac
    for flag in $want; do
        grep -q "^#define $flag\( 1\)\?\$" "$BUILD/src/webp/config.h" || port_fail "CMake found no $flag ($OUT/configure.log)"
    done
    # Ninja would run CMake again by itself (outside port_cmake) only if
    # a CMakeLists.txt changed, and the tree is taken out fresh each time.
    nice "$HOST_NINJA" -C "$BUILD" -j"$JOBS" > "$OUT/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$OUT/build.log" | head -20 >&2; port_fail "the library did not build ($OUT/build.log)"; }
    grep -E 'warning:' "$OUT/build.log" >> "$OUT/warnings.log" || true
    port_cmake --install "$BUILD" > "$OUT/install.log" 2>&1 \
        || { tail -20 "$OUT/install.log" >&2; port_fail "the library did not install"; }
    # What is kept: the static libraries and the headers. Not the CMake
    # package, pkg-config files or man pages (no program here uses them).
    # Nor libwebpdecoder.a (libwebp.a's decoder alone: nothing links it).
    rm -rf "$BUILD" "$OUT/share" "$OUT/lib/cmake" "$OUT/lib/pkgconfig" "$OUT/bin" "$OUT/lib/libwebpdecoder.a"
    for lib in libwebp libwebpdemux libwebpmux libsharpyuv; do
        [ -f "$OUT/lib/$lib.a" ] || port_fail "no $lib.a was installed"
    done
    # libwebp.a's encoder calls libsharpyuv's SharpYuvConvert. Upstream
    # says so only in libwebp.pc (Requires.private), and WebKit's
    # FindWebP links webp, webpdemux and webpmux by name, without
    # pkg-config: so libsharpyuv's objects go into libwebp.a as well.
    rm -rf "$OUT/sharpyuv-objects"
    mkdir "$OUT/sharpyuv-objects"
    (cd "$OUT/sharpyuv-objects" && llvm-ar x "$OUT/lib/libsharpyuv.a") || port_fail "cannot take libsharpyuv.a apart"
    for object in "$OUT/sharpyuv-objects"/*.o; do
        if llvm-ar t "$OUT/lib/libwebp.a" | grep -qx "$(basename "$object")"; then
            port_fail "libwebp.a already has a $(basename "$object")"
        fi
    done
    llvm-ar rs "$OUT/lib/libwebp.a" "$OUT/sharpyuv-objects"/*.o || port_fail "cannot add libsharpyuv's objects to libwebp.a"
    rm -rf "$OUT/sharpyuv-objects"
    [ -f "$OUT/include/webp/mux.h" ] || port_fail "no webp/mux.h was installed"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

# The test, with every warning an error.
OBJ=$OUT/obj
mkdir -p "$OBJ"
TEST=$PORT_ROOT/ports/libwebp/libwebp-test.c
if [ ! -f "$OBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$PORT_ROOT/tools/port-md5.h" "$OUT/.taaj-stamp" -newer "$OBJ/test.o")" ]; then
    echo "  CC      libwebp-test.c ($ARCH)"
    clang $TEST_CFLAGS $MAP -I "$OUT/include" -I "$PORT_ROOT/tools" -c "$TEST" -o "$OBJ/test.o" \
        || port_fail "libwebp-test.c did not compile"
fi
# Without libsharpyuv.a, as WebKit links: libwebp.a holds it.
port_link "$OUT/libwebp-test" "$OBJ/test.o" "$OUT/lib/libwebpmux.a" "$OUT/lib/libwebpdemux.a" "$OUT/lib/libwebp.a"
echo "build-libwebp: $OUT/lib/libwebp.a ($(wc -c < "$OUT/lib/libwebp.a") bytes), libwebpdemux.a ($(wc -c < "$OUT/lib/libwebpdemux.a")), libwebpmux.a ($(wc -c < "$OUT/lib/libwebpmux.a")), libsharpyuv.a ($(wc -c < "$OUT/lib/libsharpyuv.a")), $OUT/libwebp-test ($(wc -c < "$OUT/libwebp-test") bytes)"
