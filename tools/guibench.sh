#!/bin/sh
# guibench.sh - the desktop's frames, measured where they are drawn
# (gui-fast-1): what deskbench-test.sh (K114) does not time.
#
#   usage: guibench.sh IMAGE DISK LOG
#
# One boot of the PC (KVM where there is one, 2 CPUs, QEMU's VGA at
# 1024x768), the display's own clocks:
#
#   display bench frames        every frame the display draws timed,
#   time cat long20000          while the terminal scrolls 20000 lines of
#   display bench frames        79 characters; the frames said
#   display bench frames        on again: each new window timed to its
#   display keys 20             program's first frame on the screen
#   edit long5000 &             the editor's window: its first frame
#   pgdn x 20                   key to the window's frame: a page scrolled
#   a .. t                      ... a letter typed
#   down x 40                   ... the cursor down a line: the first 20
#                               keys in the view, most of the next 20
#                               scrolling it a line
#   Ctrl+Esc, calc, Enter       the menu's start of calc to its first frame
#
# The display prints each as one line ("[display] frames: ...",
# "[display] key to a window's frame: ..."), and the shell `time`'s
# "took"; this script checks each was printed and prints them - not how
# fast: a busy host is slower, and a benchmark that fails on a slow
# machine is a flaky test (entry 105).

set -u
IMAGE=$1
DISK=$2
LOG=$3
HERE=$(dirname "$0")
BOOT=${KERNEL64_DIR:-kernel/kernel64}/scripts/qemu-boot.sh

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

keys() {
    echo "$1" | sed -e 's/ /_/g' -e 's/./& /g' -e 's/_/spc/g'
}

# The text scrolled: 20000 lines, each 79 characters; the text opened,
# its first 5000 (the editor takes up to 1 MiB, `gui::text::FILE_MAX`).
awk 'BEGIN { for (i = 1; i <= 20000; i++) printf "line %5d of 20000: the quick brown fox jumps over the lazy dog, again and %4d\n", i, i % 9973 }' > "$DISK.long"
head -n 5000 "$DISK.long" > "$DISK.long5000"
"$TFSTOOL" put "$DISK" long20000 "$DISK.long" > /dev/null || fail "the long text was not put on the disk"
"$TFSTOOL" put "$DISK" long5000 "$DISK.long5000" > /dev/null || fail "the editor's text was not put on the disk"

pgdn=""
down=""
for n in $(seq 20); do
    pgdn="$pgdn pgdn"
    down="$down down down"
done
steps="$(keys 'display bench frames') ret see:frames:,watching"
steps="$steps $(keys 'time cat long20000') ret ~~"
steps="$steps $(keys 'display bench frames') ret see:drawn,in"
steps="$steps $(keys 'display bench frames') ret ~ $(keys 'display keys 20') ret ~"
steps="$steps $(keys 'edit long5000') spc shift-7 ret see:first,frame,on,the,screen"
steps="$steps $pgdn see:key,to,a,window"
steps="$steps a b c d e f g h i j k l m n o p q r s t next:key,to,a,window"
steps="$steps $down next:key,to,a,window"
steps="$steps ctrl-esc see:menu,opened $(keys 'calc') ret see:after,the,menu,started,calc"

echo "Booting x86_64 for the desktop's frames (log: $LOG)..."
DISK="$DISK" SMP=${SMP:-2} KEYS="$steps" "$BOOT" "$IMAGE" "$LOG" 180

grep -aEq '\[display\] frames: [0-9]+ drawn in [0-9]+ ms' "$LOG" || fail "the display did not say the scroll's frames"
grep -aEq 'took [0-9]+\.[0-9]+ s' "$LOG" || fail "the shell did not time the scroll"
grep -aEq "\\[display\\] frames: window [0-9]+'s first frame on the screen [0-9]+ us after it opened" "$LOG" || fail "the editor's first frame was not timed"
[ "$(grep -ac "key to a window's frame: 20 keys" "$LOG")" -ge 4 ] || fail "the editor's 20 pages, 20 letters and twice 20 lines down were not all timed"
grep -aEq 'us after the menu started calc' "$LOG" || fail "calc's first frame was not timed from the menu"
grep -a 'has not answered for' "$LOG" && fail "a service stopped answering"

grep -aoE '(\[display\] (frames: [0-9].*|frames: window.*|key to a window.s frame.*)|took [0-9]+\.[0-9]+ s.*)' "$LOG" | sed 's/^\[display\] /    /; s/^took/    took/'
