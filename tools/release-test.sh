#!/bin/sh
# release-test.sh - the release key (TheTaaJ K106's rest, pkg::release,
# docs/signatures.md's "The release key"): a disk made by a build given
# TAAJ_RELEASE_KEY and TAAJ_RELEASE_ROOT - every program signed by a
# release line's intermediate key, the disk trusting the root and the
# root's certificate for that key, never build.pub - and the same disk
# once the root has revoked the intermediate.
#
#   usage: release-test.sh ISO DISK LOG SCRIPTS TFSTOOL PKGTOOL KEYS
#
# ISO the PC's image; DISK a test disk made with the release key
# (make-test-disk, TAAJ_RELEASE_KEY=KEYS/line); SCRIPTS kernel64/scripts
# (qemu-boot.sh, key-names.py); TFSTOOL and PKGTOOL the host's; KEYS the
# directory of the keys made for this test alone (root, line), never a
# real release's.
#
#   host    the disk has packages/roots/release.pub (the root's), and
#           packages/trusted/release.cert (the certificate) and no
#           build.pub; its /bin/signed opens with the line's key; no
#           file on it holds a private key's bytes.
#   first   ls given its names (the shell's check through the
#           certificate): it lists /packages/trusted; no /bin program
#           is refused. poweroff.
#   host    packages/revoked put on: the root revokes the line's key.
#   second  the certificate is not taken (its key is revoked) and every
#           /bin program runs with no names - not "nothing to check".

set -u
IMAGE=$1
DISK=$2
LOG=$3
HERE=$4
TFSTOOL=$5
PKGTOOL=$6
KEYS=$7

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
boot() { DISK=$DISK KEYS="$3" SMP=2 "$HERE/qemu-boot.sh" "$IMAGE" "$1" "$2" > /dev/null 2> "$1.err"; }

# On the host: what trusts what.
"$TFSTOOL" get "$DISK" packages/roots/release.pub > "$LOG.root" 2> "$LOG.host" || fail "no packages/roots/release.pub on the disk ($LOG.host)"
cmp -s "$LOG.root" "$KEYS/root.pub" || fail "packages/roots/release.pub is not the root's public key"
"$TFSTOOL" get "$DISK" packages/trusted/release.cert > "$LOG.cert" 2>> "$LOG.host" || fail "no packages/trusted/release.cert on the disk"
cmp -s "$LOG.cert" "$KEYS/line.cert" || fail "packages/trusted/release.cert is not the line's certificate"
if "$TFSTOOL" get "$DISK" packages/trusted/build.pub > /dev/null 2>&1; then
    fail "a release disk trusts build.pub too"
fi
"$PKGTOOL" trusted --root "$LOG.root" --cert "$LOG.cert" --expect "$KEYS/line.pub" --policy hybrid > "$LOG.trusted" 2>&1 \
    || fail "the disk's root and certificate do not trust the line's key ($LOG.trusted)"
"$TFSTOOL" get "$DISK" bin/signed > "$LOG.signed" 2>> "$LOG.host" || fail "no /bin/signed on the disk"
head -c 19 "$LOG.signed" | grep -aq '^TheTaaJ programs 1$' || fail "/bin/signed is not a list of programs"
# Neither private key's bytes anywhere on the disk, nor in the logs:
# its 64 bytes as hex, and their first 16 bytes as they are.
for name in root line; do
    seed=$(od -An -tx1 -v "$KEYS/$name.seed" | tr -d ' \n')
    [ ${#seed} -eq 128 ] || fail "$name.seed is not a hybrid key's 64 bytes"
    if od -An -tx1 -v "$DISK" | tr -d ' \n' | grep -q "$(echo "$seed" | cut -c1-32)"; then
        fail "the disk holds $name's private key"
    fi
done

echo "Booting twice for the release key (logs: $LOG.first, $LOG.second)..."
boot "$LOG.first" 240 "see~~:ready,-,type,a,command \
$(line 'echo mark trusted') $(line 'ls /packages/trusted') $(line 'ls /packages/roots') $(line 'cat /welcome') \
$(keys 'poweroff') ret"
L="$LOG.first"
hasnt "$L" 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "something failed"
step() { text "$1" | sed -n "/^mark $2\$/,\$p"; }
step "$L" trusted | grep -aEq '^ *[0-9]+ +release\.cert$' || fail "$L: ls did not list /packages/trusted (not given its names)"
step "$L" trusted | grep -aEq '^ *[0-9]+ +release\.pub$' || fail "$L: ls did not list /packages/roots"
step "$L" trusted | grep -aq '^Hello from the host$' || fail "$L: cat did not read /welcome"
hasnt "$L" '^\[shell\] (ls|cat) is not signed' "a /bin program was refused on the release disk"
hasnt "$L" '^\[signed\] ' "a certificate was not taken"

# The root revokes the line's key.
"$PKGTOOL" revoke "$LOG.revoked" --key "$KEYS/root.seed" "$KEYS/line.pub" > /dev/null || fail "pkgtool revoke"
"$TFSTOOL" put "$DISK" packages/revoked "$LOG.revoked" > /dev/null || fail "could not put packages/revoked on the disk"
boot "$LOG.second" 240 "see~~:ready,-,type,a,command \
$(line 'echo mark revoked') $(line 'ls /packages/trusted') $(line 'cat /welcome') \
$(keys 'poweroff') ret"
L="$LOG.second"
hasnt "$L" 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "something failed"
has "$L" '^\[signed\] /packages/trusted/release\.cert not taken: its key is revoked$' "the revoked certificate was taken"
has "$L" '^\[shell\] ls is not signed \(no key is trusted: each certificate was refused or revoked\): started with no names' \
    "ls was given its names with the release key revoked"
has "$L" '^\[shell\] cat is not signed \(no key is trusted' "cat was given its names with the release key revoked"
step "$L" revoked | grep -aEq '^ *[0-9]+ +release\.cert$' && fail "$L: ls listed /packages/trusted with no names"
step "$L" revoked | grep -aq '^Hello from the host$' && fail "$L: cat read /welcome with no names"
for name in root line; do
    seed=$(od -An -tx1 -v "$KEYS/$name.seed" | tr -d ' \n' | cut -c1-32)
    for file in "$LOG.first" "$LOG.second" "$LOG.host" "$LOG.trusted"; do
        if grep -aq "$seed" "$file"; then fail "$file holds $name's private key"; fi
    done
done
echo "release: a disk signed by a release line's key, trusting the root and its certificate alone, gave its programs their names; with the key revoked by the root, none"
