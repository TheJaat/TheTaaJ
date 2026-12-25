#!/bin/sh
# percpu-test.sh - libc's per-CPU C files (setjmp.c, fenv.c) built for
# one CPU with tools/percpu-test.c and run on QEMU as a bare machine
# (K166). `make percpu-test` runs it for every CPU of docs/port-contract.md.
#
#   usage: percpu-test.sh CPU OUT
#
# CPU: x86_64 aarch64 riscv64 i686 riscv32 loongarch64 armv7 ppc64le
# ppc64 s390x mips64el sparc64. OUT: a directory for the program and the
# log. Run where qemu-system-* for the CPU is installed (the Arm, RISC-V
# and LoongArch machines; since k173-7 MIPS64's Malta and SPARC64's
# sun4u, also from ~/opt/qemu-misc; QEMU's x86 machines boot no ELF this
# way, and the PowerPC and s390x ones are not installed here - built
# only, which still checks every instruction assembles for the CPU). On
# MIPS64 and SPARC64 libc/c/fp128.c is linked in too: percpu-test.c
# checks long double there (on SPARC64 through the _Qp_* functions). The
# compiler is clang (PATH's first: the Makefile gives the system's,
# whose LLVM has every target, until host-tools' llvm-23.1.5-all is the
# one in use), the linker ld.lld.
#
# Passed: the program's last line is "percpu-test: passed". Each run is
# at most 60 seconds.

set -eu
[ $# -eq 2 ] || { echo "usage: percpu-test.sh CPU OUT" >&2; exit 2; }
CPU=$1
OUT=$2
ROOT=$(cd "$(dirname "$0")/.." && pwd)

# flags | the link address (RAM on QEMU's machine) | the QEMU command, or
# nothing for a CPU that is built only.
case $CPU in
aarch64) FLAGS="--target=aarch64-unknown-none-elf"; AT=0x40080000
    QEMU="qemu-system-aarch64 -M virt -cpu cortex-a57 -semihosting" ;;
armv7) FLAGS="--target=armv7a-none-eabihf -mfloat-abi=hard -mfpu=vfpv3-d16 -marm"; AT=0x40010000
    QEMU="qemu-system-arm -M virt -cpu cortex-a15 -semihosting" ;;
riscv64) FLAGS="--target=riscv64-unknown-elf -march=rv64gc -mabi=lp64d -mcmodel=medany"; AT=0x80000000
    QEMU="qemu-system-riscv64 -M virt -bios none" ;;
riscv32) FLAGS="--target=riscv32-unknown-elf -march=rv32gc -mabi=ilp32d -mcmodel=medany"; AT=0x80000000
    QEMU="qemu-system-riscv32 -M virt -bios none" ;;
loongarch64) FLAGS="--target=loongarch64-unknown-none-elf -march=loongarch64 -mabi=lp64d"; AT=0x200000
    QEMU="qemu-system-loongarch64 -M virt -m 512M" ;;
x86_64) FLAGS="--target=x86_64-unknown-none-elf -mno-red-zone"; AT=0x200000; QEMU= ;;
i686) FLAGS="--target=i686-unknown-none-elf -march=pentium4 -mfpmath=sse"; AT=0x200000; QEMU= ;;
ppc64le) FLAGS="--target=powerpc64le-unknown-none-elf -mcpu=pwr8 -mabi=elfv2"; AT=0x200000; QEMU= ;;
ppc64) FLAGS="--target=powerpc64-unknown-none-elf -mcpu=pwr8 -mabi=elfv2"; AT=0x200000; QEMU= ;;
s390x) FLAGS="--target=s390x-unknown-none-elf -march=z10"; AT=0x200000; QEMU= ;;
# MIPS64 and SPARC64 (k173-7): run where Debian's qemu-system-mips and
# qemu-system-sparc are on PATH or unpacked in ~/opt/qemu-misc. Malta
# loads the ELF itself (kseg0, the boot code jumps to the entry); sun4u
# takes a flat image, which OpenBIOS loads at 0x404000 and jumps to.
# -G0 on MIPS: no small data reached through gp, which nothing sets up
# here (the constants were read from 0 - 0x7f28).
mips64el) FLAGS="--target=mips64el-unknown-none-elf -march=mips64r2 -mabi=64 -mno-abicalls -G0"; AT=0xffffffff80200000
    QEMU="qemu-system-mips64el -M malta -cpu Loongson-3A1000 -m 64M" ;;
sparc64) FLAGS="--target=sparcv9-unknown-none-elf -mcpu=v9 -mcmodel=medlow"; AT=0x404000; FLAT=yes
    QEMU="qemu-system-sparc64 -M sun4u -m 256M" ;;
*) echo "percpu-test: no CPU $CPU" >&2; exit 2 ;;
esac

mkdir -p "$OUT"
# long double's software (fp128.c) for the two CPUs whose long double
# percpu-test.c checks (k173-7).
PARTS="$ROOT/tools/percpu-test.c $ROOT/libc/c/setjmp.c $ROOT/libc/c/fenv.c"
case $CPU in mips64el|sparc64) PARTS="$PARTS $ROOT/libc/c/fp128.c" ;; esac
# libc's own flags for its parts (LIBC_PART_FLAGS): strict FP exceptions,
# no contraction - and the warning that some CPUs' clang does not model
# strict exceptions off, as libc-check-* has it.
CFLAGS="$FLAGS -std=c11 -O2 -Wall -Wextra -Werror -ffreestanding -fno-pic -fno-stack-protector \
    -ffp-contract=off -ffp-exception-behavior=strict -Wno-unsupported-floating-point-opt \
    -nostdlibinc -isystem $ROOT/libc/include -DPERCPU_NAME=\"$CPU\""
for part in $PARTS; do
    # shellcheck disable=SC2086
    clang $CFLAGS -c "$part" -o "$OUT/$(basename "$part" .c).o"
done
# Everything from the link address on, in one place QEMU loads.
printf 'ENTRY(_start)\nSECTIONS {\n  . = %s;\n  .text : { *(.text .text.*) }\n  .rodata : { *(.rodata .rodata.* .srodata .srodata.*) }\n  .data : { *(.data .data.* .sdata .sdata.* .got .got.*) }\n  .bss : { *(.bss .bss.* .sbss .sbss.* COMMON) }\n}\n' "$AT" > "$OUT/link.ld"
objects=
for part in $PARTS; do objects="$objects $OUT/$(basename "$part" .c).o"; done
# shellcheck disable=SC2086
ld.lld -static -nostdlib -T "$OUT/link.ld" $objects -o "$OUT/percpu-test"
BOOTED=$OUT/percpu-test
if [ "${FLAT:-}" = yes ]; then
    llvm-objcopy -O binary "$OUT/percpu-test" "$OUT/percpu-test.bin"
    BOOTED=$OUT/percpu-test.bin
fi

if [ -z "$QEMU" ]; then
    echo "percpu-test ($CPU): built, not run (no QEMU machine for it here)"
    exit 0
fi
qemu=${QEMU%% *}
if ! command -v "$qemu" > /dev/null && [ -x "$HOME/opt/qemu-misc/usr/bin/$qemu" ]; then
    QEMU="$HOME/opt/qemu-misc/usr/bin/$QEMU"
    qemu=${QEMU%% *}
fi
if ! command -v "$qemu" > /dev/null; then
    echo "percpu-test ($CPU): built, not run ($qemu not found)"
    exit 0
fi
# The machines that cannot stop themselves (LoongArch) are stopped by
# the timeout once the last line is out; the others stop at once.
# shellcheck disable=SC2086
timeout -k 5 60 $QEMU -nographic -no-reboot -kernel "$BOOTED" > "$OUT/log" 2>&1 &
pid=$!
waited=0
while kill -0 $pid 2> /dev/null && [ $waited -lt 60 ]; do
    if grep -q "^percpu-test: \(passed\|FAILED\)" "$OUT/log" 2> /dev/null; then
        sleep 1
        kill $pid 2> /dev/null || true
        break
    fi
    sleep 1
    waited=$((waited + 1))
done
wait $pid 2> /dev/null || true
tr -d '\r' < "$OUT/log" | grep "^percpu-test\|^  " | sed "s/^/  [$CPU] /"
if tr -d '\r' < "$OUT/log" | grep -q "^percpu-test: passed"; then
    echo "percpu-test ($CPU): passed on $qemu"
else
    echo "percpu-test ($CPU): FAILED (log: $OUT/log)" >&2
    exit 1
fi
