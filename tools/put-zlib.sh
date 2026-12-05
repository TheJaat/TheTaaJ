#!/bin/sh
# put-zlib.sh - puts zlib (ports/zlib, journal entry 100) on a TaajFS
# disk, installed as a library is on a Unix, for programs compiled on
# TheTaaJ (J56):
#
#   /lib/libz.a          the library, as the build made it for the disk's
#                        CPU (make zlib64, make zlib-aarch64)
#   /include/zlib.h      its header, unchanged
#   /include/zconf.h     its configuration, as zlib's ./configure
#                        installs it: HAVE_UNISTD_H's test set to 1, the
#                        way the library itself was compiled (ZLIB_CFLAGS:
#                        -DZ_HAVE_UNISTD_H) - so z_off_t is off_t in a
#                        program as in the library
#
# A program then needs only its library named:
#
#   tcc zprog.c -lz -o zprog
#
#   usage: put-zlib.sh DISK LIBZ_A        put it on DISK
#          put-zlib.sh --headers DIR      write the two headers, as the
#                                         disk has them, into DIR
#
# A file already on the disk is replaced, so this does for a disk kept
# from one run to the next too (make run-disk).

set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
ZLIB=$ROOT/ports/zlib
CONFIGURED='#if HAVE_UNISTD_H-0     /\* may be set to #if 1 by ./configure \*/'

# headers DIR: zlib.h and the configured zconf.h, written into DIR.
headers() {
    [ "$(grep -c "^$CONFIGURED\$" "$ZLIB/zconf.h")" -eq 1 ] \
        || { echo "put-zlib: zconf.h's HAVE_UNISTD_H line is not there once: a newer zlib? (ports/zlib/zconf.h)" >&2; exit 1; }
    cp "$ZLIB/zlib.h" "$1/zlib.h"
    sed "s|^$CONFIGURED\$|#if 1     /* set to #if 1 as ./configure does (tools/put-zlib.sh): the library is built so */|" \
        "$ZLIB/zconf.h" > "$1/zconf.h"
}

if [ "${1:-}" = --headers ]; then
    [ $# -eq 2 ] || { echo "usage: put-zlib.sh --headers DIR" >&2; exit 2; }
    headers "$2"
    exit 0
fi
[ $# -eq 2 ] || { echo "usage: put-zlib.sh DISK LIBZ_A" >&2; exit 2; }
DISK=$1
LIBZ_A=$2
[ -f "$LIBZ_A" ] || { echo "put-zlib: no $LIBZ_A (make zlib64 or make zlib-aarch64 makes it)" >&2; exit 1; }
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
headers "$WORK"

put() {
    "$TFSTOOL" rm "$DISK" "$1" > /dev/null 2>&1 || true
    "$TFSTOOL" put "$DISK" "$1" "$2" > /dev/null || { echo "put-zlib: cannot put $1 on $DISK" >&2; exit 1; }
}
for d in lib include; do
    "$TFSTOOL" mkdir "$DISK" $d > /dev/null 2>&1 || true
done
put lib/libz.a "$LIBZ_A"
put include/zlib.h "$WORK/zlib.h"
put include/zconf.h "$WORK/zconf.h"
