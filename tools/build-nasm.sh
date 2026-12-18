#!/bin/sh
# build-nasm.sh - NASM (ports/nasm, J23) for TheTaaJ, or for the host:
# nasm, the assembler, and ndisasm, its disassembler.
#
#   usage: build-nasm.sh ARCH OUT "CFLAGS" "LDFLAGS" LIBC_A LIBZ_A
#          build-nasm.sh host OUT
#
# For x86_64 or aarch64: compiled by clang with TheTaaJ's flags for that
# CPU (CFLAGS, as the Makefile's TAAJ_CFLAGS), linked by ld.lld (LDFLAGS)
# with that CPU's C library and zlib (ports/zlib, make zlib64). For
# host: by the host's cc, with ports/zlib's inflate compiled in - the
# same NASM, to compare TheTaaJ's output with (the host's own nasm, if
# it has one, may be another version).
#
#   OUT/nasm, OUT/ndisasm      the programs
#   OUT/obj/...                their objects
#
# The sources are NASM 3.01's C as released (ports/nasm/UPSTREAM); the
# configuration is ports/nasm/config/config.h, written by hand. Its
# HAVE_UNISTD_H also makes zlib's zconf.h say Z_HAVE_UNISTD_H, as zlib
# itself is compiled (ZLIB_CFLAGS). Only what changed is compiled again.

set -eu
ARCH=$1
OUT=$2
ROOT=$(cd "$(dirname "$0")/.." && pwd)
SRC=$ROOT/ports/nasm

# The objects, as NASM's Makefile.in names them (LIBOBJ_W, LIBOBJ_NW,
# OUTPUTOBJ, LIBOBJ_DIS), without its own zlib.
OUTPUT="output/outform output/outlib output/nulldbg output/nullout output/outbin output/outaout
        output/outcoff output/outelf output/outobj output/outas86 output/outdbg output/outieee
        output/outmacho output/codeview"
LIB_W="nasmlib/readnum asm/error asm/floats asm/directiv asm/pragma asm/assemble asm/labels
       asm/parser asm/preproc asm/quote asm/listing asm/eval asm/exprlib asm/exprdump asm/stdscan
       asm/getbool asm/strfunc asm/segalloc asm/rdstrnum asm/srcfile $OUTPUT"
LIB_NW="stdlib/snprintf stdlib/vsnprintf stdlib/strlcpy stdlib/strnlen stdlib/strrchrnul
        asm/directbl asm/pptok asm/tokhash asm/uncompress macros/macros nasmlib/ver nasmlib/alloc
        nasmlib/asprintf nasmlib/crc32b nasmlib/crc64 nasmlib/md5c nasmlib/string nasmlib/nctype
        nasmlib/file nasmlib/mmap nasmlib/ilog2 nasmlib/realpath nasmlib/path nasmlib/filename
        nasmlib/rlimit nasmlib/numstr nasmlib/zerobuf nasmlib/bsi nasmlib/rbtree nasmlib/hashtbl
        nasmlib/raa nasmlib/saa nasmlib/strlist nasmlib/perfhash nasmlib/badenum common/common
        x86/insnsa x86/insnsb x86/insnsn x86/regs x86/regvals x86/regflags x86/iflag asm/warnings"
LIB_DIS="disasm/disasm disasm/sync disasm/prefix x86/insnsd x86/regdis"
ZLIB_INFLATE="adler32 crc32 infback inffast inflate inftrees zutil"

INCLUDES="-I $SRC -I $SRC/include -I $SRC/x86 -I $SRC/asm -I $SRC/disasm -I $SRC/output -I $ROOT/ports/zlib"
case $ARCH in
    host)
        CC="${HOST_CC:-cc}"
        # POSIX as TheTaaJ has it, without glibc's extras (htole16 and the
        # like, which config.h says are not there): one config.h for both.
        FLAGS="-O2 -w -std=gnu11 -D_XOPEN_SOURCE=700 -DHAVE_CONFIG_H $INCLUDES"
        ;;
    x86_64 | aarch64)
        [ $# -eq 6 ] || { echo "usage: build-nasm.sh ARCH OUT CFLAGS LDFLAGS LIBC_A LIBZ_A" >&2; exit 2; }
        CC=clang
        # GNU's C11 (NASM uses typeof); -Werror kept, with the two
        # warnings NASM's own code gives named (a variable only set, in
        # two places; a function path.c leaves unused): anything else -
        # a function the C library does not declare - stops the build.
        FLAGS="$(echo "$3" | sed 's/-std=c11/-std=gnu11/') -Wno-unused-but-set-variable -Wno-unused-function -DHAVE_CONFIG_H $INCLUDES"
        LDFLAGS=$4
        LIBC_A=$5
        LIBZ_A=$6
        ;;
    *) echo "build-nasm: no such machine: $ARCH (x86_64, aarch64 or host)" >&2; exit 2 ;;
esac

mkdir -p "$OUT/obj"
# One build of this directory at a time (build-lock-1): make test64
# builds it for a part while another part's own `$(MAKE) run-disk`
# (stick64-test, llvm64-test) builds it in a second make, in the same
# directory - one run's rm took what the other was copying (full-1217:
# git64 and git-aarch64 failed, and the four git tests never ran).
exec 8> "$OUT/.build.lock"
flock 8
OBJ=$OUT/obj
# The flags are part of what an object is made from.
echo "$CC $FLAGS" > "$OBJ/flags.new"
cmp -s "$OBJ/flags.new" "$OBJ/flags" || { rm -rf "$OBJ"/*/; mv "$OBJ/flags.new" "$OBJ/flags"; }
rm -f "$OBJ/flags.new"

# compile SOURCE OBJECT: again if the object is older than its source
# or than any of NASM's headers.
compile() {
    if [ "$2" -nt "$1" ] && [ -z "$(find "$SRC" -name '*.h' -newer "$2" -print -quit)" ]; then
        return 0
    fi
    mkdir -p "$(dirname "$2")"
    $CC $FLAGS -c "$1" -o "$2" || { echo "build-nasm: $1 did not compile" >&2; exit 1; }
}
objects() { # objects NAMES: their object files, compiled
    for name in $1; do
        compile "$SRC/$name.c" "$OBJ/$name.o"
        printf '%s ' "$OBJ/$name.o"
    done
}
echo "  NASM    ports/nasm ($ARCH)"
COMMON=$(objects "$LIB_W $LIB_NW")
NASM_O=$(objects asm/nasm)
NDISASM_O=$(objects "disasm/ndisasm $LIB_DIS")
# The library both programs are linked with, as NASM's own build
# makes it (libnasm.a): from an archive each takes only what it uses -
# ndisasm none of the assembler's output formats.
rm -f "$OUT/libnasm.a"
# shellcheck disable=SC2086 # the lists are words
${AR:-llvm-ar} rcs "$OUT/libnasm.a" $COMMON
case $ARCH in
    host)
        ZLIB_O=""
        for part in $ZLIB_INFLATE; do
            compile "$ROOT/ports/zlib/$part.c" "$OBJ/zlib/$part.o"
            ZLIB_O="$ZLIB_O $OBJ/zlib/$part.o"
        done
        # shellcheck disable=SC2086
        $CC $NASM_O "$OUT/libnasm.a" $ZLIB_O -o "$OUT/nasm"
        # shellcheck disable=SC2086
        $CC $NDISASM_O "$OUT/libnasm.a" -o "$OUT/ndisasm"
        ;;
    *)
        # shellcheck disable=SC2086
        ld.lld $LDFLAGS $NASM_O "$OUT/libnasm.a" "$LIBZ_A" "$LIBC_A" -o "$OUT/nasm"
        # shellcheck disable=SC2086
        ld.lld $LDFLAGS $NDISASM_O "$OUT/libnasm.a" "$LIBC_A" -o "$OUT/ndisasm"
        ;;
esac
