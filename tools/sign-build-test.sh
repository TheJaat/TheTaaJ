#!/bin/sh
# sign-build-test.sh - TheTaaJ signs its own kernels (selfbuild-4, J97
# step 4): its sh runs build/selfbuild/sign-build-x86_64.sh with its own
# clang and ld.lld (llvm64's), which build kernel-sign (C, Monocypher's
# Ed25519 from libc.a) for TheTaaJ; that kernel-sign then writes the
# loaders' kernel-key.h and signs the PC's stripped kernel and AArch64's
# kernel image with a test key given on the disk. kernel-key.h, both
# signatures and kernel-sign itself are compared, byte for byte, with the
# host's run of the same script with the same key.
#
#   usage: sign-build-test.sh IMAGE DISK LOG SCRIPT LLVM_BIN TAAJ_SH KERNEL_SIGN MAKE_KEY
#
# IMAGE boots; DISK is a test disk (make-test-disk). LLVM_BIN is
# TheTaaJ's LLVM (make llvm64): clang and lld (as ld.lld) in the root,
# clang's headers in /lib/clang/23/include. TAAJ_SH and KERNEL_SIGN are
# the host's (tools/taaj-sh-host.rs built; make's kernel-sign). MAKE_KEY
# is the tree's KERNEL_KEY: the host test is run with it first (the
# script against make's own files), and it never goes on the disk - the
# boot is given a key made for it (kernel-sign keygen), in the tree at
# build/keys/kernel.key, the script's default.
#
# ARCH=aarch64 in the environment (selfbuild-a64-1; make
# aarch64-sign-build-test): the same on an AArch64 TheTaaJ - SCRIPT
# build/selfbuild/sign-build-aarch64.sh (kernel-sign built for AArch64,
# both kernels signed), IMAGE the kernel's Image, LLVM_BIN
# llvm-aarch64's. tools/selfbuild-arch.sh says what differs.
#
# Not run on a development day; written and checked with sh -n and
# make -n (selfbuild-4). Short: one compile and link, three signings of
# files up to some 10 MB; not in test64.
set -eu
IMAGE=$1
DISK=$2
LOG=$3
SCRIPT=$4
LLVM_BIN=$5
TAAJ_SH=$6
KERNEL_SIGN=$7
MAKE_KEY=$8
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
. "$HERE/selfbuild-arch.sh"
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
OUTPUTS=${SCRIPT%.sh}.outputs
PLACE=/var/tmp/taaj-sign-build
RESOURCE=$LLVM_BIN/../lib/clang/23/include
# Six waits of ninety seconds at most (each ends when the line has run);
# on AArch64 (TCG, selfbuild-arch.sh's rule) one compile and link and
# two signings, under a second on the host: the hour every AArch64 limit
# has at least, forty waits.
WAIT=$(limit "$(waits 6)" "$(waits 40)")
TIME_LIMIT=$(limit 900 3600)
case $SCRIPT in
*-$ARCH.sh) ;;
*) echo "FAIL: $SCRIPT is not the script for $ARCH (sign-build-$ARCH.sh)"; exit 1 ;;
esac

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}
keys() {
    python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"
}
put() {
    "$TFSTOOL" put "$DISK" "$1" "$2" > /dev/null || fail "cannot put $1 on the disk"
}
directory() {
    "$TFSTOOL" ls "$DISK" "$1" > /dev/null 2>&1 || "$TFSTOOL" mkdir "$DISK" "$1" > /dev/null || fail "cannot make $1 on the disk"
}
for tool in clang lld; do
    [ -f "$LLVM_BIN/$tool" ] || fail "no $LLVM_BIN/$tool (make llvm64)"
done
[ -f "$RESOURCE/stddef.h" ] || fail "no clang headers in $RESOURCE"
WORK=$(cd "$(dirname "$LOG")" && pwd)/$(basename "$LOG").work
case $WORK in
*/sign-build.log.work) ;;
*) fail "LOG is not sign-build.log: $LOG" ;;
esac
rm -rf "$WORK"
mkdir -p "$WORK"
# 1. The script is make's signing: run on the host with the tree's key,
# its files are make's (or this stops).
"$HERE/sign-build-host-test.sh" "$SCRIPT" "$TAAJ_SH" "$KERNEL_SIGN" "$MAKE_KEY" /var/tmp/taaj-sign-host-test-boot \
    || fail "the host's run of the script with the tree's key is not make's"
# 2. A test key, and the host's run with it: what TheTaaJ must match.
"$KERNEL_SIGN" keygen "$WORK/test.key" || fail "cannot make a test key"
KEEP=1 COMPARE_MAKE=0 "$HERE/sign-build-host-test.sh" "$SCRIPT" "$TAAJ_SH" "$KERNEL_SIGN" "$WORK/test.key" \
    /var/tmp/taaj-sign-host-test-boot || fail "the host's run of the script with the test key failed"
mv /var/tmp/taaj-sign-host-test-boot/tree "$WORK/host"
mv /var/tmp/taaj-sign-host-test-boot/clean "$WORK/tree"
rm -rf /var/tmp/taaj-sign-host-test-boot
mkdir -p "$WORK/tree/build/keys"
cp "$WORK/test.key" "$WORK/tree/build/keys/kernel.key"

for d in lib lib/clang lib/clang/23 lib/clang/23/include var var/tmp; do
    directory "$d"
done
put clang "$LLVM_BIN/clang"
put ld.lld "$LLVM_BIN/lld"
for d in $(cd "$RESOURCE" && find . -mindepth 1 -type d | sort); do
    directory "lib/clang/23/include/${d#./}"
done
for f in $(cd "$RESOURCE" && find . -type f | sort); do
    put "lib/clang/23/include/${f#./}" "$RESOURCE/${f#./}"
done
DISK_PLACE=${PLACE#/}
for d in $(cd "$WORK/tree" && find . -type d | sort); do
    d=${d#./}
    [ "$d" = . ] && d=
    directory "$DISK_PLACE${d:+/$d}"
done
for f in $(cd "$WORK/tree" && find . -type f | sort); do
    put "$DISK_PLACE/${f#./}" "$WORK/tree/${f#./}"
done

steps="$(keys "cd $PLACE") ret ~"
steps="$steps $(keys 'echo == build ==') ret ~ $(keys 'time with programs sh sign-build.sh') ret$WAIT"
steps="$steps $(keys 'echo == end ==') ret ~"
echo "Booting $MACHINE_NAME: TheTaaJ builds kernel-sign and signs its kernels (log: $LOG; at most $TIME_LIMIT s)..."
DISK=$DISK KEYS="$steps" SMP=2 MEMORY=1G "$BOOT" "$IMAGE" "$LOG" "$TIME_LIMIT" > /dev/null 2> "$LOG.err" || true
tr -d '\r' < "$LOG" > "$WORK/log"
grep -aq '== end ==$' "$WORK/log" || fail "the steps did not all run (the machine stopped, or a step took too long)"
awk '$0 == "== build ==" || /> == build ==$/ { on = 1; next } /(^|> )== end ==$/ { on = 0 } on' "$WORK/log" > "$WORK/build.txt"
grep -aE '^(error|FAIL)|: error:|ld.lld: error|^kernel-sign: ' "$WORK/build.txt" | head -3 > "$WORK/errors.txt" || true
[ -s "$WORK/errors.txt" ] && fail "the build on TheTaaJ said: $(head -1 "$WORK/errors.txt")"
grep -aq '^== sign-build: done' "$WORK/build.txt" \
    || fail "the script did not finish on TheTaaJ; its last lines: $(tail -3 "$WORK/build.txt" | tr '\n' ' ')"
while read -r kind path; do
    mkdir -p "$WORK/taaj/$(dirname "$path")"
    "$TFSTOOL" get "$DISK" "$DISK_PLACE/$path" > "$WORK/taaj/$path" 2> /dev/null || fail "TheTaaJ's run made no $path"
done < "$OUTPUTS"
python3 -I "$HERE/selfbuild-compare.py" --kinds tool,header,signature "$OUTPUTS" "$WORK/host" "$WORK/taaj" > "$WORK/compare.txt" \
    || fail "made on TheTaaJ, not the host's: $(head -3 "$WORK/compare.txt" | tr '\n' ' ') (all: $WORK/compare.txt)"
# And the signatures check with the test key's public half, on the host.
cp "$WORK/tree/build/aarch64/Image" "$WORK/Image"
cp "$WORK/taaj/build/aarch64/Image.sig" "$WORK/Image.sig"
"$KERNEL_SIGN" check "$WORK/test.key.pub" "$WORK/Image" || fail "TheTaaJ's AArch64 signature does not check"
cp "$WORK/tree/build/iso64/kernel/kernel.elf" "$WORK/kernel.elf"
cp "$WORK/taaj/build/kernel64.elf.sig" "$WORK/kernel.elf.sig"
"$KERNEL_SIGN" check "$WORK/test.key.pub" "$WORK/kernel.elf" || fail "TheTaaJ's signature of the PC's kernel does not check"
took=$(grep -aEo '^took [0-9.]+ s' "$WORK/build.txt" | head -1)
echo "sign-build ($ARCH): TheTaaJ built kernel-sign and signed both kernels with a test key${took:+ in ${took#took }}: $(tail -1 "$WORK/compare.txt" | sed 's/^selfbuild-compare: //') as the host's run; both signatures check"
