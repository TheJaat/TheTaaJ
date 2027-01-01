#!/bin/sh
# on-aarch64.sh - runs one of the PC's boot tests on AArch64 (K168), for
# a test whose programs already run there and whose script only boots
# through qemu-boot.sh: the script is run unchanged from a directory of
# links to kernel64/scripts in which qemu-boot.sh is
# tools/aarch64-as-qemu-boot.sh instead.
#
#   usage: on-aarch64.sh SCRIPTS SHIM TEST IMAGE ARGS...
#
# SCRIPTS kernel64/scripts; SHIM a directory to make (the links go in
# it, made afresh); TEST the script's name in SCRIPTS - or a path (with
# a '/') to a script of this tree's tools/ that takes SCRIPTS as an
# argument: it is run as it is, and is given SHIM there in SCRIPTS'
# place (j100-updater-2, sysupdate-test.sh); IMAGE AArch64's kernel
# image, given to TEST where it takes the ISO; ARGS the rest of TEST's
# arguments.
#
# A script finds its helpers next to itself ($(dirname "$0")), so it
# finds the links. TEST may instead be a path to a script outside
# SCRIPTS (one with a "/" in it, tools/scrub-test.sh): it is run where
# it is, with TEST_SCRIPTS set to SHIM in its environment, and must
# find qemu-boot.sh and its other helpers through $TEST_SCRIPTS
# (k168-3). A test that boots through another script, or gives
# QEMU the PC's own devices (a VGA, the q35's AHCI, the PC's firmware) or
# monitor steps, does not fit: it needs an
# AArch64 part of its own (docs/tier1-tests.md says which).

set -eu
[ $# -ge 4 ] || { echo "usage: on-aarch64.sh SCRIPTS SHIM TEST IMAGE ARGS..." >&2; exit 2; }
SCRIPTS=$(cd "$1" && pwd)
SHIM=$2
TEST=$3
shift 3
HERE=$(cd "$(dirname "$0")" && pwd)

case $TEST in
    */*) [ -f "$TEST" ] || { echo "FAIL: no $TEST" >&2; exit 1; } ;;
    *) [ -f "$SCRIPTS/$TEST" ] || { echo "FAIL: no $TEST in $SCRIPTS" >&2; exit 1; } ;;
esac
mkdir -p "$SHIM"
for f in "$SCRIPTS"/*; do
    name=$(basename "$f")
    rm -f "$SHIM/$name"
    if [ "$name" = qemu-boot.sh ]; then
        ln -s "$HERE/aarch64-as-qemu-boot.sh" "$SHIM/$name"
    else
        ln -s "$f" "$SHIM/$name"
    fi
done
case $TEST in
    # Exported first: an assignment in front of `exec` (a special
    # built-in) need not reach the command's environment in POSIX sh
    # (k168-3). Run by sh: a tools/ script need not be executable
    # (j100-updater-2's sysupdate-test.sh is not).
    */*)
        TEST_SCRIPTS=$(cd "$SHIM" && pwd)
        export TEST_SCRIPTS
        exec sh "$TEST" "$@"
        ;;
    *) exec "$SHIM/$TEST" "$@" ;;
esac
