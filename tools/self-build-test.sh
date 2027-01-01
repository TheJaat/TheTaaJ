#!/bin/sh
# self-build-test.sh - TheTaaJ builds itself (selfbuild-7, J97/J25): a
# boot in which TheTaaJ runs the driver (build/selfbuild/self-build/
# self-build-x86_64.sh) on a copy of the tree, with its own clang, lld,
# nasm, cargo, rustc and disk tools - and every product it makes is make's,
# byte for byte. Also step 8 (self-build-again-test): the image and test
# disk TheTaaJ made, booted, build themselves again, the same bytes.
#
#   usage: self-build-test.sh IMAGE DISK LOG WORK REFERENCE LLVM_BIN NASM CARGO RUSTC DISKTOOLS
#
# IMAGE boots; DISK is the disk it boots with (the Makefile made it: a
# test disk, or for step 8 the test disk the first build made, grown, with
# cargo and rustc signed into its /bin/signed); WORK is
# tools/self-build-reference.sh's (the keys, the scripts for TheTaaJ's
# place /var/tmp/taaj-self-build). REFERENCE: what the products must be,
# under the driver's names - make's (WORK/make) or, for step 8, the first
# build's. LLVM_BIN: TheTaaJ's LLVM (make llvm64): clang, lld (as ld.lld,
# lld-link and cargo's rust-lld), llvm-ar, llvm-objcopy, llvm-nm, and
# clang's headers beside it (../lib/clang/23/include). NASM: nasm64's.
# CARGO, RUSTC: TheTaaJ's (cargo64, rustc64). DISKTOOLS: tfstool, pkgtool,
# esptool, mkiso and rustc-remap built for TheTaaJ (disktools64:
# NAME-x86_64).
#
# On the disk: the copy (tools/self-build-tree.sh) at /var/tmp/taaj-self-
# build - tree/, vendor/, home/ (CARGO_HOME) - Rust's library at
# /lib/rustlib/src/rust/library and the release's x86_64-unknown-none
# rlibs at /lib/rustlib/x86_64-unknown-none/lib (TheTaaJ's sysroot is
# "/"), and the tools. TheTaaJ runs the driver under `time with programs
# sh`; the host takes out/ back with tfstool and compares it.
#
# The time limit: 18000 s (5 hours). The steps' own boot tests, each
# limited from its measured runs, add up to about that: user-build-test
# 4200 s, libc-build-test 6000, kernel-build-test 1500, loaders-build-
# test 1500, sign-build-test 900, image-build-test 600, diskbuild-test
# 1500, and crypto's C (user-build-test's ten waits, 900): 17100 s, each
# with a boot of its own. The driver also copies the products to out/
# (about 120 MB). Long: not part of test64, a night's test alone.
#
# ARCH=aarch64 in the environment (selfbuild-a64-1; make
# aarch64-self-build-test, aarch64-self-build-again-test): AArch64's
# image built on an AArch64 TheTaaJ, under TCG - the driver
# self-build-aarch64.sh; IMAGE AArch64's EFI partition (make's
# build/aarch64/esp.img, or for step 8 the one the first run made),
# booted by QEMU's UEFI firmware, so that step 8 boots TheTaaJ's own
# loader and Image; LLVM_BIN, CARGO, RUSTC llvm-, cargo- and
# rustc-aarch64's; NASM "none" (AArch64's image has no BIOS loader);
# DISKTOOLS' NAME-aarch64; the kernel's rlibs
# aarch64-unknown-none-softfloat. The limit: TIME_LIMIT below, from the
# host's run (tools/selfbuild-arch.sh and the selfbuild-a64-1 journal
# say how).
set -eu
[ $# -eq 10 ] || { echo "usage: self-build-test.sh IMAGE DISK LOG WORK REFERENCE LLVM_BIN NASM CARGO RUSTC DISKTOOLS" >&2; exit 2; }
IMAGE=$1
DISK=$2
LOG=$3
WORK=$4
REFERENCE=$5
LLVM_BIN=$6
NASM=$7
CARGO=$8
RUSTC=$9
DISKTOOLS=${10}
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
. "$HERE/selfbuild-arch.sh"
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
PLACE=/var/tmp/taaj-self-build
RESOURCE=$LLVM_BIN/../lib/clang/23/include
case $ARCH in
x86_64) KERNEL_TARGET=x86_64-unknown-none WHAT="its PC image" ;;
aarch64) KERNEL_TARGET=aarch64-unknown-none-softfloat WHAT="its AArch64 image (Image, EFI partition)" ;;
esac
# On the PC two hundred waits of ninety seconds at most: 18000 s
# (above). On AArch64, under TCG (selfbuild-arch.sh's rule): the host ran
# the whole AArch64 driver from nothing in 160 s (2026-12-22), so about
# 7200 s (two hours) there; five times that, 36000 s (ten hours), and
# 395 waits. Long, but a night's test, not over a day: a whole
# self-build of AArch64 under TCG is meant to run.
WAIT=$(limit "$(waits 200)" "$(waits 395)")
TIME_LIMIT=$(limit 18300 36300)
# NASM "none": AArch64's image has no BIOS loader.
[ "$NASM" = none ] && NASM=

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
OUTPUTS=$WORK/scripts/self-build-$ARCH.outputs
for file in "$IMAGE" "$DISK" "$OUTPUTS" "$WORK/keys/kernel.key" "$CARGO" "$RUSTC" ${NASM:+"$NASM"}; do
    [ -f "$file" ] || fail "no $file"
done
for tool in clang lld llvm-ar llvm-objcopy llvm-nm; do
    [ -f "$LLVM_BIN/$tool" ] || fail "no $LLVM_BIN/$tool (make llvm64)"
done
[ -f "$RESOURCE/stddef.h" ] || fail "no clang headers in $RESOURCE"
for tool in tfstool pkgtool esptool mkiso rustc-remap; do
    [ -f "$DISKTOOLS/$tool-$ARCH" ] || fail "no $DISKTOOLS/$tool-$ARCH (make disktools64, or disktools-aarch64)"
done
SYSROOT=$(rustup run 1.100.0 rustc --print sysroot) || fail "no host rustc 1.100.0"
LIBS=$SYSROOT/lib/rustlib/$KERNEL_TARGET/lib
ls "$LIBS"/libcore-*.rlib > /dev/null 2>&1 || fail "rustc 1.100.0 has no $KERNEL_TARGET (rustup target add)"
RUN=$(cd "$(dirname "$LOG")" && pwd)/$(basename "$LOG").run
rm -rf "$RUN"
mkdir -p "$RUN"

# The copy.
"$HERE/self-build-tree.sh" "$RUN/copy" "$WORK/scripts" "$WORK/keys/kernel.key" > "$RUN/tree.txt" 2>&1 \
    || fail "self-build-tree.sh: $(tail -2 "$RUN/tree.txt" | tr '\n' ' ')"

# The tools, where a TheTaaJ with them has them: LLVM's in the root
# (clang finds its headers at lib/clang/23 from there), lld by each name
# that picks its linker, and as cargo's rust-lld; the disk tools in bin.
put clang "$LLVM_BIN/clang"
put ld.lld "$LLVM_BIN/lld"
put lld-link "$LLVM_BIN/lld"
for tool in llvm-ar llvm-objcopy llvm-nm; do
    put $tool "$LLVM_BIN/$tool"
done
[ -z "$NASM" ] || put nasm "$NASM"
for d in lib lib/clang lib/clang/23 lib/clang/23/include lib/rustlib lib/rustlib/$HOST_TARGET lib/rustlib/$HOST_TARGET/bin \
    lib/rustlib/$KERNEL_TARGET lib/rustlib/$KERNEL_TARGET/lib lib/rustlib/src lib/rustlib/src/rust var var/tmp; do
    directory "$d"
done
put "lib/rustlib/$HOST_TARGET/bin/rust-lld" "$LLVM_BIN/lld"
put bin/cargo "$CARGO"
put bin/rustc "$RUSTC"
for tool in tfstool pkgtool esptool mkiso rustc-remap; do
    put "bin/$tool" "$DISKTOOLS/$tool-$ARCH"
done
for d in $(cd "$RESOURCE" && find . -mindepth 1 -type d | sort); do
    directory "lib/clang/23/include/${d#./}"
done
for f in $(cd "$RESOURCE" && find . -type f | sort); do
    put "lib/clang/23/include/${f#./}" "$RESOURCE/${f#./}"
done
for file in "$LIBS"/*.rlib "$LIBS"/*.rmeta; do
    put "lib/rustlib/$KERNEL_TARGET/lib/$(basename "$file")" "$file"
done
# A tree's files, a tfstool each, directories first (sorted: byte order).
put_tree() { # put_tree HOST_DIR DISK_DIR
    for d in $(cd "$1" && LC_ALL=C find . -type d | LC_ALL=C sort); do
        d=${d#./}
        [ "$d" = . ] && d=
        directory "$2${d:+/$d}"
    done
    (cd "$1" && LC_ALL=C find . -type f | LC_ALL=C sort) > "$RUN/files.txt"
    while read -r f; do
        put "$2/${f#./}" "$1/${f#./}"
    done < "$RUN/files.txt"
}
put_tree "$RUN/copy/rust/library" lib/rustlib/src/rust/library
DISK_PLACE=${PLACE#/}
# PLACE's parents first: tfstool's mkdir makes one level, and a fresh
# test disk has no var/tmp (m4-all-1's night test, the first boot).
parent=
for level in $(echo "$DISK_PLACE" | tr '/' ' '); do
    parent=${parent:+$parent/}$level
    directory "$parent"
done
for part in tree vendor home; do
    put_tree "$RUN/copy/$part" "$DISK_PLACE/$part"
done
rm -rf "$RUN/copy"

steps="$(keys "cd $PLACE/tree") ret ~"
steps="$steps $(keys 'echo == version ==') ret ~ $(keys 'cargo -V') ret ~~ $(keys 'clang --version') ret ~~"
steps="$steps $(keys 'export CARGO_BUILD_JOBS=4') ret ~"
steps="$steps $(keys 'echo == build ==') ret ~ $(keys "time with programs sh build/selfbuild/self-build/self-build-$ARCH.sh") ret$WAIT"
steps="$steps $(keys 'echo == end ==') ret ~"
echo "Booting $MACHINE_NAME: TheTaaJ builds itself (log: $LOG; at most $TIME_LIMIT s)..."
if [ "$ARCH" = aarch64 ]; then
    # Started by QEMU's UEFI firmware from the EFI partition IMAGE: its
    # BOOTAA64.EFI checks and loads its Image (aarch64-boot.sh's UEFI).
    UEFI=$IMAGE DISK=$DISK KEYS="$steps" SMP=4 SLOTS=5 MEMORY=6G "$BOOT" "$IMAGE" "$LOG" "$TIME_LIMIT" > /dev/null 2> "$LOG.err" || true
else
    DISK=$DISK KEYS="$steps" SMP=4 MEMORY=6G "$BOOT" "$IMAGE" "$LOG" "$TIME_LIMIT" > /dev/null 2> "$LOG.err" || true
fi
tr -d '\r' < "$LOG" > "$RUN/log"
grep -aq '== end ==$' "$RUN/log" || fail "the steps did not all run (the build took too long, or the machine stopped)"
awk '$0 == "== build ==" || /> == build ==$/ { on = 1; next } /(^|> )== end ==$/ { on = 0 } on' "$RUN/log" > "$RUN/build.txt"
grep -aE '^(error|FAIL)|^[a-z-]+: .*failed' "$RUN/build.txt" | head -3 > "$RUN/errors.txt" || true
[ -s "$RUN/errors.txt" ] && fail "the build on TheTaaJ said: $(head -1 "$RUN/errors.txt")"
grep -aq '^== self-build: done' "$RUN/build.txt" \
    || fail "the driver did not finish on TheTaaJ; its last lines: $(grep -av '^ *\(CC\|Compiling\) ' "$RUN/build.txt" | tail -3 | tr '\n' ' ')"
grep -aE '"(cargo|rustc|rust-lld|ld.lld|lld-link|clang|llvm-ar|llvm-objcopy|llvm-nm|nasm|awk|sh|tfstool|pkgtool|esptool|mkiso)" killed' "$RUN/log" \
    && fail "a program of the build was killed"

# out/, taken back, against REFERENCE.
while read -r kind path; do
    mkdir -p "$RUN/out/$(dirname "$path")"
    "$TFSTOOL" get "$DISK" "$DISK_PLACE/tree/out/$path" > "$RUN/out/$path" 2> /dev/null || fail "TheTaaJ's build has no out/$path"
done < "$OUTPUTS"
python3 -I "$HERE/selfbuild-compare.py" "$OUTPUTS" "$REFERENCE" "$RUN/out" > "$RUN/compare.txt" \
    || fail "built on TheTaaJ, not as $REFERENCE: $(head -3 "$RUN/compare.txt" | tr '\n' ' ') (all: $RUN/compare.txt)"
took=$(grep -aEo '^took [0-9.]+ s' "$RUN/build.txt" | tail -1)
echo "self-build ($ARCH): TheTaaJ built $WHAT and a test disk from its own tree${took:+ in ${took#took }}: $(tail -1 "$RUN/compare.txt" | sed 's/^selfbuild-compare: //') as $REFERENCE (out/: $RUN/out)"
