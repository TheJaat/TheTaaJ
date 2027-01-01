#!/bin/sh
# build-sc.sh - sc, the spreadsheet calculator (ports/sc, K236's office
# part, office-1), and the curses it draws with, PDCursesMod's VT port
# (ports/pdcurses), built static for TheTaaJ.
#
#   usage: build-sc.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#          build-sc.sh host OUT
#
#   ARCH     x86_64 or aarch64; or host: the same sources, patches and
#            options built for the machine this runs on (Linux, its own
#            libc), for sc-host-test - what TheTaaJ's sc does is
#            checked against it
#   OUT      where it is built: OUT/pdcurses (the library's tree, as
#            ports/pdcurses/patches leave it), OUT/sc-src (sc's, with
#            ports/sc/patches), OUT/obj, and the results: OUT/libpdcurses.a,
#            OUT/sc and OUT/psc (sc's importer: a table of words and
#            numbers, a CSV for one, made into an sc file)
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS; LIBC_A TheTaaJ's C library
#
# The two releases are downloaded once into host-tools/ (git ignores it),
# each checked against its SHA-256 every time (ports/sc/UPSTREAM and
# ports/pdcurses/UPSTREAM say where from). Neither has a build TheTaaJ
# can use as it stands - sc's ./configure compiles and runs test
# programs, PDCursesMod's Makefile is GNU make for the host - so this
# script is their build: the same files and the same definitions their
# own builds would choose for a POSIX system with PDCurses (ports/sc's
# compat.h is what sc's configure writes there). The host needs clang,
# ld.lld, llvm-ar and bison (sc's grammar, gram.y, is yacc's).
#
# Everything is compiled again when a patch, compat.h, this script,
# the flags or libc's headers change (sc and PDCursesMod are 34,000
# lines: a few seconds); otherwise nothing is, and a program is linked
# again only if libc.a is newer than it.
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
# TheTaaJ's flags without -Werror -Wall -Wextra (TheTaaJ's own code's:
# sc is 2002's C, cleaned of -Wall's warnings by its maintainer but not
# of -Wextra's) and -ffreestanding (it also means -fno-builtin: every
# memcpy a call). Both are hosted programs; libc's headers are the same
# either way (-nostdlibinc and -isystem stay). -std=c11 stays.
plain() {
    for word in $1; do
        case $word in -Werror | -Wall | -Wextra | -ffreestanding) ;; *) printf '%s ' "$word" ;; esac
    done
}
ARCH=$1
OUT=$2
case $ARCH in
    x86_64 | aarch64)
        CFLAGS=$(plain "$(absolute "$3")")
        LDFLAGS=$(absolute "$4")
        LIBC_A=$(cd "$(dirname "$5")" && pwd)/$(basename "$5")
        ;;
    host) ;;
    *) echo "build-sc: no such machine: $ARCH (x86_64, aarch64, or host)" >&2; exit 2 ;;
esac

SC_VERSION=7.16_1.2.0
SC_SHA256=c53285a6a6f30d37e0bab21563e3e2c5c01ee62da63efeb2219029cde1c01ace
SC_TARBALL=$ROOT/host-tools/sc-$SC_VERSION.tar.gz
PDC_VERSION=4.5.4
PDC_SHA256=d5efc7f2b7107abe382bdf8bac0a9bfd8e716facbca2bb9cf12dfeb8e1122c4b
PDC_TARBALL=$ROOT/host-tools/PDCursesMod-$PDC_VERSION.tar.gz

for tool in clang ld.lld llvm-ar bison sha256sum curl; do
    command -v "$tool" > /dev/null || { echo "build-sc: no $tool on this host" >&2; exit 1; }
done

mkdir -p "$ROOT/host-tools" "$OUT"
OUT=$(cd "$OUT" && pwd)
# One build of this directory at a time, as the other ports'.
exec 8> "$OUT/.build.lock"
flock 8

# fetch FILE URL SHA256 WHAT: downloaded once, one download at a time,
# and checked every time (build-mesa.sh's).
fetch() {
    exec 9> "$1.lock"
    flock 9
    if [ ! -f "$1" ]; then
        echo "build-sc: downloading $(basename "$1")..."
        curl -sSfL -o "$1.part" "$2" \
            || { rm -f "$1.part"
                 echo "build-sc: the download failed (no network?): put $(basename "$1") (SHA-256 $3) at $1 to build without one" >&2
                 exit 1; }
        mv "$1.part" "$1"
    fi
    exec 9>&-
    echo "$3  $1" | sha256sum -c --quiet - \
        || { echo "build-sc: $1 is not $4 (its SHA-256 differs); remove it to download again" >&2; exit 1; }
}
fetch "$SC_TARBALL" "https://github.com/n-t-roff/sc/archive/refs/tags/$SC_VERSION.tar.gz" "$SC_SHA256" "sc $SC_VERSION's source"
fetch "$PDC_TARBALL" "https://github.com/Bill-Gray/PDCursesMod/archive/refs/tags/v$PDC_VERSION.tar.gz" "$PDC_SHA256" "PDCursesMod $PDC_VERSION's source"

# The trees, changed for TheTaaJ by the ports' patches, in order; made
# again, and everything compiled again, when anything that shapes them
# changes.
# For TheTaaJ that is also the flags and libc's headers (a header
# changed, an object may differ).
headers=
[ "$ARCH" = host ] || headers=$(find "$ROOT/libc/include" -name '*.h' | sort)
stamp=$( (echo "$SC_VERSION $PDC_VERSION $ARCH ${CFLAGS:-} ${LDFLAGS:-}"; cat "$ROOT"/ports/pdcurses/patches/*.patch \
    "$ROOT/ports/sc/compat.h" "$0" $headers; cat "$ROOT"/ports/sc/patches/*.patch 2> /dev/null || true) | sha256sum | cut -d' ' -f1)
PDC=$OUT/pdcurses
SC=$OUT/sc-src
OBJ=$OUT/obj
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ]; then
    echo "build-sc: making the trees in $OUT..."
    rm -rf "$PDC" "$SC" "$OBJ" "$OUT/.taaj-stamp"
    : > "$OUT/warnings.log"
    mkdir -p "$PDC" "$SC" "$OBJ"
    tar -xzf "$PDC_TARBALL" -C "$PDC" --strip-components=1
    tar -xzf "$SC_TARBALL" -C "$SC" --strip-components=1
    for patch in "$ROOT"/ports/pdcurses/patches/*.patch; do
        patch -p1 -s -d "$PDC" < "$patch" || { echo "build-sc: $patch does not apply" >&2; exit 1; }
    done
    for patch in "$ROOT"/ports/sc/patches/*.patch; do
        [ -f "$patch" ] || continue
        patch -p1 -s -d "$SC" < "$patch" || { echo "build-sc: $patch does not apply" >&2; exit 1; }
    done
    cp "$ROOT/ports/sc/compat.h" "$SC/compat.h"
    # sc's grammar: yacc's parser and token header (Makefile.in's gram.c
    # and y.tab.h), and the two tables of its words sed makes from it.
    (cd "$SC" && bison -y -d gram.y 2> "$OUT/bison.log" && mv y.tab.c gram.c \
        && sed -f eres.sed < gram.y > experres.h && sed -f sres.sed < gram.y > statres.h) \
        || { cat "$OUT/bison.log" >&2; echo "build-sc: bison could not make sc's parser" >&2; exit 1; }
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

# The compiler: clang, for TheTaaJ with its flags and libc's headers;
# for the host with the host's. The prefix map takes this machine's
# directories out of __FILE__ (asserts keep it).
MAP="-ffile-prefix-map=$OUT=. -ffile-prefix-map=$ROOT=."
if [ "$ARCH" = host ]; then
    cc() { clang -std=c11 -D_DEFAULT_SOURCE -D_XOPEN_SOURCE=700 -O2 -g0 $MAP "$@"; }
else
    cc() { clang $CFLAGS $MAP "$@"; }
fi
# PDCursesMod's options: the VT port (vt/: xterm's and ANSI's control
# sequences, the terminal's own size, keys read with termios and
# select); narrow characters (sc 7.16 is), and chtype 32 bits wide
# (CHTYPE_32): sc keeps attributes in an int, and in the 64-bit default
# A_STANDOUT is bit 37 - sc's cell cursor, drawn in standout, came out
# plain (office-1's Bugs, 1).
PDC_DEFS="-DCHTYPE_32"
# sc's definitions: what its ./configure finds with PDCurses on a POSIX
# libc (HAVE_*: isfinite, stdbool.h, keyname, attr_t and attr_get,
# fixterm and resetterm; no strlcpy or strlcat in TheTaaJ's libc - nor
# glibc's before 2.38 - so sc's own, compat.c, as configure decides),
# and Makefile.in's for each file: locale-aware numbers (USELOCALE),
# POSIX signals (SIGVOID) and regular expressions (REGCOMP), PDCurses's
# missing notimeout (NONOTIMEOUT), the pager for help ("less", which
# TheTaaJ has), the backup name, a 10 KiB field, and where the tutorial
# is put (/share/sc on TheTaaJ's disks).
SC_DEFS="-DHAVE_ISFINITE -DHAVE_STDBOOL_H -DHAVE_CURSES_KEYNAME -DHAVE_ATTR_T -DHAVE_ATTR_GET -DHAVE_FIXTERM -DHAVE_RESETTERM"
SC_DEFS="$SC_DEFS -DFBUFLEN=10240 -DUSELOCALE -DSIGVOID -DREGCOMP -DNONOTIMEOUT"
# The compilers' warnings go to OUT/warnings.log (emptied when the trees
# are made again), not to the screen and never fatal: this is 2002's
# code, cleaned for -Wall by its maintainer, not for TheTaaJ's -Wextra
# -Werror - a patch only for a warning that is a fault (office-1's
# Bugs, 1 was one). PDCursesMod is compiled with -w: its VT port is
# not ours to clean either.
compile() { # SOURCE OBJECT FLAGS...
    source=$1 object=$2
    shift 2
    if [ ! -f "$object" ]; then
        echo "  CC      $(basename "$source") (sc, $ARCH)"
        cc "$@" -c "$source" -o "$object" 2>> "$OUT/warnings.log" \
            || { tail -n 20 "$OUT/warnings.log" >&2; echo "build-sc: $source did not compile" >&2; exit 1; }
    fi
}

# PDCursesMod: the portable core (pdcurses/) and the VT port (vt/), as
# common/libobjs.mif lists them.
# _POSIX_C_SOURCE: getch.c times its waits with clock_gettime only if
# it is defined - else ftime and sys/timeb.h, which TheTaaJ's libc has
# not (POSIX dropped them); libc's headers ask for no such macro.
for source in "$PDC"/pdcurses/*.c "$PDC"/vt/*.c; do
    compile "$source" "$OBJ/pdc-$(basename "$source" .c).o" $PDC_DEFS -D_POSIX_C_SOURCE=200809L -I "$PDC" -w
done
if [ ! -f "$OUT/libpdcurses.a" ] || [ -n "$(find "$OBJ" -name 'pdc-*.o' -newer "$OUT/libpdcurses.a")" ]; then
    rm -f "$OUT/libpdcurses.a.new"
    llvm-ar rcsD "$OUT/libpdcurses.a.new" "$OBJ"/pdc-*.o
    mv "$OUT/libpdcurses.a.new" "$OUT/libpdcurses.a"
fi

# sc: Makefile.in's OBJS, each with its own definitions.
SC_PARTS="abbrev cmds color crypt format frame gram help interp lex pipe range sc screen sort version vi vmtbl xmalloc compat"
for part in $SC_PARTS; do
    case $part in
        abbrev | sc) set -- '-DDFLT_PAGER="less"' '-DSAVENAME="SC.SAVE"' ;;
        lex) set -- '-DLIBDIR="/share/sc"' ;;
        *) set -- ;;
    esac
    compile "$SC/$part.c" "$OBJ/sc-$part.o" "$@" $PDC_DEFS $SC_DEFS -I "$SC" -I "$PDC" -Wall -Wno-unused-result
done
# psc: psc.c with vmtbl.c and xmalloc.c built again for it (-DPSC),
# and version.c.
compile "$SC/psc.c" "$OBJ/psc.o" $SC_DEFS -I "$SC" -I "$PDC" $PDC_DEFS -Wall
compile "$SC/vmtbl.c" "$OBJ/psc-vmtbl.o" -DPSC $SC_DEFS -I "$SC" -I "$PDC" $PDC_DEFS -Wall
compile "$SC/xmalloc.c" "$OBJ/psc-xmalloc.o" -DPSC $SC_DEFS -I "$SC" -I "$PDC" $PDC_DEFS -Wall

link() { # PROGRAM OBJECTS...
    program=$1
    shift
    if [ -f "$program" ] && [ -z "$(find "$@" ${LIBC_A:-} -newer "$program" 2> /dev/null)" ]; then
        return
    fi
    echo "  LD      $(basename "$program") ($ARCH)"
    if [ "$ARCH" = host ]; then
        clang -o "$program.new" "$@" -lm
    else
        ld.lld $LDFLAGS "$@" "$LIBC_A" -o "$program.new"
    fi
    mv "$program.new" "$program"
}
objects=
for part in $SC_PARTS; do objects="$objects $OBJ/sc-$part.o"; done
link "$OUT/sc" $objects "$OUT/libpdcurses.a"
link "$OUT/psc" "$OBJ/psc.o" "$OBJ/psc-vmtbl.o" "$OBJ/psc-xmalloc.o" "$OBJ/sc-version.o"
cp "$SC/tutorial.sc" "$OUT/tutorial.sc"
echo "build-sc: $OUT/sc ($(wc -c < "$OUT/sc") bytes) and $OUT/psc ($(wc -c < "$OUT/psc") bytes)"
