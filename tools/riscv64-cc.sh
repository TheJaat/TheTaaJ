#!/bin/sh
# riscv64-cc.sh - the C compiler the crypto crate's build script runs
# (it runs $CC) when `user/` and libc are built for RISC-V 64 (K169,
# user-riscv64-1): clang for rv64gc and the lp64d ABI, freestanding,
# with TheTaaJ's libc headers.
#
# Why: crypto/build.rs knows the flags for x86_64 and AArch64 only; for
# any other target it compiles Monocypher and BearSSL as for the host,
# and no RISC-V program links ("... is incompatible"). The arm for
# RISC-V is asked of the crate's owner (the mailbox, 125); until it is
# in, the Makefile's RISC-V rules name this script as $CC, which adds
# what that arm would. Once it is in, the flags are only given twice,
# the same both times, and this script can go.
ROOT=$(cd "$(dirname "$0")/.." && pwd)
exec clang --target=riscv64-unknown-elf -march=rv64gc -mabi=lp64d -mcmodel=medany \
    -ffreestanding -fno-stack-protector -nostdlibinc -isystem "$ROOT/libc/include" "$@"
