#!/bin/sh
# efi-test.sh - the system disk's EFI system partition at /efi (TheTaaJ
# J67, j67-taajfs-1): an installed disk (a GPT, its EFI system partition
# with the loader, kernels A and B and boot.state "good=a try=b left=1",
# then TaajFS), started by UEFI. The efi service - mnt started as "efi"
# - serves the partition; init has `kernels` mark B good through it.
# Typed at the machine's shell:
#
#   ls /efi                                       ls is given efi.look
#   cat /efi/kernel/boot.state                    cat too
#   echo written from the shell > /efi/kernel/note.txt   the shell has efi
#   cat /efi/kernel/note.txt
#   write /efi/kernel/w.txt by write              write is not given efi:
#   cp /efi/kernel/note.txt /efi/kernel/copy.txt  nor cp,
#   rm /efi/kernel/note.txt                       nor rm - each refused
#   kernels                                       A and B, through efi
#
# Then here: mtools reads note.txt as written, w.txt and copy.txt are not
# there, boot.state says B is good, and fsck.fat finds the partition
# clean.
#
#   usage: efi-test.sh DISK LOG SCRIPTS
#
# DISK a test disk (make-test-disk); SCRIPTS kernel64/scripts. In the
# environment: OVMF, LOADER (BOOTX64.EFI), KERNEL (kernel.elf), MKFS_FAT,
# TFSTOOL.

set -u
DISK=$1
LOG=$2
HERE=$3
OVMF=${OVMF:?the UEFI firmware}
LOADER=${LOADER:?the UEFI loader}
KERNEL=${KERNEL:?the kernel}
MKFS_FAT=${MKFS_FAT:-mkfs.fat}
TFSTOOL=${TFSTOOL:?tfstool}
DRIVE=$LOG.drive
ESP="$DRIVE@@1M"
export MTOOLS_SKIP_CHECK=1
PATH=$PATH:/usr/sbin:/sbin

fail() {
    echo "FAIL: $1 (logs: $LOG.*)"
    exit 1
}

keys() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"
}
typed() {
    out=""
    for command in "$@"; do out="$out $(keys "$command") ret ~"; done
    echo "$out"
}

rm -f "$LOG.esp" "$DRIVE" "$LOG.state" "$LOG.boot" "$LOG.boot.text" "$LOG.after" "$LOG.fsck"
# 64 MiB, as `install` makes it (kernels A and B, 16.8 MB each at
# stack-night-1, no longer fitted in 32).
"$MKFS_FAT" -C -n TAAJESP "$LOG.esp" 65536 > /dev/null || fail "cannot make the EFI system partition"
mmd -i "$LOG.esp" ::/EFI ::/EFI/BOOT ::/kernel || fail "mmd"
mcopy -i "$LOG.esp" "$LOADER" ::/EFI/BOOT/BOOTX64.EFI && mcopy -i "$LOG.esp" "$KERNEL" ::/kernel/kernel.elf \
    && mcopy -i "$LOG.esp" "$KERNEL" ::/kernel/kernel-b.elf || fail "mcopy"
printf 'good=a try=b left=1            \n' > "$LOG.state"
mcopy -i "$LOG.esp" "$LOG.state" ::/kernel/boot.state || fail "mcopy boot.state"
"$TFSTOOL" gpt "$DRIVE" "$DISK" "$LOG.esp" || fail "tfstool could not make the disk"
rm -f "$LOG.esp" "$LOG.state"

MACHINE="-machine q35 -bios $OVMF -drive file=$DRIVE,format=raw,if=none,id=d0 -device nvme,serial=taajefi,drive=d0"
KEYS="see~~:[kernels],kernel,B,came,up $(typed 'ls /efi' 'cat /efi/kernel/boot.state' 'echo written from the shell > /efi/kernel/note.txt' \
    'cat /efi/kernel/note.txt' 'write /efi/kernel/w.txt by write' 'cp /efi/kernel/note.txt /efi/kernel/copy.txt' 'rm /efi/kernel/note.txt' \
    'kernels' 'echo == end ==')"
echo "Booting x86_64 by UEFI from an installed disk, its EFI system partition at /efi (log: $LOG.boot)..."
KEYS="$KEYS" QEMU_ARGS="$MACHINE" SMP=2 SLOTS=3 "$HERE/qemu-boot.sh" none "$LOG.boot" 90
tr -d '\r' < "$LOG.boot" > "$LOG.boot.text"
L=$LOG.boot.text
said() {
    grep -aEq "$1" "$L" || fail "$2"
}
said '^== end ==$' "the steps did not all run"
grep -aEq 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$L" && fail "the kernel stopped"
said "^\[efi\] ready: the system disk's EFI system partition, Fat(16|32) at sectors 2048 to [0-9]+, [0-9]+ of [0-9]+ KiB free, at /efi$" "the efi service did not serve the partition"
said '^\[kernels\] kernel B came up: it is the good one now$' "kernels did not mark B good through the efi service"
said ' EFI/?$' "ls /efi did not list EFI"
said ' kernel/?$' "ls /efi did not list kernel"
said '^good=b try=- left=0' "cat did not read boot.state as kernels left it"
said '^written from the shell$' "cat did not read back what the shell wrote"
said '^write: /efi/kernel/w\.txt: ' "write was not refused /efi"
said '^cp: ' "cp was not refused /efi"
said '^rm: ' "rm was not refused /efi"
said '^kernel A: \\kernel\\kernel\.elf \([0-9]+ KiB\)$' "kernels did not list kernel A"
said '^kernel B: \\kernel\\kernel-b\.elf \([0-9]+ KiB\), good$' "kernels did not list kernel B as good"
# Here: the partition as TheTaaJ left it.
[ "$(mtype -i "$ESP" ::/kernel/note.txt 2>/dev/null)" = "written from the shell" ] || fail "note.txt is not on the partition as the shell wrote it"
mtype -i "$ESP" ::/kernel/w.txt > /dev/null 2>&1 && fail "write wrote the partition"
mtype -i "$ESP" ::/kernel/copy.txt > /dev/null 2>&1 && fail "cp wrote the partition"
[ "$(mtype -i "$ESP" ::/kernel/boot.state 2>/dev/null | tr -s ' ' | sed 's/ $//')" = "good=b try=- left=0" ] || fail "boot.state does not say B is good"
if command -v fsck.fat > /dev/null; then
    dd if="$DRIVE" of="$LOG.after" bs=1M skip=1 count=64 2>/dev/null
    fsck.fat -n "$LOG.after" > "$LOG.fsck" 2>&1 || { cat "$LOG.fsck"; fail "fsck.fat finds the partition damaged"; }
    rm -f "$LOG.after" "$LOG.fsck"
else
    echo "efi: fsck.fat is not installed (sudo apt install dosfstools): the partition not checked"
fi
rm -f "$DRIVE"
echo "efi: the EFI system partition at /efi - read by ls and cat, written by the shell, kernels marked B good through it; write, cp and rm not given it; mtools reads it as written, fsck.fat clean"
