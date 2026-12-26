#!/bin/sh
# ehci-test.sh - USB 2.0: an EHCI controller and its companion (K76).
#
#   usage: ehci-test.sh ISO DISK LOG
#
# Three machines, booted at once:
#   ehci       QEMU's usb-ehci alone, a USB keyboard and a USB stick on
#              it: a line typed on the keyboard; the stick started by
#              usbstorage (the system's disk is the virtio one) and served
#              as usb.disk; a keyboard plugged in while it runs, typed on,
#              pulled out.
#   stick      no disk but the stick, on EHCI: it is the system's disk.
#              fs finds TaajFS on it; a file read, copied and the copy
#              read - every byte through EHCI's bulk queue heads - typed
#              on the EHCI keyboard; then `poweroff`, and the copy read
#              off the stick's image on the host.
#   companion  ICH9's EHCI with its UHCI companions (one PCI device, the
#              EHCI function 7), a full-speed-only keyboard on it
#              (usb_version=1): EHCI hands the port to the companion -
#              plugged in once a line is typed on PS/2 - it is not reset
#              again and again, and nothing fails. (The
#              companion's own driver, UHCI, is the journal's Not done:
#              its keyboard is not typed on here.)
#
# QEMU sends the keys typed through its monitor to the keyboard that
# came last - here the USB one, where there is one.

set -u
ISO=$1
DISK=$2
LOG=$3
ROOT=$(cd "$(dirname "$0")/.." && pwd)
HERE=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}

fail() {
    echo "FAIL: $1"
    exit 1
}
keys() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"
}
text() { tr -d '\r' < "$1"; }
has() { # has LOG PATTERN WHY
    text "$1" | grep -aEq "$2" || fail "$1: $3"
}

[ -f "$DISK" ] || fail "no test disk at $DISK"
SECTORS=$(( $(stat -c %s "$DISK") / 512 ))
MIB=$(( SECTORS / 2048 ))
for copy in ehci stick estick companion; do
    cp "$DISK" "$DISK.$copy" || fail "cannot copy the disk"
done

echo "Booting x86_64 three times with EHCI (logs: $LOG.*)..."
boot() { # boot NAME KEYS QEMU_ARGS [no-disk]
    [ "${4:-}" = no-disk ] && disk= || disk="$DISK.$1"
    DISK="$disk" SMP=2 KEYS="$2" QEMU_ARGS="$3" "$HERE/qemu-boot.sh" "$ISO" "$LOG.$1" 120 > /dev/null 2> "$LOG.$1.err"
}

TYPED="see:keys,from,0627:0001 $(keys 'echo typed on ehci') ret ~"
HOTPLUG="!device_add,usb-kbd+bus=ehci.0+id=hotkbd next:keys,from,0627:0001 $(keys 'echo the late one') ret ~ !device_del,hotkbd see:unplugged"
boot ehci "$TYPED $HOTPLUG $(keys 'echo done') ret ~" \
    "-device usb-ehci,id=ehci -device usb-kbd,bus=ehci.0 -drive if=none,id=stick,format=raw,file=$DISK.estick -device usb-storage,bus=ehci.0,drive=stick" &
STICK="$TYPED $(keys 'cat welcome') ret ~ $(keys 'cp welcome copied') ret ~ $(keys 'cat copied') ret ~ $(keys 'poweroff') ret"
boot stick "$STICK" "-device usb-ehci,id=ehci -device usb-kbd,bus=ehci.0 -drive if=none,id=stick,format=raw,file=$DISK.stick -device usb-storage,bus=ehci.0,drive=stick" no-disk &
# Typed on the PS/2 keyboard first: once a USB keyboard is plugged in,
# QEMU sends the keys to it, and the companion's is not driven.
COMPANION="see:EHCI,1.0 $(keys 'echo typed on ps2') ret ~ !device_add,usb-kbd+bus=ehci.0+usb_version=1+id=fs see:handed,to,the,companion"
boot companion "$COMPANION" \
    "-device ich9-usb-ehci1,id=ehci,addr=1d.7,multifunction=on -device ich9-usb-uhci1,masterbus=ehci.0,firstport=0,addr=1d.0,multifunction=on -device ich9-usb-uhci2,masterbus=ehci.0,firstport=2,addr=1d.1 -device ich9-usb-uhci3,masterbus=ehci.0,firstport=4,addr=1d.2" &
wait

for machine in ehci stick companion; do
    L="$LOG.$machine"
    [ -s "$L" ] || fail "$L: no log"
    has "$L" '^\[usb\] EHCI 1\.0 controller at ..:..\..: [0-9]+ ports, [0-9]+ companion controllers, ' "the driver did not start the EHCI controller"
    text "$L" | grep -aEq 'KERNEL PANIC|CPU EXCEPTION|\[init\] usb(hid|storage)? ended (with|by)|has not answered for|^\[usb\] .*(would not|refused|only fail)' && fail "$L: something failed"
done
for machine in ehci stick; do
    L="$LOG.$machine"
    has "$L" '^\[usb\] EHCI .*: 6 ports, 0 companion controllers, ' "usb-ehci is not six ports without companions"
    has "$L" '^\[usb\] port [0-9]+: keyboard \(0627:0001, high speed\) ready$' "the keyboard was not enumerated at high speed"
    has "$L" '^typed on ehci$' "the line typed on the EHCI keyboard did not arrive"
    has "$L" '^\[usb\] port [0-9]+: a stick \(46f4:0001, high speed\) - to usbstorage$' "the stick was not handed to usbstorage"
    has "$L" '^\[usbstorage\] port [0-9]+: disk "QEMU QEMU HARDDISK" \(46f4:0001, high speed\), '"$SECTORS"' sectors \('"$MIB"' MiB\) ready$' "usbstorage did not start the stick"
done

L=$LOG.ehci
has "$L" '^\[usbstorage\] port [0-9]+: served as usb\.disk and usb\.disk\.look$' "the stick was not served as usb.disk"
text "$L" | grep -aq "^\[usbstorage\] .*the system's disk" && fail "$L: the stick was taken for the system's disk beside a virtio one"
has "$L" '^the late one$' "the line typed on the keyboard plugged in later did not arrive"
has "$L" '^\[usb\] port [0-9]+: unplugged$' "the keyboard was not seen to go"
[ "$(text "$L" | grep -acE '^\[usb\] port [0-9]+: keyboard \(0627:0001, high speed\) ready$')" = 2 ] || fail "$L: not two keyboards enumerated (the first, then the late one)"

L=$LOG.stick
has "$L" '\[fs\] ready: TaajFS on the disk' "fs did not mount the stick"
[ "$(text "$L" | grep -ac 'Hello from the host')" -ge 2 ] || fail "$L: the file and its copy were not both read"
has "$L" '^\[init\] stopped usb$' "usb was not stopped at the poweroff"
"$TFSTOOL" get "$DISK.stick" copied > "$LOG.copied" 2> /dev/null || fail "$DISK.stick: the copy is not on the stick"
grep -q 'Hello from the host' "$LOG.copied" || fail "$LOG.copied: the copy on the stick is not the file"

L=$LOG.companion
has "$L" '^\[usb\] EHCI .*: 6 ports, 3 companion controllers, ' "ICH9's EHCI does not say its three companions"
has "$L" '^typed on ps2$' "the line typed on the PS/2 keyboard did not arrive"
has "$L" '^\[usb\] port [0-9]+: a full speed device - handed to the companion controller$' "the full-speed keyboard was not handed to the companion"
[ "$(text "$L" | grep -ac 'handed to the companion controller')" = 1 ] || fail "$L: the port was handed over more than once"

rm -f "$DISK.ehci" "$DISK.stick" "$DISK.estick" "$DISK.companion" "$LOG.copied"
echo "ehci-test: all passed"
