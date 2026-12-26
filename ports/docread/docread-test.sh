#!/bin/sh
# docread-test.sh - docread on TheTaaJ (ports/docread, K236's office part,
# office-docread-1): the sample document (docs.py) as .odt and as .docx,
# each converted to Markdown and to text in a boot, the output written by
# the shell's redirection onto the disk; then, on the host, each file
# read off the disk and compared with what docs.py says, byte for byte.
# A hostile archive (a name with "..") is refused on TheTaaJ, and the
# log shows the names the shell gave docread (its manifest's: files,
# read-only, and nothing else).
#
#   usage: docread-test.sh IMAGE DISK LOG DOCREAD
#
#   IMAGE     the ISO
#   DISK      the disk to make and boot with
#   DOCREAD   built for x86_64 (make docread64)

set -u
IMAGE=$1
DISK=$2
LOG=$3
DOCREAD=$4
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

[ -f "$DOCREAD" ] || fail "no $DOCREAD: make docread64 first"
rm -rf "$DISK" "$LOG".*
mkdir -p "$LOG.files"
python3 -I "$ROOT/ports/docread/docs.py" "$LOG.files" || fail "docs.py could not write the sample"
python3 -I - "$ROOT/ports/docread" "$LOG.files/unsafe.odt" << 'EOF' || fail "could not write the unsafe archive"
import sys
sys.path.insert(0, sys.argv[1])
import docs
with open(sys.argv[2], "wb") as f:
    f.write(docs.odt(extra=[("../escape.xml", "x")]))
EOF
"$TFSTOOL" mkfs "$DISK" 4096 > /dev/null && truncate -s 16M "$DISK" || fail "cannot make the disk"
"$TFSTOOL" put "$DISK" docread "$DOCREAD" > /dev/null || fail "cannot put docread on the disk"
for file in sample.odt sample.docx unsafe.odt; do
    "$TFSTOOL" put "$DISK" "$file" "$LOG.files/$file" > /dev/null || fail "cannot put $file on the disk"
done

steps="$(keys 'docread sample.odt > odt.md') ret ~~"
steps="$steps $(keys 'docread -t sample.odt > odt.txt') ret ~~"
steps="$steps $(keys 'docread sample.docx > docx.md') ret ~~"
steps="$steps $(keys 'docread -t sample.docx > docx.txt') ret ~~"
steps="$steps $(keys 'docread unsafe.odt') ret ~~"
steps="$steps $(keys 'echo done') ret ~"

echo "Booting to read an .odt and a .docx with docread (log: $LOG)..."
DISK="$DISK" SMP=2 KEYS="$steps" "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 120

said '\[shell\] line: "docread sample.odt > odt.md"' "the keys did not reach the shell"
said '\[shell\] line: "echo done"' "the shell did not get its keys back at the end"
grep -a '"docread" ended by signal' "$LOG" && fail "docread was ended by a signal"
[ "$(grep -ac '"docread" exited with code 0' "$LOG")" -eq 4 ] || fail "not all four conversions exited with 0"
[ "$(grep -ac '"docread" exited with code 1' "$LOG")" -eq 1 ] || fail "the unsafe archive was not refused (exit 1)"
said 'docread: unsafe.odt: the zip has an unsafe name' "the unsafe archive's reason was not said"
# What the shell gave it: its manifest's one name.
gave=$(grep -aoE 'gave docread: [a-z.= ]*' "$LOG" | head -n 1)
[ -n "$gave" ] || fail "the log does not say what the shell gave docread"
for name in dev tmp net init proc windows; do
    case " ${gave#gave docread: } " in *" $name "*) fail "docread was given $name: $gave" ;; esac
done
grep -a 'has not answered for' "$LOG" && fail "a service stopped answering during the test"

for kind in odt.md odt.txt docx.md docx.txt; do
    "$TFSTOOL" get "$DISK" "$kind" > "$LOG.$kind" || fail "$kind cannot be read off the disk"
done
for kind in odt docx; do
    cmp -s "$LOG.files/sample.md" "$LOG.$kind.md" || fail "the .$kind's Markdown made on TheTaaJ differs: $(diff "$LOG.files/sample.md" "$LOG.$kind.md" | head -n 20)"
    cmp -s "$LOG.files/sample.txt" "$LOG.$kind.txt" || fail "the .$kind's text made on TheTaaJ differs: $(diff "$LOG.files/sample.txt" "$LOG.$kind.txt" | head -n 20)"
done
echo "docread on TheTaaJ: an .odt and a .docx made into Markdown and text, each as the host test expects to the byte; an unsafe archive refused; given: ${gave#gave docread: }"
exit 0
