#!/bin/sh
# mnt-usb-test.sh - USB sticks at /mnt as they come and go (K78's rest,
# mnt-usb-1): mnt looks for usbstorage's `usb.disk` when it is asked
# for, mounts its volume at /mnt/usb, answers "nothing in the drive"
# once it is pulled out - and the mount goes - and mounts the next stick
# put in. QEMU's monitor plugs and pulls the sticks, as MaK-WSL's
# usb-test.sh's hotstick boot does (that script is theirs: this is a
# copy of its way, not a change to it).
#
#   usage: mnt-usb-test.sh IMAGE DISK LOG SCRIPTS
#
# IMAGE the PC's boot image; DISK the system disk (the test disk, on
# virtio, as mnt-test's); LOG where the logs go; SCRIPTS kernel64/scripts
# (qemu-boot.sh, key-names.py). Needs mkfs.fat and mtools (dosfstools,
# mtools), as mnt-test.sh does.
#
# One boot: a USB 3 controller with nothing on it.
#
#   (a stick plugged in: FAT32, hello.txt)      usbstorage: usb.disk
#   ls /mnt                                     mnt mounts it at /mnt/usb
#   cat /mnt/usb/hello.txt                      read
#   write /mnt/usb/made.txt from taaj           written
#   (pulled out)                                usb.disk withdrawn
#   cat /mnt/usb/hello.txt                      "nothing in the drive"
#   ls /mnt                                     /mnt/usb gone
#   cat /mnt/usb/hello.txt                      no such file
#   (another stick plugged in: back.txt)
#   cat /mnt/usb/back.txt                       mounted again
#
# Then here: the first stick is whole to fsck.fat and holds made.txt.

set -u
IMAGE=$1
DISK=$2
LOG=$3
HERE=$4

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

PATH=$PATH:/usr/sbin:/sbin
for tool in mkfs.fat fsck.fat mcopy mtype; do
    command -v $tool > /dev/null || { echo "mnt-usb: $tool is not installed (sudo apt install dosfstools mtools): not checked"; exit 0; }
done

keys() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"
}
line() {
    echo "$(keys "$1") ret ~"
}

# The two sticks: FAT32 volumes made here.
FIRST=$LOG.stick1.img
SECOND=$LOG.stick2.img
rm -f "$FIRST" "$SECOND"
printf 'hello from a stick\n' > "$LOG.hello"
printf 'the stick put back\n' > "$LOG.back"
mkfs.fat -F 32 -C -n FIRSTSTICK "$FIRST" 65536 > /dev/null || fail "mkfs.fat could not make the first stick"
mkfs.fat -F 32 -C -n SECONDSTICK "$SECOND" 65536 > /dev/null || fail "mkfs.fat could not make the second stick"
MTOOLS_SKIP_CHECK=1 mcopy -i "$FIRST" "$LOG.hello" ::/hello.txt || fail "mcopy"
MTOOLS_SKIP_CHECK=1 mcopy -i "$SECOND" "$LOG.back" ::/back.txt || fail "mcopy"

KEYS="!device_add,usb-storage+bus=xhci.0+drive=s1+id=s1 see:served,as,usb.disk $(line 'ls /mnt') $(line 'cat /mnt/usb/hello.txt') \
$(line 'write /mnt/usb/made.txt from taaj') !device_del,s1 see:usb.disk,withdrawn $(line 'cat /mnt/usb/hello.txt') $(line 'ls /mnt') \
$(line 'cat /mnt/usb/hello.txt') !device_add,usb-storage+bus=xhci.0+drive=s2+id=s2 see:served,as,usb.disk $(line 'cat /mnt/usb/back.txt') \
$(line 'echo == end ==')"

log=$LOG.boot
echo "Booting the PC with USB sticks plugged in and pulled out at /mnt (log: $log)..."
DISK="$DISK" SMP=2 KEYS="$KEYS" \
    QEMU_ARGS="-device qemu-xhci,id=xhci -drive if=none,id=s1,format=raw,file=$FIRST -drive if=none,id=s2,format=raw,file=$SECOND" \
    "$HERE/qemu-boot.sh" "$IMAGE" "$log" 150 > /dev/null 2> "$log.err"

said() {
    grep -aEq "$1" "$log" || fail "$2"
}
said '^== end ==' "the commands did not all run"
grep -aE 'KERNEL PANIC|CPU EXCEPTION|panicked' "$log" && fail "something stopped"
said "\[mnt\] ready: usb\.disk's Fat32 at sectors 0 to [0-9]+, [0-9]+ of [0-9]+ KiB free, at /mnt/usb.?$" "mnt did not mount the stick at /mnt/usb"
said '^hello from a stick' "cat did not read the stick's file"
said '/mnt/usb/made\.txt: 10 bytes' "write did not write on the stick"
said 'cat: /mnt/usb/hello\.txt: nothing in the drive' "the stick pulled out was not 'nothing in the drive'"
said "\[mnt\] usb\.disk: nothing in the drive - /mnt/usb gone" "mnt did not drop the mount"
said 'cat: /mnt/usb/hello\.txt: no such file' "the mount was still there after the stick went"
[ "$(grep -ac "\[mnt\] ready: usb\.disk's Fat32" "$log")" -ge 2 ] || fail "the stick put back was not mounted again"
said '^the stick put back' "cat did not read the stick put back"
said '\[mnt\] ready: usb\.disk' "mnt never mounted a stick"
grep -aEq "\[mnt\] ready: usb\.disk.* at /mnt.?$" "$log" && fail "a stick was mounted at /mnt itself"
# The first stick, on the host: whole, and holding what was written.
fsck.fat -n "$FIRST" > "$log.fsck" 2>&1 || { cat "$log.fsck"; fail "fsck.fat finds the first stick damaged"; }
MTOOLS_SKIP_CHECK=1 mtype -i "$FIRST" ::/made.txt 2>/dev/null | grep -q '^from taaj$' || fail "made.txt is not on the first stick"
rm -f "$FIRST" "$SECOND" "$LOG.hello" "$LOG.back"
echo "mnt-usb: a stick mounted at /mnt/usb when asked for, read and written; pulled out - nothing in the drive, the mount gone; another mounted at /mnt/usb again; the first whole to fsck.fat"
exit 0
