#!/bin/sh
# build-harfbuzz.sh - HarfBuzz (ports/harfbuzz, webkit-1: the text
# shaper - every run of text WebKit draws becomes glyphs and positions
# through it) as static libraries for TheTaaJ, and its boot test program.
#
#   usage: build-harfbuzz.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#          (the C++ flags in the environment: tools/port-common.sh's
#          port_cxx_args)
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release), OUT/build (Meson's
#            tree, removed once installed), and the results:
#            OUT/include/harfbuzz, OUT/lib/libharfbuzz.a and
#            libharfbuzz-icu.a, OUT/lib/pkgconfig/harfbuzz.pc and
#            harfbuzz-icu.pc, OUT/harfbuzz-test
#            (ports/harfbuzz/harfbuzz-test.c, its object in OUT/obj) and
#            its disk's files, OUT/testdata: upstream's shaping tests and
#            their fonts (in-house in tests/ and fonts/, aots in aots/,
#            text-rendering-tests in trt/), its fuzzing corpus (fuzz/),
#            its OpenType
#            MATH test font, and TheTaaJ's DejaVu Sans and Noto Sans
#            Devanagari
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library. ICU is the port built beside this one
#            (build/icu/ARCH), found by its pkg-config files and nothing
#            else
#
# The release (ports/harfbuzz/UPSTREAM) is downloaded once into
# host-tools/ and checked against its SHA-256 every time; it is built by
# its own Meson files with the host's Meson and Ninja and a cross file
# for TheTaaJ (tools/port-common.sh), release build, static, with
# HB_NO_VAR_COMPOSITES (no VARC table: FreeType's port has it off too,
# and WebKit takes glyph outlines and extents from Skia). Switches:
#   icu                        on, required: WebKit asks for HarfBuzz
#                              with its ICU part (OptionsWPE.cmake)
#   icu_builtin false          hb-icu as its own library, as WebKit's
#                              FindHarfBuzz looks for it
#   freetype                   off: WPE draws through Skia, whose
#                              SkiaHarfBuzzFont gives HarfBuzz its own
#                              font functions; nothing calls hb-ft, and
#                              with it every link would carry FreeType
#   subset, raster, vector,    off: WebKit uses none (Skia's PDF subsetter
#   gpu, gpu_demo              is off in WebKit's Skia build)
#   glib, gobject, cairo,      off: WebKit's Skia path uses none
#   chafa, png, zlib
#   graphite, graphite2,       off, as released (graphite) or for this
#   fontations, harfrust,      system (the platform shapers); wasm and
#   kbts, wasm, gdi,           experimental API off, as released
#   directwrite, coretext,
#   experimental_api
#   tests, utilities, docs,    off: the port's own test program is the
#   introspection, benchmark   test
# No download at configure time: the release's subprojects/ (its wraps
# for GLib, ICU, FreeType and the rest) is removed before Meson runs,
# --wrap-mode=nofallback stops dependency() falling back to one, and
# the configure log must show no subproject run; every dependency is a
# port.
set -eu
PORT_NAME=harfbuzz
. "$(dirname "$0")/port-common.sh"
port_args "$@"
port_cxx_args
ICU_DIR=$(port_sibling icu)
for tool in xz ninja meson; do
    command -v $tool > /dev/null || port_fail "no $tool on the host (sudo apt install xz-utils ninja-build meson)"
done

VERSION=15.2.0
SHA256=e2ec49090744383cdbe7df808c1cedaafba06a97be8dc4211fe546ba585f12cb
TARBALL=$PORT_ROOT/host-tools/harfbuzz-$VERSION.tar.xz
port_fetch "$TARBALL" "https://github.com/harfbuzz/harfbuzz/releases/download/$VERSION/harfbuzz-$VERSION.tar.xz" "$SHA256" "HarfBuzz $VERSION's source"
JOBS=${JOBS:-2}
# VARC (variable composite glyphs) compiled out, as FreeType's is. No
# contraction of floating-point expressions (fused multiply-adds), as in
# the C library: AArch64 has them and x86_64's baseline does not, and
# HarfBuzz's variation and scaling arithmetic must give the same
# positions on both.
CFLAGS="$CFLAGS -ffp-contract=off"
CXXFLAGS="$CXXFLAGS -DHB_NO_VAR_COMPOSITES -ffp-contract=off"

# What config.h may say, all of it: the system's functions and headers
# Meson found, ICU and threads; no other feature (FreeType, GLib,
# Graphite, Cairo, subsetting, the raster, vector and GPU libraries,
# the platform shapers, WebAssembly, the experimental API).
CONFIG_EXPECTED="HAVE_ATEXIT HAVE_GETPAGESIZE HAVE_ICU HAVE_ISATTY HAVE_MMAP HAVE_MPROTECT HAVE_NEWLOCALE HAVE_PTHREAD
HAVE_SINCOS HAVE_SINCOSF HAVE_STDBOOL_H HAVE_SYSCONF HAVE_SYS_MMAN_H HAVE_UNISTD_H HAVE_USELOCALE"

SRC=$OUT/src
BUILD=$OUT/build
# The C library's headers, listed into a file (find's failure stops the
# script) in a fixed order.
find "$PORT_ROOT/libc/include" -name '*.h' > "$OUT/.taaj-headers" || port_fail "cannot list the C library's headers"
LC_ALL=C sort -o "$OUT/.taaj-headers" "$OUT/.taaj-headers"
# What the build depends on, hashed; a file that cannot be read stops
# the script (a pipe would hide it).
{ echo "$VERSION $ARCH $CFLAGS $CXXFLAGS $LDFLAGS $CXX_LDFLAGS $PORT_CC $TEST_CFLAGS $MAP" && meson --version &&
    ninja --version && clang --version &&
    cat "$0" "$PORT_ROOT/tools/port-common.sh" "$PORT_ROOT/ports/mesa/taaj-cc" "$ICU_DIR/.taaj-stamp" &&
    while IFS= read -r header; do cat "$header" || port_fail "cannot read $header"; done < "$OUT/.taaj-headers" &&
    sha256sum "$LIBC_A" "$LIBCXX_A"; } > "$OUT/.taaj-stamp-input" || port_fail "cannot read what the build depends on"
stamp=$(sha256sum < "$OUT/.taaj-stamp-input" | cut -d' ' -f1)
rm -f "$OUT/.taaj-stamp-input" "$OUT/.taaj-headers"
# The test disk's files as built (each entry's type and name, and each
# file's SHA-256; without TheTaaJ's two fonts, copied below every time):
# a tree partly deleted or changed is built again. No directory sizes,
# which change on tmpfs and btrfs as files come and go. Its output goes
# to a file, whose sort fails the script if find or sha256sum did.
testdata_list() {
    (cd "$OUT/testdata" 2> /dev/null &&
        find . -mindepth 1 ! -path ./DejaVuSans.ttf ! -path ./NotoSansDevanagari-Regular.ttf \
            \( -type f -exec sha256sum {} + -o -printf '%y %P\n' \)) > "$OUT/.taaj-testdata-list" &&
        LC_ALL=C sort "$OUT/.taaj-testdata-list"
}
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ] || [ ! -f "$OUT/.taaj-testdata" ] ||
    [ "$(testdata_list)" != "$(cat "$OUT/.taaj-testdata")" ]; then
    echo "build-harfbuzz: building HarfBuzz $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$BUILD" "$OUT/testdata" "$OUT/include" "$OUT/lib" "$OUT/obj" "$OUT/.taaj-stamp" "$OUT/.taaj-testdata"
    : > "$OUT/warnings.log"
    mkdir -p "$SRC" "$OUT/testdata"
    tar -xJf "$TARBALL" -C "$SRC" --strip-components=1
    # Upstream's shaping tests (every file its meson.build runs, and no
    # other) and their fonts, as released; its fuzzing corpus (every
    # file, as its meson.build gives them to hb-shape-fuzzer); its MATH
    # test font.
    HOUSE=$SRC/test/shape/data/in-house
    listed=$(grep -o "'[a-z0-9-]*\.tests'" "$HOUSE/meson.build" | tr -d "'" | LC_ALL=C sort -u)
    [ "$(echo "$listed" | wc -l)" = 97 ] || port_fail "the release's meson.build does not list 97 shaping test files"
    [ "$(LC_ALL=C ls "$HOUSE/tests")" = "$listed" ] || port_fail "the release's shaping test files differ from its meson.build's list"
    [ "$(ls "$SRC/test/fuzzing/fonts" | wc -l)" = 542 ] || port_fail "the release's fuzzing corpus is not 542 files"
    [ -z "$(find "$HOUSE/tests" "$HOUSE/fonts" "$SRC/test/fuzzing/fonts" -mindepth 1 ! -type f)" ] \
        || port_fail "the release's test directories hold something not a file"
    cp -R "$HOUSE/tests" "$HOUSE/fonts" "$OUT/testdata/"
    # The two other sets upstream's meson.build runs, each in its own
    # directory: aots (Adobe's tests of every GSUB and GPOS lookup type
    # and format: all 128 files) and text-rendering-tests (AAT morx and
    # kern, variations, CFF, CFF2, cmap: the 78 files its meson.build
    # runs, not the 16 it lists as disabled).
    AOTS=$SRC/test/shape/data/aots
    listed=$(grep -o "'[A-Za-z0-9_-]*\.tests'" "$AOTS/meson.build" | tr -d "'" | LC_ALL=C sort -u)
    [ "$(echo "$listed" | wc -l)" = 128 ] && [ "$(LC_ALL=C ls "$AOTS/tests")" = "$listed" ] \
        || port_fail "the release's aots tests are not the 128 files its meson.build lists"
    TRT=$SRC/test/shape/data/text-rendering-tests
    enabled=$(sed -n '/^text_rendering_tests_tests = \[/,/^\]/p' "$TRT/meson.build" | grep -o "'[A-Za-z0-9_-]*\.tests'" \
        | tr -d "'" | LC_ALL=C sort -u)
    disabled=$(sed -n '/^disabled_text_rendering_tests_tests = \[/,/^\]/p' "$TRT/meson.build" \
        | grep -o "'[A-Za-z0-9_-]*\.tests'" | tr -d "'" | LC_ALL=C sort -u)
    [ "$(echo "$enabled" | wc -l)" = 78 ] && [ "$(echo "$disabled" | wc -l)" = 16 ] \
        && [ "$(LC_ALL=C ls "$TRT/tests")" = "$(printf '%s\n%s\n' "$enabled" "$disabled" | LC_ALL=C sort)" ] \
        || port_fail "the release's text-rendering tests are not its meson.build's 78 and 16 disabled"
    [ -z "$(find "$AOTS/tests" "$AOTS/fonts" "$TRT/tests" "$TRT/fonts" -mindepth 1 ! -type f)" ] \
        || port_fail "the release's test directories hold something not a file"
    mkdir -p "$OUT/testdata/aots" "$OUT/testdata/trt/tests"
    cp -R "$AOTS/tests" "$AOTS/fonts" "$OUT/testdata/aots/"
    cp -R "$TRT/fonts" "$OUT/testdata/trt/"
    for file in $enabled; do
        cp "$TRT/tests/$file" "$OUT/testdata/trt/tests/" || port_fail "cannot copy $file"
    done
    cp -R "$SRC/test/fuzzing/fonts" "$OUT/testdata/fuzz"
    cp "$SRC/test/api/fonts/MathTestFontFull.otf" "$OUT/testdata/"
    # The licences that go with the disk (UPSTREAM): the SIL Open Font
    # License's (most of the test fonts), the Apache License's for aots
    # and for text-rendering-tests.
    cp "$SRC/test/COPYING" "$OUT/testdata/COPYING"
    cp "$AOTS/COPYING" "$OUT/testdata/aots/COPYING"
    cp "$TRT/COPYING" "$OUT/testdata/trt/COPYING"
    rm -rf "$SRC/subprojects"
    port_meson_cross "$OUT/machine.ini" "$ICU_DIR/lib/pkgconfig"
    port_meson setup "$BUILD" "$SRC" --cross-file="$OUT/machine.ini" --prefix="$OUT" --libdir=lib --includedir=include \
        --buildtype=release --default-library=static --wrap-mode=nofallback -Db_staticpic=false -Db_ndebug=true \
        -Dfreetype=disabled -Dicu=enabled -Dicu_builtin=false \
        -Dsubset=disabled -Draster=disabled -Dvector=disabled -Dgpu=disabled -Dgpu_demo=disabled \
        -Dglib=disabled -Dgobject=disabled -Dcairo=disabled -Dchafa=disabled -Dpng=disabled -Dzlib=disabled \
        -Dgraphite=disabled -Dgraphite2=disabled -Dfontations=disabled -Dharfrust=disabled -Dkbts=disabled \
        -Dwasm=disabled -Dgdi=disabled -Ddirectwrite=disabled -Dcoretext=disabled -Dexperimental_api=false \
        -Dtests=disabled -Dutilities=disabled -Ddocs=disabled -Ddoc_tests=false -Dintrospection=disabled \
        -Dbenchmark=disabled -Dwith_libstdcxx=false -Dragel_subproject=false \
        > "$OUT/configure.log" 2>&1 \
        || { tail -30 "$OUT/configure.log" >&2; port_fail "Meson's configuration failed ($OUT/configure.log)"; }
    ! grep -q 'Executing subproject' "$OUT/configure.log" || port_fail "Meson ran a subproject ($OUT/configure.log)"
    # What the build will use, read back from Meson's config.h: every
    # definition in it, exactly the expected ones; and VARC compiled out
    # (every compile's flags, once built).
    defined=$(sed -n 's/^#define \([A-Z0-9_]*\).*/\1/p' "$BUILD/config.h" | sort | tr '\n' ' ')
    expected=$(echo $CONFIG_EXPECTED | tr ' ' '\n' | sort | tr '\n' ' ')
    [ "$defined" = "$expected" ] || port_fail "the build's config.h defines $defined; expected $expected ($OUT/configure.log)"
    nice ninja -C "$BUILD" -j"$JOBS" > "$OUT/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$OUT/build.log" | head -20 >&2; port_fail "the libraries did not build ($OUT/build.log)"; }
    grep -E 'warning:' "$OUT/build.log" >> "$OUT/warnings.log" || true
    compiles=$(grep -c '"command":' "$BUILD/compile_commands.json") || port_fail "Meson wrote no compile commands"
    for flag in -DHB_NO_VAR_COMPOSITES -ffp-contract=off; do
        [ "$compiles" -gt 0 ] && [ "$(grep '"command":' "$BUILD/compile_commands.json" | grep -c -e "$flag")" = "$compiles" ] \
            || port_fail "a compile lacks $flag"
    done
    port_meson install -C "$BUILD" > "$OUT/install.log" 2>&1 \
        || { tail -20 "$OUT/install.log" >&2; port_fail "the libraries did not install"; }
    for library in libharfbuzz.a libharfbuzz-icu.a; do
        [ -f "$OUT/lib/$library" ] || port_fail "no $library was installed"
    done
    for pc in harfbuzz harfbuzz-icu; do
        [ -f "$OUT/lib/pkgconfig/$pc.pc" ] || port_fail "no $pc.pc was installed"
    done
    # Kept: the libraries, the headers and the pkg-config files
    # (harfbuzz-icu's Requires names icu-uc, whose port keeps its). Not
    # the CMake package files: WebKit's FindHarfBuzz is given these
    # directories.
    rm -rf "$BUILD" "$OUT/lib/cmake" "$OUT/share" "$OUT/bin"
    testdata_list > "$OUT/.taaj-testdata"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi
# TheTaaJ's own fonts, as the system has them, beside the tests (the
# test's known answers are these files').
for font in "$PORT_ROOT/fonts/sans/DejaVuSans.ttf" "$PORT_ROOT/fonts/disk/NotoSansDevanagari-Regular.ttf"; do
    [ -f "$font" ] || port_fail "no $font"
    cmp -s "$font" "$OUT/testdata/${font##*/}" || cp "$font" "$OUT/testdata/" || port_fail "cannot copy $font"
done

# The test, in C, with every warning an error; it includes upstream's
# test/api/test-ot-face.c (test_font, which upstream's fuzzer runs, and
# which sums plain chars: signed, as on x86_64, on both machines, so
# its pinned counts are one), and does its arithmetic uncontracted too.
TOBJ=$OUT/obj
mkdir -p "$TOBJ"
TEST=$PORT_ROOT/ports/harfbuzz/harfbuzz-test.c
if [ ! -f "$TOBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$TOBJ/test.o")" ]; then
    echo "  CC      harfbuzz-test.c ($ARCH)"
    clang $TEST_CFLAGS -fsigned-char -ffp-contract=off $MAP -DU_STATIC_IMPLEMENTATION -I "$OUT/include/harfbuzz" -I "$SRC/test/api" \
        -I "$ICU_DIR/include" -I "$PORT_ROOT/tools" -c "$TEST" -o "$TOBJ/test.o" || port_fail "harfbuzz-test.c did not compile"
fi
port_cxx_link "$OUT/harfbuzz-test" "$TOBJ/test.o" "$OUT/lib/libharfbuzz-icu.a" "$OUT/lib/libharfbuzz.a" \
    "$ICU_DIR/lib/libicuuc.a" "$ICU_DIR/lib/libicudata.a"
echo "build-harfbuzz: $OUT/lib/libharfbuzz.a ($(wc -c < "$OUT/lib/libharfbuzz.a") bytes), $OUT/harfbuzz-test ($(wc -c < "$OUT/harfbuzz-test") bytes)"
