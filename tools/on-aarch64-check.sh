#!/bin/sh
# on-aarch64-check.sh - checks tools/on-aarch64.sh and
# tools/aarch64-as-qemu-boot.sh without booting (K168): a made-up
# scripts directory whose test boots through "$HERE/qemu-boot.sh" and
# whose aarch64-boot.sh only writes down what it was given.
#
#   usage: on-aarch64-check.sh WORK

set -u
WORK=$1
HERE=$(cd "$(dirname "$0")" && pwd)
fail() { echo "FAIL: on-aarch64-check: $1"; exit 1; }

case $WORK in ''|/) fail "WORK must be a directory to make" ;; esac
rm -rf "$WORK/scripts" "$WORK/shim"
mkdir -p "$WORK/scripts" || fail "cannot make $WORK/scripts"
S=$WORK/scripts
cat > "$S/qemu-boot.sh" <<'END'
#!/bin/sh
echo "the PC's qemu-boot.sh ran" > "$2"
END
cat > "$S/aarch64-boot.sh" <<'END'
#!/bin/sh
{ echo "image=$1 log=$2 seconds=${3:-}"; echo "qemu_args=$QEMU_ARGS"; echo "slots=$SLOTS"; echo "keys=$KEYS"; } > "$2"
END
cat > "$S/helper.txt" <<'END'
found next to the test
END
cat > "$S/a-test.sh" <<'END'
#!/bin/sh
HERE=$(cd "$(dirname "$0")" && pwd)
cat "$HERE/helper.txt" > "$3.helper"
DISK=$2 SMP=2 KEYS="$4" QEMU_ARGS="${5:-}" "$HERE/qemu-boot.sh" "$1" "$3" 150
END
chmod +x "$S"/*.sh

LOG=$WORK/log
sh "$HERE/on-aarch64.sh" "$S" "$WORK/shim" a-test.sh IMAGE "$WORK/d.img" "$LOG" "l s ret ~ see:ready" || fail "a plain test did not run"
grep -q "found next to the test" "$LOG.helper" || fail "the test did not find its helpers next to itself"
grep -q "the PC's qemu-boot.sh" "$LOG" && fail "the PC's qemu-boot.sh ran, not AArch64's"
grep -qx "image=IMAGE log=$LOG seconds=150" "$LOG" || fail "aarch64-boot.sh was not given the image, log and seconds: $(head -1 "$LOG")"
grep -q "^qemu_args=-smp 2 -drive file=$WORK/d.img,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 *$" "$LOG" || fail "DISK and SMP not turned into QEMU's options: $(grep qemu_args "$LOG")"
grep -qx "slots=2" "$LOG" || fail "SLOTS is not SMP"
grep -qx "keys=l s ret ~ see:ready" "$LOG" || fail "KEYS not handed on whole"

rm -f "$LOG"
sh "$HERE/on-aarch64.sh" "$S" "$WORK/shim" a-test.sh IMAGE "$WORK/d.img" "$LOG" "x" "-device virtio-rng-pci" || fail "a test with its own QEMU options did not run"
grep -q "^qemu_args=.*drive=d0 -device virtio-rng-pci$" "$LOG" || fail "the test's own QEMU_ARGS were not kept after the disk"

rm -f "$LOG"
sh "$HERE/on-aarch64.sh" "$S" "$WORK/shim" a-test.sh IMAGE "$WORK/d.img" "$LOG" "x !mouse_move,1,1" 2> "$WORK/err" && [ -f "$LOG" ] && fail "a PC monitor step was not refused"
grep -q "PC monitor command" "$WORK/err" || fail "the refusal did not say why"

# k168-5: a bare "-machine q35" is the virt machine here, and dropped;
# a q35 with options, or the PC's firmware, is refused.
rm -f "$LOG"
sh "$HERE/on-aarch64.sh" "$S" "$WORK/shim" a-test.sh IMAGE "$WORK/d.img" "$LOG" "x" "-machine q35 -device virtio-rng-pci" || fail "a test asking for a q35 did not run"
grep -q "^qemu_args=.*drive=d0 -device virtio-rng-pci$" "$LOG" || fail "-machine q35 was not dropped: $(grep qemu_args "$LOG")"
for pc in "-machine q35,smm=off" "-M q35 -bios OVMF.fd"; do
    rm -f "$LOG"
    sh "$HERE/on-aarch64.sh" "$S" "$WORK/shim" a-test.sh IMAGE "$WORK/d.img" "$LOG" "x" "$pc" 2> "$WORK/err" && [ -f "$LOG" ] && fail "\"$pc\" was not refused"
    grep -q "the PC's machine or firmware" "$WORK/err" || fail "the refusal of \"$pc\" did not say why"
done

sh "$HERE/on-aarch64.sh" "$S" "$WORK/shim" no-such-test.sh IMAGE 2> /dev/null && fail "a missing test was not refused"
rm -rf "$WORK/scripts" "$WORK/shim" "$WORK/err" "$LOG" "$LOG.helper"
echo "on-aarch64: the test run from links, AArch64's boot given the image, disk, CPUs and keys; a bare q35 dropped; a PC monitor step, a q35 with options, the PC's firmware and a missing test refused"
