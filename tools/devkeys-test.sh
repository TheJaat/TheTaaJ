#!/bin/sh
# devkeys-test.sh - programs a user builds (TheTaaJ K106's rest,
# k106-dev-1, docs/design/developer-programs.md): signed with a
# developer key in the user's own key ring, which an administrator
# trusts for that user alone.
#
#   usage: devkeys-test.sh ARCH IMAGE DISK LOG SCRIPTS TFSTOOL
#
# ARCH x86_64 or aarch64; IMAGE the ISO or the AArch64 kernel image; DISK
# a test disk (make-test-disk: its /bin signed with the tree's key);
# SCRIPTS kernel64/scripts (qemu-boot.sh, aarch64-boot.sh, key-names.py);
# TFSTOOL the host's tfstool.
#
#   first   ann (an administrator) and bob made; poweroff.
#   second  bob: a developer key made in his ring; a copy of cat put in
#           ~/bin with a manifest (files from files.look); devsign
#           --check says no key is trusted for him; devsign signs it;
#           a manifest asking mnt is refused and nothing written; his
#           public key exported, and refused where only an
#           administrator may write (/packages/developers). ann: trusts
#           it. bob: devsign --check says signed, with its names; the
#           program changed, not signed; signed again, signed. ann:
#           the trust taken away. bob: not signed. poweroff.
#   host    ~/bin/signed is bob's list, with the names, and its
#           signature block; the trust file is gone.

set -u
ARCH=$1
IMAGE=$2
DISK=$3
LOG=$4
HERE=$5
TFSTOOL=$6

fail() {
    echo "FAIL: $*" >&2
    exit 1
}
text() { tr -d '\r' < "$1"; }
has() { # has LOG PATTERN WHY
    text "$1" | grep -aEq -- "$2" || fail "$1: $3"
}
hasnt() { # hasnt LOG PATTERN WHY
    if text "$1" | grep -aEq -- "$2"; then fail "$1: $3"; fi
}
keys() { python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"; }
line() { echo "$(keys "$1") ret ~"; }

[ -f "$DISK" ] || fail "no test disk at $DISK"
# boot LOG SECONDS KEYS
boot() {
    if [ "$ARCH" = aarch64 ]; then
        KEYS="$3" QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0" \
            "$HERE/aarch64-boot.sh" "$IMAGE" "$1" "$2" > /dev/null 2> "$1.err"
    else
        DISK=$DISK KEYS="$3" SMP=2 "$HERE/qemu-boot.sh" "$IMAGE" "$1" "$2" > /dev/null 2> "$1.err"
    fi
}
ANN=sesame-ann-7
BOB=sesame-bob-4
pw() { echo "next~~:$1 $(keys "$2") ret"; }
ASK='next~~:[login],ready'
IN='next~~:ready,in,another,terminal'
login() { echo "$ASK $(keys "$1") ret $(pw [login],asking,for,the,password "$2") $IN"; }
BIN=/home/bob/bin

echo "Booting $ARCH twice for programs a user builds (logs: $LOG.first, $LOG.second)..."
boot "$LOG.first" 240 "see~~:ready,-,type,a,command \
$(keys 'useradd ann') ret $(pw [login],asking,for,a,new,password $ANN) $(pw [login],asking,for,it,again $ANN) ~~ \
$(keys 'useradd bob') ret $(pw [login],asking,for,a,new,password $BOB) $(pw [login],asking,for,it,again $BOB) ~~ \
$(keys 'poweroff') ret"
has "$LOG.first" '^useradd: ann is user 1000, an administrator, home /home/ann$' "ann was not made the first user"
has "$LOG.first" '^useradd: bob is user 1001, home /home/bob$' "bob was not made a user"

boot "$LOG.second" 900 "$(login bob $BOB) \
$(line 'keyring make sign-hybrid developer') $(line "mkdir $BIN") $(line "cp /bin/cat $BIN/mycat") \
$(line "echo uses files from files.look > $BIN/mycat.manifest") \
$(line 'echo mark untrusted') $(line 'devsign --check') $(line 'devsign') \
$(line "cp /bin/cat $BIN/bad") $(line "echo uses mnt > $BIN/bad.manifest") $(line 'echo mark asks-mnt') $(line 'devsign') \
$(line "rm $BIN/bad") $(line "rm $BIN/bad.manifest") \
$(line 'keyring public developer raw > /home/bob/developer.pub') \
$(line 'echo mark bob-trusts-himself') $(line 'mkdir /packages/developers') $(line 'cp /home/bob/developer.pub /packages/developers/bob.pub') \
$(line 'devsign --check') $(keys 'exit') ret \
$(login ann $ANN) $(line 'mkdir /packages/developers') $(line 'cp /home/bob/developer.pub /packages/developers/bob.pub') \
$(line 'ls /packages/developers') $(keys 'exit') ret \
$(login bob $BOB) $(line 'echo mark trusted') $(line 'devsign --check') \
$(line "echo changed >> $BIN/mycat") $(line 'echo mark changed') $(line 'devsign --check') \
$(line 'devsign') $(line 'echo mark signed-again') $(line 'devsign --check') $(keys 'exit') ret \
$(login ann $ANN) $(line 'rm /packages/developers/bob.pub') $(keys 'exit') ret \
$(login bob $BOB) $(line 'echo mark trust-taken-away') $(line 'devsign --check') $(keys 'exit') ret \
$(login ann $ANN) $(keys 'poweroff') ret"
L="$LOG.second"
hasnt "$L" 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "something failed"
has "$L" "^\[login\] user 1001's key ring (made|unlocked)$" "bob's key ring was not opened"
has "$L" '^keyring: made developer, a sign-hybrid key$' "bob's developer key was not made"
# Each step's lines, between its marker and the next marker.
step() { text "$L" | sed -n "/^mark $1\$/,/^mark /p"; }
step untrusted | grep -aq '^devsign: mycat: not signed (no developer key is trusted for bob)$' \
    || fail "$L: a program was not refused while no key was trusted for bob"
step untrusted | grep -aq '^devsign: /home/bob/bin/signed: 1 program(s) signed with developer$' \
    || fail "$L: devsign did not sign bob's program"
step asks-mnt | grep -aq '^devsign: bad.manifest asks for mnt: not a name a user.s program may have' \
    || fail "$L: a manifest asking mnt was not refused"
step asks-mnt | grep -aq 'program(s) signed' && fail "$L: devsign wrote a list with a program asking mnt"
step bob-trusts-himself | grep -aq '^cp: /packages/developers/bob.pub: the files are read-only here$' \
    || fail "$L: bob's copy into /packages/developers was not refused as read-only"
step bob-trusts-himself | grep -aq '^devsign: mycat: not signed (no developer key is trusted for bob)$' \
    || fail "$L: bob trusted his own key (/packages/developers written from a user's session)"
text "$L" | grep -aEq '^ *[0-9]+ +bob\.pub$' || fail "$L: ann's trust file was not listed"
step trusted | grep -aq '^devsign: mycat: signed - given files from files.look$' \
    || fail "$L: bob's program was not signed, with its names, once ann trusted his key"
step changed | grep -aq '^devsign: mycat: not signed (not the size the signed list says)$' \
    || fail "$L: a program changed after signing was still signed"
step signed-again | grep -aq '^devsign: mycat: signed - given files from files.look$' \
    || fail "$L: the changed program, signed again, was not signed"
step trust-taken-away | grep -aq '^devsign: mycat: not signed (no developer key is trusted for bob)$' \
    || fail "$L: bob's program was still signed after ann took the trust away"
hasnt "$L" 'sesame' "a password is in the log"

# On the host: bob's list as it is on the disk.
"$TFSTOOL" get "$DISK" home/bob/bin/signed > "$LOG.signed" 2> "$LOG.host" || fail "no /home/bob/bin/signed on the disk (log: $LOG.host)"
head -c 28 "$LOG.signed" | grep -aq '^TheTaaJ user programs 1 bob$' || fail "the list is not bob's ($LOG.signed)"
grep -aEq '^program mycat [0-9]+ [0-9a-f]{64} files=files\.look$' "$LOG.signed" || fail "the list does not name mycat with its names ($LOG.signed)"
grep -aq '^program bad ' "$LOG.signed" && fail "the list names the program that asked for mnt"
if "$TFSTOOL" get "$DISK" packages/developers/bob.pub > /dev/null 2>&1; then
    fail "the trust file is still on the disk after ann removed it"
fi
echo "devkeys: a user's program signed with their own ring's key once an administrator trusted it, with its names; refused untrusted, changed, asking mnt and after the trust was taken away; a user could not trust their own key"
