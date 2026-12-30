#!/bin/sh
# build-wordgrinder.sh - WordGrinder 0.8, a word processor for the
# terminal (ports/wordgrinder, K236's office part, office-wg-1), over
# PDCursesMod's VT port built for wide characters and UTF-8
# (ports/pdcurses), built static for TheTaaJ.
#
#   usage: build-wordgrinder.sh ARCH OUT CFLAGS LDFLAGS LIBC_A LIBZ_A
#          build-wordgrinder.sh host OUT
#
#   ARCH     x86_64 or aarch64; or host: the same sources, patches and
#            options built for the machine this runs on (Linux, its own
#            libc), for WordGrinder's own test suite and for
#            wordgrinder64-test, which reads what TheTaaJ's saved with it
#   OUT      where it is built: OUT/pdcurses (PDCursesMod's tree, as
#            ports/pdcurses/patches leave it), OUT/wg-src (WordGrinder's,
#            with ports/wordgrinder/patches), OUT/obj, and the results:
#            OUT/libpdcursesw.a and OUT/wordgrinder
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS; LIBC_A TheTaaJ's C library; LIBZ_A its
#            zlib (make zlib64: ports/zlib). The host build compiles
#            ports/zlib itself, so it needs no zlib of the host's.
#
# The two releases are downloaded once into host-tools/ (git ignores
# it), each checked against its SHA-256 every time (ports/wordgrinder/
# UPSTREAM and ports/pdcurses/UPSTREAM say where from); the PDCursesMod
# release is the one build-sc.sh uses. WordGrinder's own build is a Lua
# script writing a ninja file from pkg-config's answers for the host -
# nothing TheTaaJ can answer - so this script is its build: build.lua's
# list of files and its flags for the "static" curses build with the
# built-in Lua 5.1, lpeg, LuaBitOp and uthash, written out here - and
# with zlib 1.3.2's minizip and docread's library (tools/build-docread.sh
# builds them into OUT/docread) in place of the bundled minizip 1.01e, so
# that WordGrinder imports Word files through docread (patches/03,
# wordgrinder-doc-1). Like upstream, it first compiles the built-in Lua for the host
# and runs tools/multibin2c.lua with it: WordGrinder's Lua program
# (src/lua, 50 files) becomes a C table compiled into the binary, as
# text - nothing in it depends on the machine it was made on. The host
# needs clang, ld.lld and llvm-ar.
#
# Everything is compiled again when a patch, this script, the flags or
# libc's headers change (about 45,000 lines of C: seconds); otherwise
# nothing is, and wordgrinder is linked again only if libc.a or libz.a
# is newer than it.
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
# TheTaaJ's flags without -Werror -Wall -Wextra (TheTaaJ's own code's,
# not a port's) and -ffreestanding (it also means -fno-builtin); as
# build-sc.sh. -std=c11 is replaced by build.lua's gnu99 below.
plain() {
    for word in $1; do
        case $word in -Werror | -Wall | -Wextra | -ffreestanding | -std=*) ;; *) printf '%s ' "$word" ;; esac
    done
}
ARCH=$1
OUT=$2
# As given, for tools/build-docread.sh (which takes them so itself).
GIVEN_CFLAGS=${3:-} GIVEN_LDFLAGS=${4:-} GIVEN_LIBC_A=${5:-} GIVEN_LIBZ_A=${6:-}
case $ARCH in
    x86_64 | aarch64)
        CFLAGS=$(plain "$(absolute "$3")")
        LDFLAGS=$(absolute "$4")
        LIBC_A=$(cd "$(dirname "$5")" && pwd)/$(basename "$5")
        LIBZ_A=$(cd "$(dirname "$6")" && pwd)/$(basename "$6")
        ;;
    host) ;;
    *) echo "build-wordgrinder: no such machine: $ARCH (x86_64, aarch64, or host)" >&2; exit 2 ;;
esac

WG_VERSION=0.8
WG_SHA256=856cbed2b4ccd5127f61c4997a30e642d414247970f69932f25b4b5a81b18d3f
WG_TARBALL=$ROOT/host-tools/wordgrinder-$WG_VERSION.tar.gz
PDC_VERSION=4.5.4
PDC_SHA256=d5efc7f2b7107abe382bdf8bac0a9bfd8e716facbca2bb9cf12dfeb8e1122c4b
PDC_TARBALL=$ROOT/host-tools/PDCursesMod-$PDC_VERSION.tar.gz

for tool in clang ld.lld llvm-ar sha256sum curl; do
    command -v "$tool" > /dev/null || { echo "build-wordgrinder: no $tool on this host" >&2; exit 1; }
done

mkdir -p "$ROOT/host-tools" "$OUT"
OUT=$(cd "$OUT" && pwd)
# One build of this directory at a time, as the other ports'.
exec 8> "$OUT/.build.lock"
flock 8

# fetch FILE URL SHA256 WHAT: downloaded once, one download at a time,
# and checked every time (build-sc.sh's).
fetch() {
    exec 9> "$1.lock"
    flock 9
    if [ ! -f "$1" ]; then
        echo "build-wordgrinder: downloading $(basename "$1")..."
        curl -sSfL -o "$1.part" "$2" \
            || { rm -f "$1.part"
                 echo "build-wordgrinder: the download failed (no network?): put $(basename "$1") (SHA-256 $3) at $1 to build without one" >&2
                 exit 1; }
        mv "$1.part" "$1"
    fi
    exec 9>&-
    echo "$3  $1" | sha256sum -c --quiet - \
        || { echo "build-wordgrinder: $1 is not $4 (its SHA-256 differs); remove it to download again" >&2; exit 1; }
}
fetch "$WG_TARBALL" "https://github.com/davidgiven/wordgrinder/archive/refs/tags/$WG_VERSION.tar.gz" "$WG_SHA256" "WordGrinder $WG_VERSION's source"
fetch "$PDC_TARBALL" "https://github.com/Bill-Gray/PDCursesMod/archive/refs/tags/v$PDC_VERSION.tar.gz" "$PDC_SHA256" "PDCursesMod $PDC_VERSION's source"

# The trees, changed for TheTaaJ by the ports' patches, in order; made
# again, and everything compiled again, when anything that shapes them
# changes - for TheTaaJ also the flags and libc's headers.
headers=
[ "$ARCH" = host ] || headers=$(find "$ROOT/libc/include" -name '*.h' | sort)
stamp=$( (echo "$WG_VERSION $PDC_VERSION $ARCH ${CFLAGS:-} ${LDFLAGS:-}"; cat "$ROOT"/ports/pdcurses/patches/*.patch \
    "$ROOT"/ports/wordgrinder/patches/*.patch "$0" "$ROOT/tools/build-docread.sh" "$ROOT/ports/docread/docread.h" $headers) | sha256sum | cut -d' ' -f1)
PDC=$OUT/pdcurses
WG=$OUT/wg-src
OBJ=$OUT/obj
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ]; then
    echo "build-wordgrinder: making the trees in $OUT..."
    rm -rf "$PDC" "$WG" "$OBJ" "$OUT/.taaj-stamp" "$OUT/lua"
    : > "$OUT/warnings.log"
    mkdir -p "$PDC" "$WG" "$OBJ"
    tar -xzf "$PDC_TARBALL" -C "$PDC" --strip-components=1
    tar -xzf "$WG_TARBALL" -C "$WG" --strip-components=1
    for patch in "$ROOT"/ports/pdcurses/patches/*.patch; do
        patch -p1 -s -d "$PDC" < "$patch" || { echo "build-wordgrinder: $patch does not apply" >&2; exit 1; }
    done
    for patch in "$ROOT"/ports/wordgrinder/patches/*.patch; do
        patch -p1 -s -d "$WG" < "$patch" || { echo "build-wordgrinder: $patch does not apply" >&2; exit 1; }
    done
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

# WordGrinder's Lua program as a C table (build.lua's luascripts rule),
# made by its own tool run on the built-in Lua compiled for this host
# (the Makefile's "Bootstrapping build"). The order is build.lua's: the
# files are run in it.
LUA_FILES="_prologue events main xml utils redraw settings document forms ui browser html margin xpattern fileio
    export export/text export/html export/latex export/troff export/opendocument export/markdown
    import import/html import/text import/opendocument import/markdown import/docx navigate
    addons/goto addons/autosave addons/docsetman addons/scrapbook addons/statusbar_charstyle
    addons/statusbar_pagecount addons/statusbar_position addons/statusbar_wordcount addons/debug
    addons/look-and-feel addons/keymapoverride addons/smartquotes addons/undo addons/spillchocker
    addons/templates addons/directories addons/recents menu cli lunamark/util lunamark/entities lunamark/markdown"
if [ ! -x "$OUT/lua" ]; then
    echo "  HOSTCC  lua (to make WordGrinder's script table)"
    clang -o "$OUT/lua" -O -w "$WG"/src/c/emu/lua-5.1.5/*.c "$WG/src/c/emu/tmpnam.c" -lm -DLUA_USE_EMU_TMPNAM
fi
if [ ! -f "$OBJ/luascripts.c" ]; then
    set --
    for file in $LUA_FILES; do set -- "$@" "src/lua/$file.lua"; done
    (cd "$WG" && "$OUT/lua" tools/multibin2c.lua script_table "$@") > "$OBJ/luascripts.c.new"
    mv "$OBJ/luascripts.c.new" "$OBJ/luascripts.c"
fi

# The compiler: clang, for TheTaaJ with its flags and libc's headers;
# for the host with the host's. The prefix map takes this machine's
# directories out of __FILE__.
MAP="-ffile-prefix-map=$OUT=. -ffile-prefix-map=$ROOT=."
if [ "$ARCH" = host ]; then
    # _DEFAULT_SOURCE: glibc hides usleep (PDCurses's napms) under
    # _POSIX_C_SOURCE alone; TheTaaJ's headers never hide it.
    cc() { clang -D_DEFAULT_SOURCE -O2 -g0 $MAP "$@"; }
else
    cc() { clang $CFLAGS $MAP "$@"; }
fi
# PDCursesMod's options: the VT port; wide characters (PDC_WIDE: get_wch
# and characters past 255, which WordGrinder needs) and UTF-8 whatever
# the locale says (PDC_FORCE_UTF8: TheTaaJ's terminal is UTF-8, and its
# libc's locale has no say in what curses sends). The default 64-bit
# chtype: with CHTYPE_32 a wide character is cut to 16 bits (curses.h),
# and WordGrinder is fixed instead to keep attributes in attr_t
# (patches/01). sc's build of the same library (build-sc.sh) is narrow
# and separate: libpdcurses.a there, libpdcursesw.a here.
PDC_DEFS="-DPDC_WIDE -DPDC_FORCE_UTF8"
# PDCursesMod's asserts stay on, as its own build has them (and sc's):
# WordGrinder without a screen (--lua, its own tests) no longer calls
# curses (patches/01), and what the terminal sends is checked, not
# asserted (ports/pdcurses's 03 patch).
# build.lua's flags for the static curses build: the version and file
# format (the Makefile's), no encryption in minizip, its own wcwidth
# (EMULATED_WCWIDTH: TheTaaJ's libc has a wcwidth, but WordGrinder's
# table is the one its layout was tested with), the built-in Lua with
# its tmpnam (LUA_USE_EMU_TMPNAM: no LUA_USE_POSIX, so no io.popen -
# WordGrinder never runs a program), and the -Os -DNDEBUG of a release.
WG_DEFS="-DVERSION=\"$WG_VERSION\" -DFILEFORMAT=8 -DNOUNCRYPT -DNOCRYPT -DEMULATED_WCWIDTH -DWINSHIM -DLUA_USE_EMU_TMPNAM -DARCH=\"unix\""
# One minizip for WordGrinder and docread (wordgrinder-doc-1): zlib
# 1.3.2's, the one libdocread.a holds (its unzip.c and ioapi.c; zip.c
# compiled here from the same tree), not WordGrinder's bundled 1.01e -
# whose unzOpen and the rest clashed with libdocread.a's at the link.
DR=$OUT/docread
if [ "$ARCH" = host ]; then
    "$ROOT/tools/build-docread.sh" host-lib "$DR" > /dev/null
else
    "$ROOT/tools/build-docread.sh" "$ARCH" "$DR" "$GIVEN_CFLAGS" "$GIVEN_LDFLAGS" "$GIVEN_LIBC_A" "$GIVEN_LIBZ_A" > /dev/null
fi
WG_INCS="-I $WG/src/c -I $WG/src/c/emu/lua-5.1.5 -I $WG/src/c/emu/luabitop -I $WG/src/c/emu/uthash -I $DR/minizip -I $ROOT/ports/docread -I $WG/src/c/emu/lpeg"
ZINC="-I $ROOT/ports/zlib -DZ_HAVE_UNISTD_H" # zlib.h as ZLIB_CFLAGS says it
# The compilers' warnings go to OUT/warnings.log (emptied when the trees
# are made again), never fatal - as build-sc.sh. PDCursesMod with -w.
compile() { # SOURCE OBJECT FLAGS...
    source=$1 object=$2
    shift 2
    if [ ! -f "$object" ]; then
        echo "  CC      $(basename "$source") (wordgrinder, $ARCH)"
        cc "$@" -c "$source" -o "$object" 2>> "$OUT/warnings.log" \
            || { tail -n 20 "$OUT/warnings.log" >&2; echo "build-wordgrinder: $source did not compile" >&2; exit 1; }
    fi
}

# PDCursesMod: the core and the VT port (build-sc.sh's list and its
# _POSIX_C_SOURCE, for clock_gettime).
for source in "$PDC"/pdcurses/*.c "$PDC"/vt/*.c; do
    compile "$source" "$OBJ/pdc-$(basename "$source" .c).o" $PDC_DEFS -D_POSIX_C_SOURCE=200809L -I "$PDC" -w
done
if [ ! -f "$OUT/libpdcursesw.a" ] || [ -n "$(find "$OBJ" -name 'pdc-*.o' -newer "$OUT/libpdcursesw.a")" ]; then
    rm -f "$OUT/libpdcursesw.a.new"
    llvm-ar rcsD "$OUT/libpdcursesw.a.new" "$OBJ"/pdc-*.o
    mv "$OUT/libpdcursesw.a.new" "$OUT/libpdcursesw.a"
fi

# WordGrinder: build.lua's files for the curses frontend with the
# built-in libraries, in its order.
WG_SOURCES="src/c/utils.c src/c/filesystem.c src/c/zip.c src/c/main.c src/c/lua.c src/c/word.c src/c/screen.c
    src/c/emu/wcwidth.c src/c/emu/luabitop/lua-bitop.c
    src/c/emu/lua-5.1.5/lapi.c src/c/emu/lua-5.1.5/lauxlib.c src/c/emu/lua-5.1.5/lbaselib.c src/c/emu/lua-5.1.5/lcode.c
    src/c/emu/lua-5.1.5/ldblib.c src/c/emu/lua-5.1.5/ldebug.c src/c/emu/lua-5.1.5/ldo.c src/c/emu/lua-5.1.5/ldump.c
    src/c/emu/lua-5.1.5/lfunc.c src/c/emu/lua-5.1.5/lgc.c src/c/emu/lua-5.1.5/linit.c src/c/emu/lua-5.1.5/liolib.c
    src/c/emu/lua-5.1.5/llex.c src/c/emu/lua-5.1.5/lmathlib.c src/c/emu/lua-5.1.5/lmem.c src/c/emu/lua-5.1.5/loadlib.c
    src/c/emu/lua-5.1.5/lobject.c src/c/emu/lua-5.1.5/lopcodes.c src/c/emu/lua-5.1.5/loslib.c src/c/emu/lua-5.1.5/lparser.c
    src/c/emu/lua-5.1.5/lstate.c src/c/emu/lua-5.1.5/lstring.c src/c/emu/lua-5.1.5/lstrlib.c src/c/emu/lua-5.1.5/ltable.c
    src/c/emu/lua-5.1.5/ltablib.c src/c/emu/lua-5.1.5/ltm.c src/c/emu/lua-5.1.5/lundump.c src/c/emu/lua-5.1.5/lvm.c
    src/c/emu/lua-5.1.5/lzio.c src/c/emu/lua-5.1.5/winshim.c src/c/emu/tmpnam.c
    src/c/arch/unix/cursesw/dpy.c
    src/c/emu/lpeg/lpvm.c src/c/emu/lpeg/lpcap.c src/c/emu/lpeg/lptree.c src/c/emu/lpeg/lpcode.c src/c/emu/lpeg/lpprint.c"
objects=
for source in $WG_SOURCES "$OBJ/luascripts.c"; do
    case $source in /*) path=$source ;; *) path=$WG/$source ;; esac
    object=$OBJ/wg-$(echo "$source" | sed 's|.*/src/c/||; s|^src/c/||; s|.*/obj/||; s|/|-|g; s|\.c$|.o|')
    compile "$path" "$object" -std=gnu99 -Os -DNDEBUG -ffunction-sections -fdata-sections \
        -Werror=implicit-function-declaration -Wall -Wno-unused-function $WG_DEFS $WG_INCS $ZINC $PDC_DEFS -I "$PDC"
    objects="$objects $object"
done
# minizip's zip.c, as libdocread.a's unzip.c and ioapi.c are built.
compile "$DR/minizip/zip.c" "$OBJ/mz-zip.o" -std=gnu99 -Os -DNDEBUG -ffunction-sections -fdata-sections -DNOCRYPT -DIOAPI_NO_64 $ZINC -I "$DR/minizip" -w
objects="$objects $OBJ/mz-zip.o"

# zlib for the host build: ports/zlib compiled as the Makefile's
# zlib64 does (its ZLIB_PARTS), so the host's sees the same zlib.
if [ "$ARCH" = host ]; then
    LIBZ_A=$OUT/libz.a
    for part in adler32 compress crc32 deflate gzclose gzlib gzread gzwrite infback inffast inflate inftrees trees uncompr zutil; do
        compile "$ROOT/ports/zlib/$part.c" "$OBJ/z-$part.o" -DZ_HAVE_UNISTD_H -I "$ROOT/ports/zlib" -w
    done
    if [ ! -f "$LIBZ_A" ] || [ -n "$(find "$OBJ" -name 'z-*.o' -newer "$LIBZ_A")" ]; then
        rm -f "$LIBZ_A.new"
        llvm-ar rcsD "$LIBZ_A.new" "$OBJ"/z-*.o
        mv "$LIBZ_A.new" "$LIBZ_A"
    fi
fi

program=$OUT/wordgrinder
if [ ! -f "$program" ] || [ -n "$(find $objects "$OUT/libpdcursesw.a" "$DR/libdocread.a" "$LIBZ_A" ${LIBC_A:-} -newer "$program" 2> /dev/null)" ]; then
    echo "  LD      wordgrinder ($ARCH)"
    if [ "$ARCH" = host ]; then
        clang -o "$program.new" $objects "$OUT/libpdcursesw.a" "$DR/libdocread.a" "$LIBZ_A" -lm -Wl,--gc-sections
    else
        ld.lld $LDFLAGS --gc-sections $objects "$OUT/libpdcursesw.a" "$DR/libdocread.a" "$LIBZ_A" "$LIBC_A" -o "$program.new"
    fi
    mv "$program.new" "$program"
fi
echo "build-wordgrinder: $program ($(wc -c < "$program") bytes)"
