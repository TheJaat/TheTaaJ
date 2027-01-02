#!/bin/sh
# backup-test.sh - backups and restores on TheTaaJ (K303, backup-1):
# three boots of one system disk, then the repositories read on this host
# by tools/backup-read.py, a reader written from the format's document
# alone (docs/design/backup.md).
#
#   usage: backup-test.sh IMAGE DISK LOG SCRIPTS TFSTOOL
#
# IMAGE the ISO; DISK the system disk made for this test (512 MiB: the
# tree, its restores and a restore over it);
# LOG where the boots' logs go; SCRIPTS kernel64/scripts (qemu-boot.sh,
# key-names.py); TFSTOOL the host tool. Needs mkfs.fat and mtools, and
# mkfs.ext4 and debugfs, and Python's `cryptography`: without one it
# says so and boots nothing.
#
# Here first: /data, a tree of text, a binary of 8 MiB, a unicode name, a
# deep folder; /data/sparse.img, written 8 MiB in (a hole before); /big2.bin,
# 96 MiB, for the third backup; /pw, the password.
#
# Boot 1, a FAT32 disk at /mnt: a file of mode 600 (umask 077) and an
# empty folder made, a symbolic link and a hard link added; a repository made, a backup; a
# file added, a second backup (what it stored new is checked: a few KiB,
# not 8 MiB); list; restored whole into /restored and compared with the
# backup (every byte, mode, link and hard link), and /data too; one file
# restored alone; verify. Then big2.bin moved in and a third backup
# started - and QEMU quit a random 1 to 3 seconds after it began: the power cut.
# Here: the FAT disk's repository read by backup-read.py - both backups
# verify, every file's sha256 and mode as made here - and one chunk of
# big.bin changed on the disk.
# Boot 2, the same disks: verify finds the changed chunk (and names the
# file); `verify --repair` moves it aside; a backup runs - the cut run's
# lock taken as stale, its objects reused - and stores the chunk again;
# verify is clean; hello.txt removed, the backup restored over /data
# (what was there kept); prune --keep-last 2; verify; list.
# Boot 3, an ext4 disk (in a Linux partition) at /mnt: a repository, a
# backup, a restore compared, verify. Here: e2fsck finds the volume
# clean, and the repository, taken out by debugfs, is read by
# backup-read.py.

set -u
IMAGE=$1
DISK=$2
LOG=$3
HERE=$4
TFSTOOL=$5
READER=$(dirname "$0")/backup-read.py

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

PATH=$PATH:/usr/sbin:/sbin
for tool in mkfs.fat mcopy mkfs.ext4 debugfs e2fsck sfdisk sha256sum; do
    command -v $tool > /dev/null || { echo "backup-test: $tool is not installed: not checked"; exit 0; }
done
python3 -I -c 'import cryptography.hazmat.primitives.kdf.argon2' 2> /dev/null || { echo "backup-test: Python's cryptography (with Argon2id) is not installed: not checked"; exit 0; }

names() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"
}
# A line typed, and its wait: ~ ten seconds, ~~ ninety.
line() {
    printf '%s ret %s ' "$(names "$1")" "${2:-~}"
}

# ---- the files ------------------------------------------------------------
# Made here and put on the disk by tfstool (TheTaaJ's tar, a C program,
# is not given the file service: the first boot's "tar: /data.tar: Cannot
# open"); secret.txt and the empty folder are made in the guest under
# umask 077 (TheTaaJ has no chmod; the Rust mkdir does not take the
# mask, so only the file's mode is asked of), the links by `ln`.
case $LOG in /*) ;; *) LOG=$PWD/$LOG ;; esac
W=$LOG.work
rm -rf "$W"
mkdir -p "$W/tree/docs/deep/a/b" "$W/tree/empty"
printf 'hello, world\n' > "$W/tree/hello.txt"
printf 'not for everyone\n' > "$W/tree/secret.txt"
chmod 600 "$W/tree/secret.txt"
head -c 8388608 /dev/urandom > "$W/tree/big.bin"
printf 'unicode\n' > "$W/tree/ünïcödé ✓.txt"
printf 'at the bottom\n' > "$W/tree/docs/deep/a/b/bottom.txt"
head -c 100663296 /dev/urandom > "$W/big2.bin"
printf 'the end of a sparse file\n' > "$W/sparse.tail"
printf 'a password for the test\n' > "$W/pw"
"$TFSTOOL" put "$DISK" big2.bin "$W/big2.bin" > /dev/null || fail "big2.bin could not be put"
"$TFSTOOL" put "$DISK" pw "$W/pw" > /dev/null || fail "pw could not be put"
for d in data data/docs data/docs/deep data/docs/deep/a data/docs/deep/a/b; do
    "$TFSTOOL" mkdir "$DISK" "$d" > /dev/null || fail "$d could not be made"
done
for f in hello.txt big.bin "ünïcödé ✓.txt" docs/deep/a/b/bottom.txt; do
    "$TFSTOOL" put "$DISK" "data/$f" "$W/tree/$f" > /dev/null || fail "$f could not be put"
done
: > "$W/empty"
"$TFSTOOL" put "$DISK" data/sparse.img "$W/empty" > /dev/null || fail "sparse.img could not be made"
"$TFSTOOL" write "$DISK" data/sparse.img 8388608 "$W/sparse.tail" > /dev/null || fail "sparse.img could not be written"

FAT=$LOG.fat.img
rm -f "$FAT"
mkfs.fat -F 32 -C -n TAAJBACKUP "$FAT" 262144 > /dev/null || fail "mkfs.fat could not make the FAT disk"

PW="--password-file /pw"
boot() { # boot LOG SECOND-DISK KEYS
    DISK="$DISK" SMP=2 MEMORY=1G KEYS="$3" QEMU_ARGS="-drive file=$2,format=raw,if=none,id=m0 -device virtio-blk-pci,drive=m0" \
        "$HERE/qemu-boot.sh" "$IMAGE" "$1" 400 > /dev/null 2> "$1.err"
    tr -d '\r' < "$1" > "$1.text"
    grep -aE 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED|panicked' "$1.text" && fail "the kernel or a program stopped ($1)"
}
said() { # said LOG PATTERN WHY
    grep -aEq "$2" "$1.text" || fail "$3"
}
count() { # count LOG PATTERN
    grep -aEc "$2" "$1.text"
}

# ---- boot 1: FAT, two backups, restores, then the power cut ---------------
CUT=$(( $(od -An -N1 -tu1 /dev/urandom) % 3 + 1 ))
PAUSES=""
i=0
while [ $i -lt $CUT ]; do PAUSES="$PAUSES pause"; i=$((i + 1)); done
L1=$LOG.1
KEYS="see:[shell],ready see:[mnt],ready $(line 'umask 077') $(line 'echo not for everyone > /data/secret.txt') $(line 'mkdir /data/empty') $(line 'umask 022') $(line 'ln -s hello.txt /data/link') $(line 'ln /data/big.bin /data/big.hard') \
$(line "backup init /mnt/repo $PW" '~~') $(line "backup run /mnt/repo /data $PW" '~~') \
$(line 'write /data/new.txt made after the first backup') $(line "backup run /mnt/repo /data $PW" '~~') \
$(line "backup list /mnt/repo $PW" '~~') $(line "backup restore /mnt/repo latest --to /restored $PW" '~~') \
$(line "backup compare /mnt/repo latest /restored $PW" '~~') $(line "backup compare /mnt/repo latest /data $PW" '~~') \
$(line "backup restore /mnt/repo latest big.bin --to /one $PW" '~~') $(line 'ls /one') $(line "backup verify /mnt/repo $PW" '~~') \
$(line 'mv /big2.bin /data/big2.bin') $(names 'echo == the cut ==') ret $(names "backup run /mnt/repo /data $PW") ret \
next~~:/data,into,/mnt/repo $PAUSES !quit"
echo "Booting on two CPUs: backups to a FAT disk, restores, and a power cut ${CUT} s into a third backup (log: $L1)..."
boot "$L1" "$FAT" "$KEYS"
said "$L1" '^backup: a repository made at /mnt/repo' "init did not make the repository"
[ "$(count "$L1" '^backup: [0-9a-f]{12} made: ')" -eq 2 ] || fail "two backups were not made before the cut"
said "$L1" '^backup: [0-9a-f]{12} made: 7 files, [56] directories, 1 links' "the first backup did not hold the tree (7 files, 6 directories with its top, 1 link)"
second=$(grep -aE '^backup: [0-9a-f]{12} made: ' "$L1.text" | sed -n 2p)
echo "backup: the second backup said: $second"
new=$(echo "$second" | sed -n 's/.*; \([0-9]*\) \(bytes\|KiB\) new in .*/\1 \2/p')
[ -n "$new" ] || fail "the second backup stored more than 10 MiB new, or said nothing of it: dedup failed ($second)"
said "$L1" '^backup: 2 backups$' "list did not list two backups"
said "$L1" '^backup: restored 8 files, [56] directories, 1 links, .* into /restored$' "the restore into /restored was not whole"
[ "$(count "$L1" '^backup: /(restored|data) is the same as the backup: ')" -eq 2 ] || fail "compare did not find /restored and /data the same as the backup"
said "$L1" '^backup: restored 1 files, 0 directories, 0 links, 8192 KiB into /one$' "big.bin was not restored alone"
said "$L1" '^backup: verified: 2 backups, ' "verify did not pass"
if grep -aA1000 '^== the cut ==' "$L1.text" | grep -aqE '^backup: [0-9a-f]{12} made: '; then
    fail "the third backup finished before the power cut (${CUT} s): the cut was not in the middle"
fi
echo "backup: boot 1 - two backups, restored whole and alone, compared, verified; the power cut ${CUT} s into the third"

# ---- here: the FAT disk read by the Python reader ---------------------------
OUT=$W/fat-repo
rm -rf "$OUT"
MTOOLS_SKIP_CHECK=1 mcopy -s -n -i "$FAT" ::/repo "$OUT" || fail "mcopy could not take the repository out of the FAT disk"
python3 -I "$READER" "$OUT" "$W/pw" verify > "$W/read.verify" 2>&1 || { cat "$W/read.verify"; fail "backup-read.py: the repository does not verify after the cut"; }
python3 -I "$READER" "$OUT" "$W/pw" files latest > "$W/read.files" 2>&1 || { cat "$W/read.files"; fail "backup-read.py could not list the latest backup"; }
for f in hello.txt secret.txt big.bin "ünïcödé ✓.txt" docs/deep/a/b/bottom.txt; do
    sum=$(sha256sum < "$W/tree/$f" | cut -d' ' -f1)
    grep -qF "$f file $(stat -c %s "$W/tree/$f") $sum " "$W/read.files" || fail "backup-read.py: $f is not as made here (sha256, size)"
done
grep -qx "secret.txt file $(stat -c %s "$W/tree/secret.txt") $(sha256sum < "$W/tree/secret.txt" | cut -d' ' -f1) 600" "$W/read.files" || fail "backup-read.py: secret.txt is not mode 600"
grep -qF "big.hard file 8388608 $(sha256sum < "$W/tree/big.bin" | cut -d' ' -f1)" "$W/read.files" || fail "backup-read.py: the hard link's bytes are not big.bin's"
grep -qx 'link link hello.txt' "$W/read.files" || fail "backup-read.py: the symbolic link is not there"
grep -q '^empty dir ' "$W/read.files" || fail "backup-read.py: the empty directory is not there"
sparse=$( (head -c 8388608 /dev/zero; cat "$W/sparse.tail") | sha256sum | cut -d' ' -f1)
grep -qF "sparse.img file $((8388608 + $(stat -c %s "$W/sparse.tail"))) $sparse" "$W/read.files" || fail "backup-read.py: sparse.img is not as written"
python3 -I "$READER" "$OUT" "$W/pw" restore latest "$W/restored" > /dev/null || fail "backup-read.py could not restore"
cmp "$W/restored/big.bin" "$W/tree/big.bin" || fail "backup-read.py's restore of big.bin differs"
echo "backup: the FAT disk's repository read here by backup-read.py: both backups verify after the cut; every file as made here"
# One chunk of big.bin changed on the disk.
obj=$(python3 -I "$READER" "$OUT" "$W/pw" objects latest big.bin | head -1)
[ -n "$obj" ] || fail "backup-read.py named no chunk of big.bin"
MTOOLS_SKIP_CHECK=1 mcopy -n -i "$FAT" "::/repo/$obj" "$W/chunk" || fail "the chunk could not be taken out"
printf '\001' | dd of="$W/chunk" bs=1 seek=100 conv=notrunc 2> /dev/null
MTOOLS_SKIP_CHECK=1 mcopy -o -n -i "$FAT" "$W/chunk" "::/repo/$obj" || fail "the changed chunk could not be put back"
echo "backup: $obj changed here, one byte"

# ---- boot 2: the damage found and mended, a run after the cut, --over, prune ---
L2=$LOG.2
KEYS="see:[shell],ready see:[mnt],ready $(line "backup verify /mnt/repo $PW" '~~') $(line "backup verify /mnt/repo --repair $PW" '~~') \
$(line "backup run /mnt/repo /data $PW" '~~') $(line "backup verify /mnt/repo $PW" '~~') $(line 'rm /data/hello.txt') \
$(line "backup restore /mnt/repo latest --over /data --yes $PW" '~~') $(line 'cat /data/hello.txt') \
$(line "backup prune /mnt/repo --keep-last 2 $PW" '~~') $(line "backup verify /mnt/repo $PW" '~~') $(line "backup list /mnt/repo $PW" '~~') \
$(line 'echo == end ==')"
echo "Booting again: the damage found, a backup after the cut, a restore over the original, a prune (log: $L2)..."
boot "$L2" "$FAT" "$KEYS"
said "$L2" '^== end ==$' "the steps did not all run"
said "$L2" "^backup:   DAMAGED $obj: " "verify did not find the changed chunk"
said "$L2" '^backup:   in [0-9a-f]{8}: /big.bin: a chunk of it is damaged or missing$' "verify did not name the file the damage breaks"
said "$L2" '^backup: VERIFY FAILED: 1 damaged objects' "verify did not fail"
said "$L2" '^backup: 1 damaged objects moved into damaged/' "verify --repair did not move the damaged chunk"
said "$L2" '^backup: a stale lock removed: ' "the cut run's lock was not taken as stale"
said "$L2" '^backup: [0-9a-f]{12} made: 9 files' "the backup after the cut did not succeed"
[ "$(count "$L2" '^backup: verified: ')" -ge 2 ] || fail "verify was not clean after the repair and after the prune"
said "$L2" '^backup: [0-9a-f]{12} restored over /data: .* what was there is in /data/\.before-restore-' "the restore over /data did not happen"
said "$L2" '^hello, world$' "hello.txt was not back after the restore over /data"
said "$L2" '^backup: pruned: 2 kept, 1 forgotten, [1-9][0-9]* objects removed$' "prune did not keep 2 and forget 1"
said "$L2" '^backup: 2 backups$' "list did not say two backups after the prune"
echo "backup: boot 2 - the changed chunk found and named, moved aside and stored again; the run after the cut succeeded; restored over /data keeping what was there; pruned; verified"
rm -rf "$OUT"
MTOOLS_SKIP_CHECK=1 mcopy -s -n -i "$FAT" ::/repo "$OUT" || fail "mcopy could not take the repository out again"
python3 -I "$READER" "$OUT" "$W/pw" verify > "$W/read.verify" 2>&1 || { cat "$W/read.verify"; fail "backup-read.py: the repository does not verify after boot 2"; }

# ---- boot 3: ext4 ------------------------------------------------------------
VOLUME=$W/ext4.volume
EXT=$LOG.ext4.img
rm -f "$VOLUME" "$EXT"
mkfs.ext4 -q -F -b 4096 -N 4000 -L taajbackup "$VOLUME" 256M > /dev/null 2>&1 || fail "mkfs.ext4 could not make the volume"
dd if=/dev/zero of="$EXT" bs=1M count=258 2> /dev/null
printf 'label: dos\nstart=2048, size=%s, type=83\n' $(($(wc -c < "$VOLUME") / 512)) | sfdisk -q "$EXT" || fail "sfdisk could not make the partition table"
dd if="$VOLUME" of="$EXT" bs=512 seek=2048 conv=notrunc 2> /dev/null
L3=$LOG.3
KEYS="see:[shell],ready see:[mnt],ready $(line "backup init /mnt/repo $PW" '~~') $(line "backup run /mnt/repo /data $PW" '~~') \
$(line "backup restore /mnt/repo latest --to /r3 $PW" '~~') $(line "backup compare /mnt/repo latest /r3 $PW" '~~') \
$(line "backup verify /mnt/repo $PW" '~~') $(line 'echo == end ==')"
echo "Booting a third time: a backup to an ext4 disk (log: $L3)..."
boot "$L3" "$EXT" "$KEYS"
said "$L3" '^== end ==$' "the steps did not all run"
said "$L3" '\[mnt\] ready: .*ext4' "mnt did not mount the ext4 disk"
said "$L3" '^backup: a repository made at /mnt/repo' "init did not make the repository on ext4"
said "$L3" '^backup: [0-9a-f]{12} made: ' "the backup to ext4 was not made"
said "$L3" '^backup: /r3 is the same as the backup: ' "the restore from ext4 was not the same"
said "$L3" '^backup: verified: 1 backups, ' "verify on ext4 did not pass"
dd if="$EXT" of="$VOLUME" bs=512 skip=2048 2> /dev/null
e2fsck -fn "$VOLUME" > "$W/e2fsck" 2>&1 || { cat "$W/e2fsck"; fail "e2fsck finds the ext4 volume damaged"; }
rm -rf "$W/ext4-repo"
mkdir -p "$W/ext4-repo"
debugfs -R "rdump /repo $W/ext4-repo" "$VOLUME" > /dev/null 2>&1 || fail "debugfs could not take the repository out"
python3 -I "$READER" "$W/ext4-repo/repo" "$W/pw" verify > "$W/read.verify" 2>&1 || { cat "$W/read.verify"; fail "backup-read.py: the ext4 repository does not verify"; }
python3 -I "$READER" "$W/ext4-repo/repo" "$W/pw" files latest > "$W/read.files" 2>&1 || fail "backup-read.py could not list the ext4 backup"
grep -qF "big2.bin file 100663296 $(sha256sum < "$W/big2.bin" | cut -d' ' -f1)" "$W/read.files" || fail "backup-read.py: big2.bin on ext4 is not as made here"
echo "backup: boot 3 - a backup to ext4, restored and compared, verified; e2fsck clean; read here by backup-read.py"
rm -rf "$W" "$FAT" "$EXT"
exit 0
