#!/bin/sh
# put-netsurf.sh - puts NetSurf's resources (ports/netsurf, K235) on a
# TaajFS disk, where the program looks for them (NETSURF_FB_RESPATH,
# ports/netsurf/Makefile.config): /share/netsurf. The program itself
# goes in /bin by the Makefile's put-signed-program, so that it is
# signed with the disk's other programs.
#
#   usage: put-netsurf.sh DISK RES
#
#   RES   tools/build-netsurf.sh's OUT/res: Messages, default.css and
#         the rest
#
# A file already on the disk is replaced, so this does for a disk kept
# from one run to the next too (make run-disk).
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
[ $# -eq 2 ] || { echo "usage: put-netsurf.sh DISK RES" >&2; exit 2; }
DISK=$1
RES=$2
[ -f "$RES/Messages" ] || { echo "put-netsurf: no $RES/Messages (make netsurf64 makes it)" >&2; exit 1; }
"$TFSTOOL" mkdir "$DISK" share > /dev/null 2>&1 || true
"$TFSTOOL" mkdir "$DISK" share/netsurf > /dev/null 2>&1 || true
for file in "$RES"/*; do
    name=share/netsurf/$(basename "$file")
    "$TFSTOOL" rm "$DISK" "$name" > /dev/null 2>&1 || true
    "$TFSTOOL" put "$DISK" "$name" "$file" > /dev/null \
        || { echo "put-netsurf: cannot put $name on $DISK" >&2; exit 1; }
done
