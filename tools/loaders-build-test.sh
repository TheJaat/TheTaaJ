#!/bin/sh
# loaders-build-test.sh - TheTaaJ builds its own loaders (selfbuild-3, J97
# step 3): its sh runs build/selfbuild/loaders-build-x86_64.sh with its
# own clang, ld.lld, lld-link (LLVM 23.1.5, llvm64's lld, which has the
# COFF linker since selfbuild-3) and NASM 3.01 (nasm64), and builds and
# runs the revision tool. Every file is then compared, byte for byte,
# with the host's run of the same script (tools/loaders-build-host-test.sh,
# which this runs first) and, but for the revision tool, with make's own
# build in this tree: revision.h, stage1.bin, mbr.bin, diskboot.bin,
# stage2's objects and stage2.bin, BOOTX64.EFI and BOOTAA64.EFI and their
# objects.
#
#   usage: loaders-build-test.sh IMAGE DISK LOG SCRIPT LLVM_BIN NASM TAAJ_SH HOST_NASM HOST_REVISION
#
# IMAGE boots; DISK is a test disk (make's make-test-disk). LLVM_BIN is
# TheTaaJ's LLVM (make llvm64): clang, and lld as ld.lld and as lld-link
# (lld picks its linker by the name it is run by), go in the root, with
# clang's headers in /lib/clang/23/include. NASM is TheTaaJ's (make
# nasm64), put as /nasm. The tree (the host test's copy, before its
# build) goes to /var/tmp/taaj-loaders-build. TAAJ_SH, HOST_NASM and
# HOST_REVISION are the host test's.
#
# ARCH=aarch64 in the environment (selfbuild-a64-1; make
# aarch64-loaders-build-test): AArch64's image's loader on an AArch64
# TheTaaJ - SCRIPT build/selfbuild/loaders-build-bootaa64.sh (BOOTAA64.EFI
# alone: no BIOS loader, no revision tool, so no NASM - give NASM as
# "none"), IMAGE the kernel's Image, LLVM_BIN llvm-aarch64's.
# tools/selfbuild-arch.sh says what differs (the boot, the limits).
#
# Not run on a development day; written and checked with sh -n and
# make -n (selfbuild-3). Long: some 20 compiles and links, then the
# comparison; not in test64.
set -eu

IMAGE=$1
DISK=$2
LOG=$3
SCRIPT=$4
LLVM_BIN=$5
NASM=$6
TAAJ_SH=$7
HOST_NASM=$8
HOST_REVISION=$9
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
. "$HERE/selfbuild-arch.sh"
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
OUTPUTS=${SCRIPT%.sh}.outputs
PLACE=/var/tmp/taaj-loaders-build
RESOURCE=$LLVM_BIN/../lib/clang/23/include
# Ten waits of ninety seconds at most (each ends when the line has run):
# monocypher.c is the longest compile, three times. On AArch64 (TCG,
# selfbuild-arch.sh's rule) BOOTAA64.EFI alone, 1.1 s on the host, about
# 50 s there: the hour every AArch64 limit has at least, forty waits.
WAIT=$(limit "$(waits 10)" "$(waits 40)")
TIME_LIMIT=$(limit 1500 3600)
# NASM "none": the script builds no BIOS loader (BOOTAA64.EFI alone).
BIOS=yes
[ "$NASM" = none ] && BIOS=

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
# lld-link: lld for TheTaaJ has the COFF linker only since selfbuild-3.
grep -aq 'lld-link' "$LLVM_BIN/lld" || fail "$LLVM_BIN/lld has no COFF linker (lld-link): built before selfbuild-3? make llvm64"
[ -z "$BIOS" ] || [ -f "$NASM" ] || fail "no $NASM (make nasm64)"
[ -f "$RESOURCE/stddef.h" ] || fail "no clang headers in $RESOURCE"

WORK=$(cd "$(dirname "$LOG")" && pwd)/$(basename "$LOG").work
case $WORK in
*/loaders-build.log.work) ;;
*) fail "LOG is not loaders-build.log: $LOG" ;;
esac
# The host's side first: the same script, the same tree, by TheTaaJ's sh
# language and the host's tools of the same releases - its files are
# make's (the host test says so, or stops this one).
HOST_WORK=/var/tmp/taaj-loaders-host-test-boot
KEEP=1 "$HERE/loaders-build-host-test.sh" "$SCRIPT" "$TAAJ_SH" "$HOST_NASM" "$HOST_REVISION" "$HOST_WORK" \
    || fail "the host's side of the test failed"
rm -rf "$WORK"
mkdir -p "$WORK"
mv "$HOST_WORK/tree" "$WORK/host"
mv "$HOST_WORK/clean" "$WORK/tree"
rm -rf "$HOST_WORK"

# TheTaaJ's disk: the tools, clang's headers, the tree at the place.
for d in lib lib/clang lib/clang/23 lib/clang/23/include var var/tmp; do
    directory "$d"
done
put clang "$LLVM_BIN/clang"
put ld.lld "$LLVM_BIN/lld"
put lld-link "$LLVM_BIN/lld"
[ -z "$BIOS" ] || put nasm "$NASM"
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

step() { # step NAME COMMAND...
    out="$(keys "echo == $1 ==") ret ~"
    shift
    for command in "$@"; do out="$out $(keys "$command") ret ~~"; done
    echo "$out"
}
steps="$(keys "cd $PLACE") ret ~"
steps="$steps $(step version 'clang --version' 'ld.lld --version' 'lld-link --version' ${BIOS:+'nasm -v'})"
steps="$steps $(keys 'echo == build ==') ret ~ $(keys 'time with programs sh loaders-build.sh') ret$WAIT"
steps="$steps $(keys 'echo == end ==') ret ~"

echo "Booting $MACHINE_NAME: TheTaaJ builds its loaders (log: $LOG; at most $TIME_LIMIT s)..."
DISK=$DISK KEYS="$steps" SMP=2 MEMORY=2G "$BOOT" "$IMAGE" "$LOG" "$TIME_LIMIT" > /dev/null 2> "$LOG.err" || true
tr -d '\r' < "$LOG" > "$WORK/log"
part() { # part NAME: the lines after "== NAME ==", up to the next mark
    awk -v start="== $1 ==" '$0 == start || index($0, "> " start) && substr($0, length($0) - length(start) + 1) == start { on = 1; next } /(^|> )== [a-z-]+ ==$/ { on = 0 } on' "$WORK/log"
}
grep -aq '== end ==$' "$WORK/log" || fail "the steps did not all run (the build took too long, or the machine stopped)"
part version > "$WORK/version.txt"
grep -aq 'clang version 23\.1\.5' "$WORK/version.txt" || fail "TheTaaJ's clang is not 23.1.5: $(grep -a 'clang' "$WORK/version.txt" | head -1)"
[ "$(grep -ac 'LLD 23\.1\.5' "$WORK/version.txt")" -ge 2 ] \
    || fail "ld.lld and lld-link on TheTaaJ did not both say LLD 23.1.5: $(grep -a 'LLD' "$WORK/version.txt" | tr '\n' ' ')"
[ -z "$BIOS" ] || grep -aq 'NASM version 3\.01' "$WORK/version.txt" || fail "TheTaaJ's nasm is not 3.01"
part build > "$WORK/build.txt"
grep -aE '^(error|FAIL|loaders-build:)|: error:|lld-link: error|ld.lld: error' "$WORK/build.txt" | head -3 > "$WORK/errors.txt" || true
[ -s "$WORK/errors.txt" ] && fail "the build on TheTaaJ said: $(head -1 "$WORK/errors.txt")"
grep -aq '^== loaders-build: done' "$WORK/build.txt" \
    || fail "the script did not finish on TheTaaJ; its last lines: $(tail -3 "$WORK/build.txt" | tr '\n' ' ')"
grep -aE '"(clang|ld.lld|lld-link|nasm|revision|sh)" killed' "$WORK/log" && fail "a program of the build was killed"

# Every file: TheTaaJ's against the host's run, then against make's own.
while read -r kind path; do
    mkdir -p "$WORK/taaj/$(dirname "$path")"
    "$TFSTOOL" get "$DISK" "$DISK_PLACE/$path" > "$WORK/taaj/$path" 2> /dev/null || fail "TheTaaJ's build made no $path"
done < "$OUTPUTS"
python3 -I "$HERE/selfbuild-compare.py" --kinds header,nasm-bin,nasm-object,loader-object,loader,tool "$OUTPUTS" "$WORK/host" "$WORK/taaj" \
    > "$WORK/compare.txt" || fail "built on TheTaaJ, not the host's: $(head -3 "$WORK/compare.txt" | tr '\n' ' ') (all: $WORK/compare.txt)"
python3 -I "$HERE/selfbuild-compare.py" --kinds header,nasm-bin,nasm-object,loader-object,loader "$OUTPUTS" "$ROOT" "$WORK/taaj" \
    > "$WORK/compare-make.txt" || fail "TheTaaJ's loaders are not make's: $(head -3 "$WORK/compare-make.txt" | tr '\n' ' ')"
took=$(grep -aEo '^took [0-9.]+ s' "$WORK/build.txt" | head -1)
echo "loaders-build ($ARCH): TheTaaJ built its loaders (its sh, clang, ld.lld, lld-link, nasm, and the revision tool it built)${took:+ in ${took#took }}: $(tail -1 "$WORK/compare.txt" | sed 's/^selfbuild-compare: //') as the host's run; $(tail -1 "$WORK/compare-make.txt" | sed 's/^selfbuild-compare: //') with make's"
