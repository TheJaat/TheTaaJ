#!/bin/sh
# pc.sh new DIR          - a PC's disks for the hand tests, made anew in DIR
# pc.sh args DIR STICK   - QEMU's arguments for that PC, on one line
#
# The PC of Milestone 1's test by hand (docs/milestones/M1-manual-test.md),
# simulated: UEFI, an empty NVMe disk of 8 GiB (DIR/internal.img), two USB
# controllers, a keyboard and a mouse, and a hub with four people's sticks
# in it: FAT32, exFAT, NTFS and ext4. STICK is TheTaaJ's own stick, which
# the PC starts from when it is in; "no" for a PC with it pulled out.
# The hand test's `make run64-pc` and pc-test.sh both use this, so what
# the user is asked to do is what was tried.
set -u
fail() {
    echo "pc.sh: $1" >&2
    exit 1
}
DIR=${2:?usage: pc.sh new DIR, or pc.sh args DIR STICK}
KINDS="fat32 exfat ntfs ext4"

case ${1:-} in
new)
    mkdir -p "$DIR" || fail "cannot make $DIR"
    rm -f "$DIR/internal.img"
    truncate -s 8G "$DIR/internal.img" || fail "no room for the disk"
    T=$(mktemp -d) || fail "no temporary folder"
    mkdir "$T/files" && echo "hello from the ext4 stick" > "$T/files/hello.txt" || fail "cannot write $T"
    for kind in $KINDS; do
        # Each volume in a partition from 1 MiB on, as sticks are sold.
        case $kind in
            fat32)
                type=c
                truncate -s 64M "$T/v" && /usr/sbin/mkfs.fat -F 32 -n FAT32STICK "$T/v" > /dev/null \
                    && echo "hello from the fat32 stick" > "$T/hello" && mcopy -i "$T/v" "$T/hello" ::/hello.txt ;;
            exfat)
                type=7
                truncate -s 64M "$T/v" && /usr/sbin/mkfs.exfat -q -L EXFATSTICK "$T/v" > /dev/null ;;
            ntfs)
                type=7
                truncate -s 64M "$T/v" && /usr/sbin/mkntfs -F -Q -q -L ntfsstick "$T/v" > /dev/null 2>&1 ;;
            ext4)
                type=83
                truncate -s 64M "$T/v" && /usr/sbin/mkfs.ext4 -q -F -L ext4stick -d "$T/files" "$T/v" ;;
        esac || fail "cannot make the $kind stick (its mkfs is in Ubuntu's dosfstools, mtools, exfatprogs, ntfs-3g and e2fsprogs)"
        rm -f "$DIR/$kind.img"
        truncate -s 66M "$DIR/$kind.img" \
            && echo "2048,131072,$type" | /usr/sbin/sfdisk -q "$DIR/$kind.img" > /dev/null \
            && dd if="$T/v" of="$DIR/$kind.img" bs=1M seek=1 conv=notrunc,sparse status=none || fail "cannot write the $kind stick"
        rm -f "$T/v"
    done
    rm -f "$T/hello" "$T/files/hello.txt" && rmdir "$T/files" "$T"
    ;;
args)
    STICK=${3:?usage: pc.sh args DIR STICK}
    [ -f "$DIR/internal.img" ] || fail "no disks in $DIR: make them first"
    out="-machine q35 -bios ${OVMF:?the UEFI firmware} -device qemu-xhci,id=one -device qemu-xhci,id=two"
    out="$out -device usb-kbd,bus=one.0,port=1 -device usb-mouse,bus=one.0,port=2"
    if [ "$STICK" != no ]; then
        [ -f "$STICK" ] || fail "no stick at $STICK"
        out="$out -drive if=none,id=stick,format=raw,file=$STICK -device usb-storage,bus=one.0,port=3,drive=stick,bootindex=0"
    fi
    out="$out -drive if=none,id=internal,format=raw,file=$DIR/internal.img -device nvme,serial=taajpc01,drive=internal,bootindex=1"
    out="$out -device usb-hub,bus=two.0,port=1"
    n=0
    for kind in $KINDS; do
        n=$((n + 1))
        out="$out -drive if=none,id=$kind,format=raw,file=$DIR/$kind.img -device usb-storage,bus=two.0,port=1.$n,drive=$kind"
    done
    echo "$out"
    ;;
*)
    fail "usage: pc.sh new DIR, or pc.sh args DIR STICK"
    ;;
esac
