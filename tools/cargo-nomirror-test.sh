#!/bin/sh
# cargo-nomirror-test.sh - cargo on TheTaaJ with no mirror named
# (cargo-curl-1): a project that names a dependency on crates.io, and no
# .cargo/config.toml replacing it. cargo goes for crates.io's index; the
# program, started `with programs`, has no network ("net" is not in its
# namespace; by name its manifest gives it - cargo-https-test.sh), so the
# download fails. It must end with a clear error, and no
# thread of it may panic: before cargo-curl-1, curl_multi_init gave NULL
# (curl's multi handle woke itself through a TCP connection to
# 127.0.0.1, which a program without the network cannot make) and curl's
# crate panicked at multi.rs ("assertion failed: !ptr.is_null()").
#
#   usage: cargo-nomirror-test.sh IMAGE DISK LOG CARGO
#   ARCH, in the environment: x86_64 (the default) or aarch64
#   TFSTOOL, in the environment: tfstool-rs's program
#
# CARGO is built for TheTaaJ (tools/build-cargo.sh). Nothing is compiled
# on TheTaaJ (no rustc is put there): `cargo generate-lockfile` only
# resolves the dependencies, which needs the registry.

set -u
IMAGE=$1
DISK=$2
LOG=$3
CARGO=$4
ROOT=$(cd "$(dirname "$0")/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
ARCH=${ARCH:-x86_64}
case $ARCH in
x86_64) WAIT='~~ ~~' ;;
aarch64) WAIT='~~ ~~ ~~ ~~ ~~ ~~' ;;
*) echo "FAIL: ARCH is x86_64 or aarch64, not $ARCH"; exit 1 ;;
esac

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}
keys() {
    python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"
}
put() {
    "$TFSTOOL" put "$DISK" "$1" "$2" > /dev/null || fail "cannot put $1 on the disk"
}
directory() {
    "$TFSTOOL" ls "$DISK" "$1" > /dev/null 2>&1 || "$TFSTOOL" mkdir "$DISK" "$1" > /dev/null || fail "cannot make $1 on the disk"
}
[ -f "$CARGO" ] || fail "no $CARGO"

WORK=$(cd "$(dirname "$LOG")" && pwd)/$(basename "$LOG").work
rm -rf "$WORK"
mkdir -p "$WORK/wants/src"
cat > "$WORK/wants/Cargo.toml" <<'EOF'
[package]
name = "wants"
version = "0.1.0"
edition = "2021"

[dependencies]
itoa = "1"
EOF
echo 'fn main() { println!("{}", itoa::Buffer::new().format(1)); }' > "$WORK/wants/src/main.rs"

directory bin
put bin/cargo "$CARGO"
for d in wants wants/src; do directory "$d"; done
put wants/Cargo.toml "$WORK/wants/Cargo.toml"
put wants/src/main.rs "$WORK/wants/src/main.rs"

steps="$(keys 'cd wants') ret ~"
steps="$steps $(keys 'echo == fetch ==') ret ~ $(keys 'with programs cargo generate-lockfile') ret $WAIT"
steps="$steps $(keys 'echo cargo said $?') ret ~"
steps="$steps $(keys 'echo == end ==') ret ~"

echo "Booting $ARCH: cargo with no mirror, crates.io out of reach (log: $LOG)..."
if [ "$ARCH" = aarch64 ]; then
    KEYS="$steps" MEMORY=1G QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0" \
        "$SCRIPTS/aarch64-boot.sh" "$IMAGE" "$LOG" 600 > /dev/null 2> "$LOG.err"
else
    DISK=$DISK KEYS="$steps" MEMORY=1G "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 300 > /dev/null 2> "$LOG.err"
fi
tr -d '\r' < "$LOG" > "$WORK/log"

grep -aq '^== end ==$' "$WORK/log" || fail "the steps did not all run"
grep -aEq 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$WORK/log" && fail "the kernel stopped"
sed -n '/^== fetch ==$/,/^== end ==$/p' "$WORK/log" | grep -av '^\[' | head -20
grep -aq 'panicked at' "$WORK/log" && fail "a program panicked: $(grep -a -A1 'panicked at' "$WORK/log" | tail -1)"
grep -aEq 'Updating crates\.io index' "$WORK/log" || fail "cargo did not go for crates.io's index"
grep -aEq '^error: failed to (get|load|download|query)|^error: .*crates\.io|download of config\.json failed' "$WORK/log" \
    || fail "cargo did not say why it could not get crates.io's index"
grep -aEq '^cargo said 101$' "$WORK/log" || fail "cargo did not end with its error code (101)"
grep -aE '"cargo" killed' "$WORK/log" && fail "cargo was killed"
echo "$ARCH: cargo with no mirror went for crates.io, could not have it, and said so: no panic"
