#!/bin/sh
# self-build-reference.sh - make's side of a self-build test (selfbuild-7,
# J97/J25): keys made for the test, make's own build of this commit with
# them, the driver's scripts for the copy's place, and make's products
# under the driver's names - what TheTaaJ's build of itself must equal.
#
#   usage: self-build-reference.sh WORK PLACE RUST_SRC LINKER
#
# MAKE and KERNEL_SIGN, PKGTOOL (the host's builds) in the environment;
# ARCH, the CPU whose image is built (x86_64, the default, or aarch64:
# selfbuild-a64-1) - its driver's outputs are what is copied.
# Writes, in WORK (made if not there):
#   keys/kernel.key, keys/signing.{seed,pub}   made for the test - never
#            this tree's own keys or a real installation's
#   scripts/ make self-build-scripts' output for a copy at PLACE, Rust's
#            sources at RUST_SRC, linked by LINKER (self-build-config.sh;
#            given for both CPUs' targets: only ARCH's are built)
#   make/PATH   make's products, PATH each one's line in
#            scripts/self-build-ARCH.outputs; the test disk is
#            repro-test-disk's (REPRO_DISKS=yes, the same signing key),
#            AArch64's repro-a64-test-disk's (aarch64-test-disk's recipe)
#   make.txt what make said
# make's build is this tree's: iso64 and cprogs64 with KERNEL_KEY the
# test's (so the loaders built here carry its public half until the
# next ordinary make, which writes kernel-key.h again), and the AArch64
# UEFI loader (the loaders' script builds it too). For AArch64:
# kernel-aarch64, aarch64-esp (BOOTAA64.EFI with the test key's half,
# the Image signed with it) and cprogs-aarch64.
set -eu
[ $# -eq 4 ] || { echo "usage: self-build-reference.sh WORK PLACE RUST_SRC LINKER" >&2; exit 2; }
WORK=$1
PLACE=$2
RUST_SRC=$3
LINKER=$4
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
ARCH=${ARCH:-x86_64}
fail() {
    echo "self-build-reference: $1" >&2
    exit 1
}
case $ARCH in
x86_64) REFERENCE=self-build-reference DISK_TARGET=repro-test-disk ;;
aarch64) REFERENCE=self-build-reference-aarch64 DISK_TARGET=repro-a64-test-disk ;;
*) fail "ARCH is x86_64 or aarch64, not $ARCH" ;;
esac
for name in MAKE KERNEL_SIGN PKGTOOL; do
    eval "value=\${$name:-}"
    [ -n "$value" ] || fail "$name is not set"
done
mkdir -p "$WORK/keys"
WORK=$(cd "$WORK" && pwd)
[ ! -e "$WORK/keys/kernel.key" ] || fail "$WORK/keys has keys already: a test makes its own"
"$KERNEL_SIGN" keygen "$WORK/keys/kernel.key" || fail "no kernel key"
"$PKGTOOL" key "$WORK/keys/signing" > /dev/null || fail "no signing key"

: > "$WORK/make.txt"
run_make() {
    (cd "$ROOT" && "$MAKE" --no-print-directory "$@") >> "$WORK/make.txt" 2>&1 \
        || fail "make $1 failed: $(tail -3 "$WORK/make.txt" | tr '\n' ' ') (all: $WORK/make.txt)"
}
run_make $REFERENCE KERNEL_KEY="$WORK/keys/kernel.key"
run_make $DISK_TARGET REPRO_DISKS=yes SIGNING_KEY="$WORK/keys/signing" REPRO_DISK_AT="$WORK/make-disk"
run_make self-build-scripts SELF_BUILD_PLACE="$PLACE" SELF_BUILD_SCRIPTS="$WORK/scripts" SELF_BUILD_RUST_SRC="$RUST_SRC" \
    SELF_BUILD_LINKER="$LINKER" SELF_BUILD_A64_LINKER="$LINKER" SIGNING_KEY="$WORK/keys/signing"
# make's products under the driver's names, before anything else
# touches the tree.
while read -r kind path; do
    mkdir -p "$WORK/make/$(dirname "$path")"
    if [ "$kind" = disk ]; then
        cp "$WORK/make-disk/test.disk" "$WORK/make/$path"
    else
        cp "$ROOT/$path" "$WORK/make/$path" || fail "make built no $path"
    fi
done < "$WORK/scripts/self-build-$ARCH.outputs"
rm -rf "$WORK/make-disk"
echo "self-build-reference: $(wc -l < "$WORK/scripts/self-build-$ARCH.outputs") of make's products ($ARCH) in $WORK/make, with keys made for the test"
