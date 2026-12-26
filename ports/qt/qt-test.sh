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
#   popups              (qt-popup-2, K233) Alt+F: the File menu, a
#                       display MENU of the window; Down, Right: its
#                       Recent submenu, right of it (a picture: both
#                       drawn by Qt, where the display put them);
#                       Enter: "menu: first". Alt+F, Down twice, Right:
#                       More - a submenu whose Qt parent is the window -
#                       still a MENU of the File menu; Enter: "menu:
#                       third". Alt+F and a click on Open, its first
#                       item: "menu: Open". Alt+F again and a click
#                       outside, in the middle of the window: the
#                       display ends the menu, Qt closes it, and the
#                       list hears nothing.
#                       F5: the colour list (a MENU, pictured), Down and Enter:
#                       "combo: green". F2: a tool tip below the field
#                       (a TOOLTIP, pictured). F3: a dialog, centred
#                       on the window; Escape closes it.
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
rm -f "$DISK" "$LOG".*.ppm "$LOG".*.check
# 64 MiB: qtdemo is ~20 MB (QtCore, QtGui, QtWidgets, FreeType, HarfBuzz,
# static), and DejaVu Sans for its text.
"$TFSTOOL" mkfs "$DISK" 16384 > /dev/null && truncate -s 64M "$DISK" || fail "cannot make the disk"
"$TFSTOOL" put "$DISK" qtdemo "$QTDEMO" > /dev/null || fail "cannot put qtdemo on the disk"
"$TFSTOOL" mkdir "$DISK" fonts > /dev/null && "$TFSTOOL" mkdir "$DISK" fonts/sans > /dev/null \
    && "$TFSTOOL" put "$DISK" fonts/sans/DejaVuSans.ttf "$ROOT/fonts/sans/DejaVuSans.ttf" > /dev/null \
    || fail "cannot put DejaVu Sans on the disk"

# Unaccelerated, the mouse's steps land to the pixel (gui-test.sh's).
steps="$(keys 'display accel 0') ret ~ $(keys 'qtdemo') ret see~~:[qtdemo],window"
# The window drawn and the field focused before the first key.
steps="$steps see~~:opened"
steps="$steps $(keys 'hello') ret next~~:[qtdemo],added:,hello"
steps="$steps $(keys 'copy') ctrl-a ctrl-shift-c end ctrl-shift-v ret next~~:[qtdemo],added:"
steps="$steps !mouse_button,1 next~~:[qtdemo],selected: !mouse_button,0"
steps="$steps !mouse_move,0,0,-1 next~~:[qtdemo],wheel:"
steps="$steps delete next~~:[qtdemo],removed:"
steps="$steps !screendump,$LOG.1.ppm !screendump,$LOG.1b.ppm"
# The popups (qt-popup-2). A key's own wait is for what the display says.
# A picture once Qt said the popup was drawn (qtdemo's "painted:").
steps="$steps alt-f next~~:painted:,file down right next~~:painted:,recent"
steps="$steps !screendump,$LOG.2.ppm !screendump,$LOG.2b.ppm"
steps="$steps ret next~~:[qtdemo],menu:,first"
steps="$steps alt-f next~~:painted:,file down down right next~~:painted:,more ret next~~:[qtdemo],menu:,third"
# Open, the File menu's first item: the menu at (201, 193) below the
# menu bar (qtdemo's window's content at (201, 173)), the item's middle
# about 12 down. From the middle of the screen, and back.
steps="$steps alt-f next~~:painted:,file !mouse_move,-120,-90 !mouse_move,-120,-89 !mouse_move,-32,0"
steps="$steps !mouse_button,1 !mouse_button,0 next~~:[qtdemo],menu:,Open"
steps="$steps !mouse_move,120,90 !mouse_move,120,89 !mouse_move,32,0"
steps="$steps alt-f next~~:(menu),of,window !mouse_button,1 next~~:a,press,outside !mouse_button,0"
steps="$steps f5 next~~:painted:,colours !screendump,$LOG.4.ppm !screendump,$LOG.4b.ppm down ret next~~:[qtdemo],combo:"
steps="$steps f2 next~~:painted:,qtooltip_label !screendump,$LOG.3.ppm !screendump,$LOG.3b.ppm"
steps="$steps f3 next~~:is,a,dialog,of,window esc next~~:[qtdemo],dialog,closed"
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
# The popups (qt-popup-2).
popup() { # NTH KIND PICTURE: the NTH popup of KIND the display opened, on the screen
    PLACE=$(grep -aoE "popup [0-9]+ \\($2\\) of window [0-9]+ opened, [0-9]+x[0-9]+ at \\([0-9]+, [0-9]+\\)" "$LOG" | sed -n "$1p" |
        sed -E 's/.* ([0-9]+)x([0-9]+) at \(([0-9]+), ([0-9]+)\)/\3 \4 \1 \2/')
    [ -n "$PLACE" ] || fail "the display did not open Qt's $2 (number $1)"
    python3 -I "$ROOT/ports/qt/qt-check.py" popup "$LOG.$3.ppm" $PLACE > "$LOG.$3.check" 2>&1 \
        || python3 -I "$ROOT/ports/qt/qt-check.py" popup "$LOG.$3b.ppm" $PLACE > "$LOG.$3.check" 2>&1 \
        || fail "Qt's $2 on the screen: $(cat "$LOG.$3.check")"
    cat "$LOG.$3.check"
}
popup 1 menu 2
popup 2 menu 2
# Each popup opened once (none opened again and again): File four
# times, Recent, More and the colour list once each; one tool tip.
[ "$(grep -ac 'popup [0-9]* (menu) of window [0-9]* opened' "$LOG")" -eq 7 ] || fail "Qt's menus were not opened once each ($(grep -ac 'popup [0-9]* (menu) of window' "$LOG") menus opened, not 7)"
[ "$(grep -ac 'popup [0-9]* (tool tip) of window [0-9]* opened' "$LOG")" -eq 1 ] || fail "Qt's tool tip was not opened once"
# Recent right of File; More a menu of File's, not of the window.
menu_at() { # NTH: "ID PARENT X W" of the NTH menu opened
    grep -aoE 'popup [0-9]+ \(menu\) of window [0-9]+ opened, [0-9]+x[0-9]+ at \([0-9]+, ' "$LOG" | sed -n "$1p" |
        sed -E 's/popup ([0-9]+) \(menu\) of window ([0-9]+) opened, ([0-9]+)x[0-9]+ at \(([0-9]+), /\1 \2 \4 \3/'
}
set -- $(menu_at 1) $(menu_at 2)
[ $# -eq 8 ] && [ "$6" = "$1" ] && [ "$7" -ge $(($3 + $4 - 12)) ] || fail "Recent did not open as a menu of File, right of it ($*)"
set -- $(menu_at 3) $(menu_at 4)
[ $# -eq 8 ] && [ "$6" = "$1" ] || fail "More (its Qt parent the window) did not open as a menu of File ($*)"
said '\[qtdemo\] menu: third' "More's item chosen by keys did not reach Qt"
said '\[qtdemo\] menu: Open' "a click on the File menu's Open did not choose it"
said '\[qtdemo\] menu: first' "the submenu's item chosen by keys did not reach Qt"
said '\[display\] popup [0-9]+ ended \(a press outside\)' "a click outside did not end Qt's menu"
[ "$(grep -ac '\[qtdemo\] menu closed' "$LOG")" -ge 2 ] || fail "Qt did not close its menu when the display ended it"
[ "$(grep -ac '\[qtdemo\] pressed at' "$LOG")" -eq 1 ] || fail "the click that ended the menu reached the list"
popup 7 menu 4
said '\[qtdemo\] combo: green' "Down and Enter in the colour list did not choose green"
popup 1 'tool tip' 3
said '\[qtdemo\] dialog [0-9]+x[0-9]+' "qtdemo did not open its dialog"
CENTRES=$(grep -aoE 'is a dialog of window [0-9]+: centred at \([0-9]+, [0-9]+\), its parent.s centre \([0-9]+, [0-9]+\)' "$LOG" | head -n 1 | tr -dc '0-9 ,' | tr ',' ' ')
set -- $CENTRES
[ $# -eq 5 ] || fail "the display did not open Qt's dialog as a dialog of its window"
# Within a pixel: a frame of odd width centred on one of even width.
dx=$(($2 - $4)); dy=$(($3 - $5))
[ "${dx#-}" -le 1 ] && [ "${dy#-}" -le 1 ] || fail "Qt's dialog is not centred on its window ($2, $3 against $4, $5)"
said '\[qtdemo\] dialog closed' "Escape did not close Qt's dialog"
said '\[qtdemo\] closed' "Alt+F4 did not close Qt's window"
said '"qtdemo" exited with code 0' "qtdemo did not exit with 0"
said '\[shell\] line: "echo done"' "the shell did not get its keys back after qtdemo"
grep -a 'has not answered for' "$LOG" && fail "a service stopped answering during the test"
echo "Qt's popups: a menu and its submenu, a click outside, a colour list, a tool tip, a dialog centred on its window"
echo "Qt Widgets on TheTaaJ: $(grep -a '\[qtdemo\] window' "$LOG" | head -1 | sed 's/.*\[qtdemo\] //' | tr -d '\r')"
exit 0
