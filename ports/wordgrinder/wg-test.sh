#!/bin/sh
# wg-test.sh - WordGrinder, the word processor, on TheTaaJ
# (ports/wordgrinder, K236's office part, office-wg-1): a text file made
# into a WordGrinder document, the document opened in the terminal, a
# sentence with a bold word typed into it, saved, quit; then exported as
# HTML, Markdown and OpenDocument (.odt), and the .odt imported again.
# Afterwards, on the host, every file read back off the disk: the
# document opened by the host's own WordGrinder (make wordgrinder-host,
# the same sources and patches), whose HTML and Markdown of it must be
# TheTaaJ's to the byte, and whose .odt must say the same.
#
#   usage: wg-test.sh IMAGE DISK LOG WORDGRINDER HOST_WORDGRINDER
#
#   IMAGE             the ISO
#   DISK              the disk to make and boot with
#   WORDGRINDER       built for x86_64 (tools/build-wordgrinder.sh)
#   HOST_WORDGRINDER  built for this machine (make wordgrinder-host)
#
# The steps (Enter in WordGrinder is typed as Ctrl+J: the same byte,
# "\n", by the time it gets there - TheTaaJ's terminal sends Enter so -
# but the boot script counts every Enter as a command for the shell):
#
#   wordgrinder -c letter.txt letter.wg
#                       ports/wordgrinder/letter.txt (a heading, two
#                       paragraphs) imported and saved as a document
#   wordgrinder letter.wg
#                       opened in the terminal, drawn by PDCurses
#                       ("Welcome to WordGrinder!")
#     Words ground on Ctrl+B TheTaaJ Ctrl+O . Ctrl+J
#                       typed at the start: a new first paragraph, its
#                       last word bold (Ctrl+B, then plain again)
#     Ctrl+S            saved to letter.wg ("Save succeeded.")
#     Ctrl+Q            quits (nothing unsaved: not asked)
#   wordgrinder -c letter.wg letter.html   (and letter.md, letter.odt)
#   wordgrinder -c letter.odt back.txt
#                       the .odt read back by WordGrinder's own importer
#   wordgrinder -c sample.docx docx.md   (and sample.odt to odt.md)
#                       ports/docread/docs.py's sample Word and
#                       OpenDocument files imported (the .docx through
#                       docread, wordgrinder-doc-1) and written as
#                       Markdown: each the host WordGrinder's to the byte
#   echo done

set -u
IMAGE=$1
DISK=$2
LOG=$3
WG=$4
HOST_WG=$5
# Here, beside the port, as ports/sc's test; it boots with the kernel's
# scripts.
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

[ -f "$WG" ] || fail "no $WG: make wordgrinder64 first"
[ -x "$HOST_WG" ] || fail "no $HOST_WG: make wordgrinder-host first"
rm -f "$DISK" "$LOG".*
"$TFSTOOL" mkfs "$DISK" 4096 > /dev/null && truncate -s 16M "$DISK" || fail "cannot make the disk"
"$TFSTOOL" put "$DISK" wordgrinder "$WG" > /dev/null || fail "cannot put wordgrinder on the disk"
"$TFSTOOL" put "$DISK" letter.txt "$ROOT/ports/wordgrinder/letter.txt" > /dev/null || fail "cannot put letter.txt on the disk"
mkdir -p "$LOG.docs"
python3 -I "$ROOT/ports/docread/docs.py" "$LOG.docs" || fail "docs.py could not write the sample documents"
for file in sample.docx sample.odt; do
    "$TFSTOOL" put "$DISK" "$file" "$LOG.docs/$file" > /dev/null || fail "cannot put $file on the disk"
done

# Each step waits for what WordGrinder says after it. The typed text is
# not waited for: curses draws it a character at a time, never as one
# word in the log; the keys reach WordGrinder in order, so Ctrl+S saves
# what came before it.
steps="$(keys 'wordgrinder -c letter.txt letter.wg') ret ~~"
steps="$steps $(keys 'wordgrinder letter.wg') ret see~~:Welcome,to,WordGrinder!"
steps="$steps $(keys 'Words ground on ') ctrl-b $(keys 'TheTaaJ') ctrl-o dot ctrl-j"
steps="$steps ctrl-s next~~:Save,succeeded."
steps="$steps ctrl-q next~~:exited,with,code"
steps="$steps $(keys 'wordgrinder -c letter.wg letter.html') ret ~~"
steps="$steps $(keys 'wordgrinder -c letter.wg letter.md') ret ~~"
steps="$steps $(keys 'wordgrinder -c letter.wg letter.odt') ret ~~"
steps="$steps $(keys 'wordgrinder -c letter.odt back.txt') ret ~~"
steps="$steps $(keys 'wordgrinder -c sample.docx docx.md') ret ~~"
steps="$steps $(keys 'wordgrinder -c sample.odt odt.md') ret ~~"
steps="$steps $(keys 'echo done') ret ~"

echo "Booting to write a letter with WordGrinder (log: $LOG)..."
DISK="$DISK" SMP=2 KEYS="$steps" "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 180

said '\[shell\] line: "wordgrinder -c letter.txt letter.wg"' "the keys did not reach the shell"
grep -aE '"wordgrinder" (ended by signal|exited with code [1-9])' "$LOG" && fail "wordgrinder did not end well"
grep -a 'Lua error' "$LOG" && fail "WordGrinder's Lua program failed"
said '\[shell\] line: "wordgrinder letter.wg"' "the document was not opened"
said 'Welcome to WordGrinder!' "WordGrinder's screen was not drawn"
said 'Save succeeded\.' "WordGrinder did not save letter.wg (Ctrl+S)"
said '\[shell\] line: "wordgrinder -c letter.wg letter.html"' "the shell did not get its keys back after WordGrinder"
said '\[shell\] line: "wordgrinder -c letter.odt back.txt"' "the .odt was not imported"
said '\[shell\] line: "echo done"' "the shell did not get its keys back at the end"
said '\[shell\] line: "wordgrinder -c sample.docx docx.md"' "the sample .docx was not imported"
said '\[shell\] line: "wordgrinder -c sample.odt odt.md"' "the sample .odt was not imported"
[ "$(grep -ac '"wordgrinder" exited with code 0' "$LOG")" -ge 8 ] || fail "not every wordgrinder run exited with 0"
grep -a 'has not answered for' "$LOG" && fail "a service stopped answering during the test"

# The files themselves, off the disk.
for file in letter.wg letter.html letter.md letter.odt back.txt docx.md odt.md; do
    "$TFSTOOL" get "$DISK" "$file" > "$LOG.$file" || fail "$file cannot be read off the disk"
done
# The typed paragraph in the document: the bold word between WordGrinder's
# style bytes (Ctrl+X for bold on, Ctrl+P for plain).
grep -aq "^P Words ground on $(printf '\030')TheTaaJ$(printf '\020')\.\$" "$LOG.letter.wg" \
    || fail "the saved letter.wg has not the typed paragraph: $(sed -n '/^#2/,$p' "$LOG.letter.wg" | cat -v)"
grep -aq '^P The second paragraph\.$' "$LOG.letter.wg" || fail "the saved letter.wg lost the imported text"
# The host's WordGrinder, from TheTaaJ's document: the same HTML and
# Markdown, byte for byte, and the same text in its .odt.
host=$LOG.host
mkdir -p "$host"
for kind in html md odt; do
    env -u HOME "$HOST_WG" -c "$LOG.letter.wg" "$host/letter.$kind" < /dev/null > /dev/null 2>&1 \
        || fail "the host's WordGrinder could not export TheTaaJ's letter.wg as .$kind"
done
grep -q '<p>Words ground on <b>TheTaaJ</b>\.</p>' "$LOG.letter.html" || fail "TheTaaJ's letter.html has not the bold word: $(cat "$LOG.letter.html")"
cmp -s "$host/letter.html" "$LOG.letter.html" || fail "TheTaaJ's letter.html differs from the host's: $(diff "$host/letter.html" "$LOG.letter.html" | head -n 20)"
grep -q '^Words ground on <b>TheTaaJ</b>\.$' "$LOG.letter.md" || fail "TheTaaJ's letter.md has not the paragraph: $(cat "$LOG.letter.md")"
cmp -s "$host/letter.md" "$LOG.letter.md" || fail "TheTaaJ's letter.md differs from the host's: $(diff "$host/letter.md" "$LOG.letter.md" | head -n 20)"
# The .odt: a zip whose every member checks (its CRCs), content.xml the
# host's to the byte, the bold word in a bold span.
python3 -I - "$LOG.letter.odt" "$host/letter.odt" << 'EOF' || fail "TheTaaJ's letter.odt is not the host's (above)"
import sys, zipfile
taaj, host = (zipfile.ZipFile(name) for name in sys.argv[1:3])
bad = taaj.testzip()
if bad:
    sys.exit(f"{bad}: its CRC does not check")
if taaj.read("mimetype") != b"application/vnd.oasis.opendocument.text":
    sys.exit("mimetype is not an OpenDocument text's")
content = taaj.read("content.xml")
if content != host.read("content.xml"):
    sys.exit("content.xml differs from the host's")
if b'<text:span text:style-name="B">TheTaaJ</text:span>' not in content:
    sys.exit("content.xml has not the bold word")
EOF
grep -q '^Words ground on TheTaaJ\.$' "$LOG.back.txt" || fail "the .odt imported on TheTaaJ has not the paragraph: $(cat "$LOG.back.txt")"
grep -q '^The second paragraph\.$' "$LOG.back.txt" || fail "the .odt imported on TheTaaJ lost the text: $(cat "$LOG.back.txt")"
# The sample Word and OpenDocument files, imported on TheTaaJ: the
# host's WordGrinder's Markdown of each, to the byte, with the sample's
# heading and its bold word.
for kind in docx odt; do
    env -u HOME "$HOST_WG" -c "$LOG.docs/sample.$kind" "$host/$kind.md" < /dev/null > /dev/null 2>&1 \
        || fail "the host's WordGrinder could not import sample.$kind"
    grep -q '^# Report title$' "$LOG.$kind.md" || fail "sample.$kind imported on TheTaaJ has not the heading: $(head -n 20 "$LOG.$kind.md")"
    grep -q '<b>bold</b>' "$LOG.$kind.md" || fail "sample.$kind imported on TheTaaJ has not the bold word: $(head -n 20 "$LOG.$kind.md")"
    cmp -s "$host/$kind.md" "$LOG.$kind.md" || fail "TheTaaJ's import of sample.$kind differs from the host's: $(diff "$host/$kind.md" "$LOG.$kind.md" | head -n 20)"
done
echo "WordGrinder on TheTaaJ: a letter imported, edited (a bold word), saved and exported; the host's WordGrinder makes the same HTML, Markdown and .odt of it, and TheTaaJ read its own .odt back; a Word (.docx, through docread) and an OpenDocument file imported as on the host"
exit 0
