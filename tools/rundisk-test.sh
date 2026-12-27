#!/bin/sh
# rundisk-test.sh - the run disk made of packages (TheTaaJ J100): a disk
# kept from run to run, as `make run64` attaches, filled by run-disk
# with every program a package of its own, installed and recorded in
# var/packages, as the test disks are since crypto-1.
#
#   usage: rundisk-test.sh ISO DISK DIR SCRIPTS TFSTOOL PKGTOOL USER_BIN
#
# DISK the test's run disk, made by rundisk64-test as one kept from
# before J100 (bin/ls put by make - cat's bytes, no package's - and
# bin/mine, the user's own), then filled by run-disk twice: DIR/first.make
# and DIR/second.make are what make said. SCRIPTS kernel64/scripts
# (qemu-boot.sh, key-names.py); TFSTOOL, PKGTOOL the host's; USER_BIN
# the programs just built.
#
#   host    the first run took bin/ls over (pkgtool install --adopt),
#           the second replaced its own packages and took nothing over;
#           every program of DISK_PROGRAMS is a package (pkgtool
#           installed), bin/ls is ls's bytes now, var/packages/ls its
#           record; bin/mine is as the user left it; /bin/signed signs
#           the packages' programs.
#           packages/active has libc, libc-dev, libunwind and libc++ in
#           use, each package's file there (small-tools-1).
#   boot    cat reads var/packages/ls and ls lists /bin - each given its
#           names (signed); no /bin program refused; /system/lib has
#           libc.so, libunwind.so and libc++.so.

set -u
IMAGE=$1
DISK=$2
DIR=$3
HERE=$4
TFSTOOL=$5
PKGTOOL=$6
USER_BIN=$7

fail() {
    echo "FAIL: $*" >&2
    exit 1
}
text() { tr -d '\r' < "$1"; }
has() { # has FILE PATTERN WHY
    text "$1" | grep -aEq -- "$2" || fail "$1: $3"
}
hasnt() { # hasnt FILE PATTERN WHY
    if text "$1" | grep -aEq -- "$2"; then fail "$1: $3"; fi
}
keys() { python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"; }
line() { echo "$(keys "$1") ret ~"; }

[ -f "$DISK" ] || fail "no run disk at $DISK"

# What make said.
has "$DIR/first.make" "^pkgtool: [0-9]+ packages installed in $DISK\$" "the first run installed no packages"
has "$DIR/first.make" "^pkgtool: 1 file of no package's taken over: bin/ls\$" "the first run did not take over the ls make had put (and only it)"
has "$DIR/second.make" "^pkgtool: [0-9]+ packages installed in $DISK\$" "the second run installed no packages"
hasnt "$DIR/second.make" "taken over" "the second run took a file over: its own packages' files are no longer no package's"
hasnt "$DIR/first.make" "is there already, and is no package's" "a file was refused"

# The disk.
"$PKGTOOL" installed "$DISK" > "$DIR/installed" 2>&1 || fail "pkgtool installed: $(cat "$DIR/installed")"
for program in ls cat devsign edit; do
    [ -f "$USER_BIN/$program" ] || continue
    grep -q "^$program 0\.1\.0\$" "$DIR/installed" || fail "$program is not a package on the run disk ($DIR/installed)"
done
count=$(wc -l < "$DIR/installed")
[ "$count" -ge 100 ] || fail "only $count packages on the run disk ($DIR/installed)"
"$TFSTOOL" get "$DISK" bin/ls > "$DIR/ls" 2> "$DIR/host" || fail "no bin/ls"
cmp -s "$DIR/ls" "$USER_BIN/ls" || fail "bin/ls is not the ls just built (the old one, cat's bytes, was not replaced)"
"$TFSTOOL" get "$DISK" var/packages/ls > "$DIR/ls.record" 2>> "$DIR/host" || fail "no var/packages/ls"
head -1 "$DIR/ls.record" | grep -q '^package ls$' || fail "var/packages/ls is not ls's record"
grep -q '^file bin/ls$' "$DIR/ls.record" || fail "ls's record does not own bin/ls"
"$TFSTOOL" get "$DISK" bin/mine > "$DIR/mine.after" 2>> "$DIR/host" || fail "bin/mine, the user's own, is gone"
cmp -s "$DIR/mine.after" "$DIR/mine" || fail "bin/mine, the user's own, was changed"
grep -q '^mine ' "$DIR/installed" && fail "the user's own program became a package"
"$TFSTOOL" get "$DISK" bin/signed > "$DIR/signed" 2>> "$DIR/host" || fail "no /bin/signed"
grep -aEq "^program ls $(wc -c < "$USER_BIN/ls") [0-9a-f]{64}\$" "$DIR/signed" || fail "/bin/signed does not sign the packaged ls"
grep -aq '^program mine ' "$DIR/signed" && fail "/bin/signed signs the user's own program"
# The shared libraries' packages in use (RUN_LIBC_PACKAGE, the default):
# libc and libc-dev (shlib-12, libc-dev-1), and the C++ runtime's,
# libunwind and libc++ (k216-shared-7; small-tools-1).
"$TFSTOOL" get "$DISK" packages/active > "$DIR/active" 2>> "$DIR/host" || fail "no packages/active on the run disk"
for package in libc libc-dev libunwind libc++; do
    grep -q "^$package 0\.1\.0\$" "$DIR/active" || fail "the $package package is not in use on the run disk ($DIR/active)"
    "$TFSTOOL" get "$DISK" "packages/$package-0.1.0.pkg" > /dev/null 2>> "$DIR/host" || fail "no packages/$package-0.1.0.pkg on the run disk"
done

echo "Booting the run disk (log: $DIR/boot.log)..."
DISK=$DISK KEYS="see~~:ready,-,type,a,command $(line 'echo mark packaged') $(line 'cat /var/packages/ls') $(line 'ls /bin') $(line 'echo mark lib') $(line 'ls /system/lib') $(keys 'poweroff') ret" \
    SMP=2 "$HERE/qemu-boot.sh" "$IMAGE" "$DIR/boot.log" 300 > /dev/null 2> "$DIR/boot.err"
L="$DIR/boot.log"
hasnt "$L" 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "something failed"
step() { text "$L" | sed -n '/^mark packaged$/,$p'; }
step | grep -aq '^package ls$' || fail "$L: cat did not read var/packages/ls (not given its names?)"
step | grep -aEq '^ *[0-9]+ +mine$' || fail "$L: ls did not list /bin"
lib() { text "$L" | sed -n '/^mark lib$/,$p'; }
for so in libc.so libunwind.so 'libc\+\+\.so'; do
    lib | grep -aEq " $so\$" || fail "$L: /system/lib has no $so (the packages not in use?)"
done
hasnt "$L" '^\[shell\] (cat|ls) is not signed' "a packaged program was refused"
echo "rundisk: the run disk's programs packages - the kept disk's put ls taken over, the user's own left - signed, and run with their names; libc, libunwind and libc++ shared at /system/lib"
