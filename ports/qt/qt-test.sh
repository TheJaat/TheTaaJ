#!/bin/sh
# qt-test.sh - Qt Widgets on TheTaaJ (ports/qt, qt-1): qtdemo, built with
# the static qtbase and TheTaaJ's platform plugin (tools/build-qt.sh), in
# a boot - its window opened through the display, typed in, clicked,
# copied and pasted through the display's clipboard, and closed.
#
#   usage: qt-test.sh IMAGE DISK LOG QTDEMO
#
#   IMAGE   the ISO
#   DISK    the disk to make and boot with
#   QTDEMO  qtdemo, built for x86_64
#
# The steps (qtdemo says each: ports/qt/demo/qtdemo.cpp):
#
#   qtdemo              "[qtdemo] window WxH, platform taaj, font F" and
#                       the display's "window N "Qt on TheTaaJ" opened";
#                       the field has the focus
#   hello, Enter        typed into the field (key codes and their bytes
#                       made one Qt key each): "added: hello (17 items)"
#   copy, Ctrl+A,       the field's text selected by Qt's own Select All,
#   Ctrl+Shift+C, End,  copied by the display's keys (the plugin gives Qt
#   Ctrl+Shift+V,       Ctrl+C and offers what Qt copied), pasted back at
#   Enter               the end by the display's paste (the text put on
#                       Qt's clipboard and Ctrl+V given):
#                       "added: copycopy (18 items)"
#   a click             the left button pressed and let go where the
#                       pointer starts, the middle of the screen, which is
#                       where the display opens the window: on the list -
#                       "pressed at X,Y on ROW" and "selected: N ROW"
#   the wheel           over the list: "wheel: 120" or "wheel: -120"
#   Delete              the list has the focus now: the row removed
#   a picture           the window on the screen (qt-check.py: Qt's window
#                       colour in one box of the window's size, text, the
#                       list's white)
#   Alt+F4              the display's close: Qt closes the window and the
#                       program ends - "[qtdemo] closed", exit 0
#   echo done
set -u
IMAGE=$1
DISK=$2
LOG=$3
QTDEMO=$4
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

[ -f "$QTDEMO" ] || fail "no $QTDEMO: make qt64 first"
rm -f "$DISK" "$LOG".*.ppm
# 64 MiB: qtdemo is ~20 MB (QtCore, QtGui, QtWidgets, FreeType, HarfBuzz,
# static), and DejaVu Sans for its text.
"$TFSTOOL" mkfs "$DISK" 16384 > /dev/null && truncate -s 64M "$DISK" || fail "cannot make the disk"
"$TFSTOOL" put "$DISK" qtdemo "$QTDEMO" > /dev/null || fail "cannot put qtdemo on the disk"
"$TFSTOOL" mkdir "$DISK" fonts > /dev/null && "$TFSTOOL" mkdir "$DISK" fonts/sans > /dev/null \
    && "$TFSTOOL" put "$DISK" fonts/sans/DejaVuSans.ttf "$ROOT/fonts/sans/DejaVuSans.ttf" > /dev/null \
    || fail "cannot put DejaVu Sans on the disk"

steps="$(keys 'qtdemo') ret see~~:[qtdemo],window"
# The window drawn and the field focused before the first key.
steps="$steps see~~:opened"
steps="$steps $(keys 'hello') ret next~~:[qtdemo],added:,hello"
steps="$steps $(keys 'copy') ctrl-a ctrl-shift-c end ctrl-shift-v ret next~~:[qtdemo],added:"
steps="$steps !mouse_button,1 next~~:[qtdemo],selected: !mouse_button,0"
steps="$steps !mouse_move,0,0,-1 next~~:[qtdemo],wheel:"
steps="$steps delete next~~:[qtdemo],removed:"
steps="$steps !screendump,$LOG.1.ppm !screendump,$LOG.1b.ppm"
steps="$steps alt-f4 see~~:[qtdemo],closed"
steps="$steps $(keys 'echo done') ret ~"

echo "Booting to run Qt Widgets (log: $LOG)..."
DISK="$DISK" SMP=2 MEMORY=1G KEYS="$steps" "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 180

said '\[shell\] line: "qtdemo"' "the keys did not reach the shell"
grep -aE '"qtdemo" (ended by signal|exited with code [1-9])' "$LOG" && fail "qtdemo did not end well"
grep -a 'qt.qpa.taaj' "$LOG" | grep -av 'late' && fail "the platform plugin complained"
said '\[qtdemo\] window [0-9]+x[0-9]+, platform taaj, font ' "qtdemo did not say its window (platform taaj)"
said '\[display\] window [0-9]+ "Qt on TheTaaJ" opened' "the display did not open Qt's window"
said '\[qtdemo\] added: hello \(17 items\)' "the keys typed did not reach Qt's field (hello)"
said '\[qtdemo\] added: copycopy \(18 items\)' "the display's copy and paste did not go through Qt (copycopy)"
said '\[qtdemo\] pressed at [0-9]+,[0-9]+ on ' "the click did not reach Qt's list"
said '\[qtdemo\] selected: [0-9]+ ' "the click did not choose a row"
said '\[qtdemo\] wheel: -?120' "the wheel did not reach Qt"
said '\[qtdemo\] removed: ' "Delete did not reach the list (the focus did not follow the click)"
SIZE=$(grep -aoE '\[qtdemo\] window [0-9]+x[0-9]+' "$LOG" | head -1 | sed 's/.* //')
python3 -I "$ROOT/ports/qt/qt-check.py" "$LOG.1.ppm" "$SIZE" > "$LOG.check" 2>&1 \
    || python3 -I "$ROOT/ports/qt/qt-check.py" "$LOG.1b.ppm" "$SIZE" > "$LOG.check" 2>&1 \
    || fail "the window on the screen: $(cat "$LOG.check")"
cat "$LOG.check"
said '\[qtdemo\] closed' "Alt+F4 did not close Qt's window"
said '"qtdemo" exited with code 0' "qtdemo did not exit with 0"
said '\[shell\] line: "echo done"' "the shell did not get its keys back after qtdemo"
grep -a 'has not answered for' "$LOG" && fail "a service stopped answering during the test"
echo "Qt Widgets on TheTaaJ: $(grep -a '\[qtdemo\] window' "$LOG" | head -1 | sed 's/.*\[qtdemo\] //' | tr -d '\r')"
exit 0
