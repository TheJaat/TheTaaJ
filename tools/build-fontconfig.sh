#!/bin/sh
# build-fontconfig.sh - Fontconfig (ports/fontconfig, webkit-1: which
# font file draws which text - Skia's SkFontMgr_fontconfig matches every
# CSS family and style through it, and WebKit's
# SkiaSystemFallbackFontCache finds the font for a character no listed
# font has) as a static library for TheTaaJ, on FreeType and expat, and
# its boot test program.
#
#   usage: build-fontconfig.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release), OUT/build (Meson's
#            tree, removed once installed), OUT/expat (expat's sources
#            and objects), and the results: OUT/include/fontconfig,
#            OUT/lib/libfontconfig.a and libexpat.a, OUT/include/expat.h
#            and expat_external.h, OUT/lib/pkgconfig/fontconfig.pc and
#            expat.pc, OUT/fontconfig-test
#            (ports/fontconfig/fontconfig-test.c, with upstream's own
#            tests in OUT/obj) and its disk's files, OUT/testdata: the
#            fonts as TheTaaJ's /fonts has them (fonts/, as
#            tools/put-fonts.sh puts them), TheTaaJ's configuration
#            (ports/fontconfig/fonts.conf) and upstream's test fonts
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library. FreeType is the port built beside this one
#            (build/freetype/ARCH), found by its pkg-config file and
#            nothing else
#
# The release (ports/fontconfig/UPSTREAM) is downloaded once into
# host-tools/ and checked against its SHA-256 every time; it is built by
# its own Meson files with the host's Meson, Ninja, gperf and Python and
# a cross file for TheTaaJ (tools/port-common.sh), release build,
# static, with ports/fontconfig/fontconfig.patch. Its XML parser is
# expat 2.11.0 (ports/expat, the release and configuration docread
# uses), built here into libexpat.a: Fontconfig's libxml2 backend needs
# libxml2's SAX1 interface (its startElement callback), which the
# libxml2 port has off (docs/design/webkit.md, section 9, decision 14),
# and expat is upstream's own, tested choice. Switches:
#   xml-backend expat
#   freetype            on (the only indexer: Fontations is Rust's, off)
#   nls, iconv          off: no translations, no iconv (Fontconfig's
#                       iconv is for Mac and Windows name tables)
#   doc, tests, tools,  off: the port's own test program is the test;
#   cache-build         nothing is run on the build machine for TheTaaJ
#   woff, woff2         off (only with Fontations)
#   paths               TheTaaJ's: the fonts in /fonts, the
#                       configuration in /fonts/fontconfig/fonts.conf,
#                       the cache directory /fonts/fontconfig/cache (read
#                       only: ports/fontconfig/UPSTREAM says why no cache
#                       is written at run time)
# No download at configure time: the release's subprojects/ is removed
# before Meson runs, --wrap-mode=nofallback stops dependency() falling
# back to one, and the configure log must show no subproject run.
set -eu
PORT_NAME=fontconfig
. "$(dirname "$0")/port-common.sh"
port_args "$@"
FREETYPE_DIR=$(port_sibling freetype)
for tool in xz ninja meson gperf python3; do
    command -v $tool > /dev/null || port_fail "no $tool on the host (sudo apt install xz-utils ninja-build meson gperf python3)"
done

VERSION=2.19.0
SHA256=726aa8ef573c08ae3a721ed537dea45070bd23f531b369a5b65034f4e3553227
TARBALL=$PORT_ROOT/host-tools/fontconfig-$VERSION.tar.xz
port_fetch "$TARBALL" "https://gitlab.freedesktop.org/api/v4/projects/890/packages/generic/fontconfig/$VERSION/fontconfig-$VERSION.tar.xz" \
    "$SHA256" "Fontconfig $VERSION's source"
EXPAT_VERSION=2.11.0
EXPAT_SHA256=b3e3fcbb629e4d357a9cc0af5b146b85959bcf1cefe87e529d2c0a9234be737f
EXPAT_TARBALL=$PORT_ROOT/host-tools/expat-$EXPAT_VERSION.tar.gz
port_fetch "$EXPAT_TARBALL" "https://github.com/libexpat/libexpat/releases/download/R_2_11_0/expat-$EXPAT_VERSION.tar.gz" \
    "$EXPAT_SHA256" "expat $EXPAT_VERSION's source"
JOBS=${JOBS:-2}
PATCH=$PORT_ROOT/ports/fontconfig/fontconfig.patch
CONF=$PORT_ROOT/ports/fontconfig/fonts.conf

# What meson-config.h (config.h's part from Meson) may define, all of
# it: the C library's headers and functions Meson found, FreeType's
# functions, expat's, threads, and Fontconfig's own settings; nothing
# else (no iconv, libintl, libxml2, Fontations or json-c; no statfs:
# TheTaaJ's libc has statvfs only).
CONFIG_EXPECTED="ALIGNOF_DOUBLE ALIGNOF_VOID_P CONFIGDIR ENABLE_FREETYPE EXEEXT FC_CACHEDIR FC_DEFAULT_FONTS
FC_FONTPATH FC_GPERF_SIZE_T FC_TEMPLATEDIR FC_VERSION_MAJOR FC_VERSION_MICRO FC_VERSION_MINOR FLEXIBLE_ARRAY_MEMBER
FONTCONFIG_PATH GETTEXT_PACKAGE HAVE_C99_VSNPRINTF HAVE_DIRENT_H HAVE_DLFCN_H HAVE_FCNTL_H HAVE_FSTATVFS
HAVE_FT_DONE_MM_VAR HAVE_FT_GET_BDF_PROPERTY HAVE_FT_GET_PS_FONT_INFO HAVE_FT_GET_X11_FONT_FORMAT
HAVE_FT_HAS_PS_GLYPH_NAMES HAVE_GETOPT HAVE_GETOPT_LONG HAVE_GETPAGESIZE HAVE_GETPID HAVE_GETPROGNAME
HAVE_INTEL_ATOMIC_PRIMITIVES HAVE_INTTYPES_H HAVE_LINK HAVE_LOCALTIME_R HAVE_LRAND48 HAVE_LSTAT HAVE_MKDTEMP
HAVE_MKOSTEMP HAVE_MKSTEMP HAVE_MMAP HAVE_POSIX_MEMALIGN HAVE_PTHREAD HAVE_RAND HAVE_RANDOM HAVE_READLINK
HAVE_STDATOMIC_PRIMITIVES HAVE_STDINT_H HAVE_STDIO_H HAVE_STDLIB_H HAVE_STRDUP HAVE_STRERROR HAVE_STRERROR_R
HAVE_STRINGS_H HAVE_STRING_H HAVE_STRUCT_DIRENT_D_TYPE HAVE_STRUCT_STAT_ST_MTIM HAVE_SYMLINK HAVE_SYS_PARAM_H
HAVE_SYS_STATVFS_H HAVE_SYS_STAT_H HAVE_SYS_TYPES_H HAVE_TIME_H HAVE_UNISTD_H HAVE_USELOCALE HAVE_VASPRINTF
HAVE_VPRINTF HAVE_VSNPRINTF HAVE_VSPRINTF HAVE_WCHAR_H HAVE_XML_GETCURRENTLINENUMBER64 PACKAGE_BUGREPORT PACKAGE_NAME
PACKAGE_STRING PACKAGE_TARNAME PACKAGE_URL PACKAGE_VERSION SIZEOF_VOID_P USE_ICONV WORDS_BIGENDIAN _FILE_OFFSET_BITS
_GNU_SOURCE _TIME_BITS"

SRC=$OUT/src
BUILD=$OUT/build
EXPAT=$OUT/expat
# The C library's headers, listed into a file (find's failure stops the
# script) in a fixed order.
find "$PORT_ROOT/libc/include" -name '*.h' > "$OUT/.taaj-headers" || port_fail "cannot list the C library's headers"
LC_ALL=C sort -o "$OUT/.taaj-headers" "$OUT/.taaj-headers"
# What the build depends on, hashed (the test disk's fonts with it);
# a file that cannot be read stops the script (a pipe would hide it).
{ echo "$VERSION $EXPAT_VERSION $ARCH $CFLAGS $LDFLAGS $PORT_CC $TEST_CFLAGS $MAP" && meson --version &&
    ninja --version && gperf --version && python3 --version && clang --version &&
    cat "$0" "$PORT_ROOT/tools/port-common.sh" "$PORT_ROOT/ports/mesa/taaj-cc" "$PATCH" \
        "$PORT_ROOT/ports/expat/expat_config.h" "$FREETYPE_DIR/.taaj-stamp" &&
    while IFS= read -r header; do cat "$header" || port_fail "cannot read $header"; done < "$OUT/.taaj-headers" &&
    sha256sum "$LIBC_A" "$CONF" "$PORT_ROOT"/fonts/disk/*.ttf "$PORT_ROOT"/fonts/mono/*.ttf \
        "$PORT_ROOT"/fonts/sans/*.ttf "$PORT_ROOT"/fonts/serif/*.ttf "$PORT_ROOT"/fonts/LICENSE-*.txt; } > "$OUT/.taaj-stamp-input" || port_fail "cannot read what the build depends on"
stamp=$(sha256sum < "$OUT/.taaj-stamp-input" | cut -d' ' -f1)
rm -f "$OUT/.taaj-stamp-input" "$OUT/.taaj-headers"
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ]; then
    echo "build-fontconfig: building Fontconfig $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$BUILD" "$EXPAT" "$OUT/testdata" "$OUT/include" "$OUT/lib" "$OUT/obj" "$OUT/config" "$OUT/.taaj-stamp"
    : > "$OUT/warnings.log"
    mkdir -p "$SRC" "$EXPAT/obj" "$OUT/include" "$OUT/lib/pkgconfig"
    tar -xJf "$TARBALL" -C "$SRC" --strip-components=1
    patch -d "$SRC" -p1 --no-backup-if-mismatch < "$PATCH" > "$OUT/patch.log" 2>&1 \
        || { cat "$OUT/patch.log" >&2; port_fail "ports/fontconfig/fontconfig.patch does not apply"; }
    rm -rf "$SRC/subprojects"

    # expat: its library's files as its Makefile.am lists them, with the
    # arc4random_buf entropy source (ports/expat/expat_config.h: DTDs
    # parsed, so its billion-laughs protection covers an internal
    # subset's entities; namespaces built in, unused here).
    tar -xzf "$EXPAT_TARBALL" -C "$EXPAT" --strip-components=1 "expat-$EXPAT_VERSION/lib" "expat-$EXPAT_VERSION/COPYING"
    for part in xmlparse xmltok xmlrole xcs random_arc4random_buf; do
        port_compile "$EXPAT/lib/$part.c" "$EXPAT/obj/$part.o" -std=c99 -DHAVE_EXPAT_CONFIG_H \
            -I "$PORT_ROOT/ports/expat" -I "$EXPAT/lib"
    done
    port_archive "$OUT/lib/libexpat.a" "$EXPAT"/obj/*.o
    cp "$EXPAT/lib/expat.h" "$EXPAT/lib/expat_external.h" "$OUT/include/"
    {
        echo "prefix=$OUT"
        echo "libdir=\${prefix}/lib"
        echo "includedir=\${prefix}/include"
        echo
        echo "Name: expat"
        echo "Version: $EXPAT_VERSION"
        echo "Description: expat XML parser (TheTaaJ's, built by tools/build-fontconfig.sh)"
        echo "Libs: \${libdir}/libexpat.a"
        echo "Cflags: -I\${includedir}"
    } > "$OUT/lib/pkgconfig/expat.pc"

    port_meson_cross "$OUT/machine.ini" "$FREETYPE_DIR/lib/pkgconfig" "$OUT/lib/pkgconfig"
    unset GIT_DIR GIT_WORK_TREE
    GIT_CEILING_DIRECTORIES=$OUT
    export GIT_CEILING_DIRECTORIES
    port_meson setup "$BUILD" "$SRC" --cross-file="$OUT/machine.ini" --prefix="$OUT" --libdir=lib --includedir=include \
        --buildtype=release --default-library=static --wrap-mode=nofallback -Db_staticpic=false -Db_ndebug=true \
        -Dxml-backend=expat -Dfreetype=enabled -Dfontations=disabled -Dwoff=disabled -Dwoff2=disabled \
        -Dnls=disabled -Diconv=disabled -Ddoc=disabled -Dtests=disabled -Dtools=disabled -Dcache-build=disabled \
        -Dtests-external-fonts=disabled -Dtest-hooks=disabled \
        -Ddefault-fonts-dirs=/fonts -Dadditional-fonts-dirs=no \
        -Dbaseconfig-dir=/fonts/fontconfig -Dconfig-dir=/fonts/fontconfig/conf.d \
        -Dtemplate-dir=/fonts/fontconfig/conf.avail -Dcache-dir=/fonts/fontconfig/cache \
        -Dxml-dir=/fonts/fontconfig/xml \
        > "$OUT/configure.log" 2>&1 \
        || { tail -30 "$OUT/configure.log" >&2; port_fail "Meson's configuration failed ($OUT/configure.log)"; }
    ! grep -q 'Executing subproject' "$OUT/configure.log" || port_fail "Meson ran a subproject ($OUT/configure.log)"
    # What the build will use, read back from Meson's config.h: every
    # definition in it, exactly the expected ones, and the paths
    # TheTaaJ's.
    defined=$(sed -n 's/^#define \([A-Za-z0-9_]*\).*/\1/p' "$BUILD/meson-config.h" | LC_ALL=C sort | tr '\n' ' ')
    expected=$(echo $CONFIG_EXPECTED | tr ' ' '\n' | LC_ALL=C sort | tr '\n' ' ')
    [ "$defined" = "$expected" ] || port_fail "the build's meson-config.h defines $defined; expected $expected ($OUT/configure.log)"
    for setting in 'CONFIGDIR "/fonts/fontconfig/conf.d"' 'FC_CACHEDIR "/fonts/fontconfig/cache"' \
        'FONTCONFIG_PATH "/fonts/fontconfig"' 'FC_DEFAULT_FONTS "\t<dir>/fonts</dir>\n"' 'FC_FONTPATH ""' \
        'FC_TEMPLATEDIR "/fonts/fontconfig/conf.avail"' 'USE_ICONV 0' 'WORDS_BIGENDIAN 0'; do
        grep -qxF "#define $setting" "$BUILD/meson-config.h" || port_fail "the build's meson-config.h lacks #define $setting"
    done
    nice ninja -C "$BUILD" -j"$JOBS" libfontconfig.a > "$OUT/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$OUT/build.log" | head -20 >&2; port_fail "the library did not build ($OUT/build.log)"; }
    grep -E 'warning:' "$OUT/build.log" >> "$OUT/warnings.log" || true
    # The library, its headers and its pkg-config file, by hand: Meson's
    # install would also put upstream's conf.d (TheTaaJ has its own
    # fonts.conf) and the cache directory's files in place.
    cp "$BUILD/libfontconfig.a" "$OUT/lib/"
    mkdir -p "$OUT/include/fontconfig"
    cp "$BUILD/fontconfig/fontconfig.h" "$SRC/fontconfig/fcfreetype.h" "$SRC/fontconfig/fcprivate.h" "$OUT/include/fontconfig/"
    [ -f "$BUILD/meson-private/fontconfig.pc" ] || port_fail "Meson wrote no fontconfig.pc"
    sed "s|^prefix=.*|prefix=$OUT|" "$BUILD/meson-private/fontconfig.pc" > "$OUT/lib/pkgconfig/fontconfig.pc"
    # For upstream's tests: the build's config.h and generated headers
    # (its internal tests include src/fcint.h).
    mkdir -p "$OUT/config"
    cp "$BUILD/config.h" "$BUILD/meson-config.h" "$SRC/config-fixups.h" "$BUILD/fcstdint.h" "$BUILD"/fcalias.h "$BUILD"/fcaliastail.h "$BUILD"/fcftalias.h \
        "$BUILD"/fcftaliastail.h "$OUT/config/"
    cp "$BUILD"/fc-*/*.h "$OUT/config/" 2> /dev/null || true
    cp "$BUILD"/src/*.h "$OUT/config/" 2> /dev/null || true

    # The test disk: TheTaaJ's fonts as tools/put-fonts.sh puts them in
    # /fonts (fonts/disk's files at the top, mono/, sans/ and serif/ with
    # their licence), the configuration in fonts/fontconfig/fonts.conf, and
    # upstream's test fonts (test/: a font with no family name, a
    # bitmap-only TrueType font, a broken CFF font) in upstream/.
    mkdir -p "$OUT/testdata/fonts/mono" "$OUT/testdata/fonts/sans" "$OUT/testdata/fonts/serif" "$OUT/testdata/fonts/fontconfig" "$OUT/testdata/upstream"
    for font in "$PORT_ROOT"/fonts/disk/*.ttf; do cp "$font" "$OUT/testdata/fonts/"; done
    for family in mono sans serif; do
        for font in "$PORT_ROOT"/fonts/$family/*.ttf; do cp "$font" "$OUT/testdata/fonts/$family/"; done
        cp "$PORT_ROOT/fonts/LICENSE-DejaVu.txt" "$OUT/testdata/fonts/$family/"
    done
    cp "$PORT_ROOT/fonts/LICENSE-OFL.txt" "$OUT/testdata/fonts/"
    cp "$CONF" "$OUT/testdata/fonts/fontconfig/fonts.conf"
    for name in no_family_name.ttf no_family_name_serif.ttf bitmap_only.ttf broken_cff_major.otf; do
        cp "$SRC/test/$name" "$OUT/testdata/upstream/" || port_fail "the release lacks test/$name"
    done
    cp "$SRC/COPYING" "$OUT/testdata/upstream/COPYING"
    rm -rf "$BUILD"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi
cmp -s "$CONF" "$OUT/testdata/fonts/fontconfig/fonts.conf" || cp "$CONF" "$OUT/testdata/fonts/fontconfig/fonts.conf"

# The test, in C, with every warning an error; and upstream's tests
# (test/test-*.c, each main renamed fontconfig_NAME_main), each its own
# object, with the library's own flags, its headers and config.h, each
# one's warnings logged in OUT/NAME-warnings.log.
TOBJ=$OUT/obj
mkdir -p "$TOBJ"
TEST=$PORT_ROOT/ports/fontconfig/fontconfig-test.c
if [ ! -f "$TOBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$TOBJ/test.o")" ]; then
    echo "  CC      fontconfig-test.c ($ARCH)"
    clang $TEST_CFLAGS $MAP -I "$OUT/include" -I "$FREETYPE_DIR/include/freetype2" -I "$PORT_ROOT/tools" -c "$TEST" -o "$TOBJ/test.o" \
        || port_fail "fontconfig-test.c did not compile"
fi
UPSTREAM_TESTS="name-parse bz131804 bz96676 bz1744377 issue180 family-matching charset-merge issue77 versioned-conf
ptrlist fcstr pthread crbug1004254 mt-fccfg rwlock mt-fontsort-race mt-fontmatch-race mt-fontlist-race
mt-appfontclear-race foundry"
objects=
for name in $UPSTREAM_TESTS; do
    source=$SRC/test/test-$name.c
    object=$TOBJ/test-$name.o
    if [ ! -f "$object" ] || [ -n "$(find "$source" "$OUT/.taaj-stamp" -newer "$object")" ]; then
        echo "  CC      test-$name.c ($ARCH)"
        cname=$(echo "$name" | tr - _)
        clang $CFLAGS $MAP -DHAVE_CONFIG_H -Dmain=fontconfig_${cname}_main -DFONTFILE='"upstream/no_family_name.ttf"' \
            -I "$OUT/config" -I "$OUT/include" -I "$SRC" -I "$SRC/src" -I "$SRC/test" -I "$FREETYPE_DIR/include/freetype2" \
            -c "$source" -o "$object" 2> "$OUT/test-$name-warnings.log" \
            || { cat "$OUT/test-$name-warnings.log" >&2; port_fail "test-$name.c did not compile"; }
    fi
    objects="$objects $object"
done
# shellcheck disable=SC2086
port_link "$OUT/fontconfig-test" "$TOBJ/test.o" $objects "$OUT/lib/libfontconfig.a" "$OUT/lib/libexpat.a" \
    "$FREETYPE_DIR/lib/libfreetype.a" $(sed -n 's/^Libs: -L${libdir} -lfreetype //p' "$FREETYPE_DIR/lib/pkgconfig/freetype2.pc")
echo "build-fontconfig: $OUT/lib/libfontconfig.a ($(wc -c < "$OUT/lib/libfontconfig.a") bytes), $OUT/fontconfig-test ($(wc -c < "$OUT/fontconfig-test") bytes)"
