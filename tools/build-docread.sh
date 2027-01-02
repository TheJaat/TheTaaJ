#!/bin/sh
# build-docread.sh - docread, the .odt/.docx reader (ports/docread, K236's
# office part, office-docread-1), with expat (ports/expat) and minizip
# (ports/minizip), static for TheTaaJ.
#
#   usage: build-docread.sh ARCH OUT CFLAGS LDFLAGS LIBC_A LIBZ_A
#          build-docread.sh host OUT
#          build-docread.sh fuzz OUT
#          build-docread.sh host-lib OUT
#
#   ARCH     x86_64 or aarch64; host: the same sources for this machine,
#            with AddressSanitizer and UndefinedBehaviorSanitizer (the
#            host tests run it); fuzz: the libFuzzer target
#            (ports/docread/docread-fuzz.c) with both sanitizers;
#            host-lib: OUT/libdocread.a alone for this machine, without
#            them (wordgrinder-host links it)
#   OUT      where it is built: OUT/expat and OUT/minizip (the sources
#            taken from the releases), OUT/obj, and the results:
#            OUT/libdocread.a (docread, expat and minizip, for any C
#            program to link with zlib), OUT/docread (or
#            OUT/docread-fuzz)
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS; LIBC_A TheTaaJ's C library; LIBZ_A its
#            zlib (make zlib64: ports/zlib). The host and fuzz builds
#            compile ports/zlib themselves.
#
# The releases are downloaded once into host-tools/ (git ignores it),
# each checked against its SHA-256 every time (ports/expat/UPSTREAM,
# ports/minizip/UPSTREAM): expat 2.11.0, and zlib 1.3.2's release for
# its contrib/minizip - the same zlib as ports/zlib. Only the files
# built are taken out of them: expat's lib/ (five C files and their
# headers) and minizip's unzip.c, ioapi.c and ints.h - and its zip.c,
# not in libdocread.a (docread never writes an archive), which
# WordGrinder compiles from here (tools/build-wordgrinder.sh,
# wordgrinder-doc-1), so that one minizip serves both. The host needs
# clang, ld.lld and llvm-ar.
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
# TheTaaJ's flags without -Werror -Wall -Wextra and -ffreestanding (as
# build-sc.sh); docread's own file gets its warnings back below.
plain() {
    for word in $1; do
        case $word in -Werror | -Wall | -Wextra | -ffreestanding | -std=*) ;; *) printf '%s ' "$word" ;; esac
    done
}
ARCH=$1
OUT=$2
case $ARCH in
    x86_64 | aarch64)
        CFLAGS=$(plain "$(absolute "$3")")
        LDFLAGS=$(absolute "$4")
        LIBC_A=$(cd "$(dirname "$5")" && pwd)/$(basename "$5")
        LIBZ_A=$(cd "$(dirname "$6")" && pwd)/$(basename "$6")
        ;;
    host | fuzz | host-lib) ;;
    *) echo "build-docread: no such machine: $ARCH (x86_64, aarch64, host, host-lib or fuzz)" >&2; exit 2 ;;
esac

EXPAT_VERSION=2.11.0
EXPAT_SHA256=b3e3fcbb629e4d357a9cc0af5b146b85959bcf1cefe87e529d2c0a9234be737f
EXPAT_TARBALL=$ROOT/host-tools/expat-$EXPAT_VERSION.tar.gz
ZLIB_VERSION=1.3.2
ZLIB_SHA256=bb329a0a2cd0274d05519d61c667c062e06990d72e125ee2dfa8de64f0119d16
ZLIB_TARBALL=$ROOT/host-tools/zlib-$ZLIB_VERSION.tar.gz

for tool in clang ld.lld llvm-ar sha256sum curl; do
    command -v "$tool" > /dev/null || { echo "build-docread: no $tool on this host" >&2; exit 1; }
done

mkdir -p "$ROOT/host-tools" "$OUT"
OUT=$(cd "$OUT" && pwd)
exec 8> "$OUT/.build.lock"
flock 8

# fetch FILE URL SHA256 WHAT: downloaded once, one download at a time,
# and checked every time (build-sc.sh's).
fetch() {
    exec 9> "$1.lock"
    flock 9
    if [ ! -f "$1" ]; then
        echo "build-docread: downloading $(basename "$1")..."
        curl -sSfL -o "$1.part" "$2" \
            || { rm -f "$1.part"
                 echo "build-docread: the download failed (no network?): put $(basename "$1") (SHA-256 $3) at $1 to build without one" >&2
                 exit 1; }
        mv "$1.part" "$1"
    fi
    exec 9>&-
    echo "$3  $1" | sha256sum -c --quiet - \
        || { echo "build-docread: $1 is not $4 (its SHA-256 differs); remove it to download again" >&2; exit 1; }
}
fetch "$EXPAT_TARBALL" "https://github.com/libexpat/libexpat/releases/download/R_$(echo $EXPAT_VERSION | tr . _)/expat-$EXPAT_VERSION.tar.gz" "$EXPAT_SHA256" "expat $EXPAT_VERSION's source"
fetch "$ZLIB_TARBALL" "https://github.com/madler/zlib/releases/download/v$ZLIB_VERSION/zlib-$ZLIB_VERSION.tar.gz" "$ZLIB_SHA256" "zlib $ZLIB_VERSION's source (for minizip)"

# The sources, taken out again (and everything compiled again) when
# anything that shapes the build changes.
headers=
case $ARCH in host | fuzz | host-lib) ;; *) headers=$(find "$ROOT/libc/include" -name '*.h' | sort) ;; esac
stamp=$( (echo "$EXPAT_VERSION $ZLIB_VERSION $ARCH ${CFLAGS:-} ${LDFLAGS:-}"; cat "$0" "$ROOT/ports/expat/expat_config.h" $headers) | sha256sum | cut -d' ' -f1)
EXPAT=$OUT/expat
MZ=$OUT/minizip
OBJ=$OUT/obj
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ]; then
    echo "build-docread: taking the sources out into $OUT..."
    rm -rf "$EXPAT" "$MZ" "$OBJ" "$OUT/.taaj-stamp"
    : > "$OUT/warnings.log"
    mkdir -p "$EXPAT" "$MZ" "$OBJ"
    tar -xzf "$EXPAT_TARBALL" -C "$EXPAT" --strip-components=2 "expat-$EXPAT_VERSION/lib" "expat-$EXPAT_VERSION/COPYING"
    tar -xzf "$ZLIB_TARBALL" -C "$MZ" --strip-components=3 \
        "zlib-$ZLIB_VERSION/contrib/minizip/unzip.c" "zlib-$ZLIB_VERSION/contrib/minizip/unzip.h" \
        "zlib-$ZLIB_VERSION/contrib/minizip/ioapi.c" "zlib-$ZLIB_VERSION/contrib/minizip/ioapi.h" \
        "zlib-$ZLIB_VERSION/contrib/minizip/zip.c" "zlib-$ZLIB_VERSION/contrib/minizip/zip.h" "zlib-$ZLIB_VERSION/contrib/minizip/skipset.h" \
        "zlib-$ZLIB_VERSION/contrib/minizip/ints.h" "zlib-$ZLIB_VERSION/contrib/minizip/LICENSE.Info-Zip" \
        "zlib-$ZLIB_VERSION/contrib/minizip/MiniZip64_info.txt"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

MAP="-ffile-prefix-map=$OUT=. -ffile-prefix-map=$ROOT=."
SAN="-fsanitize=address,undefined -fno-sanitize-recover=undefined"
# The host's own clang for the sanitizers and libFuzzer: the project's
# LLVM, which the Makefile puts first on PATH, has no runtimes for them
# (as vplay-fuzz).
HOSTCC=${DOCREAD_HOSTCC:-/usr/bin/clang}
[ -x "$HOSTCC" ] || HOSTCC=clang
case $ARCH in
    host) cc() { "$HOSTCC" -O1 -g $SAN $MAP "$@"; } ;;
    fuzz) cc() { "$HOSTCC" -O1 -g $SAN -fsanitize=fuzzer-no-link $MAP "$@"; } ;;
    host-lib) cc() { "$HOSTCC" -D_DEFAULT_SOURCE -O2 -g0 $MAP "$@"; } ;;
    *) cc() { clang $CFLAGS $MAP "$@"; } ;;
esac
compile() { # SOURCE OBJECT FLAGS...
    source=$1 object=$2
    shift 2
    if [ ! -f "$object" ] || [ "$source" -nt "$object" ]; then
        echo "  CC      $(basename "$source") (docread, $ARCH)"
        cc "$@" -c "$source" -o "$object" 2>> "$OUT/warnings.log" \
            || { tail -n 20 "$OUT/warnings.log" >&2; echo "build-docread: $source did not compile" >&2; exit 1; }
    fi
}

ZINC="-I $ROOT/ports/zlib -DZ_HAVE_UNISTD_H"
# expat: its library's files as its Makefile.am lists them, with the
# arc4random_buf entropy source (ports/expat/expat_config.h).
for part in xmlparse xmltok xmlrole xcs random_arc4random_buf; do
    compile "$EXPAT/$part.c" "$OBJ/expat-$part.o" -std=c99 -DHAVE_EXPAT_CONFIG_H -I "$ROOT/ports/expat" -I "$EXPAT" -w
done
# minizip: reading only, no decryption (NOUNCRYPT: an encrypted entry is
# refused), the 32-bit stdio calls (IOAPI_NO_64: docread hands minizip
# its own memory functions, so docread never calls them; WordGrinder's
# unzOpen and zipOpen, linking this library, do).
for part in unzip ioapi; do
    compile "$MZ/$part.c" "$OBJ/mz-$part.o" -std=gnu99 -DNOUNCRYPT -DIOAPI_NO_64 $ZINC -I "$MZ" -w
done
# docread itself, with every warning, as an error.
compile "$ROOT/ports/docread/docread.c" "$OBJ/docread.o" -std=gnu99 -Wall -Wextra -Werror -include "$ROOT/ports/expat/expat_config.h" -I "$EXPAT" -I "$MZ" $ZINC
LIB_OBJS="$OBJ/docread.o $OBJ/expat-xmlparse.o $OBJ/expat-xmltok.o $OBJ/expat-xmlrole.o $OBJ/expat-xcs.o $OBJ/expat-random_arc4random_buf.o $OBJ/mz-unzip.o $OBJ/mz-ioapi.o"
if [ ! -f "$OUT/libdocread.a" ] || [ -n "$(find $LIB_OBJS -newer "$OUT/libdocread.a")" ]; then
    rm -f "$OUT/libdocread.a.new"
    llvm-ar rcsD "$OUT/libdocread.a.new" $LIB_OBJS
    mv "$OUT/libdocread.a.new" "$OUT/libdocread.a"
fi

# host-lib: the library alone, without the sanitizers, for a program of
# this machine's that links it (WordGrinder's, wordgrinder-doc-1).
[ "$ARCH" = host-lib ] && { echo "build-docread: $OUT/libdocread.a"; exit 0; }

case $ARCH in
    host | fuzz)
        LIBZ_A=$OUT/libz.a
        for part in adler32 compress crc32 deflate gzclose gzlib gzread gzwrite infback inffast inflate inftrees trees uncompr zutil; do
            compile "$ROOT/ports/zlib/$part.c" "$OBJ/z-$part.o" -DZ_HAVE_UNISTD_H -I "$ROOT/ports/zlib" -w
        done
        if [ ! -f "$LIBZ_A" ] || [ -n "$(find "$OBJ" -name 'z-*.o' -newer "$LIBZ_A")" ]; then
            rm -f "$LIBZ_A.new"
            llvm-ar rcsD "$LIBZ_A.new" "$OBJ"/z-*.o
            mv "$LIBZ_A.new" "$LIBZ_A"
        fi
        ;;
esac

if [ "$ARCH" = fuzz ]; then
    compile "$ROOT/ports/docread/docread-fuzz.c" "$OBJ/docread-fuzz.o" -std=gnu99 -Wall -Wextra -Werror -I "$ROOT/ports/docread" $ZINC
    program=$OUT/docread-fuzz
    echo "  LD      docread-fuzz"
    "$HOSTCC" $SAN -fsanitize=fuzzer -o "$program.new" "$OBJ/docread-fuzz.o" "$OUT/libdocread.a" "$LIBZ_A"
    mv "$program.new" "$program"
    echo "build-docread: $program"
    exit 0
fi

compile "$ROOT/ports/docread/main.c" "$OBJ/main.o" -std=gnu99 -Wall -Wextra -Werror -I "$ROOT/ports/docread"
program=$OUT/docread
if [ ! -f "$program" ] || [ -n "$(find "$OBJ/main.o" "$OUT/libdocread.a" "$LIBZ_A" ${LIBC_A:-} -newer "$program" 2> /dev/null)" ]; then
    echo "  LD      docread ($ARCH)"
    if [ "$ARCH" = host ]; then
        "$HOSTCC" $SAN -o "$program.new" "$OBJ/main.o" "$OUT/libdocread.a" "$LIBZ_A"
    else
        ld.lld $LDFLAGS --gc-sections "$OBJ/main.o" "$OUT/libdocread.a" "$LIBZ_A" "$LIBC_A" -o "$program.new"
    fi
    mv "$program.new" "$program"
fi
echo "build-docread: $program ($(wc -c < "$program") bytes)"
