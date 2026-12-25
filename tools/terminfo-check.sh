#!/bin/sh
# terminfo-check.sh - terminfo/t/taaj, the compiled entry the terminfo
# package puts at /system/share/terminfo/t/taaj, is terminfo/taaj.ti
# compiled (term-taaj-1). With ncurses' tic and infocmp on this host:
# the source checked (tic -c), compiled again into a directory of its
# own, and the two entries compared - byte for byte, or, if this host's
# tic writes its file another way, capability by capability (infocmp
# -d, which must list no difference). It also checks that the entry has
# the left and right margins (smglr) and the name the terminal sets.
#
#   usage: tools/terminfo-check.sh
#
# Passed over, and said so, without tic or infocmp here.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SOURCE=$ROOT/terminfo/taaj.ti
KEPT=$ROOT/terminfo

fail() {
    echo "FAIL: terminfo-check: $1"
    exit 1
}

for tool in tic infocmp; do
    command -v "$tool" > /dev/null 2>&1 || { echo "terminfo-check: no $tool on this host (ncurses-bin): skipped"; exit 0; }
done
[ -f "$KEPT/t/taaj" ] || fail "no terminfo/t/taaj"
WORK=$(mktemp -d) || fail "no directory for the compiled entry"
trap 'rm -rf "$WORK"' EXIT

warnings=$(tic -c -x "$SOURCE" 2>&1) || fail "tic -c: $warnings"
[ -z "$warnings" ] || fail "tic -c warned: $warnings"
tic -x -o "$WORK" "$SOURCE" > /dev/null 2>&1 || fail "tic could not compile terminfo/taaj.ti"
[ -f "$WORK/t/taaj" ] || fail "tic did not write t/taaj"
if cmp -s "$WORK/t/taaj" "$KEPT/t/taaj"; then
    how="the same bytes"
else
    differences=$(infocmp -x -A "$KEPT" -B "$WORK" -d taaj taaj 2>&1 | grep -v '^comparing\|^    comparing') \
        || true
    [ -z "$differences" ] || fail "terminfo/t/taaj is not terminfo/taaj.ti compiled: $differences"
    how="the same capabilities (this host's tic writes other bytes)"
fi
entry=$(infocmp -x -1 -A "$KEPT" taaj 2>&1) || fail "infocmp could not read terminfo/t/taaj: $entry"
for wanted in 'smglr=\\E\[?69h\\E\[%i%p1%d;%p2%ds,' 'colors#0x100,' 'Tc,' 'kbs=^H,' 'cud1=\\E\[B,'; do
    printf '%s\n' "$entry" | grep -q "^	$wanted" || fail "the entry has no $wanted"
done
echo "terminfo-check: terminfo/t/taaj is terminfo/taaj.ti compiled ($how; $(printf '%s\n' "$entry" | grep -c '^	') capabilities)"
