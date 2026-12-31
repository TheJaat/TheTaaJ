#!/bin/sh
# build-libpng.sh - libpng (ports/libpng, webkit-1: WebKit's PNG decoder,
# and the encoder behind a canvas's image/png) as a static library for
# TheTaaJ, and its boot test program.
#
#   usage: build-libpng.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release, with its test
#            images), OUT/obj, and the results: OUT/include (png.h,
#            pngconf.h, pnglibconf.h), OUT/lib/libpng.a and
#            OUT/libpng-test (ports/libpng/libpng-test.c)
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library. zlib is ports/zlib's: its headers from there, its
#            libz.a from beside LIBC_A (make zlib64 and zlib-aarch64 put
#            it there)
#
# The release (ports/libpng/UPSTREAM) is downloaded once into
# host-tools/ and checked against its SHA-256 every time. No configure
# script or CMake: pnglibconf.h is made libpng's own way, from
# scripts/pnglibconf.dfa with ports/libpng/taaj.dfa added (awk and the
# C preprocessor, as scripts/pnglibconf.mak does), and the library's
# fifteen C files are compiled. No CPU-specific code: PNG_ARM_NEON_OPT=0
# on AArch64 (x86-64's SSE code is only built when asked for). The
# library is not patched; ports/libpng/pngvalid-taaj.patch changes one
# line of upstream's test program (ports/libpng/UPSTREAM).
set -eu
PORT_NAME=libpng
. "$(dirname "$0")/port-common.sh"
port_args "$@"
ZLIB_A=$(dirname "$LIBC_A")/libz.a
[ -f "$ZLIB_A" ] || port_fail "no zlib at $ZLIB_A (make zlib64 or zlib-aarch64)"
command -v awk > /dev/null || port_fail "no awk on this host"

VERSION=1.6.59
SHA256=d80dd2a38a37f803cb9b6ac7b14bd6e74ddc3b654780a8380bdf93523fdb4389
TARBALL=$PORT_ROOT/host-tools/libpng-$VERSION.tar.xz
DFA=$PORT_ROOT/ports/libpng/taaj.dfa
PATCH=$PORT_ROOT/ports/libpng/pngvalid-taaj.patch
port_fetch "$TARBALL" "https://download.sourceforge.net/libpng/libpng-$VERSION.tar.xz" "$SHA256" "libpng $VERSION's source"

# zconf.h as zlib itself is built (the Makefile's ZLIB_CFLAGS).
ZINC="-DZ_HAVE_UNISTD_H -I $PORT_ROOT/ports/zlib"
OPTIONS="-DPNG_ARM_NEON_OPT=0"
PARTS="png pngerror pngget pngmem pngpread pngread pngrio pngrtran pngrutil pngset pngtrans pngwio pngwrite pngwtran pngwutil"
SRC=$OUT/src
OBJ=$OUT/obj
headers=$(find "$PORT_ROOT/libc/include" -name '*.h' | sort)
stamp=$( (echo "$VERSION $ARCH $CFLAGS $LDFLAGS $OPTIONS $PORT_CC"; cat "$0" "$PORT_ROOT/tools/port-common.sh" "$DFA" "$PATCH" "$PORT_ROOT/ports/zlib/zlib.h" "$PORT_ROOT/ports/zlib/zconf.h" $headers) | sha256sum | cut -d' ' -f1)
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ]; then
    echo "build-libpng: taking the sources out into $OUT..."
    rm -rf "$SRC" "$OBJ" "$OUT/include" "$OUT/lib" "$OUT/.taaj-stamp"
    : > "$OUT/warnings.log"
    mkdir -p "$SRC" "$OBJ" "$OUT/include" "$OUT/lib"
    tar -xJf "$TARBALL" -C "$SRC" --strip-components=1
    patch -s --fuzz=0 -d "$SRC" -p1 < "$PATCH" || port_fail "the test program's patch does not apply"
    # pnglibconf.h, as scripts/pnglibconf.mak makes it.
    (cd "$SRC" \
        && awk -f scripts/options.awk out=pnglibconf.pre version=search pngconf.h scripts/pnglibconf.dfa pngusr.dfa "$DFA" > "$OUT/pnglibconf.log" 2>&1 \
        && awk -f scripts/options.awk out=pnglibconf.dfn pnglibconf.pre >> "$OUT/pnglibconf.log" 2>&1 \
        && echo '#include "pnglibconf.dfn"' > pnglibconf.c \
        && clang $CFLAGS $ZINC -E pnglibconf.c > pnglibconf.out \
        && awk -f scripts/dfn.awk out=pnglibconf.h pnglibconf.out >> "$OUT/pnglibconf.log" 2>&1) \
        || { tail -20 "$OUT/pnglibconf.log" >&2; port_fail "pnglibconf.h could not be made ($OUT/pnglibconf.log)"; }
    # The result against upstream's own default (scripts/
    # pnglibconf.h.prebuilt): different in exactly the readers taaj.dfa
    # takes out, and zlib's version (the prebuilt one is made without
    # zlib.h). Anything else - an option read wrongly, or a default
    # changed in a new release - stops the build.
    readers="TEXT hIST iTXt oFFs pCAL sCAL sPLT tEXt tIME zTXt"
    want=$( (for name in $readers; do
            echo "< #define PNG_READ_${name}_SUPPORTED"
            echo "> /*#undef PNG_READ_${name}_SUPPORTED*/"
        done
        echo "< #define PNG_ZLIB_VERNUM 0 /* unknown */"
        echo "> #define PNG_ZLIB_VERNUM 0x$(sed -n 's/^#define ZLIB_VERNUM 0x\([0-9a-f]*\).*/\1/p' "$PORT_ROOT/ports/zlib/zlib.h")") | sort)
    got=$(diff "$SRC/scripts/pnglibconf.h.prebuilt" "$SRC/pnglibconf.h" | grep '^[<>] ' | sort)
    [ "$got" = "$want" ] \
        || { diff "$SRC/scripts/pnglibconf.h.prebuilt" "$SRC/pnglibconf.h" >&2; port_fail "pnglibconf.h is not upstream's default less taaj.dfa's readers"; }
    cp "$SRC/png.h" "$SRC/pngconf.h" "$SRC/pnglibconf.h" "$OUT/include/"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

OBJECTS=
for part in $PARTS; do
    port_compile "$SRC/$part.c" "$OBJ/$part.o" $OPTIONS $ZINC -I "$SRC"
    OBJECTS="$OBJECTS $OBJ/$part.o"
done
port_archive "$OUT/lib/libpng.a" $OBJECTS

# The test: upstream's pngvalid (contrib/libtests/pngvalid.c: every
# colour type, depth, transform and reader checked against its own
# arithmetic) and pngunknown (each chunk kept, dropped or handed on as
# asked) built with their mains renamed, then the test itself with
# every warning an error. (pngtest.c is not used: it needs the chunk
# readers taaj.dfa leaves out, and is empty without them.)
port_compile "$SRC/contrib/libtests/pngvalid.c" "$OBJ/pngvalid.o" $OPTIONS $ZINC -I "$SRC" -Dmain=png_upstream_valid_main -w
port_compile "$SRC/contrib/libtests/pngunknown.c" "$OBJ/pngunknown.o" $OPTIONS $ZINC -I "$SRC" -Dmain=png_upstream_unknown_main -w
TEST=$PORT_ROOT/ports/libpng/libpng-test.c
if [ ! -f "$OBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$OBJ/test.o")" ]; then
    echo "  CC      libpng-test.c ($ARCH)"
    clang $TEST_CFLAGS $MAP -I "$OUT/include" $ZINC -I "$PORT_ROOT/tools" -c "$TEST" -o "$OBJ/test.o" \
        || port_fail "libpng-test.c did not compile"
fi
port_link "$OUT/libpng-test" "$OBJ/test.o" "$OBJ/pngvalid.o" "$OBJ/pngunknown.o" "$OUT/lib/libpng.a" "$ZLIB_A"
echo "build-libpng: $OUT/lib/libpng.a ($(wc -c < "$OUT/lib/libpng.a") bytes), $OUT/libpng-test ($(wc -c < "$OUT/libpng-test") bytes)"
