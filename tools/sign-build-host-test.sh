#!/bin/sh
# sign-build-host-test.sh - the kernel's signing for TheTaaJ, run on the
# host before any boot (selfbuild-4, J97 step 4): the tree's sources
# copied to another directory, build/selfbuild/sign-build-x86_64.sh run
# there by TheTaaJ's own shell language (tools/taaj-sh-host.rs) with the
# host's LLVM 23.1.5 (TheTaaJ's release) and the host's kernel-sign from
# the same source, and kernel-key.h and the two kernels' signatures
# compared, byte for byte, with make's.
#
#   usage: sign-build-host-test.sh SCRIPT TAAJ_SH KERNEL_SIGN KEY WORK
#
# SCRIPT       build/selfbuild/sign-build-x86_64.sh (its .outputs beside it),
#              or sign-build-aarch64.sh: the same signing on an AArch64
#              TheTaaJ, kernel-sign built for it (selfbuild-a64-1)
# TAAJ_SH      tools/taaj-sh-host.rs, built
# KERNEL_SIGN  make's kernel-sign for the host: the script builds TheTaaJ's
#              own, which only TheTaaJ runs
# KEY          the key: make's KERNEL_KEY, to compare with make's files;
#              or another (COMPARE_MAKE=0: the boot test's own test key,
#              whose files only another run of the script can match)
# WORK         a directory of its own (removed and made again; kept with
#              KEEP=1: the host's run in WORK/tree, the tree before it in
#              WORK/clean, for tools/sign-build-test.sh)
#
# The key is read where it is, never copied into the tree.
set -eu
SCRIPT=$1
TAAJ_SH=$2
KERNEL_SIGN=$3
KEY=$4
WORK=$5
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
HOST_LLVM=${HOST_LLVM:-$ROOT/host-tools/llvm-23.1.5/bin}

fail() {
    echo "FAIL: sign-build-host-test: $1"
    exit 1
}
OUTPUTS=${SCRIPT%.sh}.outputs
# The C library kernel-sign is linked with, and what `file` calls the
# CPU it is built for: the script's CPU's (sign-build-ARCH.sh).
case $SCRIPT in
*-aarch64.sh) LIBC=build/c-aarch64/libc.a MACHINE='ARM aarch64' ;;
*) LIBC=build/c/libc.a MACHINE=x86-64 ;;
esac
for file in "$SCRIPT" "$OUTPUTS" "$TAAJ_SH" "$KERNEL_SIGN" "$KEY" "$ROOT/$LIBC" "$ROOT/build/iso64/kernel/kernel.elf" \
    "$ROOT/build/aarch64/Image"; do
    [ -f "$file" ] || fail "no $file"
done
for tool in clang ld.lld; do
    [ -x "$HOST_LLVM/$tool" ] || fail "no $HOST_LLVM/$tool (make host-llvm)"
done
case $WORK in
/var/tmp/taaj-sign-host-test*) ;;
*) fail "WORK is not a directory this test removes: $WORK" ;;
esac
abs() { echo "$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"; }
SCRIPT=$(abs "$SCRIPT")
OUTPUTS=${SCRIPT%.sh}.outputs
TAAJ_SH=$(abs "$TAAJ_SH")
KERNEL_SIGN=$(abs "$KERNEL_SIGN")
KEY=$(abs "$KEY")
rm -rf "$WORK"
mkdir -p "$WORK/tree"
(cd "$ROOT" && tar -cf - tools/kernel-sign.c ports/monocypher/src libc/include user/user.ld $LIBC \
    build/iso64/kernel/kernel.elf build/aarch64/Image) | (cd "$WORK/tree" && tar -xf -) || fail "cannot copy the tree"
cp "$SCRIPT" "$WORK/tree/sign-build.sh"
cp -r "$WORK/tree" "$WORK/clean"

(cd "$WORK/tree" && env -i PATH=/usr/bin:/bin CLANG="$HOST_LLVM/clang" LLD="$HOST_LLVM/ld.lld" KERNEL_SIGN="$KERNEL_SIGN" \
    KEY="$KEY" "$TAAJ_SH" sign-build.sh) > "$WORK/build.txt" 2>&1 \
    || fail "the script stopped: $(tail -3 "$WORK/build.txt" | tr '\n' ' ')"
grep -aq '^== sign-build: done' "$WORK/build.txt" || fail "the script did not finish: $(tail -2 "$WORK/build.txt" | tr '\n' ' ')"
while read -r kind path; do
    [ -f "$WORK/tree/$path" ] || fail "the script made no $path"
done < "$OUTPUTS"
file -b "$WORK/tree/build/selfbuild/tools/kernel-sign" | grep -q "ELF 64-bit LSB pie executable, $MACHINE.*static" \
    || fail "kernel-sign is not a static $MACHINE executable for TheTaaJ: $(file -b "$WORK/tree/build/selfbuild/tools/kernel-sign")"
grep -aq "$ROOT\|$WORK\|$HOME" "$WORK/tree/build/selfbuild/tools/kernel-sign" && fail "kernel-sign for TheTaaJ names a path of this machine's"
if [ "${COMPARE_MAKE:-1}" = 1 ]; then
    python3 -I "$HERE/selfbuild-compare.py" --kinds header,signature "$OUTPUTS" "$ROOT" "$WORK/tree" > "$WORK/compare.txt" \
        || fail "not make's: $(head -3 "$WORK/compare.txt" | tr '\n' ' ') (all: $WORK/compare.txt)"
    said="$(tail -1 "$WORK/compare.txt" | sed 's/^selfbuild-compare: //') as make's"
else
    said="kernel-key.h and two signatures made with the given key"
fi
echo "sign-build-host-test: the script signed as make does - $said; kernel-sign built for TheTaaJ"
[ "${KEEP:-}" = 1 ] || rm -rf "$WORK"
