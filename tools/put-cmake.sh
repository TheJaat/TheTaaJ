#!/bin/sh
# put-cmake.sh - puts CMake (ports/cmake, K263) on a TaajFS disk, where it
# looks for itself on TheTaaJ:
#
#   /bin/cmake                    the program
#   /share/cmake-4.2/Modules/...  CMake's modules (CMAKE_ROOT), with
#                                 Platform/TheTaaJ.cmake from the patch
#   /share/cmake-4.2/Templates/...
#
#   usage: put-cmake.sh DISK CMAKE SOURCE
#
# CMAKE is what tools/build-cmake.sh built for the disk's CPU, SOURCE the
# patched release it built it from (build/cmake/cmake-4.2.3). A file
# already on the disk is replaced.

set -eu
DISK=$1
CMAKE=$2
SOURCE=$3
ROOT=$(cd "$(dirname "$0")/.." && pwd)
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
DATA=share/cmake-4.2

put() {
    "$TFSTOOL" rm "$DISK" "$1" > /dev/null 2>&1 || true
    "$TFSTOOL" put "$DISK" "$1" "$2" > /dev/null || { echo "put-cmake: cannot put $1 on $DISK" >&2; exit 1; }
}
directory() {
    "$TFSTOOL" mkdir "$DISK" "$1" > /dev/null 2>&1 || true
}
put_tree() { # put_tree FROM TO: every directory and file below FROM
    for d in $(cd "$1" && find . -type d | sort); do
        d=${d#./}
        [ "$d" = . ] || directory "$2/$d"
    done
    for f in $(cd "$1" && find . -type f | sort); do
        put "$2/${f#./}" "$1/${f#./}"
    done
}

[ -f "$SOURCE/Modules/Platform/TheTaaJ.cmake" ] \
    || { echo "put-cmake: $SOURCE is not the patched source (no Modules/Platform/TheTaaJ.cmake)" >&2; exit 1; }
for d in bin share "$DATA" "$DATA/Modules" "$DATA/Templates"; do
    directory "$d"
done
put bin/cmake "$CMAKE"
put_tree "$SOURCE/Modules" "$DATA/Modules"
put_tree "$SOURCE/Templates" "$DATA/Templates"
