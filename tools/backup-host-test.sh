#!/bin/sh
# backup-host-test.sh - the backup crate's repository read by
# tools/backup-read.py, on this host (K303, backup-1): two programs
# written apart, one from the code and one from docs/design/backup.md,
# agreeing on every byte of every file. No boot.
#
#   usage: backup-host-test.sh [SCRATCH]     (default: a new directory in /tmp)
set -eu
cd "$(dirname "$0")/.."
python3 -I -c 'import cryptography.hazmat.primitives.kdf.argon2' 2> /dev/null || { echo "backup-host-test: Python's cryptography (with Argon2id) is not installed: not checked"; exit 0; }
S=${1:-$(mktemp -d)}
mkdir -p "$S"
rm -rf "$S/tree" "$S/repo" "$S/out"
mkdir -p "$S/tree/a/b/c" "$S/tree/empty"
printf 'hello\n' > "$S/tree/hello.txt"
printf 'ünï\n' > "$S/tree/a/ünïcödé.txt"
head -c 9000000 /dev/urandom > "$S/tree/a/b/big.bin"
head -c 300000 /dev/zero > "$S/tree/zeros"
: > "$S/tree/a/b/c/empty-file"
ln -s ../hello.txt "$S/tree/a/link"
chmod 640 "$S/tree/hello.txt"
printf 'pw\n' > "$S/pw"
(cd backup && cargo build -q --release --example backuphost)
HOSTTOOL=backup/target/release/examples/backuphost
"$HOSTTOOL" init "$S/repo" "$S/pw"
"$HOSTTOOL" run "$S/repo" "$S/pw" "$S/tree" > /dev/null
printf 'more\n' >> "$S/tree/hello.txt"
"$HOSTTOOL" run "$S/repo" "$S/pw" "$S/tree" > /dev/null
python3 -I tools/backup-read.py "$S/repo" "$S/pw" verify > /dev/null
python3 -I tools/backup-read.py "$S/repo" "$S/pw" restore latest "$S/out" > /dev/null
diff -r --no-dereference "$S/tree" "$S/out" || { echo "FAIL: backup-read.py's restore differs from the tree"; exit 1; }
[ "$(readlink "$S/out/a/link")" = ../hello.txt ] || { echo "FAIL: the link"; exit 1; }
[ "$(stat -c %a "$S/out/hello.txt")" = 640 ] || { echo "FAIL: the mode"; exit 1; }
printf 'wrong\n' > "$S/wrong"
if python3 -I tools/backup-read.py "$S/repo" "$S/wrong" list > /dev/null 2>&1; then echo "FAIL: a wrong password opened it"; exit 1; fi
f=$(find "$S/repo/data" -type f -size +100k | head -1)
printf '\001' | dd of="$f" bs=1 seek=200 conv=notrunc 2> /dev/null
if python3 -I tools/backup-read.py "$S/repo" "$S/pw" verify > /dev/null 2>&1; then echo "FAIL: a changed chunk was not found"; exit 1; fi
"$HOSTTOOL" verify "$S/repo" "$S/pw" | grep -q 'clean: false' || { echo "FAIL: the crate did not find the changed chunk"; exit 1; }
rm -rf "$S/tree" "$S/repo" "$S/out"
echo "backup-host-test passed: the crate's repository read, restored and verified by backup-read.py; a wrong password and a changed chunk refused by both"
