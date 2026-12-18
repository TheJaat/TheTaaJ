#!/bin/sh
# build-tcc.sh - TCC for TheTaaJ, for one CPU: a cross compiler that
# runs here, and the compiler that runs on TheTaaJ.
#
#   usage: build-tcc.sh ARCH OUT LIBC_A CFLAGS LDFLAGS
#
#   ARCH     x86_64 or aarch64
#   OUT      the directory to build in (made if need be)
#   LIBC_A   TheTaaJ's C library for that CPU, already built
#   CFLAGS   clang's flags for a TheTaaJ C program (TAAJ_CFLAGS)
#   LDFLAGS  ld.lld's (TAAJ_LDFLAGS)
#
# What it leaves in OUT:
#
#   cross/taaj-tcc   TCC for this machine, writing TheTaaJ programs; it
#                    finds the headers in libc/include and libc.a beside
#                    LIBC_A, as tcc on TheTaaJ finds them in /include
#                    and /lib
#   lib/tcc/         what goes in /lib/tcc on a TheTaaJ disk: TCC's own
#                    headers (include/: stddef.h, stdarg.h, tccdefs.h,
#                    ...) and libtcc1.a, its helpers
#   tcc              TCC itself, compiled by clang, linked with LIBC_A:
#                    the program that runs on TheTaaJ
#   libc-rust.o      the Rust half of LIBC_A as one object, for building
#                    the C library on TheTaaJ (libc/build.taaj): there is
#                    no Rust compiler there, so this half comes made
#
# libtcc1.a is compiled by the cross TCC - the helpers are what code TCC
# writes calls, so TCC compiles them, as upstream's own build does. On
# AArch64 it leaves out lib-arm64.c (the 128-bit long double arithmetic):
# libc.a has those already (libc/c/fp128.c, a copy of it), and two of
# each in one link is a mistake waiting to happen.
#
# The upstream sources are compiled as they come, without -Wall and
# -Werror: they are not TheTaaJ's code to keep warning-free.

set -eu
ARCH=$1
OUT=$2
LIBC_A=$3
CFLAGS=$4
LDFLAGS=$5
SRC=$(cd "$(dirname "$0")/../ports/tcc" && pwd)
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VERSION=$(cat "$SRC/VERSION")

case $ARCH in
    x86_64)  TARGET=TCC_TARGET_X86_64; HELPERS="libtcc1.c va_list.c alloca.S builtin.c stdatomic.c atomic.S" ;;
    aarch64) TARGET=TCC_TARGET_ARM64;  HELPERS="alloca.S builtin.c stdatomic.c atomic.S" ;;
    *) echo "build-tcc: no such CPU: $ARCH" >&2; exit 2 ;;
esac

mkdir -p "$OUT/cross" "$OUT/native" "$OUT/helpers" "$OUT/lib/tcc"
OUT=$(cd "$OUT" && pwd)
# One build of this directory at a time (build-lock-1): make test64
# builds it for a part while another part's own `$(MAKE) run-disk`
# (stick64-test, llvm64-test) builds it in a second make, in the same
# directory - one run's rm took what the other was copying (full-1217:
# git64 and git-aarch64 failed, and the four git tests never ran).
exec 8> "$OUT/.build.lock"
flock 8
LIBC_DIR=$(cd "$(dirname "$LIBC_A")" && pwd)

# Nothing to do when nothing it is made of is newer than its last build
# (OUT/.built, which also keeps the arguments it was built with): TCC's
# sources, the C library and its headers, this script. libc.a keeps its
# time when it comes out the same (the Makefile's replace-if-changed),
# so make test64 no longer builds TCC twice, 11 seconds, every run
# (journal entry 138).
STAMP="$OUT/.built"
SAID="$ARCH $LIBC_A $CFLAGS $LDFLAGS ${HOST_CC:-cc}"
if [ -f "$OUT/tcc" ] && [ -f "$STAMP" ] && [ "$(cat "$STAMP")" = "$SAID" ] \
   && [ -z "$(find "$SRC" "$ROOT/libc/include" "$LIBC_A" "$0" -newer "$STAMP" -print -quit)" ]; then
    echo "  tcc ($ARCH) is up to date"
    exit 0
fi
rm -f "$STAMP"

# The configuration upstream's configure script would write. Both say
# TARGETOS_TheTaaJ (the paths, no crt files, static only, __TAAJ__ and
# not __linux__: ports/tcc/tcc.h, tccpp.c); the cross compiler's paths
# are this machine's, and it keeps the host's own threads and libdl.
cat > "$OUT/cross/config.h" <<EOF
#define TCC_VERSION "$VERSION"
#define TARGETOS_TheTaaJ 1
#define CONFIG_TCCDIR "$OUT/lib/tcc"
#define CONFIG_TCC_SYSINCLUDEPATHS "{B}/include:$ROOT/libc/include"
#define CONFIG_TCC_LIBPATHS "{B}:$LIBC_DIR"
#define CONFIG_TCC_BACKTRACE 0
#define CONFIG_TCC_BCHECK 0
EOF
# On TheTaaJ: no dlopen (CONFIG_TCC_STATIC), no threads to lock against
# (CONFIG_TCC_SEMLOCK 0), and no backtraces or bounds checking, which
# need both.
cat > "$OUT/native/config.h" <<EOF
#define TCC_VERSION "$VERSION"
#define TARGETOS_TheTaaJ 1
#define CONFIG_TCCDIR "/lib/tcc"
#define CONFIG_TCC_STATIC 1
#define CONFIG_TCC_SEMLOCK 0
#define CONFIG_TCC_BACKTRACE 0
#define CONFIG_TCC_BCHECK 0
EOF

echo "  CC      ports/tcc/tcc.c (cross, $ARCH)"
${HOST_CC:-cc} -O2 -w -D$TARGET -I"$OUT/cross" "$SRC/tcc.c" -o "$OUT/cross/taaj-tcc" -lm -lpthread -ldl

rm -rf "$OUT/lib/tcc/include" "$OUT/helpers"/*.o
cp -r "$SRC/include" "$OUT/lib/tcc/include"
# Each helper is compiled from its own directory, by its bare name: the
# name given is written into the object (its file symbol), and tcc on
# TheTaaJ, rebuilding this library from /src/tcc/lib, names them the
# same way. So the two libraries can be compared byte for byte.
for helper in $HELPERS; do
    echo "  TCC     ports/tcc/lib/$helper ($ARCH)"
    (cd "$SRC/lib" && "$OUT/cross/taaj-tcc" -c "$helper" -o "$OUT/helpers/${helper%.*}.o")
done
rm -f "$OUT/lib/tcc/libtcc1.a"
"$OUT/cross/taaj-tcc" -ar rcs "$OUT/lib/tcc/libtcc1.a" "$OUT"/helpers/*.o

# The Rust half: every member of LIBC_A that is not one of libc/c's
# objects, in the archive's order, merged into one object by the
# linker (-r: a relocatable object out, not a program).
echo "  LD      libc-rust.o ($ARCH)"
rm -rf "$OUT/rust"
mkdir -p "$OUT/rust"
(cd "$OUT/rust" && ar x "$LIBC_DIR/$(basename "$LIBC_A")")
# The C objects tcc makes are those libc/build.taaj compiles: every other
# member - musl's, and C files tcc is not given (threads.c, the newer
# libm files, ...) - goes into libc-rust.o as clang built it, so that the
# library tcc builds has everything a program asks of it.
C_PARTS=$(grep '^tcc -c ' "$ROOT/libc/build.taaj" | tr ' ' '\n' | grep '\.c$' | sed 's/\.c$/.o/')
RUST_PARTS=$(ar t "$LIBC_A" | grep -vxF "$C_PARTS")
# shellcheck disable=SC2086 # one word per member
(cd "$OUT/rust" && ld.lld -r $RUST_PARTS -o "$OUT/libc-rust.o")

echo "  CC      ports/tcc/tcc.c ($ARCH)"
# shellcheck disable=SC2086 # the flags are words
clang $(echo " $CFLAGS " | sed -e 's/ -Wall / /' -e 's/ -Wextra / /' -e 's/ -Werror / /' -e 's/ -std=c11 / -std=gnu11 /') \
    -D$TARGET -I"$OUT/native" -c "$SRC/tcc.c" -o "$OUT/native/tcc.o"
# shellcheck disable=SC2086
ld.lld $LDFLAGS "$OUT/native/tcc.o" "$LIBC_A" -o "$OUT/tcc"
echo "$SAID" > "$STAMP"
