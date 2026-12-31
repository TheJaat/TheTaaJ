#!/bin/sh
# pool-test.sh - TaajFS pools in the running system (fs-pool-1, phase 3;
# docs/design/taajfs-pools.md part 4): mnt assembles a pool from the
# disks beside the system's by their labels, serves it at /mnt/pool, and
# the pool program asks it to show, scrub and change it. Seven boots of one
# machine on one system disk (a test disk, make-test-disk), the pool's
# disks made here by tfstool, sparse, in build/:
#
#   1. a mirror of two whole disks, A and B, and a third disk D holding an
#      empty GPT partition table: pool status; a file read and one
#      written; D refused as a new member without --force, named for what
#      it holds, and not changed; a scrub finds nothing to mend. Here
#      tfstool reads what was written, its fsck clean.
#   2. B taken away: not mounted, the member missing said in the log -
#      degraded only when asked.
#   3. /etc/mnt/pools says "ID pool degraded": mounted degraded; the files
#      read, one written; B replaced by a blank disk C (pool replace), C
#      rebuilt in the background, ONLINE; a scrub finds nothing.
#   3b. C away for a commit (tfstool writes A alone), then given back:
#      rebuilt at once on the idle pool, nothing typed before it is ONLINE.
#   4. blocks of a file rotted on A (here, between boots): read through a
#      copy (cp), each read from A mended from C as it is read, said in
#      the log; a scrub mends the rest. Here A's blocks are whole again,
#      the copy is the file.
#   5. a stripe of two mirrors on four TaajFS GPT partitions, two on each
#      of two disks: assembled from the partitions, a file read and one
#      written, a scrub clean; the users ann (an administrator) and bob
#      made. Here tfstool reads it, its fsck clean.
#   6. bob logged in: pool status and pool scrub refused (mnt is his only
#      to read), the pool's files read; ann logged in: pool status shown.
#
#   usage: pool-test.sh ISO DISK LOG SCRIPTS TFSTOOL

set -u
ISO=$1
DISK=$2
LOG=$3
HERE=$4
TFSTOOL=$5

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}
text() { tr -d '\r' < "$1"; }
has() { # has LOG PATTERN WHY
    text "$1" | grep -aEq -- "$2" || fail "$1: $3"
}
hasnt() { # hasnt LOG PATTERN WHY
    text "$1" | grep -aEq -- "$2" && fail "$1: $3"
    return 0
}
keys() { python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"; }
line() { echo "$(keys "$1") ret ~"; }
long() { echo "$(keys "$1") ret ~~"; }

[ -f "$DISK" ] || fail "no test disk at $DISK"
command -v sgdisk > /dev/null || fail "sgdisk is needed for the GPT disks"

A=$LOG.a.img
B=$LOG.b.img
C=$LOG.c.img
D=$LOG.d.img
P1=$LOG.p1.img
P2=$LOG.p2.img
POOL=$LOG.pool
clean() {
    rm -f "$A" "$B" "$C" "$D" "$D.before" "$P1" "$P2" "$POOL" "$LOG".m?.img "$LOG.stripe" "$LOG.payload" "$LOG.hello" "$LOG.pools" "$LOG.got" "$LOG.away" "$LOG.status" "$LOG.fsck"
}
clean

# drives FILE... - QEMU's options for the disks beside the system's.
drives() {
    n=0
    out=
    for file in "$@"; do
        out="$out -drive file=$file,format=raw,if=none,id=m$n -device virtio-blk-pci,drive=m$n"
        n=$((n + 1))
    done
    echo "$out"
}
boot() { # boot LOG SECONDS KEYS FILE...
    log=$1
    seconds=$2
    typed=$3
    shift 3
    echo "Booting with $# disk(s) beside the system's (log: $log)..."
    DISK=$DISK SMP=2 KEYS="$typed" QEMU_ARGS="$(drives "$@")" "$HERE/qemu-boot.sh" "$ISO" "$log" "$seconds" > /dev/null 2> "$log.err"
}
READY='see~~:ready,-,type,a,command'

# The mirror: two disks of 16 MiB, its volume made, files put.
truncate -s 16M "$A" "$B" "$C" "$D"
"$TFSTOOL" mkpool "$POOL" --mirror "$A" "$B" > "$LOG.mkpool" 2>&1 || { cat "$LOG.mkpool"; fail "tfstool could not make the mirror"; }
printf 'hello from the host\n' > "$LOG.hello"
# A file of 2.5 MiB, each 4 KiB block of it different: its blocks are
# found on A by their bytes.
python3 -I -c '
import sys
out = bytearray()
n = 0
while len(out) < 2560 * 1024:
    out += b"payload line %07d of the pool test, a block each different\n" % n
    n += 1
open(sys.argv[1], "wb").write(bytes(out[:2560 * 1024]))
' "$LOG.payload" || fail "no payload made"
"$TFSTOOL" put "$POOL" hello.txt "$LOG.hello" > /dev/null && "$TFSTOOL" put "$POOL" payload.txt "$LOG.payload" > /dev/null || fail "tfstool could not fill the mirror"
"$TFSTOOL" pool status "$POOL" > "$LOG.status" 2>&1 || fail "tfstool pool status failed"
ID=$(sed -n 's/^pool \([0-9a-f]\{32\}\):.*/\1/p' "$LOG.status" | head -1)
[ -n "$ID" ] || fail "no pool id in tfstool's status"
# Each member's id: its label's, in its slot block after the superblock's
# sector (bytes 552 to 568, taajfs/src/pool.rs MEMBER_ID_AT), the slot
# whose label starts with TFPL.
member() {
    python3 -I -c '
import sys
disk = open(sys.argv[1], "rb").read(8192)
for block in (0, 1):
    label = disk[block * 4096 + 512:]
    if label[:4] == b"TFPL":
        print(label[40:56].hex())
        break
' "$1"
}
A_ID=$(member "$A")
B_ID=$(member "$B")
[ -n "$A_ID" ] && [ -n "$B_ID" ] && [ "$A_ID" != "$B_ID" ] || fail "the members' ids not found (A $A_ID, B $B_ID)"
sgdisk -o "$D" > /dev/null 2>&1 || fail "sgdisk could not make D's table"
cp "$D" "$D.before"

# 1. The mirror, and D holding a partition table.
L1=$LOG.first
boot "$L1" 150 "$READY $(line 'ls /mnt') $(line 'pool status') $(line 'cat /mnt/pool/hello.txt') \
$(line 'write /mnt/pool/made.txt written in the pool') $(line "pool attach /mnt/pool $A_ID disk.3") \
$(line 'pool scrub') see~~:scrub,done $(line 'pool status') $(line 'echo == end ==')" "$A" "$B" "$D"
has "$L1" '^== end ==' "the steps did not all run"
has "$L1" "\[mnt\] ready: pool $ID at /mnt/pool" "mnt did not mount the mirror at /mnt/pool"
has "$L1" "pool $ID \(pool\): members found on disk, disk\.2" "mnt did not say where the members were"
has "$L1" "column 0 side [01]: member $A_ID on disk ONLINE" "pool status did not show A on disk, ONLINE"
has "$L1" "column 0 side [01]: member $B_ID on disk\.2 ONLINE" "pool status did not show B on disk.2, ONLINE"
has "$L1" '^hello from the host' "cat did not read the pool's file"
has "$L1" '/mnt/pool/made\.txt: 20 bytes' "write did not write in the pool"
has "$L1" 'pool: refused: .*a GPT partition table: not written over without --force' "a disk holding a partition table was not refused, named"
has "$L1" '\[mnt\] pool pool: scrub done: [0-9]+ blocks read, 0 mended, 0 lost, 0 unknown, 0 not read' "the scrub did not end clean"
cmp -s "$D" "$D.before" || fail "the refused disk was written"
[ "$("$TFSTOOL" get "$POOL" made.txt)" = "written in the pool" ] || fail "tfstool does not read what was written in the pool"
"$TFSTOOL" fsck "$POOL" > "$LOG.fsck" 2>&1 || { cat "$LOG.fsck"; fail "tfstool fsck finds the mirror damaged"; }
echo "pool: 1. the mirror at /mnt/pool - status, a file read and written, a disk holding a partition table refused unchanged, a scrub clean"

# 2. B taken away, nothing asked: not mounted, why said.
L2=$LOG.second
boot "$L2" 100 "$READY $(line 'ls /mnt') $(line 'pool status') $(line 'echo == end ==')" "$A" "$C"
has "$L2" '^== end ==' "the steps did not all run"
has "$L2" "\[mnt\] pool $ID \(pool\): not mounted: .*member\(s\) $B_ID not found: mount the pool degraded" "the missing member was not said"
has "$L2" "^pool pool: not mounted at mnt's start" "pool status did not say the pool was not mounted"
hasnt "$L2" "ready: pool $ID" "the pool was mounted degraded unasked"
echo "pool: 2. a member taken away - not mounted, the member missing said"

# 3. Degraded, asked for; B replaced by C, rebuilt.
printf '# fs-pool-1 test\n%s pool degraded\n' "$ID" > "$LOG.pools"
"$TFSTOOL" mkdir "$DISK" etc/mnt > /dev/null 2>&1
"$TFSTOOL" put "$DISK" etc/mnt/pools "$LOG.pools" > /dev/null || fail "tfstool could not put /etc/mnt/pools"
L3=$LOG.third
boot "$L3" 200 "$READY $(line 'pool status') $(line 'cat /mnt/pool/made.txt') $(line 'write /mnt/pool/degraded.txt written degraded') \
$(line "pool replace /mnt/pool $B_ID disk.2") see~~:resilver,done $(line 'pool status') \
$(line 'pool scrub') see~~:scrub,done $(line 'pool status') $(line 'echo == end ==')" "$A" "$C"
has "$L3" '^== end ==' "the steps did not all run"
has "$L3" "\[mnt\] +mounted degraded: member\(s\) $B_ID not found" "the degraded mount was not said"
has "$L3" "\[mnt\] ready: pool $ID at /mnt/pool \(degraded allowed\)" "the pool was not mounted degraded"
has "$L3" "member $B_ID MISSING" "pool status did not show B missing"
has "$L3" '^written in the pool' "the file written before was not read degraded"
has "$L3" '/mnt/pool/degraded\.txt: 17 bytes' "nothing was written degraded"
has "$L3" "pool: disk\.2 is member [0-9a-f]{32} in $B_ID's place, being rebuilt" "the replace was not done"
has "$L3" '\[mnt\] pool pool: resilver done: .*the members rebuilt are ONLINE' "C was not rebuilt"
has "$L3" '\[mnt\] pool pool: scrub done: [0-9]+ blocks read, 0 mended, 0 lost, 0 unknown, 0 not read' "the scrub after the rebuild did not end clean"
text "$L3" | sed -n '/resilver done/,$p' | grep -aEq 'column 0 side [0-9]+: member [0-9a-f]{32} on disk\.2 ONLINE' || fail "$L3: pool status after the rebuild did not show C (disk.2) ONLINE"
# (A pool file names its images from its own directory.)
printf 'pool:%s,%s\n' "$(basename "$A")" "$(basename "$C")" > "$POOL"
[ "$("$TFSTOOL" get "$POOL" degraded.txt)" = "written degraded" ] || fail "tfstool does not read the file written degraded"
"$TFSTOOL" fsck "$POOL" > "$LOG.fsck" 2>&1 || { cat "$LOG.fsck"; fail "tfstool fsck finds the rebuilt mirror damaged"; }
# C alone holds it all: B's place taken.
cp "$C" "$LOG.got" && "$TFSTOOL" --degraded get "pool:$LOG.got" degraded.txt > /dev/null 2>&1 || fail "C alone does not hold the volume"
rm -f "$LOG.got" "$B"
echo "pool: 3. mounted degraded when asked; a member replaced by a blank disk, rebuilt, a scrub clean"

# 3b. C away for a commit (here, A alone): C MISSING in A's slots. Then
# both given, and nothing typed until the resilver is done: C, back at
# the mount, is rebuilt on an idle pool - no write commits its change.
printf 'written while C was away\n' > "$LOG.away"
"$TFSTOOL" --degraded put "pool:$A" away.txt "$LOG.away" > /dev/null 2>&1 || fail "tfstool could not write A alone"
"$TFSTOOL" --degraded pool status "pool:$A" > "$LOG.status" 2>&1
grep -aEq 'member [0-9a-f]{32} MISSING' "$LOG.status" || { cat "$LOG.status"; fail "C is not MISSING in A's slots"; }
L3B=$LOG.back
boot "$L3B" 200 "$READY see~~:resilver,done $(line 'pool status') $(line 'cat /mnt/pool/away.txt') $(line 'echo == end ==')" "$A" "$C"
has "$L3B" '^== end ==' "the steps did not all run"
has "$L3B" "\[mnt\] ready: pool $ID at /mnt/pool" "mnt did not mount the mirror with C back"
has "$L3B" '\[mnt\] pool pool: resilver started' "no resilver started on the idle pool"
has "$L3B" '\[mnt\] pool pool: resilver done: .*the members rebuilt are ONLINE' "C back was not rebuilt on the idle pool"
# (The pool program's status lines begin "pool ID:", mnt's "[mnt] ".)
text "$L3B" | sed -n '1,/resilver done/p' | grep -aEq "^pool $ID: generation|^written while" && fail "$L3B: a command ran before the resilver was done"
text "$L3B" | sed -n '/resilver done/,$p' | grep -aEq 'column 0 side [0-9]+: member [0-9a-f]{32} on disk\.2 ONLINE' || fail "$L3B: pool status after the rebuild did not show C (disk.2) ONLINE"
text "$L3B" | sed -n '/resilver done/,$p' | grep -aEq 'RESILVERING|MISSING' && fail "$L3B: a member still being rebuilt or missing after the rebuild"
has "$L3B" '^written while C was away' "the file written while C was away was not read"
"$TFSTOOL" fsck "$POOL" > "$LOG.fsck" 2>&1 || { cat "$LOG.fsck"; fail "tfstool fsck finds the mirror damaged after C's rebuild"; }
cp "$C" "$LOG.got" && [ "$("$TFSTOOL" --degraded get "pool:$LOG.got" away.txt)" = "written while C was away" ] || fail "C alone does not hold what was written while it was away"
rm -f "$LOG.got" "$LOG.away"
echo "pool: 3b. a member back at the mount rebuilt on an idle pool, ONLINE with nothing written"

# 4. A's copy of the payload rotted here: one block in 16 zeroed. Each
# found on A by its bytes (the volume stores the file as it is).
python3 -I -c '
import sys
image, payload, out = sys.argv[1], sys.argv[2], sys.argv[3]
data = open(payload, "rb").read()
disk = bytearray(open(image, "rb").read())
rotted = []
for k in range(0, len(data) // 4096, 16):
    chunk = data[k * 4096:(k + 1) * 4096]
    at = disk.find(chunk)
    if at < 0 or at % 4096:
        sys.exit("block %d of the payload not found on A" % k)
    disk[at:at + 4096] = bytes(4096)
    rotted.append("%d %d" % (k, at))
open(image, "r+b").write(disk)
open(out, "w").write("\n".join(rotted) + "\n")
' "$A" "$LOG.payload" "$LOG.rotted" || fail "the payload's blocks could not be rotted on A"
L4=$LOG.fourth
boot "$L4" 200 "$READY $(long 'cp /mnt/pool/payload.txt /mnt/pool/copy.txt') $(line 'pool status') \
$(line 'pool scrub') see~~:scrub,done $(line 'pool status') $(line 'echo == end ==')" "$A" "$C"
has "$L4" '^== end ==' "the steps did not all run"
hasnt "$L4" '^cp: ' "the copy failed"
has "$L4" "\[mnt\] pool pool: block [0-9]+ mended on member $A_ID from a good side, as it was read" "a rotted block read was not mended and said"
has "$L4" '\[mnt\] pool pool: scrub done: ' "the scrub did not end"
hasnt "$L4" '(mended|checksum), [1-9][0-9]* lost' "a block was lost"
python3 -I -c '
import sys
data = open(sys.argv[2], "rb").read()
disk = open(sys.argv[1], "rb").read()
for line in open(sys.argv[3]):
    k, at = map(int, line.split())
    if disk[at:at + 4096] != data[k * 4096:(k + 1) * 4096]:
        sys.exit("block %d of the payload still rotted on A" % k)
' "$A" "$LOG.payload" "$LOG.rotted" || fail "A was not mended"
"$TFSTOOL" get "$POOL" copy.txt > "$LOG.got" && cmp -s "$LOG.got" "$LOG.payload" || fail "the copy is not the file"
"$TFSTOOL" fsck "$POOL" > "$LOG.fsck" 2>&1 || { cat "$LOG.fsck"; fail "tfstool fsck finds the mended mirror damaged"; }
rm -f "$A" "$C" "$D" "$D.before" "$LOG.got"
echo "pool: 4. rotted blocks mended as they were read and by the scrub, said in the log; A whole again"

# 5. A stripe of two mirrors on four partitions: (P1:1, P2:1), (P1:2, P2:2).
truncate -s 16M "$LOG.m0.img" "$LOG.m1.img" "$LOG.m2.img" "$LOG.m3.img"
"$TFSTOOL" mkpool "$LOG.stripe" --mirror "$LOG.m0.img" "$LOG.m1.img" --mirror "$LOG.m2.img" "$LOG.m3.img" > "$LOG.mkpool" 2>&1 || { cat "$LOG.mkpool"; fail "tfstool could not make the stripe of mirrors"; }
"$TFSTOOL" put "$LOG.stripe" hello.txt "$LOG.hello" > /dev/null || fail "tfstool could not fill the stripe"
S_ID=$("$TFSTOOL" pool status "$LOG.stripe" 2>/dev/null | sed -n 's/^pool \([0-9a-f]\{32\}\):.*/\1/p' | head -1)
# Named in /etc/mnt/pools: tank (the mirror keeps its line).
printf '# fs-pool-1 test\n%s pool degraded\n%s tank\n' "$ID" "$S_ID" > "$LOG.pools"
"$TFSTOOL" put "$DISK" etc/mnt/pools "$LOG.pools" > /dev/null || fail "tfstool could not put /etc/mnt/pools again"
TYPE=63269D6B-DB35-4854-9CD8-787AF848B87B
for p in "$P1" "$P2"; do
    truncate -s 40M "$p"
    sgdisk -o -n 1:2048:+16M -t "1:$TYPE" -n 2:34816:+16M -t "2:$TYPE" "$p" > /dev/null 2>&1 || fail "sgdisk could not make $p's partitions"
done
dd if="$LOG.m0.img" of="$P1" bs=512 seek=2048 conv=notrunc,sparse status=none \
    && dd if="$LOG.m1.img" of="$P2" bs=512 seek=2048 conv=notrunc,sparse status=none \
    && dd if="$LOG.m2.img" of="$P1" bs=512 seek=34816 conv=notrunc,sparse status=none \
    && dd if="$LOG.m3.img" of="$P2" bs=512 seek=34816 conv=notrunc,sparse status=none || fail "the members could not be put in the partitions"
rm -f "$LOG".m?.img
# ann and bob: typed where nothing is shown.
ANN=sesame-ann-7
BOB=sesame-bob-4
pw() { echo "next~~:$1 $(keys "$2") ret"; }
L5=$LOG.fifth
boot "$L5" 200 "$READY $(line 'pool status /mnt/tank') $(line 'cat /mnt/tank/hello.txt') $(line 'write /mnt/tank/made.txt in the stripe') \
$(line 'pool scrub /mnt/tank') see~~:scrub,done \
$(keys 'useradd ann') ret $(pw [login],asking,for,a,new,password $ANN) $(pw [login],asking,for,it,again $ANN) ~~ \
$(keys 'useradd bob') ret $(pw [login],asking,for,a,new,password $BOB) $(pw [login],asking,for,it,again $BOB) ~~ \
$(line 'echo == end ==') $(keys 'poweroff') ret" "$P1" "$P2"
has "$L5" '^== end ==' "the steps did not all run"
has "$L5" "pool $S_ID \(tank\): members found on disk:1, disk:2, disk\.2:1, disk\.2:2" "mnt did not find the members on the partitions"
has "$L5" "\[mnt\] ready: pool $S_ID at /mnt/tank" "mnt did not mount the stripe of mirrors"
[ "$(text "$L5" | grep -aEc '^ +column [01] side [01]: member [0-9a-f]{32} on disk(\.2)?:[12] ONLINE')" -eq 4 ] || fail "$L5: pool status did not show four members ONLINE on the partitions"
has "$L5" '^hello from the host' "cat did not read the stripe's file"
has "$L5" '/mnt/tank/made\.txt: 14 bytes' "write did not write in the stripe"
has "$L5" '\[mnt\] pool tank: scrub done: [0-9]+ blocks read, 0 mended, 0 lost, 0 unknown, 0 not read' "the stripe's scrub did not end clean"
has "$L5" '^useradd: bob is user 1001' "bob was not made"
for n in 0 1 2 3; do
    case $n in 0) p=$P1 s=2048 ;; 1) p=$P2 s=2048 ;; 2) p=$P1 s=34816 ;; 3) p=$P2 s=34816 ;; esac
    dd if="$p" of="$LOG.m$n.img" bs=512 skip=$s count=32768 conv=sparse status=none || fail "partition $n not read back"
done
printf 'pool:%s,%s,%s,%s\n' "$(basename "$LOG.m0.img")" "$(basename "$LOG.m1.img")" "$(basename "$LOG.m2.img")" "$(basename "$LOG.m3.img")" > "$LOG.stripe"
[ "$("$TFSTOOL" get "$LOG.stripe" made.txt)" = "in the stripe" ] || fail "tfstool does not read what was written in the stripe"
"$TFSTOOL" fsck "$LOG.stripe" > "$LOG.fsck" 2>&1 || { cat "$LOG.fsck"; fail "tfstool fsck finds the stripe of mirrors damaged"; }
rm -f "$LOG".m?.img
echo "pool: 5. a stripe of two mirrors on four GPT partitions - assembled, read, written, a scrub clean"

# 6. Only an administrator asks.
ASK='next~~:[login],ready'
L6=$LOG.sixth
boot "$L6" 200 "$ASK $(keys 'bob') ret $(pw [login],asking,for,the,password $BOB) next~~:ready,in,another,terminal \
$(line 'pool status /mnt/tank') $(line 'pool scrub /mnt/tank') $(line 'cat /mnt/tank/made.txt') $(line 'echo == bob ==') $(keys 'exit') ret $ASK \
$(keys 'ann') ret $(pw [login],asking,for,the,password $ANN) next~~:ready,in,another,terminal \
$(line 'echo == ann ==') $(line 'pool status /mnt/tank') $(line 'echo == end ==') $(keys 'poweroff') ret" "$P1" "$P2"
has "$L6" '^== end ==' "the steps did not all run"
# A user's session gives pool no mnt channel that may change files (mnt.look
# is for reading programs): its requests reach no pool, and are refused.
[ "$(text "$L6" | grep -aEc '^pool: /mnt/tank: (the files are read-only here|not possible on this file system)')" -eq 2 ] || fail "$L6: bob's pool status and scrub were not both refused"
has "$L6" '^in the stripe' "bob could not read the pool's files"
text "$L6" | sed -n '/^== ann ==/,$p' | grep -aEq "^pool $S_ID: generation" || fail "$L6: ann's pool status was not shown"
text "$L6" | sed -n '1,/^== bob ==/p' | grep -aEq "^pool $S_ID: generation" && fail "$L6: bob was shown the pool's status"
hasnt "$L6" '\[mnt\] pool tank: scrub started' "bob's scrub was started"
echo "pool: 6. a user who is not an administrator refused, the pool's files his to read; an administrator answered"

for log in "$L1" "$L2" "$L3" "$L3B" "$L4" "$L5" "$L6"; do
    hasnt "$log" 'panicked|FAILED' "something failed"
done
clean
rm -f "$LOG.mkpool" "$LOG.status" "$LOG.fsck" "$LOG.rotted"
echo "pool-test: mirror and stripe of mirrors in the running system - assembled by labels, degraded only when asked, a member replaced and rebuilt, rot mended as read and by scrub, a disk holding something refused, only an administrator answered"
