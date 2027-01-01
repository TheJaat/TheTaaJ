#!/bin/sh
# ddk-test.sh - the DDK works outside the tree (ddk-1, docs/design/ddk.md):
# unpacked where the tree cannot be read, `taaj-sdk driver new` makes the
# template driver (QEMU's virtio-rng-pci), and `driver test` - the
# must-pass harness - passes it; then a deliberately broken variant (one
# line: "when the library gives nothing back, read the newest used entry
# myself", trusting the device's descriptor id) is failed by the harness
# at the bad index.
#
#   usage: ddk-test.sh TARBALL SCRATCH
#
# SCRATCH is emptied first and deleted when the test passes (kept, and
# named, when it fails); outside the tree. `make ddk-test` runs this;
# run it under the test lock - it boots QEMU three times:
#   flock /tmp/taaj-test64.lock flock /tmp/taaj-build.lock make ddk-test
set -eu
[ $# -eq 2 ] || { echo "usage: ddk-test.sh TARBALL SCRATCH" >&2; exit 2; }
TARBALL=$(realpath "$1")
SCRATCH=$2
ROOT=$(cd "$(dirname "$0")/.." && pwd)
HIDE=$HOME/projects

fail() {
    echo "ddk-test: FAIL: $*" >&2
    echo "ddk-test: kept for a look: $SCRATCH" >&2
    exit 1
}

case "$(realpath -m "$SCRATCH")/" in
    "$HIDE"/*|"$ROOT"/*) fail "SCRATCH ($SCRATCH) is under $HIDE or the tree, which the test hides: put it elsewhere (/var/tmp)" ;;
    /|"$HOME"/|/var/tmp/|/tmp/) fail "SCRATCH ($SCRATCH) would delete too much: name a directory of its own" ;;
esac
case "$ROOT/" in
    "$HIDE"/*) ;;
    *) fail "the tree ($ROOT) is not under $HIDE, which the test hides" ;;
esac
command -v unshare > /dev/null || fail "no unshare (util-linux)"
if [ -e "$SCRATCH" ] && [ -n "$(ls -A "$SCRATCH" 2> /dev/null)" ] && [ ! -e "$SCRATCH/.taaj-ddk-test" ]; then
    fail "SCRATCH ($SCRATCH) is not empty and not this test's: name another"
fi
rm -rf "$SCRATCH"
mkdir -p "$SCRATCH"
: > "$SCRATCH/.taaj-ddk-test"
SCRATCH=$(realpath "$SCRATCH")

tar -xJf "$TARBALL" -C "$SCRATCH"
SDK=$(find "$SCRATCH" -mindepth 1 -maxdepth 1 -type d -name 'taaj-sdk-*' | head -1)
[ -n "$SDK" ] || fail "no taaj-sdk-* directory in the tarball"
(cd "$SDK" && sha256sum --quiet -c MANIFEST.sha256) || fail "MANIFEST.sha256 does not check"
grep -q '^ddk 0\.' "$SDK/VERSION" || fail "VERSION has no ddk 0.y line"
[ -f "$SDK/rust/crates/ddk/src/lib.rs" ] && [ -f "$SDK/docs/ddk.md" ] && [ -d "$SDK/share/templates/driver" ] \
    || fail "the DDK's crate, guide or template is not in the SDK"

cat > "$SCRATCH/inside.sh" << 'EOF'
set -eu
SDK=$1
HIDE=$2
mount -t tmpfs -o size=1m none "$HIDE"
[ -z "$(ls -A "$HIDE")" ] || { echo "ddk-test: $HIDE is not hidden" >&2; exit 1; }
cd "$(dirname "$SDK")"
export XDG_CONFIG_HOME="$PWD/config"
sdk="$SDK/bin/taaj-sdk"
"$sdk" version
"$sdk" driver new vrng
# The good driver: every case.
(cd vrng && "$sdk" driver test --timeout 300) > test-good.log 2>&1 || { cat test-good.log; echo "ddk-test: the template failed the harness" >&2; exit 1; }
cat test-good.log
# The broken variant: the template with one line changed (and the
# function it calls). Boot 1 holds the case that must catch it.
cp -r vrng vbad
rm -rf vbad/target vbad/.taaj-sdk
python3 -I - vbad/src/bin/vrng.rs << 'PY'
import sys
path = sys.argv[1]
text = open(path).read()
line = "            let taken = queue.take_used();\n"
assert text.count(line) == 1, "the template's take_used line is not there"
text = text.replace(line, "            let taken = queue.take_used().or_else(|| newest_used(queue));\n")
text += '''
/// THE BUG (ddk-test's broken variant): when the library gives nothing
/// back, the newest used entry read straight from the ring - trusting
/// the descriptor id the device wrote there.
fn newest_used(queue: &Queue) -> Option<(u16, u32)> {
    let (base, layout) = queue.rings();
    // SAFETY: the queue's own memory.
    unsafe {
        let used = base.add(layout.used);
        let index = u16::from_le(used.add(2).cast::<u16>().read_volatile());
        if index == 0 {
            return None;
        }
        let entry = used.add(4 + 8 * usize::from(index.wrapping_sub(1) % layout.size));
        Some((u32::from_le(entry.cast::<u32>().read_volatile()) as u16, u32::from_le(entry.add(4).cast::<u32>().read_volatile())))
    }
}
'''
open(path, "w").write(text)
PY
if (cd vbad && "$sdk" driver test --boot 1 --timeout 300) > test-bad.log 2>&1; then
    cat test-bad.log
    echo "ddk-test: the broken variant passed the harness" >&2
    exit 1
fi
cat test-bad.log
EOF
unshare --user --map-root-user --mount sh "$SCRATCH/inside.sh" "$SDK" "$HIDE" || fail "a step in the hidden tree failed (above)"

GOOD=$SCRATCH/vrng/target/taaj/test/report.txt
BAD=$SCRATCH/vbad/target/taaj/test/report.txt
for case in starts lies-index lies-length lies-jump lies-storm lies-gone replug escape hung-device killed-mid-io; do
    grep -q "^PASS $case:" "$GOOD" || fail "the template did not pass $case ($GOOD)"
done
grep -q "^FAIL lies-index:" "$BAD" || fail "the broken variant was not failed at lies-index ($BAD)"
grep -q "^PASS starts:" "$BAD" || fail "the broken variant did not even start ($BAD): not the bug the test means"
grep -aq '^\[drivers\] vrng ended with code' "$SCRATCH/vbad/target/taaj/test/boot1.log" || fail "the broken variant did not die at the lie"
grep -aq 'panicked\|panic' "$SCRATCH/vbad/target/taaj/test/boot1.log" || echo "ddk-test: (no panic line seen in the log)"
rm -rf "$SCRATCH"
echo "ddk-test: passed - the template driver made, built, signed and passed the harness outside the tree; the broken variant failed at lies-index"
