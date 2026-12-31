#!/bin/sh
# build-freetype.sh - FreeType (ports/freetype, webkit-1: the glyphs of
# every font Skia draws for WebKit, WOFF and WOFF2 web fonts among them)
# as a static library for TheTaaJ, and its boot test program.
#
#   usage: build-freetype.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release), OUT/build (CMake's
#            tree, removed once installed), and the results:
#            OUT/include/freetype2 (ft2build.h and freetype/),
#            OUT/lib/libfreetype.a and OUT/freetype-test
#            (ports/freetype/freetype-test.c), with its disk's files:
#            OUT/DejaVuSans.ttf (fonts/sans') and OUT/testdata (two web
#            fonts and a Type 1 font from WebKit's release)
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library. zlib is ports/zlib's (its libz.a beside LIBC_A);
#            libpng and Brotli are the ports built beside this one
#            (build/libpng/ARCH, build/brotli/ARCH)
#
# The release (ports/freetype/UPSTREAM) is downloaded once into
# host-tools/ and checked against its SHA-256 every time; it is built by
# its own CMake files with the host's CMake and Ninja and a toolchain file
# for TheTaaJ (tools/port-common.sh), at TheTaaJ's -O2. The switches:
#   BUILD_SHARED_LIBS=OFF                static only
#   FT_REQUIRE_ZLIB, FT_REQUIRE_PNG,     WOFF (zlib), colour bitmap glyphs
#   FT_REQUIRE_BROTLI                    (PNG) and WOFF2 (Brotli): each
#                                        required, so none can go missing
#                                        quietly - WebKit uses FreeType's
#                                        own WOFF2 support only if
#                                        FT_CONFIG_OPTION_USE_BROTLI is set
#                                        (its WOFF2Checks.cmake)
#   FT_DISABLE_BZIP2                     no bzip2 (only for PCF fonts)
#   FT_DISABLE_HARFBUZZ                  HarfBuzz is built on FreeType, not
#                                        under it; WebKit shapes with it
#                                        itself
#   FT_DISABLE_HVF                       Apple only
# and choices of TheTaaJ's, each a parser a hostile web font could
# otherwise reach: ports/freetype/ftmodule.h registers only the TrueType
# and OpenType drivers and what they use, and ftoption.h has
# FT_CONFIG_OPTION_MAC_FONTS (Mac resource-fork fonts) and
# TT_CONFIG_OPTION_VARC (variable composite glyphs) off.
set -eu
PORT_NAME=freetype
. "$(dirname "$0")/port-common.sh"
port_args "$@"
ZLIB_A=$(dirname "$LIBC_A")/libz.a
[ -f "$ZLIB_A" ] || port_fail "no zlib at $ZLIB_A (make zlib64 or zlib-aarch64)"
PNG_DIR=$(port_sibling libpng)
BROTLI_DIR=$(port_sibling brotli)

VERSION=2.15.0
SHA256=93cd47eb719c325107f2d3cf087d06299e944c3b48a40b55537302304dea1dd5
TARBALL=$PORT_ROOT/host-tools/freetype-$VERSION.tar.xz
port_fetch "$TARBALL" "https://download.savannah.gnu.org/releases/freetype/freetype-$VERSION.tar.xz" "$SHA256" "FreeType $VERSION's source"
command -v xz > /dev/null || port_fail "no xz on the host (sudo apt install xz-utils)"
command -v cmake > /dev/null || port_fail "no cmake on the host (sudo apt install cmake)"
HOST_NINJA=$(command -v ninja) || port_fail "no ninja on the host (sudo apt install ninja-build)"
# The test's fonts from WebKit's release (docs/design/webkit.md section
# 1; tools/build-webkit.sh builds from the same file): Red Hat Text
# Regular as WOFF and WOFF2 (its documentation's, SIL OFL 1.1) and Foxit
# Serif, a Type 1 font (pdf.js's, BSD-style licence).
WEBKIT_VERSION=2.54.6
WEBKIT_SHA256=4f13364740c9fb2d406fb838f5d0369cfc7e9e8037fee5f42b3c7283ac36ffcb
WEBKIT_TARBALL=$PORT_ROOT/host-tools/wpewebkit-$WEBKIT_VERSION.tar.xz
port_fetch "$WEBKIT_TARBALL" "https://wpewebkit.org/releases/wpewebkit-$WEBKIT_VERSION.tar.xz" "$WEBKIT_SHA256" "WPE WebKit $WEBKIT_VERSION's source"
WEBKIT_FONTS="Documentation/wpe-platform-wayland-2.0/RedHatText-Regular.woff
Documentation/wpe-platform-wayland-2.0/RedHatText-Regular.woff2
Source/ThirdParty/pdfjs/web/standard_fonts/FoxitSerif.pfb"
JOBS=${JOBS:-2}

MODULES=$PORT_ROOT/ports/freetype/ftmodule.h
FONT=$PORT_ROOT/fonts/sans/DejaVuSans.ttf
SRC=$OUT/src
BUILD=$OUT/build
headers=$(find "$PORT_ROOT/libc/include" -name '*.h' | sort)
stamp=$( (echo "$VERSION $ARCH $CFLAGS $LDFLAGS $PORT_CC $WEBKIT_SHA256"; cat "$0" "$PORT_ROOT/tools/port-common.sh" "$MODULES" \
    "$PORT_ROOT/ports/zlib/zlib.h" "$PORT_ROOT/ports/zlib/zconf.h" "$PNG_DIR/.taaj-stamp" "$BROTLI_DIR/.taaj-stamp" $headers) \
    | sha256sum | cut -d' ' -f1)
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ]; then
    echo "build-freetype: building FreeType $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$BUILD" "$OUT/testdata" "$OUT/include" "$OUT/lib" "$OUT/obj" "$OUT/.taaj-stamp"
    : > "$OUT/warnings.log"
    mkdir -p "$SRC" "$BUILD/include/freetype/config" "$OUT/testdata"
    tar -xJf "$TARBALL" -C "$SRC" --strip-components=1
    # Only the three fonts, side by side.
    tar -xJf "$WEBKIT_TARBALL" -C "$OUT/testdata" --transform='s|.*/||' \
        $(for font in $WEBKIT_FONTS; do echo "wpewebkit-$WEBKIT_VERSION/$font"; done)
    for font in $WEBKIT_FONTS; do
        [ -f "$OUT/testdata/$(basename "$font")" ] || port_fail "no $(basename "$font") in WebKit's release"
    done
    # Two options off, in the ftoption.h CMake makes the build's from: Mac
    # resource-fork fonts (dfont, MacBinary), and VARC, variable composite
    # glyphs (OpenType's newest table, 2.15.0's newest code).
    for option in FT_CONFIG_OPTION_MAC_FONTS TT_CONFIG_OPTION_VARC; do
        [ "$(grep -c "^#define $option\$" "$SRC/include/freetype/config/ftoption.h")" = 1 ] \
            || port_fail "ftoption.h does not define $option where it should"
        sed -i "s|^#define $option\$|/* #define $option */|" "$SRC/include/freetype/config/ftoption.h"
    done
    # The build's include directory comes before the release's (FreeType's
    # CMakeLists.txt puts its ftconfig.h and ftoption.h there), so
    # ftinit.c registers ports/freetype/ftmodule.h's modules.
    cp "$MODULES" "$BUILD/include/freetype/config/ftmodule.h"
    port_cmake_toolchain "$OUT/toolchain.cmake"
    # Every dependency is given, not looked for: the host's pkg-config is
    # kept out, and the ports' directories are named.
    (cd "$BUILD" && port_cmake -G Ninja -DCMAKE_MAKE_PROGRAM="$HOST_NINJA" \
        -DCMAKE_TOOLCHAIN_FILE="$OUT/toolchain.cmake" -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_FLAGS_RELEASE=-DNDEBUG \
        -DCMAKE_INSTALL_PREFIX="$OUT" -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_INSTALL_INCLUDEDIR=include \
        -DPKG_CONFIG_EXECUTABLE="$OUT/no-pkg-config" -DBUILD_SHARED_LIBS=OFF \
        -DFT_REQUIRE_ZLIB=ON -DFT_REQUIRE_PNG=ON -DFT_REQUIRE_BROTLI=ON \
        -DFT_DISABLE_BZIP2=ON -DFT_DISABLE_HARFBUZZ=ON -DFT_DISABLE_HVF=ON \
        -DZLIB_INCLUDE_DIR="$PORT_ROOT/ports/zlib" -DZLIB_LIBRARY="$ZLIB_A" \
        -DPNG_PNG_INCLUDE_DIR="$PNG_DIR/include" -DPNG_LIBRARY="$PNG_DIR/lib/libpng.a" \
        -DBROTLIDEC_INCLUDE_DIRS="$BROTLI_DIR/include" \
        -DBROTLIDEC_LIBRARIES="$BROTLI_DIR/lib/libbrotlidec.a;$BROTLI_DIR/lib/libbrotlicommon.a" \
        "$SRC" > "$OUT/configure.log" 2>&1) \
        || { grep -A8 'CMake Error' "$OUT/configure.log" | head -30 >&2; port_fail "CMake's configuration failed ($OUT/configure.log)"; }
    # What the build will use, read back from the headers it made: each
    # option on that should be, and the modules file this script gave.
    ftoption=$BUILD/include/freetype/config/ftoption.h
    for option in USE_ZLIB SYSTEM_ZLIB USE_PNG USE_BROTLI SVG; do
        grep -q "^#define FT_CONFIG_OPTION_$option\$" "$ftoption" \
            || port_fail "the build's ftoption.h lacks FT_CONFIG_OPTION_$option ($OUT/configure.log)"
    done
    for option in FT_CONFIG_OPTION_USE_BZIP2 FT_CONFIG_OPTION_USE_HARFBUZZ FT_CONFIG_OPTION_HVF \
        FT_CONFIG_OPTION_MAC_FONTS TT_CONFIG_OPTION_VARC; do
        ! grep -q "^#define $option\$" "$ftoption" || port_fail "the build's ftoption.h has $option"
    done
    cmp -s "$MODULES" "$BUILD/include/freetype/config/ftmodule.h" || port_fail "CMake changed the build's ftmodule.h"
    # Ninja would run CMake again by itself (outside port_cmake) only if
    # a CMakeLists.txt changed, and the tree is taken out fresh each time.
    nice "$HOST_NINJA" -C "$BUILD" -j"$JOBS" > "$OUT/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$OUT/build.log" | head -20 >&2; port_fail "the library did not build ($OUT/build.log)"; }
    grep -E 'warning:' "$OUT/build.log" >> "$OUT/warnings.log" || true
    port_cmake --install "$BUILD" > "$OUT/install.log" 2>&1 \
        || { tail -20 "$OUT/install.log" >&2; port_fail "the library did not install"; }
    # The release's own ftmodule.h was installed; the library registers
    # this one. Kept: the library, the headers and freetype2.pc (HarfBuzz's
    # and Fontconfig's Meson builds ask pkg-config for freetype2). A static
    # build's .pc has FreeType's libraries in Requires - zlib, libpng and
    # libbrotlidec, whose ports keep no .pc files - so they are named in
    # Libs instead, by path. Not the CMake package files: WebKit's
    # FindFreetype is given these directories and libraries.
    cp "$MODULES" "$OUT/include/freetype2/freetype/config/ftmodule.h"
    pc=$OUT/lib/pkgconfig/freetype2.pc
    grep -q '^Requires: *zlib, libpng, libbrotlidec$' "$pc" || port_fail "freetype2.pc does not require what it should"
    grep -q '^Libs: -L${libdir} -lfreetype *$' "$pc" || port_fail "freetype2.pc's Libs line is not what it should be"
    case "$PNG_DIR$BROTLI_DIR$ZLIB_A" in *'&'* | *'|'* | *'\'*) port_fail "a library's path has & | or \\ in it, which freetype2.pc's edit cannot take" ;; esac
    sed -i -e '/^Requires/d' -e '/^Libs.private:/d' \
        -e "s|^Libs: .*|Libs: -L\${libdir} -lfreetype $PNG_DIR/lib/libpng.a $BROTLI_DIR/lib/libbrotlidec.a $BROTLI_DIR/lib/libbrotlicommon.a $ZLIB_A|" "$pc"
    grep -q "^Libs: .* $ZLIB_A\$" "$pc" || port_fail "freetype2.pc's Libs line was not made"
    rm -rf "$BUILD" "$OUT/share" "$OUT/lib/cmake"
    [ -f "$OUT/lib/libfreetype.a" ] || port_fail "no libfreetype.a was installed"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi
cp "$FONT" "$OUT/DejaVuSans.ttf"

# The test, with every warning an error.
OBJ=$OUT/obj
mkdir -p "$OBJ"
TEST=$PORT_ROOT/ports/freetype/freetype-test.c
if [ ! -f "$OBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$PORT_ROOT/tools/port-md5.h" "$OUT/.taaj-stamp" -newer "$OBJ/test.o")" ]; then
    echo "  CC      freetype-test.c ($ARCH)"
    clang $TEST_CFLAGS $MAP -DZ_HAVE_UNISTD_H -I "$PORT_ROOT/ports/zlib" -I "$OUT/include/freetype2" -I "$PNG_DIR/include" -I "$BROTLI_DIR/include" \
        -I "$PORT_ROOT/tools" -c "$TEST" -o "$OBJ/test.o" || port_fail "freetype-test.c did not compile"
fi
port_link "$OUT/freetype-test" "$OBJ/test.o" "$OUT/lib/libfreetype.a" "$PNG_DIR/lib/libpng.a" \
    "$BROTLI_DIR/lib/libbrotlienc.a" "$BROTLI_DIR/lib/libbrotlidec.a" "$BROTLI_DIR/lib/libbrotlicommon.a" "$ZLIB_A"
echo "build-freetype: $OUT/lib/libfreetype.a ($(wc -c < "$OUT/lib/libfreetype.a") bytes), $OUT/freetype-test ($(wc -c < "$OUT/freetype-test") bytes)"
