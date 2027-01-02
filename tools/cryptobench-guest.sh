#!/bin/sh
# cryptobench-guest.sh - the crypto crate's speed on TheTaaJ itself
# (crypto-fast-1): boots the ISO with a test disk that has cryptobench
# on it, runs `cryptobench` and `cryptobench portable`, and leaves the
# rows in LOG.rows. Numbers, not a test: `make cryptobench64` runs it
# under KVM with the host's CPU (TAAJ_CPU=host), where they can be put
# beside the host's `cargo run --release --example cryptobench` and
# `openssl speed`. Under TCG they say nothing about the code.
#
#   usage: cryptobench-guest.sh ISO DISK LOG
set -u
ISO=$1
DISK=$2
LOG=$3
SCRIPTS=$(cd "$(dirname "$0")/../kernel/kernel64/scripts" && pwd)

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}
keys() {
    python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"
}
[ -f "$DISK" ] || fail "no test disk at $DISK"

KEYS="see:[shell],ready $(keys cryptobench) ret ~~ $(keys 'cryptobench portable') ret ~~ $(keys 'echo == end ==') ret ~"
echo "Booting x86_64 (${TAAJ_ACCEL:-tcg}, CPU ${TAAJ_CPU:-QEMU's}): cryptobench (log: $LOG)..."
DISK=$DISK KEYS="$KEYS" MEMORY=1G "$SCRIPTS/qemu-boot.sh" "$ISO" "$LOG" 240 > /dev/null 2> "$LOG.err"
tr -d '\r' < "$LOG" > "$LOG.text"
grep -aEq 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$LOG.text" && fail "the kernel stopped"
grep -aq 'panicked at' "$LOG.text" && fail "cryptobench panicked: $(grep -a -A1 'panicked at' "$LOG.text" | tail -1)"
grep -aq '^== end ==$' "$LOG.text" || fail "the runs did not finish"
[ "$(grep -ac '^cryptobench: done$' "$LOG.text")" = 2 ] || fail "cryptobench did not finish both runs"
grep -a '^cryptobench: ' "$LOG.text" > "$LOG.rows"
cat "$LOG.rows"
