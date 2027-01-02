#!/bin/sh
# unsafe-check.sh - every `unsafe` says why it is sound (K112).
#
#   make unsafe-check      (or: USER_A64_BINS="..." sh tools/unsafe-check.sh)
#
# Runs clippy with two of its lints made errors, and no other:
#   - undocumented_unsafe_blocks: an `unsafe` block, or `unsafe impl`,
#     needs a `// SAFETY:` comment just above it - what makes it sound;
#   - missing_safety_doc: a public `unsafe fn` needs a `# Safety`
#     section - what its caller must promise.
# Over every crate the system is built from, for each CPU it is built
# for: the kernel, the programs (user/) and the C library for both, and
# the crates with logic tested on the host. Exits non-zero, naming each
# place, if any is missing (journal entry 121).

set -u
cd "$(dirname "$0")/.." || exit 1

A64=aarch64-unknown-none-softfloat
# user/ and libc/: hard float (hardfloat-1) - their own targets, built
# from source with the pinned rustc, which needs RUSTC_BOOTSTRAP=1.
USER_A64=aarch64-unknown-none
# One Rust for all of them, the one the kernel, user/ and libc/ pin: the
# host crates otherwise get the machine's default, which differs between
# machines, and may have no clippy.
RUST=$(sed -n 's/^channel = "\(.*\)"/\1/p' kernel/kernel64/rust-toolchain.toml)
LINTS="-A clippy::all -D clippy::undocumented_unsafe_blocks -D clippy::missing_safety_doc"
failed=0

lint() { # lint DIR [cargo arguments]: one crate, one target
    dir=$1
    shift
    out=$(cd "$dir" && cargo "+$RUST" clippy --release --quiet "$@" -- $LINTS 2>&1)
    if [ $? -ne 0 ]; then
        echo "$out" | grep -A4 "^error" | grep -E "^error|-->" | sed "s|-->  *|  $dir/|"
        failed=1
    fi
}

lint kernel/kernel64
lint kernel/kernel64 --target "$A64"
export RUSTC_BOOTSTRAP=1
lint libc
lint libc --target "$USER_A64"
# The kernel for RISC-V 64 too (K169): its arch/riscv64 is code no other
# target compiles; and libc's Rust half, for the programs (user-riscv64-1).
# With the system's clang (SYSTEM_PATH, from the Makefile): crypto's build
# script compiles C for the target, and host-tools' LLVM 23, first on PATH
# where it is built, has no RISC-V (night-b2's night test, 2026-12-12).
ALL_PATH=$PATH
PATH=${SYSTEM_PATH:-$PATH}
lint kernel/kernel64 --target riscv64imac-unknown-none-elf
lint libc --target riscv64gc-unknown-none-elf
PATH=$ALL_PATH
# user/ for AArch64: only the programs built for it (the Makefile's
# USER_A64_BINS) - the PC's port programs are not.
lint user
lint user --target "$USER_A64" $(for bin in ${USER_A64_BINS:?run it as make unsafe-check}; do printf -- '--bin %s ' "$bin"; done)
unset RUSTC_BOOTSTRAP
# The crypto crate with its C names (K176) and the audited libraries (K177): their pointers are its unsafe.
lint crypto --features c,audited
# The C names of tls, image and http (k235-web-1: taaj/tls.h, taaj/image.h,
# taaj/http.h in libc): their pointers are their unsafe.
lint tls --lib --features c
lint image --lib --features c
lint http --lib --features c
# The C names of ttf (k235-fonts-1: taaj/font.h in libc).
lint ttf --lib --features c
for dir in kernel/abi heap virtio taajfs fileserver net tls pkg gui gfx input lineedit console ahci nvme usb e1000 igb rtl8168 registry acpi; do
    [ -f "$dir/Cargo.toml" ] && lint "$dir" --lib
done

if [ $failed -eq 0 ]; then
    echo "unsafe-check: every unsafe block, impl and public unsafe fn says why"
fi
exit $failed
