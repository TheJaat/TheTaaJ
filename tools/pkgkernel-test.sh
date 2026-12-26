#!/bin/sh
# pkgkernel-test.sh - a system update carrying a kernel (J102,
# j102-pkg-1): the packages and the kernel are one pair, marked good
# together once the start is healthy, and gone back from together.
#
# The disk is laid out as `install` lays one out (an EFI system partition
# with the loader, kernels A and B and boot.state; TaajFS after it), and
# its TaajFS holds what `pkg system update` and its staging step leave:
# the update kept (/var/sysupdate/kept: kernel 0.1.0 -> 0.2.0 tried in
# slot b, slot a good before, and pkgk 0.1.0 -> 0.2.0, /etc/pkgk), the
# versions before in /var/sysupdate/previous, and boot.state trying B.
# The staging step itself - who runs `kernels try --sealed` for pkg - is
# not decided yet, so the host puts that state on the disk: what is
# tested here is the start's side, pkgboot and init.
#
#   1. good      "good=a try=b left=1": B tried, the update tried; once
#                every service init must run is running and pkgboot's
#                grace is over, the packages' mark (boot.good) and then
#                the kernel's ("kernels good b"). The host: boot.state
#                "good=b try=- left=0", boot.good there, pkgk 0.2.0
#   2. fallback  "good=a try=b left=0" and boot.good already there (as a
#                cut between the packages' mark and the kernel's leaves
#                it): the loader gives up on B and boots A; pkgboot puts
#                the versions before back. The host: pkgk 0.1.0, kernel
#                0.1.0, nothing kept, boot.state still good=a
#   3. grace     "good=a try=b left=1": B tried; a service init must run
#                (the registry) crashes within the grace: nothing marked.
#                Then the next start: the loader gives up on B, A boots,
#                and pkgboot puts the versions before back - the kernel
#                and the packages back together
#
#   usage: pkgkernel-test.sh DISK LOG SCRIPTS
#
# DISK is a test disk (make-test-disk, put-boot: /boot has the kernel).
# SCRIPTS: TheKernel's kernel64/scripts (qemu-boot.sh, key-names.py).
# In the environment: OVMF, LOADER (BOOTX64.EFI), KERNEL (kernel.elf),
# MKFS_FAT, TFSTOOL.

set -u
DISK=$1
LOG=$2
HERE=$3
OVMF=${OVMF:?the UEFI firmware}
LOADER=${LOADER:?the UEFI loader}
KERNEL=${KERNEL:?the kernel}
MKFS_FAT=${MKFS_FAT:-mkfs.fat}
TFSTOOL=${TFSTOOL:?tfstool}
WORK=$LOG.work
DRIVE=$WORK/drive
ESP="$DRIVE@@1M"
export MTOOLS_SKIP_CHECK=1

fail() {
    echo "FAIL: $1 (logs: $LOG.*)"
    exit 1
}
keys() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"
}
state() { # boot.state, as the host reads it
    mtype -i "$ESP" ::/kernel/boot.state 2>/dev/null | tr -s ' ' | sed 's/ $//'
}

rm -rf "$WORK"
mkdir -p "$WORK" || fail "cannot make $WORK"
[ -f "$DISK" ] || fail "no test disk at $DISK"

# --- The update, as pkg system update leaves it. -------------------------
record() { # record NAME VERSION FILE: var/packages/NAME as pkgtool writes it
    printf 'package %s\nversion %s\nsigner ab\nfile %s\nmanifest\n' "$1" "$2" "$3"
}
KERNEL_SHA=$(sha256sum "$KERNEL" | cut -d' ' -f1)
printf 'TheTaaJ system update 1\npackage kernel 0.1.0 0.2.0\npackage pkgk 0.1.0 0.2.0\nkernel b a 0.2.0 %s\nreplace boot/kernel.elf\nreplace var/packages/kernel\nreplace etc/pkgk\nreplace var/packages/pkgk\n' "$KERNEL_SHA" > "$WORK/kept"
record kernel 0.2.0 boot/kernel.elf > "$WORK/kernel.new"
record kernel 0.1.0 boot/kernel.elf > "$WORK/kernel.old"
record pkgk 0.2.0 etc/pkgk > "$WORK/pkgk.new"
record pkgk 0.1.0 etc/pkgk > "$WORK/pkgk.old"
printf 'pkgk 0.2.0\n' > "$WORK/etc.new"
printf 'pkgk 0.1.0\n' > "$WORK/etc.old"
printf 'came up\n' > "$WORK/good"
# The kernel 0.1.0's file the update replaced: a stand-in - a second copy
# of the 16.8 MB kernel does not fit the test disk, and nothing boots
# from the TaajFS copy (the loader boots the partition's slots).
printf 'kernel 0.1.0 (a stand-in)\n' > "$WORK/kernel.before"
cp "$DISK" "$WORK/fs" || fail "cannot copy the test disk"
for directory in etc var var/packages var/sysupdate var/sysupdate/previous; do
    "$TFSTOOL" mkdir "$WORK/fs" "$directory" > /dev/null 2>&1
done
put() {
    "$TFSTOOL" rm "$WORK/fs" "$1" > /dev/null 2>&1
    "$TFSTOOL" put "$WORK/fs" "$1" "$2" > /dev/null || fail "cannot put $1"
}
put etc/pkgk "$WORK/etc.new"
put var/packages/kernel "$WORK/kernel.new"
put var/packages/pkgk "$WORK/pkgk.new"
put var/sysupdate/previous/0 "$WORK/kernel.before"
put var/sysupdate/previous/1 "$WORK/kernel.old"
put var/sysupdate/previous/2 "$WORK/etc.old"
put var/sysupdate/previous/3 "$WORK/pkgk.old"
put var/sysupdate/kept "$WORK/kept"
cp "$WORK/fs" "$WORK/updated" || fail "cannot keep the updated disk"
put var/sysupdate/boot.good "$WORK/good"
mv "$WORK/fs" "$WORK/updated-good" || fail "cannot keep the marked disk"

# The EFI system partition: 64 MiB, as `install` makes it.
"$MKFS_FAT" -C -n TAAJESP "$WORK/esp" 65536 > /dev/null || fail "cannot make the EFI system partition"
mmd -i "$WORK/esp" ::/EFI ::/EFI/BOOT ::/kernel || fail "mmd"
mcopy -i "$WORK/esp" "$LOADER" ::/EFI/BOOT/BOOTX64.EFI && mcopy -i "$WORK/esp" "$KERNEL" ::/kernel/kernel.elf \
    && mcopy -i "$WORK/esp" "$KERNEL" ::/kernel/kernel-b.elf || fail "mcopy"

# drive FS STATE: the drive made again from the disk FS and boot.state STATE.
drive() {
    cp "$WORK/esp" "$WORK/esp.now" || fail "cannot copy the partition"
    printf '%-31s\n' "$2" > "$WORK/state"
    mcopy -o -i "$WORK/esp.now" "$WORK/state" ::/kernel/boot.state || fail "mcopy boot.state"
    "$TFSTOOL" gpt "$DRIVE" "$1" "$WORK/esp.now" || fail "tfstool could not make the disk"
    rm -f "$WORK/esp.now"
    FS_AT=$(python3 -I -c '
import sys
d = open(sys.argv[1], "rb").read(2048)
print(int.from_bytes(d[1024 + 128 + 32:1024 + 128 + 40], "little") * 512)' "$DRIVE")
    FS_BYTES=$(stat -c %s "$1")
}
fsget() { # fsget NAME: a file of the drive's TaajFS, on standard output
    dd if="$DRIVE" of="$WORK/fs" bs=1M iflag=skip_bytes,count_bytes skip="$FS_AT" count="$FS_BYTES" status=none || fail "cannot read the TaajFS partition"
    "$TFSTOOL" get "$WORK/fs" "$1" 2>/dev/null
    status=$?
    rm -f "$WORK/fs"
    return $status
}
MACHINE="-machine q35 -bios $OVMF"
boot() { # boot NAME KEYS
    machine="$MACHINE -drive file=$DRIVE,format=raw,if=none,id=d0 -device nvme,serial=taajpk,drive=d0"
    KEYS="$2" QEMU_ARGS="$machine" SMP=2 SLOTS=3 "$HERE/qemu-boot.sh" none "$LOG.$1" 120 > /dev/null 2> "$LOG.$1.err"
    tr -d '\r' < "$LOG.$1" > "$LOG.$1.text"
    grep -aEq 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$LOG.$1.text" && fail "$1: the kernel stopped"
    return 0
}
# The loader's lines are looked for unanchored, from the slot's letter
# on: the firmware's console and COM1 both reach the log, and their
# copies cut each other ("  kernel ernel B was tried ...").
has() { # has NAME PATTERN WHY
    grep -aEq "$2" "$LOG.$1.text" || fail "$1: $3"
}
lacks() {
    ! grep -aEq "$2" "$LOG.$1.text" || fail "$1: $3"
}
END="$(keys 'echo == end ==') ret see:==,end,=="

# --- 1. good. --------------------------------------------------------------
drive "$WORK/updated" "good=a try=b left=1"
echo "Booting the update's kernel B with its packages (log: $LOG.good)..."
boot good "see~~:[pkgboot],the,system,update's,kernel,is,marked,good $(keys 'pkg system confirm') ret see~~:pkg:,system,update,confirmed $END"
has good 'command line   slot=b' "the loader did not try kernel B"
has good '\[pkgboot\] the system update is being tried \(kernel 0\.1\.0 -> 0\.2\.0, pkgk 0\.1\.0 -> 0\.2\.0\)' "pkgboot did not try the update"
has good '\[pkgboot\] the system update came up' "pkgboot did not mark the update"
has good '^\[kernels\] kernel B came up: it is the good one now$' "kernel B was not marked good"
# The packages' mark before the kernel's.
marked=$(grep -an '\[pkgboot\] the system update came up' "$LOG.good.text" | head -1 | cut -d: -f1)
kernel=$(grep -an '^\[kernels\] kernel B came up' "$LOG.good.text" | head -1 | cut -d: -f1)
[ "$marked" -lt "$kernel" ] || fail "good: the kernel was marked (line $kernel) before the packages (line $marked)"
# And not before init's "up" plus the grace: no "[kernels]" line before
# pkgboot's mark at all.
lacks good 'not the one this start runs|is not marked good' "a rollback or a refusal in a good start"
[ "$(state)" = "good=b try=- left=0" ] || fail "good: boot.state is \"$(state)\", not \"good=b try=- left=0\""
# The third mark (the review's finding 1): kernel.good, written on init's
# word that kernels good marked the kernel - after it - and only then
# pkg system confirm lets the update go.
has good "^\[pkgboot\] the system update's kernel is marked good: pkg system confirm may let the versions before go$" "pkgboot did not write kernel.good"
third=$(grep -an "\[pkgboot\] the system update's kernel is marked good" "$LOG.good.text" | head -1 | cut -d: -f1)
[ "$kernel" -lt "$third" ] || fail "good: kernel.good (line $third) before kernels marked the kernel (line $kernel)"
lacks good '\[init\] kernels could not mark' "init said kernels good failed"
has good '^pkg: system update confirmed \(kernel 0\.1\.0 -> 0\.2\.0, pkgk 0\.1\.0 -> 0\.2\.0\)' "pkg system confirm did not confirm the update once its kernel was marked"
fsget var/sysupdate/kept > /dev/null && fail "good: the update is still kept after pkg system confirm"
fsget var/sysupdate/kernel.good > /dev/null && fail "good: kernel.good left after pkg system confirm"
[ "$(fsget etc/pkgk)" = "pkgk 0.2.0" ] || fail "good: /etc/pkgk is not 0.2.0's"

# --- 2. fallback. ----------------------------------------------------------
drive "$WORK/updated-good" "good=a try=b left=0"
echo "Booting it with B's try used up: the loader falls back to A (log: $LOG.fallback)..."
boot fallback "see~~:[pkgboot],the,system,update's,kernel $END"
has fallback 'B was tried and not marked good: booting kernel A' "the loader did not give up on kernel B"
has fallback 'command line   slot=a' "kernel A was not booted"
has fallback "\\[pkgboot\\] the system update's kernel \\(slot b\\) is not the one this start runs \\(slot a\\): the loader went back to the kernel before, so the versions before are back too" "pkgboot did not put the versions before back"
[ "$(fsget etc/pkgk)" = "pkgk 0.1.0" ] || fail "fallback: /etc/pkgk is not 0.1.0's"
fsget var/packages/kernel | grep -q '^version 0\.1\.0$' || fail "fallback: the kernel's record is not 0.1.0's"
[ "$(fsget boot/kernel.elf)" = "kernel 0.1.0 (a stand-in)" ] || fail "fallback: /boot/kernel.elf is not kernel 0.1.0's"
fsget var/sysupdate/kept > /dev/null && fail "fallback: the update is still kept"
fsget var/sysupdate/boot.good > /dev/null && fail "fallback: boot.good left"
[ "$(state)" = "good=a try=- left=0" ] || fail "fallback: boot.state is \"$(state)\", not \"good=a try=- left=0\""

# --- 3. a failure within the grace. ----------------------------------------
drive "$WORK/updated" "good=a try=b left=1"
echo "Booting B again, the registry crashing within the grace (log: $LOG.grace)..."
boot grace "see:[shell],ready see~~:[pkgboot],the,start,came,up $(keys 'registry crash') ret see~~:[pkgboot],a,service,init,must,run,failed \
$(keys 'pkg system confirm') ret see:not,marked,good,yet $END"
has grace 'command line   slot=b' "the loader did not try kernel B"
has grace '\[init\] a service it must run is not running, or ended within pkgboot.s grace \([1-9][0-9]* ends since the start came up\)' "init did not find the start unhealthy"
lacks grace '\[pkgboot\] the system update came up' "the update was marked in an unhealthy start"
lacks grace '^\[kernels\]' "kernels ran in an unhealthy start"
has grace '^pkg: the update carries a kernel, and it is not marked good yet' "pkg system confirm did not refuse an update whose kernel is not marked"
fsget var/sysupdate/kernel.good > /dev/null && fail "grace: kernel.good written in an unhealthy start"
[ "$(state)" = "good=a try=b left=0" ] || fail "grace: boot.state is \"$(state)\", not \"good=a try=b left=0\""
[ "$(fsget etc/pkgk)" = "pkgk 0.2.0" ] || fail "grace: /etc/pkgk is not 0.2.0's"
echo "Booting it again: the loader falls back, pkgboot follows (log: $LOG.after)..."
boot after "see~~:[pkgboot],the,system,update's,kernel $END"
has after 'B was tried and not marked good: booting kernel A' "the loader did not give up on kernel B"
has after "\\[pkgboot\\] the system update's kernel \\(slot b\\) is not the one this start runs \\(slot a\\)" "pkgboot did not put the versions before back"
[ "$(fsget etc/pkgk)" = "pkgk 0.1.0" ] || fail "after: /etc/pkgk is not 0.1.0's"
fsget var/sysupdate/kept > /dev/null && fail "after: the update is still kept"
[ "$(state)" = "good=a try=- left=0" ] || fail "after: boot.state is \"$(state)\", not \"good=a try=- left=0\""

rm -rf "$WORK"
echo "a system update with its kernel: tried and marked good together (the packages first, once the start was healthy); the loader's fallback, even after the packages' mark, put the versions before back; a crash within the grace marked nothing, and the next start went back with both"
