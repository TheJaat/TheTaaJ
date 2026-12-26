#!/bin/sh
# sc-test.sh - sc, the spreadsheet calculator, on TheTaaJ (ports/sc,
# K236's office part, office-1): a spreadsheet opened in the terminal,
# a formula typed in and a cell changed, saved, quit, and opened again;
# then a CSV made into a spreadsheet by psc. Afterwards, on the host, the
# saved file read back off the disk and opened by the host's own sc
# (make sc-host, the same sources and patches), which must show the
# same total.
#
#   usage: sc-test.sh IMAGE DISK LOG SC PSC [HOST_SC]
#
#   IMAGE    the ISO
#   DISK     the disk to make and boot with
#   SC, PSC  sc and psc, built for x86_64 (tools/build-sc.sh)
#   HOST_SC  sc built for this machine (make sc-host); without it the
#            host's reading of the saved file is not checked
#
# The steps (Enter in sc is typed as Ctrl+J: the same byte, "\n", by the
# time sc gets it - TheTaaJ's terminal sends Enter so in every mode, and
# sc takes "\n" as Enter as it does "\r" - but the boot script counts
# every Enter as a command for the shell):
#
#   sc budget.sc        ports/sc/budget.sc: four items and their costs,
#                       the total's cell, B5, empty; the screen drawn
#                       by PDCurses (ports/pdcurses) in the terminal
#     g B5 Ctrl+J       to the total's cell
#     = @sum(B1:B4) Ctrl+J
#                       the formula: 1065.00 shown
#     Up Up             to B3 (the arrow keys' escape sequences read)
#     = 125 Ctrl+J      travel's cost changed: the total 1115.00
#     Ctrl+L            the screen drawn whole again (the total in the
#                       log as one word)
#     P Ctrl+J          put: saved to budget.sc ("File ... written")
#     q                 quits (nothing unsaved: not asked)
#   sc -W% budget.sc    opened again, not in curses: the whole sheet
#                       written out as text - "total  1115.00"
#   psc -d, < items.csv > items.sc
#                       a CSV of three rows made into sc's file
#   sc -W% items.sc     and shown: "  pens  3"
#   echo done
#
# On the host: budget.sc off the disk holds the formula and the new
# cost, and the host's sc shows the same total from it.

set -u
IMAGE=$1
DISK=$2
LOG=$3
SC=$4
PSC=$5
HOST_SC=${6:-}
# Here, beside the port, as ports/mesa's test: it tests TheTaaJ's port,
# and needs no kernel change - but it boots with the kernel's scripts.
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
HERE=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

said() {
    grep -aEq "$1" "$LOG" || fail "$2"
}

keys() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"
}

[ -f "$SC" ] || fail "no $SC: make sc64 first"
[ -f "$PSC" ] || fail "no $PSC: make sc64 first"
rm -f "$DISK" "$LOG".*
"$TFSTOOL" mkfs "$DISK" 4096 > /dev/null && truncate -s 16M "$DISK" || fail "cannot make the disk"
"$TFSTOOL" put "$DISK" sc "$SC" > /dev/null || fail "cannot put sc on the disk"
"$TFSTOOL" put "$DISK" psc "$PSC" > /dev/null || fail "cannot put psc on the disk"
"$TFSTOOL" put "$DISK" budget.sc "$ROOT/ports/sc/budget.sc" > /dev/null || fail "cannot put budget.sc on the disk"
printf 'pens,3\npaper,12\nink,7\n' > "$LOG.items.csv"
"$TFSTOOL" put "$DISK" items.csv "$LOG.items.csv" > /dev/null || fail "cannot put items.csv on the disk"

# Each step waits for what sc draws after it: the next key goes to a
# screen that has caught up.
steps="$(keys 'sc budget.sc') ret see~~:total"
steps="$steps g see:goto $(keys 'B5') ctrl-j"
steps="$steps equal see:let,B5 $(keys '@sum(B1:B4)') ctrl-j see:1065.00"
# Ctrl+L: sc draws the whole screen again. Without it the new total is
# not in the log as one word: curses writes only the characters that
# changed - "1065.00" to "1115.00" is "11" alone (seen on the host).
steps="$steps up up equal see:let,B3 $(keys '125') ctrl-j ctrl-l see:1115.00"
steps="$steps shift-p next:put ctrl-j see:written"
steps="$steps q next:exited,with,code"
steps="$steps $(keys 'sc -W% budget.sc') ret ~"
steps="$steps $(keys 'psc -d, < items.csv > items.sc') ret ~"
steps="$steps $(keys 'sc -W% items.sc') ret ~"
steps="$steps $(keys 'echo done') ret ~"

echo "Booting to edit a spreadsheet with sc (log: $LOG)..."
DISK="$DISK" SMP=2 KEYS="$steps" "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 120

said '\[shell\] line: "sc budget.sc"' "the keys did not reach the shell"
grep -aE '"sc" (ended by signal|exited with code [1-9])' "$LOG" && fail "sc did not end well"
grep -aE '"psc" (ended by signal|exited with code [1-9])' "$LOG" && fail "psc did not end well"
said 'let B5 = ' "sc did not ask for B5's formula (g B5, =)"
said '1065\.00' "the formula's total (1065.00) was not shown"
said 'let B3 = ' "sc did not ask for B3 after Up, Up (the arrow keys)"
said '1115\.00' "the total after the change (1115.00) was not shown"
said 'File "budget\.sc" written' "sc did not save budget.sc"
said '"sc" exited with code 0' "sc did not quit with 0"
said '\[shell\] line: "sc -W% budget.sc"' "the shell did not get its keys back after sc"
said '^total +1115\.00' "sc -W% did not show the saved total (1115.00)"
said '\[shell\] line: "psc -d, < items.csv > items.sc"' "psc was not run"
# psc right-justifies the words and fits each column to its widest
# ("  pens  3", " paper 12", "   ink  7" on the host).
said '^  pens  3' "the CSV made by psc was not shown by sc"
said '^ paper 12' "the CSV made by psc was not shown whole by sc"
said '^   ink  7' "the CSV made by psc was not shown whole by sc"
said '\[shell\] line: "echo done"' "the shell did not get its keys back at the end"
grep -a 'has not answered for' "$LOG" && fail "a service stopped answering during the test"

# The file itself, off the disk.
"$TFSTOOL" get "$DISK" budget.sc > "$LOG.budget.sc" || fail "budget.sc cannot be read off the disk"
grep -q '^let B5 = @sum(B1:B4)$' "$LOG.budget.sc" || fail "the saved budget.sc has no formula in B5: $(cat "$LOG.budget.sc")"
grep -q '^let B3 = 125$' "$LOG.budget.sc" || fail "the saved budget.sc has not B3's new cost: $(cat "$LOG.budget.sc")"
if [ -n "$HOST_SC" ]; then
    "$HOST_SC" -W% "$LOG.budget.sc" < /dev/null > "$LOG.host" 2> /dev/null || fail "the host's sc could not read the saved file"
    host_total=$(grep -a '^total' "$LOG.host" | tr -s ' ')
    taaj_total=$(grep -a '^total' "$LOG" | tr -d '\r' | tr -s ' ' | tail -n 1)
    [ "$host_total" = "total 1115.00" ] || fail "the host's sc shows \"$host_total\" for the saved file, not \"total 1115.00\""
    [ "$host_total" = "$taaj_total" ] || fail "TheTaaJ's sc showed \"$taaj_total\", the host's \"$host_total\""
    echo "sc on TheTaaJ: formula typed, cell changed, saved; the file read back off the disk, the host's sc showing the same ($host_total)"
else
    echo "sc on TheTaaJ: formula typed, cell changed, saved and read back off the disk (the host's sc not built: not compared)"
fi
exit 0
