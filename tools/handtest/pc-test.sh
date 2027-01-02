#!/bin/sh
# pc-test.sh STICK LOG - Milestone 1's and 2's tests by hand, typed.
#
# The steps of docs/milestones/M1-manual-test.md and M2-manual-test.md on
# the PC they are done on (pc.sh), so that the user is not asked for a
# step that does not work. STICK: make stick64's image, not changed.
#
#   live       from the stick: the lists, a file kept, the four sticks on
#              the hub, the installer
#   installed  the stick out: from the internal disk; the services
#              stopped, killed and started again (M2); switched off by
#              the power button
#   again      a file and a setting are still there
#
# OVMF, in the environment: the UEFI firmware.
set -u
STICK=$1
LOG=$2
HERE=$(cd "$(dirname "$0")" && pwd)
SCRIPTS=$HERE/../../kernel/kernel64/scripts
PC=$LOG.pc

fail() {
    echo "FAIL: $1"
    exit 1
}
keys() {
    python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"
}
typed() { # typed COMMAND...: each a line
    out=
    for command in "$@"; do out="$out $(keys "$command") ret ~"; done
    echo "$out"
}
boot() { # boot NAME KEYS STICK
    args=$("$HERE/pc.sh" args "$PC" "$3") || fail "no PC"
    DISK= SMP=4 KEYS="$2" QEMU_ARGS="$args $NET" "$SCRIPTS/qemu-boot.sh" "$LOG.blank" "$LOG.$1" 300 > /dev/null 2> "$LOG.$1.err"
    tr -d '\r' < "$LOG.$1" > "$LOG.$1.text"
    grep -aEq 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$LOG.$1.text" && fail "$LOG.$1: the kernel stopped"
    grep -aEq '^== end ==$' "$LOG.$1.text" || fail "$LOG.$1: the steps did not all run"
}
said() { # said MACHINE PATTERN WHY
    grep -aEq "$2" "$LOG.$1.text" || fail "$LOG.$1: $3"
}
NET="-netdev user,id=n0 -device e1000e,netdev=n0"

"$HERE/pc.sh" new "$PC" && cp --sparse=always "$STICK" "$LOG.stick" && head -c 65536 /dev/zero > "$LOG.blank" || fail "cannot make the PC"

echo "The hand tests' steps, from the stick (log: $LOG.live)..."
boot live "$(typed 'install --list' 'netinfo' 'write keep hello' 'cat keep' 'ls /mnt' \
    'cat /mnt/usb/hello.txt' 'cat /mnt/usb.4/hello.txt' 'write /mnt/usb/mine one' 'cat /mnt/usb/mine' \
    'write /mnt/usb.2/mine two' 'cat /mnt/usb.2/mine' 'ls /mnt/usb.3' 'install --disk 1') \
    $(keys 'install --disk 1 --erase-target --plain') ret see~~:install:,done $(typed 'echo == end ==')" "$LOG.stick"
said live '^install: disk 1: 8192 MiB$' "the internal disk was not offered"
said live '^hello$' "a file was not kept"
said live '^hello from the fat32 stick$' "the FAT32 stick was not read"
said live '^hello from the ext4 stick$' "the ext4 stick was not read"
said live '^address  10[.]0[.]2[.]15/24$' "the network card got no address"
said live '^empty$' "the NTFS stick was not listed"
said live '^one$' "the FAT32 stick was not written"
said live '^two$' "the exFAT stick was not written"
said live '^install: done - the machine can boot TheTaaJ from disk 1' "it was not installed"

echo "Installed, the stick out (log: $LOG.installed)..."
boot installed "$(typed 'df' 'cat keep' 'service list' 'service restart fs' 'cat keep' 'service restart net' 'netinfo' \
    'service restart display' 'service kill dev' 'service status dev') $(keys 'service stall init') ret \
    see~~:init,does,not,answer $(keys 'cat keep') ret ~~ \
    $(typed 'setting set test.hand yes' 'write after reboot' 'echo == end ==') !system_powerdown" no
said installed '^hello$' "the installed disk does not hold the file"
[ "$(grep -acE '^hello$' "$LOG.installed.text")" = 3 ] || fail "$LOG.installed: a file was not read after the file service or init was started again"
said installed '^dev running, restarted once, watched$' "a killed service was not started again"
[ "$(grep -acE '^address  10[.]0[.]2[.]15/24$' "$LOG.installed.text")" = 1 ] || fail "$LOG.installed: no address after the network service was started again"
[ "$(grep -acE '^.display. window 1 .terminal. opened' "$LOG.installed.text")" = 2 ] || fail "$LOG.installed: the terminal did not come back with the display"
said installed '^\[keeper\] init does not answer - stopping it' "a hung init was not found"

echo "And once more (log: $LOG.again)..."
boot again "$(typed 'setting get test.hand' 'cat after' 'echo == end ==')" no
said again '^reboot$' "a file was not there after the power button"
said again 'yes$' "a setting was not there after the power button"
rm -f "$LOG.stick" "$LOG.blank"
echo "the hand tests' steps: from the stick, the four sticks on the hub, installed, services killed, the power button, and a file and a setting still there"
