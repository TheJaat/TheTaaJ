#!/bin/sh
# build-libxml2.sh - libxml2 (ports/libxml2, webkit-1: WebKit's XML
# parser - XHTML, SVG and XML documents, XMLHttpRequest's responseXML,
# DOMParser; XSLT is off and libxslt is not ported, docs/design/webkit.md
# section 9, decision 9) as a static library for TheTaaJ, and its boot
# test program.
#
#   usage: build-libxml2.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release), OUT/build (Meson's
#            tree, removed once installed), and the results:
#            OUT/include/libxml2/libxml, OUT/lib/libxml2.a,
#            OUT/lib/pkgconfig/libxml-2.0.pc, OUT/libxml2-test
#            (ports/libxml2/libxml2-test.c) and its disk's files,
#            OUT/testdata (upstream's regression tests and their
#            expected results, test/ and result/ of the release: the
#            parts this build has; test/xhtml1 and test/xhtmlcomp in
#            xhtml/ instead)
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# The release (ports/libxml2/UPSTREAM) is downloaded once into
# host-tools/ and checked against its SHA-256 every time; it is built by
# its own Meson files with the host's Meson and Ninja and a cross file
# for TheTaaJ (tools/port-common.sh), release build, static, with
# libxml2's `minimum` set and only these on (what WebKit's
# XMLDocumentParserLibxml2.cpp, XMLDocumentParserScope.cpp and
# XMLErrors.cpp use with XSLT off):
#   push        xmlCreatePushParserCtxt and xmlParseChunk: WebKit's
#               XMLDocumentParser feeds the document as it arrives
#   output      xmlRegisterOutputCallbacks, which WebKit calls at start
#               (its callbacks write nothing); the serializer comes with
#               it
#   threads     libxml2's global state (the last error, the error
#               and loader settings) kept per thread with pthreads, as
#               in every build WebKit is used with: WebKit parses on its
#               main thread, but its processes have others
# The tree (always there with SAX2) is what WebKit's memory parser and
# its entity handling use.
# (WebKit's XMLErrors.cpp calls nothing of libxml2's, and
# XMLDocumentParserScope.cpp sets only the external entity loader: the
# error functions only with XSLT.)
# Off, with `minimum`: HTML (WebKit has its own HTML parser; libxml2's
# is libxslt's alone), XPath (libxslt's, and InitDataRegistry.cpp's
# with encrypted media on GStreamer, both off), the ISO-8859-2 to -16
# decoders (WebKit gives libxml2 UTF-16 it decoded itself; UTF-8,
# UTF-16, ISO-8859-1, windows-1252 and US-ASCII are always there), HTTP
# and FTP (libxml2 never fetches; WebKit loads every resource itself),
# catalogs (WebKit refuses the catalog's load anyway), legacy APIs,
# iconv and ICU, zlib, modules, SAX1, the reader and writer, validation,
# XInclude, XPointer, C14N, schemas, Relax-NG, Schematron, regular
# expressions, patterns, debugging, readline, Python, documentation.
set -eu
PORT_NAME=libxml2
. "$(dirname "$0")/port-common.sh"
port_args "$@"

VERSION=2.15.4
SHA256=98087fd181d9070724f3fbc65c7377db03038eb92bd882374daff44940138821
TARBALL=$PORT_ROOT/host-tools/libxml2-$VERSION.tar.xz
port_fetch "$TARBALL" "https://download.gnome.org/sources/libxml2/2.15/libxml2-$VERSION.tar.xz" "$SHA256" "libxml2 $VERSION's source"
command -v xz > /dev/null || port_fail "no xz on the host (sudo apt install xz-utils)"
command -v ninja > /dev/null || port_fail "no ninja on the host (sudo apt install ninja-build)"
JOBS=${JOBS:-2}

SRC=$OUT/src
BUILD=$OUT/build
# The C library's headers, listed into a file (find's failure stops the
# script) in a fixed order.
find "$PORT_ROOT/libc/include" -name '*.h' > "$OUT/.taaj-headers" || port_fail "cannot list the C library's headers"
LC_ALL=C sort -o "$OUT/.taaj-headers" "$OUT/.taaj-headers"
# What the build depends on, hashed; a file that cannot be read stops
# the script (a pipe would hide it).
{ echo "$VERSION $ARCH $CFLAGS $LDFLAGS $PORT_CC" && meson --version && ninja --version && clang --version &&
    cat "$0" "$PORT_ROOT/tools/port-common.sh" "$PORT_ROOT/ports/mesa/taaj-cc" &&
    while IFS= read -r header; do cat "$header" || port_fail "cannot read $header"; done < "$OUT/.taaj-headers"; } \
    > "$OUT/.taaj-stamp-input" || port_fail "cannot read what the build depends on"
stamp=$(sha256sum < "$OUT/.taaj-stamp-input" | cut -d' ' -f1)
rm -f "$OUT/.taaj-stamp-input" "$OUT/.taaj-headers"
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ]; then
    echo "build-libxml2: building libxml2 $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$BUILD" "$OUT/testdata" "$OUT/config" "$OUT/include" "$OUT/lib" "$OUT/obj" "$OUT/.taaj-stamp"
    : > "$OUT/warnings.log"
    mkdir -p "$SRC" "$OUT/testdata"
    tar -xJf "$TARBALL" -C "$SRC" --strip-components=1
    port_meson_cross "$OUT/machine.ini"
    # libxml2's meson.build adds `git describe` to the version it gives
    # (xmlParserVersion); the release lies inside this repository's
    # tree, so git must not look above OUT, nor be pointed at a
    # repository by the environment.
    unset GIT_DIR GIT_WORK_TREE
    GIT_CEILING_DIRECTORIES=$OUT
    export GIT_CEILING_DIRECTORIES
    port_meson setup "$BUILD" "$SRC" --cross-file="$OUT/machine.ini" --prefix="$OUT" --libdir=lib --includedir=include --sysconfdir=/etc \
        --buildtype=release --default-library=static --wrap-mode=nodownload -Db_staticpic=false -Db_ndebug=true \
        -Dminimum=true -Dpush=enabled -Dxpath=disabled -Doutput=enabled -Dhtml=disabled -Diso8859x=disabled \
        -Dthreads=enabled -Dhttp=disabled -Dcatalog=disabled -Dlegacy=disabled -Diconv=disabled -Dicu=disabled \
        -Dzlib=disabled -Dmodules=disabled -Dsax1=disabled -Dreader=disabled -Dwriter=disabled -Dvalid=disabled \
        -Dxinclude=disabled -Dxptr=disabled -Dc14n=disabled -Dschemas=disabled -Drelaxng=disabled \
        -Dschematron=disabled -Dregexps=disabled -Dpattern=disabled -Ddebugging=disabled -Dreadline=disabled \
        -Dhistory=disabled -Dpython=disabled -Ddocs=disabled -Dtls=disabled -Dthread-alloc=disabled \
        > "$OUT/configure.log" 2>&1 \
        || { tail -30 "$OUT/configure.log" >&2; port_fail "Meson's configuration failed ($OUT/configure.log)"; }
    # What the library will have, read back from the generated
    # xmlversion.h as a compiler sees it (its #if 0 and #if 1 blocks):
    # the LIBXML_*_ENABLED it gives every user.
    version_h=$BUILD/include/libxml/xmlversion.h
    [ -f "$version_h" ] || port_fail "no xmlversion.h was generated"
    defines=$(printf '#include <libxml/xmlversion.h>\n' | clang $CFLAGS -I "$BUILD/include" -I "$SRC/include" -dM -E -x c -) \
        || port_fail "xmlversion.h does not compile"
    for feature in THREAD TREE PUSH OUTPUT; do
        echo "$defines" | grep -q "^#define LIBXML_${feature}_ENABLED *\$" || port_fail "xmlversion.h lacks LIBXML_${feature}_ENABLED"
    done
    echo "$defines" | grep -q '^#define LIBXML_VERSION_EXTRA ""$' || port_fail "xmlversion.h's version has more than the release's"
    # And nothing else: the exact list.
    enabled=$(echo "$defines" | sed -n 's/^#define LIBXML_\([A-Z0-9_]*\)_ENABLED.*/\1/p' | LC_ALL=C sort | tr '\n' ' ')
    [ "$enabled" = "OUTPUT PUSH THREAD TREE " ] || port_fail "xmlversion.h enables $enabled, not OUTPUT PUSH THREAD TREE"
    # The library only: the programs and test modules (a shared one
    # among them) are not for TheTaaJ.
    nice ninja -C "$BUILD" -j"$JOBS" libxml2.a > "$OUT/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$OUT/build.log" | head -20 >&2; port_fail "the library did not build ($OUT/build.log)"; }
    grep -E 'warning:' "$OUT/build.log" >> "$OUT/warnings.log" || true
    port_meson install -C "$BUILD" --no-rebuild --tags devel > "$OUT/install.log" 2>&1 \
        || { tail -20 "$OUT/install.log" >&2; port_fail "the library did not install"; }
    [ -f "$OUT/lib/libxml2.a" ] || port_fail "no libxml2.a was installed"
    [ -f "$OUT/lib/pkgconfig/libxml-2.0.pc" ] || port_fail "no libxml-2.0.pc was installed"
    # For the test: the build's config.h (upstream's runtest.c and
    # test programs are compiled as upstream compiles them), and
    # upstream's regression tests with their expected results, the
    # parts runtest.c runs with this build's features (XML, namespaces,
    # entity substitution, SAX2, push, URIs, SVG, and the error cases,
    # runtest-main.c): the files at the top of test/ and result/, and
    # these directories; and testrecurse's documents (test/recurse).
    mkdir -p "$OUT/config"
    cp "$BUILD/config.h" "$OUT/config/config.h"
    (cd "$SRC" && find test result -maxdepth 1 -type f && find test/SVG test/URI test/namespaces test/errors \
        test/errors10 test/recurse result/SVG result/URI result/namespaces result/noent result/errors \
        result/errors10 -type f) > "$OUT/testdata.list" || port_fail "the release lacks a test directory"
    # Through a file, not a pipe: sh has no pipefail, and a pipe would
    # hide the sending tar's failure.
    tar -C "$SRC" -cf "$OUT/testdata.tar" -T "$OUT/testdata.list" || port_fail "cannot copy the tests"
    tar -C "$OUT/testdata" -xf "$OUT/testdata.tar" || port_fail "cannot copy the tests"
    rm -f "$OUT/testdata.list" "$OUT/testdata.tar"
    # test/xhtml1 and test/xhtmlcomp apart, in xhtml/: their serialized
    # results are libxml2's XHTML serializer's (xmlsave.c, compiled only
    # with HTML), which this build does not have (WebKit never
    # serializes through libxml2), so runtest.c's own tables, which
    # take every file of test/, must not see them; runtest-main.c
    # checks their SAX2 callbacks.
    # Not test/errors/759398.xml: it declares ISO-8859-5, which is not
    # built in (runtest.c skips such files by name, and this one's name
    # does not say it); the test checks that a declared ISO-8859 encoding
    # is refused.
    grep -q "encoding='ISO-8859-5'" "$OUT/testdata/test/errors/759398.xml" \
        || port_fail "test/errors/759398.xml no longer declares ISO-8859-5"
    for name in test/errors/759398.xml result/errors/759398.xml.err result/errors/759398.xml.ent \
        result/errors/759398.xml.str; do
        [ -f "$OUT/testdata/$name" ] || port_fail "the release lacks $name"
        rm -f "$OUT/testdata/$name"
    done
    mkdir -p "$OUT/testdata/xhtml"
    for name in xhtml1 xhtmlcomp; do
        [ -f "$OUT/testdata/test/$name" ] || port_fail "the release lacks test/$name"
        mv "$OUT/testdata/test/$name" "$OUT/testdata/xhtml/$name"
    done
    # Kept: the library, the headers and the pkg-config file. Not the
    # CMake package files, the programs or the documentation.
    rm -rf "$BUILD" "$OUT/lib/cmake" "$OUT/share" "$OUT/bin"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

# The test, in C, with every warning an error; upstream's runtest.c
# (through runtest-main.c) and its test programs testrecurse.c (through
# testrecurse-main.c), testparser.c, testchar.c and testdict.c (each
# main renamed libxml2_NAME_main), each its own object, with the
# library's own flags, its headers and config.h, each one's warnings
# logged in OUT/NAME-warnings.log (the library's are in OUT/warnings.log).
TOBJ=$OUT/obj
mkdir -p "$TOBJ"
TEST=$PORT_ROOT/ports/libxml2/libxml2-test.c
if [ ! -f "$TOBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$TOBJ/test.o")" ]; then
    echo "  CC      libxml2-test.c ($ARCH)"
    clang $TEST_CFLAGS $MAP -I "$OUT/include/libxml2" -I "$PORT_ROOT/tools" -c "$TEST" -o "$TOBJ/test.o" \
        || port_fail "libxml2-test.c did not compile"
fi
for program in runtest testrecurse testparser testchar testdict; do
    case $program in
        runtest | testrecurse) source=$PORT_ROOT/ports/libxml2/$program-main.c rename= ;;
        *) source=$SRC/$program.c rename=-Dmain=libxml2_${program}_main ;;
    esac
    if [ ! -f "$TOBJ/$program.o" ] || [ -n "$(find "$source" "$OUT/.taaj-stamp" -newer "$TOBJ/$program.o")" ]; then
        echo "  CC      $program.c ($ARCH)"
        clang $CFLAGS $MAP $rename -I "$OUT/config" -I "$OUT/include/libxml2" -I "$SRC/include" -I "$SRC" -c "$source" \
            -o "$TOBJ/$program.o" 2> "$OUT/$program-warnings.log" \
            || { cat "$OUT/$program-warnings.log" >&2; port_fail "$program.c did not compile"; }
    fi
done
port_link "$OUT/libxml2-test" "$TOBJ/test.o" "$TOBJ/runtest.o" "$TOBJ/testrecurse.o" "$TOBJ/testparser.o" \
    "$TOBJ/testchar.o" "$TOBJ/testdict.o" "$OUT/lib/libxml2.a"
echo "build-libxml2: $OUT/lib/libxml2.a ($(wc -c < "$OUT/lib/libxml2.a") bytes), $OUT/libxml2-test ($(wc -c < "$OUT/libxml2-test") bytes)"
