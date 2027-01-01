# selfbuild-arch.sh - what differs between a CPU's forms of the
# self-build's boot tests (selfbuild-a64-1, J97/J25): read with `.` by
# tools/user-build-test.sh, libc-build-test.sh, loaders-build-test.sh,
# sign-build-test.sh, image-build-test.sh and self-build-test.sh, so
# that the PC's script is AArch64's too, with ARCH in the environment,
# not a copy of it.
#
# In: ARCH (x86_64, the default, or aarch64); SCRIPTS (kernel64's
# scripts/) and HERE (tools/), set by the script first.
# Out:
#   ARCH          x86_64 or aarch64
#   HOST_TARGET   what TheTaaJ's rustc says it runs on (ARCH-unknown-taaj),
#                 where its std and rust-lld are on the disk
#   BOOT          a script with qemu-boot.sh's interface (IMAGE LOG
#                 SECONDS; DISK, KEYS, SMP, MEMORY, SLOTS): the PC's
#                 qemu-boot.sh, booting the ISO; on AArch64
#                 tools/aarch64-as-qemu-boot.sh (K168), booting the
#                 kernel's Image on QEMU's virt machine, the disk on
#                 virtio-mmio as AArch64's other tests have it
#   MACHINE_NAME  what "Booting ..." says
#   waits N       N waits ("~~": ninety seconds at most each, ending
#                 when the line has run), for after a long command
#   limit PC A64  the first word on the PC, the second on AArch64: each
#                 script's time limit and waits
#
# AArch64 is emulated (TCG) wherever the tests run - also on a host with
# KVM, which runs only the PC's guests - so its limits come from what
# was measured, not from the PC's:
#   1. The host's own run of each step (aarch64-self-build-plan-test's
#      driver from nothing, 4 jobs, 2026-12-22): crypto's C 3.4 s, user/
#      107 s, libc 38 s, the kernel 9.3 s, the loader 1.1 s, signing,
#      the EFI partition, the test disk and out/ under 1 s each - 160 s
#      in all.
#   2. TheTaaJ on the PC under KVM builds user/ in 537 s (user-build-1's
#      run), the host in 107 s: 5.0 times.
#   3. AArch64 under TCG against the PC under KVM, the same releases of
#      cargo and rustc, 2 CPUs: cargo-test.sh's hello "in full" 97-112 s
#      against 10.75-12.59 s (journal entries 783, 784), 9.0 times;
#      rustc compiling taajfs 20.33 s against 2.51 s (783), 8.1 times.
# So AArch64 TheTaaJ takes about 45 times the host's time, and a test's
# limit is five times that estimate (the ratios are each measured on
# one workload; LTO's long single-threaded links weigh more in user/),
# at least an hour (a boot under TCG and its typed lines take minutes
# whatever the work). The table is in docs/journal/1200-selfbuild-a64-1.md.
ARCH=${ARCH:-x86_64}
case $ARCH in
x86_64)
    HOST_TARGET=x86_64-unknown-taaj
    BOOT=$SCRIPTS/qemu-boot.sh
    MACHINE_NAME=x86_64
    ;;
aarch64)
    HOST_TARGET=aarch64-unknown-taaj
    BOOT=$HERE/aarch64-as-qemu-boot.sh
    MACHINE_NAME="AArch64 (emulated)"
    ;;
*)
    echo "FAIL: ARCH is x86_64 or aarch64, not $ARCH"
    exit 1
    ;;
esac
waits() {
    w=
    n=0
    while [ "$n" -lt "$1" ]; do
        w="$w ~~"
        n=$((n + 1))
    done
    echo "$w"
}
limit() {
    if [ "$ARCH" = aarch64 ]; then echo "$2"; else echo "$1"; fi
}
