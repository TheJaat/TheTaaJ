#!/bin/sh
# build-icu.sh - ICU (ports/icu, webkit-1: WebKit's text - collation,
# word and line breaking, normalization, IDNA, converters for every
# encoding a page may come in, and JavaScriptCore's Intl) as static
# libraries for TheTaaJ, its data file, and its boot test program.
#
#   usage: build-icu.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#          (the C++ flags in the environment: tools/port-common.sh's
#          port_cxx_args)
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release), OUT/obj (the
#            objects and their build.ninja), and the results:
#            OUT/include/unicode, OUT/lib/libicuuc.a, libicui18n.a and
#            libicudata.a (ICU's stub: the data is a file, below),
#            OUT/lib/pkgconfig/icu-uc.pc and icu-i18n.pc, OUT/icudt79l.dat
#            and OUT/icu-test (ports/icu/icu-test.c)
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS), for the test
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# The release and its data sources (ports/icu/UPSTREAM) are downloaded
# once into host-tools/ and checked against their SHA-256 every time.
#
# 1. The host's part, once for both machines, in OUT/../host: ICU built
#    for the host by its own configure and make, with the host's
#    compilers, and its data sources (the data zip) in place of the
#    release's prebuilt data, so that ICU's data build takes
#    ports/icu/data-filter.json. It gives the data file - archive
#    packaging, little-endian, ASCII, the same for both machines - and
#    host libraries the test's known answers were worked out with. What
#    the file holds is checked against the filter, item by item.
# 2. TheTaaJ's libraries, compiled from the release's own source lists
#    (common/, i18n/, stubdata/ sources.txt) by a build.ninja this
#    script writes, with TheTaaJ's C++ flags at -O2 and ICU's own
#    defines for a static build: no configure for TheTaaJ (its compilers
#    name no system, and ICU would take it for an unknown Unix). Two
#    choices of TheTaaJ's:
#      U_CHARSET_IS_UTF8 1    TheTaaJ's text is UTF-8, as on Linux, where
#                             ICU's platform.h says the same (TheTaaJ is
#                             U_PF_UNKNOWN there, and would get 0): one
#                             line of the release's platform.h, changed
#                             and checked by this script, so every
#                             program on ICU sees it
#      U_ENABLE_DYLOAD 0      no dlopen: plugins are off
#                             (UCONFIG_ENABLE_PLUGINS 0, as released);
#                             given to ICU's own compiles only
#    Everything else is as released.
set -eu
PORT_NAME=icu
. "$(dirname "$0")/port-common.sh"
port_args "$@"
port_cxx_args

VERSION=79.1
SHA256=06fa63ecb521048f8082f12ad988f6b678d90cbd88aafce24cbc94902b191d99
DATA_SHA256=b3a430009bb5fab77b1a4b98fab85cc8f887e26d4e4166121724298ae14d7224
TARBALL=$PORT_ROOT/host-tools/icu4c-$VERSION-sources.tgz
DATA_ZIP=$PORT_ROOT/host-tools/icu4c-$VERSION-data.zip
RELEASE=https://github.com/unicode-org/icu/releases/download/release-$VERSION
port_fetch "$TARBALL" "$RELEASE/icu4c-$VERSION-sources.tgz" "$SHA256" "ICU $VERSION's source"
port_fetch "$DATA_ZIP" "$RELEASE/icu4c-$VERSION-data.zip" "$DATA_SHA256" "ICU $VERSION's data sources"
for tool in unzip python3 make cmp; do
    command -v $tool > /dev/null || port_fail "no $tool on the host"
done
HOST_NINJA=$(command -v ninja) || port_fail "no ninja on the host (sudo apt install ninja-build)"
HOST_CC=${HOST_CC:-/usr/bin/cc}
HOST_CXX=${HOST_CXX:-/usr/bin/c++}
[ -x "$HOST_CC" ] && [ -x "$HOST_CXX" ] || port_fail "no host compilers at $HOST_CC and $HOST_CXX"
JOBS=${JOBS:-2}
FILTER=$PORT_ROOT/ports/icu/data-filter.json
DATA_NAME=icudt$(echo "$VERSION" | cut -d. -f1)l
case $OUT in *[!A-Za-z0-9/._+-]*) port_fail "OUT has characters build.ninja would need escaped: $OUT" ;; esac

# 1. The host's part.
HOST=$(dirname "$OUT")/host
mkdir -p "$HOST"
exec 7> "$HOST/../host.lock"
flock 7
host_stamp=$( (echo "$VERSION $SHA256 $DATA_SHA256"; "$HOST_CC" --version | head -n 1; "$HOST_CXX" --version | head -n 1
    cat "$0" "$FILTER") | sha256sum | cut -d' ' -f1)
if [ ! -f "$HOST/.taaj-stamp" ] || [ "$(cat "$HOST/.taaj-stamp")" != "$host_stamp" ]; then
    echo "build-icu: building ICU $VERSION and its data on the host (a few minutes)..."
    rm -rf "$HOST"
    mkdir -p "$HOST/src" "$HOST/build"
    tar -xzf "$TARBALL" -C "$HOST/src" --strip-components=1
    # The data's sources in place of the prebuilt file, as ICU's
    # documentation says for a filtered build.
    rm -rf "$HOST/src/source/data"
    unzip -q "$DATA_ZIP" -d "$HOST/src/source"
    [ -f "$HOST/src/source/data/BUILDRULES.py" ] || port_fail "the data zip did not give source/data"
    (cd "$HOST/build" && env -u CFLAGS -u CXXFLAGS -u CPPFLAGS -u LDFLAGS -u MAKEFLAGS -u MFLAGS -u MAKELEVEL \
        -u CPATH -u C_INCLUDE_PATH -u CPLUS_INCLUDE_PATH -u LIBRARY_PATH -u ICU_DATA \
        CC="$HOST_CC" CXX="$HOST_CXX" PYTHON=python3 ICU_DATA_FILTER_FILE="$FILTER" \
        "$HOST/src/source/configure" --disable-shared --enable-static --with-data-packaging=archive \
        --disable-tests --disable-samples --disable-extras --disable-icuio --disable-layoutex > configure.log 2>&1) \
        || { tail -20 "$HOST/build/configure.log" >&2; port_fail "ICU's configure failed on the host ($HOST/build/configure.log)"; }
    env -u MAKEFLAGS -u MFLAGS -u MAKELEVEL nice make -C "$HOST/build" -j"$JOBS" > "$HOST/build.log" 2>&1 \
        || { grep -E 'rror|Exception' "$HOST/build.log" | head -20 >&2; port_fail "ICU did not build on the host ($HOST/build.log)"; }
    dat=$HOST/build/data/out/$DATA_NAME.dat
    [ -f "$dat" ] || port_fail "the host build made no $DATA_NAME.dat"
    # What the file holds, against the filter.
    # (icupkg says on its error output when an item needs one that is
    # not there: an extension converter without its base table.)
    "$HOST/build/bin/icupkg" -l "$dat" > "$HOST/list.txt" 2> "$HOST/list-errors.txt" \
        || port_fail "icupkg cannot list $DATA_NAME.dat"
    [ ! -s "$HOST/list-errors.txt" ] || { cat "$HOST/list-errors.txt" >&2; port_fail "$DATA_NAME.dat is not whole"; }
    contents=$HOST/contents.txt
    sed "s|^$DATA_NAME/||" "$HOST/list.txt" | sort > "$contents"
    # Left out: transliteration, character names, StringPrep, confusables
    # and the optional break models (LSTM, the Japanese phrase model).
    if grep -E '^translit/|^unames\.icu$|\.spp$|^confusables|_model[0-9]*_?[a-z]*\.res$|^brkitr/(.*lstm|jaml)' "$contents" > "$HOST/unwanted.txt"; then
        head "$HOST/unwanted.txt" >&2
        port_fail "$DATA_NAME.dat holds what ports/icu/data-filter.json leaves out"
    fi
    # Kept: what WebKit and Intl use, a sample of each kind.
    for item in cnvalias.icu uts46.nrm nfkc.nrm nfkc_cf.nrm zoneinfo64.res timezoneTypes.res metaZones.res \
        windowsZones.res langInfo.res plurals.res numberingSystems.res supplementalData.res pluralRanges.res \
        coll/root.res coll/ucadata.icu coll/de.res coll/zh.res coll/sv.res coll/ja.res \
        brkitr/char.brk brkitr/word.brk brkitr/line.brk brkitr/line_loose.brk brkitr/line_normal.brk \
        brkitr/line_cj.brk brkitr/line_loose_cj.brk brkitr/sent.brk brkitr/thaidict.dict brkitr/laodict.dict brkitr/khmerdict.dict \
        brkitr/burmesedict.dict brkitr/cjdict.dict brkitr/root.res brkitr/ja.res \
        rbnf/root.res rbnf/en.res rbnf/he.res en.res de.res ja.res ar.res hi.res he.res th.res zh_Hant.res \
        sr_Latn.res yue.res zu.res curr/en.res lang/ja.res region/de.res unit/en.res; do
        grep -qx "$item" "$contents" || port_fail "$DATA_NAME.dat has no $item"
    done
    # Exactly the converters the filter names (each a .cnv); the
    # algorithmic ones (UTF-*, ISO-2022, HZ, Latin-1, US-ASCII and more)
    # are code, not data.
    grep '\.cnv$' "$contents" | sed 's/\.cnv$//' | sort > "$HOST/cnv-made.txt"
    python3 -I -c 'import json, sys
for stem in sorted(json.load(open(sys.argv[1]))["featureFilters"]["conversion_mappings"]["includelist"]):
    print(stem)' "$FILTER" | sort > "$HOST/cnv-asked.txt"
    cmp -s "$HOST/cnv-made.txt" "$HOST/cnv-asked.txt" \
        || { diff "$HOST/cnv-asked.txt" "$HOST/cnv-made.txt" >&2; port_fail "$DATA_NAME.dat's converters are not the filter's"; }
    echo "$host_stamp" > "$HOST/.taaj-stamp"
fi
# The data file, copied while the host's tree is held: the other
# machine's build could otherwise make it again in between.
mkdir -p "$OUT"
cmp -s "$HOST/build/data/out/$DATA_NAME.dat" "$OUT/$DATA_NAME.dat" || cp "$HOST/build/data/out/$DATA_NAME.dat" "$OUT/$DATA_NAME.dat"
exec 7>&-

# 2. TheTaaJ's libraries.
SRC=$OUT/src
OBJ=$OUT/obj
headers=$(find "$PORT_ROOT/libc/include" -name '*.h' | sort)
stamp=$( (echo "$VERSION $ARCH $CFLAGS $CXXFLAGS $LDFLAGS $CXX_LDFLAGS $PORT_CC"; cat "$0" "$PORT_ROOT/tools/port-common.sh" $headers
    sha256sum "$LIBCXX_A") | sha256sum | cut -d' ' -f1)
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ]; then
    echo "build-icu: building ICU $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$OBJ" "$OUT/include" "$OUT/lib" "$OUT/.taaj-stamp"
    : > "$OUT/warnings.log"
    mkdir -p "$SRC" "$OBJ/common" "$OBJ/i18n" "$OBJ/stubdata" "$OUT/lib/pkgconfig" "$OUT/include/unicode"
    tar -xzf "$TARBALL" -C "$SRC" --strip-components=2 icu/source/common icu/source/i18n icu/source/stubdata
    tar -xzf "$TARBALL" -C "$SRC" --strip-components=1 icu/LICENSE
    # U_CHARSET_IS_UTF8, in the release's platform.h.
    platform=$SRC/common/unicode/platform.h
    line='#elif U_PLATFORM_IS_LINUX_BASED || U_PLATFORM_IS_DARWIN_BASED || \'
    [ "$(grep -cxF "$line" "$platform")" = 1 ] && [ "$(grep -c '^#ifdef U_CHARSET_IS_UTF8$' "$platform")" = 1 ] \
        || port_fail "platform.h does not choose U_CHARSET_IS_UTF8 where it should"
    # Two lines after "#ifdef U_CHARSET_IS_UTF8" and its comment, before
    # the platforms' choice.
    sed -i '/^#ifdef U_CHARSET_IS_UTF8$/{n;a\
#elif 1 /* TheTaaJ (U_PF_UNKNOWN here): UTF-8 throughout, as Linux */\
#   define U_CHARSET_IS_UTF8 1
}' "$platform"
    [ "$(grep -c '^#elif 1 /\* TheTaaJ' "$platform")" = 1 ] && [ "$(grep -c '^#   define U_CHARSET_IS_UTF8 1$' "$platform")" = 2 ] \
        && [ "$(grep -A3 '^#ifdef U_CHARSET_IS_UTF8$' "$platform" | sed -n 3p | cut -c1-9)" = '#elif 1 /' ] \
        || port_fail "platform.h's U_CHARSET_IS_UTF8 was not changed as it should be"
    # The build, as ICU's makefiles build a static ICU: each library's
    # own define, U_STATIC_IMPLEMENTATION, deprecation attributes off
    # inside ICU, C++17 (ICU's configure's -std); and U_ENABLE_DYLOAD 0
    # (uconfig.h's, internal: read by putilimp.h, putil.cpp's uprv_dl_*
    # and icuplug.cpp, by no public header).
    flags="$CXXFLAGS $MAP -std=c++17 -DU_STATIC_IMPLEMENTATION -DU_ATTRIBUTE_DEPRECATED= -DU_ENABLE_DYLOAD=0"
    {
        echo "# ICU $VERSION for TheTaaJ ($ARCH): tools/build-icu.sh writes this."
        echo "rule cxx"
        echo "  command = clang $flags \$defs -c \$in -o \$out"
        echo "  description = CXX \$in"
        echo "rule ar"
        echo "  command = rm -f \$out && llvm-ar rcsD \$out \$in"
        echo "  description = AR \$out"
        for part in common i18n stubdata; do
            case $part in
                common) defs="-DU_COMMON_IMPLEMENTATION -I$SRC/common" library=libicuuc.a ;;
                i18n) defs="-DU_I18N_IMPLEMENTATION -I$SRC/i18n -I$SRC/common" library=libicui18n.a ;;
                stubdata) defs="-DU_COMMON_IMPLEMENTATION -I$SRC/common" library=libicudata.a ;;
            esac
            [ -s "$SRC/$part/sources.txt" ] || port_fail "no $part/sources.txt in the release"
            objects=
            for source in $(cat "$SRC/$part/sources.txt"); do
                case $source in *[!A-Za-z0-9_.-]* | '' | .*) port_fail "a strange name in $part/sources.txt: $source" ;; esac
                [ -f "$SRC/$part/$source" ] || port_fail "$part/sources.txt names $source, which is not there"
                object=$OBJ/$part/${source%.*}.o
                echo "build $object: cxx $SRC/$part/$source"
                echo "  defs = $defs"
                objects="$objects $object"
            done
            echo "build $OUT/lib/$library: ar$objects"
        done
    } > "$OBJ/build.ninja"
    nice "$HOST_NINJA" -C "$OBJ" -j"$JOBS" > "$OUT/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$OUT/build.log" | head -20 >&2; port_fail "the libraries did not build ($OUT/build.log)"; }
    grep -E 'warning:' "$OUT/build.log" >> "$OUT/warnings.log" || true
    # The public headers, both libraries', the changed platform.h among
    # them: every program on ICU sees U_CHARSET_IS_UTF8 as ICU does.
    cp "$SRC"/common/unicode/*.h "$SRC"/i18n/unicode/*.h "$OUT/include/unicode/"
    # For Meson (HarfBuzz's dependency('icu-uc')): ICU's names, the
    # static libraries by path. A program on ICU is linked with C++'s
    # library, as every TheTaaJ C++ program is.
    {
        echo "prefix=$OUT"
        echo "includedir=\${prefix}/include"
        echo "libdir=\${prefix}/lib"
        echo
        echo "Name: icu-uc"
        echo "Description: International Components for Unicode: Common and Data libraries"
        echo "Version: $VERSION"
        echo "Cflags: -I\${includedir}"
        echo "Libs: \${libdir}/libicuuc.a \${libdir}/libicudata.a"
    } > "$OUT/lib/pkgconfig/icu-uc.pc"
    {
        echo "prefix=$OUT"
        echo "includedir=\${prefix}/include"
        echo "libdir=\${prefix}/lib"
        echo
        echo "Name: icu-i18n"
        echo "Description: International Components for Unicode: Stream and I18N libraries"
        echo "Version: $VERSION"
        echo "Requires: icu-uc"
        echo "Cflags: -I\${includedir}"
        echo "Libs: \${libdir}/libicui18n.a"
    } > "$OUT/lib/pkgconfig/icu-i18n.pc"
    for library in libicuuc.a libicui18n.a libicudata.a; do
        [ -f "$OUT/lib/$library" ] || port_fail "no $library was made"
    done
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

# The test, in C on ICU's C interface, with every warning an error.
TOBJ=$OUT/test-obj
mkdir -p "$TOBJ"
TEST=$PORT_ROOT/ports/icu/icu-test.c
if [ ! -f "$TOBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$TOBJ/test.o")" ]; then
    echo "  CC      icu-test.c ($ARCH)"
    clang $TEST_CFLAGS $MAP -DU_STATIC_IMPLEMENTATION -I "$OUT/include" -I "$PORT_ROOT/tools" -c "$TEST" -o "$TOBJ/test.o" \
        || port_fail "icu-test.c did not compile"
fi
port_cxx_link "$OUT/icu-test" "$TOBJ/test.o" "$OUT/lib/libicui18n.a" "$OUT/lib/libicuuc.a" "$OUT/lib/libicudata.a"
echo "build-icu: $OUT/lib (libicuuc.a $(wc -c < "$OUT/lib/libicuuc.a"), libicui18n.a $(wc -c < "$OUT/lib/libicui18n.a") bytes)," \
    "$OUT/$DATA_NAME.dat ($(wc -c < "$OUT/$DATA_NAME.dat") bytes), $OUT/icu-test ($(wc -c < "$OUT/icu-test") bytes)"
