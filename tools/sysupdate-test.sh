#!/bin/sh
# sysupdate-test.sh - system updates (J100's updater, pkg::system): the
# programs a release disk installs in /bin as packages (var/packages)
# replaced on TheTaaJ by `pkg system update`, checked against the
# release key alone, all of them or none, rolled back by hand and by
# pkgboot after a start that never came up, finished after a cut.
#
#   usage: sysupdate-test.sh ISO DISK LOG SCRIPTS TFSTOOL PKGTOOL KEYS [DEVDISK]
#
# ISO the PC's image; DISK a test disk made with the release key
# (make-test-disk, TAAJ_RELEASE_KEY=KEYS/line), DISK.tosign beside it
# (what its /bin/signed was made from); SCRIPTS kernel64/scripts;
# TFSTOOL and PKGTOOL the host's; KEYS this test's own keys: root,
# line (the release line the disk is signed by), line2 (certified by
# the root too, then revoked), dev (a development key the disk trusts
# directly, as packages/trusted/dev.pub). DEVDISK, if given, a test
# disk made without the release key (a development disk, as `make
# run64`'s): booted first (boot 0), `pkg system update` must say it
# needs a release-built disk and change nothing, `pkg system list`
# still answers.
#
# On the host: cat and ls 0.2.0 (the disk's own programs with bytes
# added: other files, the same programs) and the release's list naming
# them, all signed by line, in /repo1; 0.3.0 the same way in /repo3; a
# cat signed by dev (/repo-dev), one by line2 (/repo-revoked), an index
# signed by dev (/repo-devindex), and an index offering cat 0.1.5
# (/repo-old).
#
#   boot 1  the dev, revoked and dev-index updates refused, nothing
#           changed; pkg system update /repo1: cat and ls 0.2.0 run with
#           their names (cat reads /welcome), var/packages says 0.2.0
#   boot 2  pkgboot tries the update, and it comes up (after the grace);
#           pkg system rollback: 0.1.0 back, and runs with its names
#   boot 3  pkg system update /repo1 again
#   boot 4  cut off (QEMU quit) as soon as pkgboot tries it
#   boot 5  pkgboot undoes it by itself: 0.1.0; pkg system update /repo1,
#           pkg system confirm; /repo-old refused (older than 0.2.0)
#   boot 6  pkg system update /repo3, cut off as soon as it says the plan
#           is committed
#   boot 7  cat and ls 0.3.0 both (pkgboot finished it if it was cut
#           half way), tried; never a mix; pkg system confirm
#   boot 8  a cut half way made on the host (0.4.0's plan committed, two
#           of its six steps done, the third cut in its copy): pkgboot
#           finishes it - 0.4.0 runs with its names; pkg system rollback:
#           0.3.0 back
#   boot 9  (j100-updater-2) a program the release adds: /repo-addbad's
#           pkgcheck, which brings a file outside /bin, refused whole;
#           pkg system update /repo5 (0.5.0, whose list names pkgcheck,
#           not on the disk): pkgcheck added in the same plan, runs with
#           its names; pkg system rollback: pkgcheck gone, its record too
#   boot 10 pkg system update /repo5 again, pkg system confirm: the
#           snapshot taken before it deleted, pkgcheck stays
#
# A snapshot `sysupdate-SEQUENCE-SECONDS` is taken before each update:
# a rollback (by hand or by pkgboot) leaves it and says so, a confirm
# deletes it.
#
# Between the boots the host reads the disk: the programs' bytes, the
# records, what var/sysupdate holds.

set -u
IMAGE=$1
DISK=$2
LOG=$3
HERE=$4
TFSTOOL=$5
PKGTOOL=$6
KEYS=$7
DEVDISK=${8:-}
WORK=$LOG.work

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
long() { echo "$(keys "$1") ret ~~"; }
get() { "$TFSTOOL" get "$DISK" "$1" 2> /dev/null; }
same() { # same PATH FILE WHY
    get "$1" > "$WORK/got" || fail "no $1 on the disk ($3)"
    cmp -s "$WORK/got" "$2" || fail "$1 is not $3"
}
version_is() { # version_is NAME X.Y.Z
    get "var/packages/$1" | grep -aq "^version $2\$" || fail "var/packages/$1 does not say version $2"
}

[ -f "$DISK" ] || fail "no test disk at $DISK"
[ -f "$DISK.tosign" ] || fail "no $DISK.tosign: what the disk's /bin/signed was made from"
rm -rf "$WORK" && mkdir -p "$WORK" || fail "no $WORK"

# ---- on the host: the new versions, their lists, the repositories

for name in cat ls; do
    get "bin/$name" > "$WORK/$name.1" || fail "no bin/$name on the disk"
    version_is "$name" 0.1.0
done
get var/packages/system-list > /dev/null && fail "the disk has a system-list package already"
# The programs signed into the disk's list, each name's last (as
# sign-run-disk takes them).
tac "$DISK.tosign" | awk -F/ '!seen[$NF]++' > "$WORK/programs" || fail "cannot read $DISK.tosign"
# The directory the disk's own programs were built in (pkgcheck, which
# the disk has not, is there too).
BIN=$(dirname "$(grep -a '/cat$' "$WORK/programs" | head -n 1)")
[ -f "$BIN/pkgcheck" ] || fail "no pkgcheck in $BIN"
# version V: cat and ls with "TheTaaJ sysupdate V" added after their
# bytes - other files (other sizes and hashes), the same programs; and
# each ADDED program (one the disk has not) as it was built, named by
# V's list and a package of V's.
make_version() { # make_version V SEQUENCE [ADDED...]
    v=$1
    sequence=$2
    shift 2
    mkdir -p "$WORK/bin.$v" "$WORK/repo.$v" "$WORK/pkgs.$v" || fail "mkdir"
    for name in cat ls; do
        { cat "$WORK/$name.1"; printf '\nTheTaaJ sysupdate %s\n' "$v"; } > "$WORK/bin.$v/$name"
    done
    grep -avE '/(cat|ls)$' "$WORK/programs" > "$WORK/programs.$v"
    printf '%s\n' "$WORK/bin.$v/cat" "$WORK/bin.$v/ls" >> "$WORK/programs.$v"
    for name in "$@"; do
        cp "$BIN/$name" "$WORK/bin.$v/$name" || fail "no $BIN/$name"
        printf '%s\n' "$WORK/bin.$v/$name" >> "$WORK/programs.$v"
    done
    "$PKGTOOL" sign-bin "$WORK/signed.$v" --key "$KEYS/line.seed" $(cat "$WORK/programs.$v") > /dev/null || fail "sign-bin for $v"
    "$PKGTOOL" programs "$WORK/pkgs.$v" --key "$KEYS/line.seed" --version "$v" --bin "$WORK/bin.$v" --manifests user/manifests cat ls "$@" > /dev/null \
        || fail "pkgtool programs for $v"
    for name in cat ls "$@"; do mv "$WORK/pkgs.$v/$name.pkg" "$WORK/repo.$v/$name-$v.pkg"; done
    "$PKGTOOL" pack "$WORK/repo.$v/system-list-$v.pkg" --key "$KEYS/line.seed" --name system-list --version "$v" \
        --summary "the release's list of programs" --file "bin/signed=$WORK/signed.$v:644" > /dev/null || fail "pack system-list $v"
    "$PKGTOOL" repo "$WORK/repo.$v" --key "$KEYS/line.seed" --name system --sequence "$sequence" --trust "$KEYS/line.pub" > /dev/null \
        || fail "pkgtool repo for $v"
}
make_version 0.2.0 1
make_version 0.3.0 2
make_version 0.5.0 4 pkgcheck
# A pkgcheck (signed by the line, the 0.5.0 list naming it) that brings
# a file outside /bin too: a program added brings nothing else.
mkdir -p "$WORK/repo-addbad" || fail "mkdir"
printf 'not a program\n' > "$WORK/pkgcheck.conf"
"$PKGTOOL" pack "$WORK/repo-addbad/pkgcheck-0.5.0.pkg" --key "$KEYS/line.seed" --name pkgcheck --version 0.5.0 \
    --file "bin/pkgcheck=$WORK/bin.0.5.0/pkgcheck:755" --file "etc/pkgcheck.conf=$WORK/pkgcheck.conf:644" > /dev/null || fail "pack pkgcheck for repo-addbad"
cp "$WORK/repo.0.5.0/system-list-0.5.0.pkg" "$WORK/repo-addbad/" || fail "cp"
"$PKGTOOL" repo "$WORK/repo-addbad" --key "$KEYS/line.seed" --name addbad --sequence 1 --trust "$KEYS/line.pub" > /dev/null || fail "pkgtool repo for repo-addbad"
# One package and the line's list, in a repository of its own (NAME).
one_repo() { # one_repo DIR NAME PACKAGE-KEY INDEX-KEY CAT-VERSION
    mkdir -p "$WORK/$1" "$WORK/$1.bin" || fail "mkdir"
    { cat "$WORK/cat.1"; printf '\nTheTaaJ sysupdate %s\n' "$1"; } > "$WORK/$1.bin/cat"
    "$PKGTOOL" pack "$WORK/$1/cat-$5.pkg" --key "$KEYS/$3.seed" --name cat --version "$5" --file "bin/cat=$WORK/$1.bin/cat:755" > /dev/null \
        || fail "pack cat for $1"
    cp "$WORK/repo.0.3.0/system-list-0.3.0.pkg" "$WORK/$1/" || fail "cp"
    "$PKGTOOL" repo "$WORK/$1" --key "$KEYS/$4.seed" --name "$2" --sequence 1 --trust "$KEYS/line.pub" --trust "$KEYS/$3.pub" > /dev/null \
        || fail "pkgtool repo for $1"
}
one_repo repo-dev dev dev line 0.3.0
one_repo repo-revoked revoked line2 line 0.3.0
one_repo repo-devindex devindex line dev 0.3.0
one_repo repo-old old line line 0.1.5

# line2 is certified by the root - trusted, until the list revokes it.
"$PKGTOOL" trusted --root "$KEYS/root.pub" --cert "$KEYS/line2.cert" --expect "$KEYS/line2.pub" --policy hybrid > /dev/null \
    || fail "line2's certificate does not check"
"$PKGTOOL" revoke "$WORK/revoked" --key "$KEYS/root.seed" "$KEYS/line2.pub" > /dev/null || fail "pkgtool revoke"
"$PKGTOOL" trusted --root "$KEYS/root.pub" --cert "$KEYS/line2.cert" --revoked "$WORK/revoked" --expect "$KEYS/line2.pub" --policy hybrid > /dev/null 2>&1 \
    && fail "line2 is still trusted with the revoked list"
put() { "$TFSTOOL" put "$DISK" "$1" "$2" > /dev/null || fail "cannot put $1 on the disk"; }
put packages/trusted/line2.cert "$KEYS/line2.cert"
put packages/revoked "$WORK/revoked"
put packages/trusted/dev.pub "$KEYS/dev.pub"
for repo in repo.0.2.0=repo1 repo.0.3.0=repo3 repo.0.5.0=repo5 repo-addbad=repo-addbad repo-dev=repo-dev repo-revoked=repo-revoked repo-devindex=repo-devindex repo-old=repo-old; do
    from=${repo%%=*}
    to=${repo#*=}
    "$TFSTOOL" mkdir "$DISK" "$to" > /dev/null 2>&1
    for file in "$WORK/$from"/*; do put "$to/$(basename "$file")" "$file"; done
done

# ---- the boots

START="see~~:ready,-,type,a,command"
TRIED="see~~:system,update,is,being,tried"
boot() { # boot N KEYS [DISK]
    DISK=${3:-$DISK} KEYS="$2" SMP=2 "$HERE/qemu-boot.sh" "$IMAGE" "$LOG.$1" 300 > /dev/null 2> "$LOG.$1.err"
    hasnt "$LOG.$1" 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "boot $1 faulted"
    has "$LOG.$1" "^== $1 ==\$" "boot $1 did not finish"
}
# A boot cut off: QEMU quit from its monitor as soon as the log says
# WANT (update-test.sh's way).
cut_off() { # cut_off N KEYS WANT
    log=$LOG.$1
    rm -f "$log"
    DISK=$DISK KEYS="$2" SMP=2 "$HERE/qemu-boot.sh" "$IMAGE" "$log" 300 > /dev/null 2> "$log.err" &
    script=$!
    ticks=0
    until grep -aq "$3" "$log" 2> /dev/null || [ $ticks -ge 3000 ]; do
        sleep 0.1
        ticks=$((ticks + 1))
    done
    echo quit | nc -U -N "$log.monitor" > /dev/null 2>&1
    wait $script
    grep -aq "$3" "$log" || fail "boot $1 never said \"$3\" (log: $log)"
    hasnt "$log" 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "boot $1 faulted"
}
# What follows "mark NAME" in a log.
after() { text "$1" | sed -n "/^mark $2\$/,\$p"; }
size_of() { wc -c < "$1" | tr -d ' '; }
# `ls /bin` after mark NAME lists cat with FILE's size.
listed() { # listed LOG MARK NAME FILE
    after "$1" "$2" | grep -aEq "^ *$(size_of "$4") +$3\$" || fail "$1: ls /bin after \"mark $2\" did not list $3 at $(size_of "$4") bytes"
}
LOOK="$(line 'cat /welcome') $(line 'ls /bin') $(line 'cat /var/packages/cat')"

if [ -n "$DEVDISK" ]; then
    echo "Booting a development disk (log: $LOG.0)..."
    "$TFSTOOL" get "$DEVDISK" packages/trusted/build.pub > /dev/null 2>&1 || fail "$DEVDISK trusts no build.pub: not a development disk"
    "$TFSTOOL" ls "$DEVDISK" packages/trusted 2> /dev/null | grep -aq '\.cert$' && fail "$DEVDISK has a release certificate: not a development disk"
    "$TFSTOOL" get "$DEVDISK" bin/cat > "$WORK/dev.cat" 2> /dev/null || fail "no bin/cat on $DEVDISK"
    boot 0 "$START $(line 'pkg system list') $(long 'pkg system update /repo1') $(line 'echo mark dev') $(line 'cat /var/packages/cat') $(line 'echo == 0 ==') $(keys 'poweroff') ret" "$DEVDISK"
    L=$LOG.0
    has "$L" '^pkg: system updates need a release-built disk: this one trusts no release key \(no certificate in /packages/trusted - a development build, made without TAAJ_RELEASE_KEY and TAAJ_RELEASE_ROOT' "a development disk did not say a system update needs a release-built disk"
    has "$L" '^cat 0\.1\.0$' "pkg system list did not answer on a development disk"
    after "$L" dev | grep -aq '^version 0\.1\.0$' || fail "$L: var/packages/cat changed on a development disk"
    # Nothing before pkg was asked hit the release trust: only pkg asks it.
    text "$L" | sed -n '/pkg system list/q;p' | grep -aEi 'release key|release-built|\[signed\].*not taken' && fail "$L: something at the start asked for a release key"
    hasnt "$L" '^\[shell\] (cat|ls|pkg) is not signed' "a program of the development disk ran with no names"
    "$TFSTOOL" get "$DEVDISK" bin/cat 2> /dev/null | cmp -s - "$WORK/dev.cat" || fail "bin/cat changed on the development disk"
    "$TFSTOOL" get "$DEVDISK" var/sysupdate/plan > /dev/null 2>&1 && fail "a plan written on the development disk"
fi

echo "Booting ten times for system updates (logs: $LOG.1 ... $LOG.10)..."
boot 1 "$START $(line 'pkg system list') $(long 'pkg system update /repo-dev') $(long 'pkg system update /repo-revoked') \
$(long 'pkg system update /repo-devindex') $(line 'echo mark refused') $(line 'ls /bin') \
$(long 'pkg system update /repo1') $(line 'echo mark one') $LOOK $(line 'echo == 1 ==') $(keys 'poweroff') ret"
L=$LOG.1
has "$L" '^pkg: cat 0\.3\.0: signed by a key not trusted \(a system update takes the release key.s packages alone\)$' "a cat signed by the dev key was not refused as not the release key's"
[ "$(text "$L" | grep -ac '^pkg: cat 0\.3\.0: signed by a key not trusted')" -eq 2 ] || fail "$L: the dev and the revoked key's cats were not both refused"
has "$L" '^\[signed\] /packages/trusted/line2\.cert not taken: its key is revoked$' "line2's certificate was taken though revoked"
has "$L" '^pkg: /repo-devindex: the index: .*signed by a key not trusted.* \(a system update takes the release key.s alone\)$' "an index signed by the dev key was not refused"
listed "$L" refused cat "$WORK/cat.1"
has "$L" '^pkg: cat 0\.2\.0 fetched and checked: signed by the release key$' "cat 0.2.0 was not checked"
has "$L" '^pkg: system update committed: cat 0\.1\.0 -> 0\.2\.0, ls 0\.1\.0 -> 0\.2\.0, system-list 0\.2\.0$' "the update was not committed"
has "$L" '^pkg: system update in place: cat 0\.1\.0 -> 0\.2\.0, ls 0\.1\.0 -> 0\.2\.0, system-list 0\.2\.0$' "the update was not put in place"
after "$L" one | grep -aq '^Hello from the host$' || fail "$L: cat 0.2.0 did not read /welcome (no names?)"
after "$L" one | grep -aq '^version 0\.2\.0$' || fail "$L: var/packages/cat does not say 0.2.0"
listed "$L" one cat "$WORK/bin.0.2.0/cat"
listed "$L" one ls "$WORK/bin.0.2.0/ls"
hasnt "$L" '^\[shell\] (cat|ls|pkg) is not signed' "a program ran with no names"
same bin/cat "$WORK/bin.0.2.0/cat" "cat 0.2.0"
same bin/ls "$WORK/bin.0.2.0/ls" "ls 0.2.0"
same bin/signed "$WORK/signed.0.2.0" "the 0.2.0 list"
version_is cat 0.2.0
version_is system-list 0.2.0
get var/sysupdate/kept > /dev/null || fail "no var/sysupdate/kept after the update"
has "$L" '^pkg: the disk as it is now kept as snapshot sysupdate-1-[0-9]+ \(snap rollback' "no snapshot was taken before the update"
get var/sysupdate/snapshot | grep -aEq '^sysupdate-1-[0-9]+$' || fail "var/sysupdate/snapshot does not name the snapshot"

boot 2 "$START $TRIED see~~:system,update,came,up $(line 'pkg system rollback') $(line 'echo mark two') $LOOK $(line 'echo == 2 ==') $(keys 'poweroff') ret"
L=$LOG.2
has "$L" '\[pkgboot\] the system update is being tried \(cat 0\.1\.0 -> 0\.2\.0, ls 0\.1\.0 -> 0\.2\.0, system-list 0\.2\.0\)' "pkgboot did not try the update"
has "$L" '\[pkgboot\] the system update came up' "the update was not marked as come up"
has "$L" '^pkg: system update undone, the versions before back: cat 0\.1\.0 -> 0\.2\.0' "pkg system rollback did not undo it"
after "$L" two | grep -aq '^Hello from the host$' || fail "$L: cat 0.1.0 did not read /welcome after the rollback"
after "$L" two | grep -aq '^version 0\.1\.0$' || fail "$L: var/packages/cat does not say 0.1.0 after the rollback"
listed "$L" two cat "$WORK/cat.1"
hasnt "$L" '^\[shell\] (cat|ls|pkg) is not signed' "a program ran with no names after the rollback"
same bin/cat "$WORK/cat.1" "cat 0.1.0 after the rollback"
same bin/ls "$WORK/ls.1" "ls 0.1.0 after the rollback"
get var/packages/system-list > /dev/null && fail "var/packages/system-list left after the rollback"
get var/sysupdate/kept > /dev/null && fail "var/sysupdate/kept left after the rollback"
has "$L" '^pkg: the disk from before the update is still kept as snapshot sysupdate-1-[0-9]+: snap delete' "pkg system rollback did not say the snapshot is kept"
get var/sysupdate/snapshot > /dev/null && fail "var/sysupdate/snapshot left after the rollback"

boot 3 "$START $(long 'pkg system update /repo1') $(line 'echo == 3 ==') $(keys 'poweroff') ret"
has "$LOG.3" '^pkg: system update in place: cat 0\.1\.0 -> 0\.2\.0' "the second update was not put in place"
same bin/cat "$WORK/bin.0.2.0/cat" "cat 0.2.0 after the second update"

cut_off 4 "$START $TRIED" "system update is being tried"
hasnt "$LOG.4" 'system update came up' "boot 4 was marked as come up before it was cut off"

boot 5 "$START $(line 'echo mark five') $LOOK $(long 'pkg system update /repo1') $(line 'pkg system confirm') \
$(long 'pkg system update /repo-old') $(line 'pkg system list') $(line 'echo == 5 ==') $(keys 'poweroff') ret"
L=$LOG.5
has "$L" '\[pkgboot\] the start before tried the system update and never came up \(or its rollback was cut off\): the versions before are back \(cat 0\.1\.0 -> 0\.2\.0' "pkgboot did not undo the update that never came up"
after "$L" five | grep -aq '^version 0\.1\.0$' || fail "$L: var/packages/cat does not say 0.1.0 after pkgboot's rollback"
has "$L" '\[pkgboot\] the disk from before the system update is still kept as snapshot sysupdate-1-[0-9]+: snap delete' "pkgboot did not say the snapshot is kept"
has "$L" '^pkg: snapshot sysupdate-1-[0-9]+ deleted$' "pkg system confirm did not delete the snapshot"
listed "$L" five cat "$WORK/cat.1"
has "$L" '^pkg: system update confirmed \(cat 0\.1\.0 -> 0\.2\.0' "pkg system confirm"
has "$L" "^pkg: old's index offers cat 0\.1\.5, older than 0\.2\.0 installed: an update never goes back" "an older cat was not refused"
same bin/cat "$WORK/bin.0.2.0/cat" "cat 0.2.0 after the confirm"
get var/sysupdate/kept > /dev/null && fail "var/sysupdate/kept left after the confirm"
"$TFSTOOL" ls "$DISK" var/sysupdate/previous 2> /dev/null | grep -aq '^ *0 files,' || fail "var/sysupdate/previous not emptied by the confirm"

cut_off 6 "$START $(keys 'pkg system update /repo3') ret see~~:system,update,committed" "system update committed"
boot 7 "$START $(line 'echo mark seven') $LOOK $(line 'cat /var/packages/ls') $(line 'pkg system confirm') $(line 'echo == 7 ==') $(keys 'poweroff') ret"
L=$LOG.7
if text "$LOG.6" | grep -aq '^pkg: system update in place: cat 0\.2\.0 -> 0\.3\.0'; then
    echo "  (boot 6: the update was in place before the cut)"
else
    has "$L" '\[pkgboot\] a system update cut off was finished: cat 0\.2\.0 -> 0\.3\.0, ls 0\.2\.0 -> 0\.3\.0, system-list 0\.2\.0 -> 0\.3\.0$' "the update cut off was neither in place nor finished by pkgboot"
    echo "  (boot 6: cut half way; pkgboot finished it at boot 7)"
fi
has "$L" '\[pkgboot\] the system update is being tried \(cat 0\.2\.0 -> 0\.3\.0' "the update cut off is not tried"
after "$L" seven | grep -aq '^Hello from the host$' || fail "$L: cat 0.3.0 did not read /welcome"
[ "$(after "$L" seven | grep -ac '^version 0\.3\.0$')" -eq 2 ] || fail "$L: var/packages/cat and ls do not both say 0.3.0"
listed "$L" seven cat "$WORK/bin.0.3.0/cat"
listed "$L" seven ls "$WORK/bin.0.3.0/ls"
hasnt "$L" '^\[shell\] (cat|ls|pkg) is not signed' "a program ran with no names after the cut"
same bin/cat "$WORK/bin.0.3.0/cat" "cat 0.3.0 after the cut"
same bin/ls "$WORK/bin.0.3.0/ls" "ls 0.3.0 after the cut"
same bin/signed "$WORK/signed.0.3.0" "the 0.3.0 list after the cut"
version_is ls 0.3.0
get var/sysupdate/kept > /dev/null && fail "var/sysupdate/kept left after boot 7's confirm"

# ---- a cut half way, made on the host: 0.4.0's plan committed and two
# of its six steps done, the third's copy cut off - what a power cut
# leaves on the disk, at a step chosen (a cut from QEMU's monitor lands
# where it lands). The records are pkgtool install's, the same bytes
# pkg writes (a host test holds the two together).
make_version 0.4.0 3
mkdir -p "$WORK/img" || fail "mkdir"
"$TFSTOOL" mkfs "$WORK/img/x" 2048 > /dev/null || fail "mkfs"
"$PKGTOOL" install "$WORK/img/x" --trust "$KEYS/line.pub" "$WORK/repo.0.4.0"/*.pkg > /dev/null || fail "install 0.4.0 in a scratch image"
for name in cat ls system-list; do
    "$TFSTOOL" get "$WORK/img/x" "var/packages/$name" > "$WORK/record.$name" 2> /dev/null || fail "no record of $name 0.4.0"
done
printf '%s\n' "TheTaaJ system update 1" "package cat 0.3.0 0.4.0" "package ls 0.3.0 0.4.0" "package system-list 0.3.0 0.4.0" \
    "replace bin/cat" "replace var/packages/cat" "replace bin/ls" "replace var/packages/ls" "replace bin/signed" "replace var/packages/system-list" > "$WORK/plan"
get bin/cat > "$WORK/old.0" && get var/packages/cat > "$WORK/old.1" && get bin/ls > "$WORK/old.2" || fail "the 0.3.0 files"
head -c 1000 "$WORK/old.2" > "$WORK/old.2.part"
# Steps 0 and 1 done: the old copies kept, the new ones in place.
put var/sysupdate/previous/0 "$WORK/old.0"
put var/sysupdate/previous/1 "$WORK/old.1"
put bin/cat "$WORK/bin.0.4.0/cat"
put var/packages/cat "$WORK/record.cat"
# Step 2 cut in its copy; steps 2 to 5 written, not yet in place.
put var/sysupdate/previous/2.part "$WORK/old.2.part"
put var/sysupdate/new/2 "$WORK/bin.0.4.0/ls"
put var/sysupdate/new/3 "$WORK/record.ls"
put var/sysupdate/new/4 "$WORK/signed.0.4.0"
put var/sysupdate/new/5 "$WORK/record.system-list"
put var/sysupdate/plan "$WORK/plan"
boot 8 "$START $(line 'echo mark eight') $LOOK $(line 'cat /var/packages/ls') $(line 'pkg system rollback') $(line 'echo mark back') $LOOK $(line 'echo == 8 ==') $(keys 'poweroff') ret"
L=$LOG.8
has "$L" '\[pkgboot\] a system update cut off was finished: cat 0\.3\.0 -> 0\.4\.0, ls 0\.3\.0 -> 0\.4\.0, system-list 0\.3\.0 -> 0\.4\.0$' "pkgboot did not finish the update cut half way"
after "$L" eight | grep -aq '^Hello from the host$' || fail "$L: cat 0.4.0 did not read /welcome"
[ "$(text "$L" | sed -n '/^mark eight$/,/^mark back$/p' | grep -ac '^version 0\.4\.0$')" -eq 2 ] || fail "$L: var/packages/cat and ls do not both say 0.4.0"
listed "$L" eight ls "$WORK/bin.0.4.0/ls"
has "$L" '^pkg: system update undone, the versions before back: cat 0\.3\.0 -> 0\.4\.0' "the finished update was not rolled back"
after "$L" back | grep -aq '^Hello from the host$' || fail "$L: cat 0.3.0 did not read /welcome after the rollback"
after "$L" back | grep -aq '^version 0\.3\.0$' || fail "$L: var/packages/cat does not say 0.3.0 after the rollback"
listed "$L" back cat "$WORK/bin.0.3.0/cat"
hasnt "$L" '^\[shell\] (cat|ls|pkg) is not signed' "a program ran with no names"
same bin/cat "$WORK/bin.0.3.0/cat" "cat 0.3.0 after the rollback of the finished update"
same bin/ls "$WORK/bin.0.3.0/ls" "ls 0.3.0 after the rollback of the finished update"
same bin/signed "$WORK/signed.0.3.0" "the 0.3.0 list after the rollback"
version_is ls 0.3.0
get var/sysupdate/kept > /dev/null && fail "var/sysupdate/kept left after the rollback at boot 8"
# ---- a program the release adds (j100-updater-2): pkgcheck, which the
# disk has not, named by 0.5.0's list. Run with no words it says its
# usage - "FAILED: usage" - if it has its names (the file service), and
# "started without the file service" if it has none.
get bin/pkgcheck > /dev/null && fail "the disk has a pkgcheck before boot 9"
ADDED="$(line 'pkgcheck') $(line 'cat /var/packages/pkgcheck')"
boot 9 "$START $(long 'pkg system update /repo-addbad') $(line 'echo mark addbad') $(line 'ls /bin') \
$(long 'pkg system update /repo5') $(line 'echo mark added') $LOOK $ADDED $(line 'pkg system list') \
$(line 'pkg system rollback') $(line 'echo mark gone') $ADDED $(line 'echo == 9 ==') $(keys 'poweroff') ret"
L=$LOG.9
has "$L" '^pkg: pkgcheck 0\.5\.0 is new: the release.s list names it$' "pkgcheck was not taken as new"
has "$L" '^pkg: pkgcheck is new to the disk and has etc/pkgcheck\.conf: a package a system update adds brings programs into /bin alone$' "a pkgcheck bringing a file outside /bin was not refused"
after "$L" addbad | sed -n '/^mark added$/q;p' | grep -aEq '^ *[0-9]+ +pkgcheck$' && fail "$L: pkgcheck put by the refused update"
has "$L" '^pkg: system update committed: cat 0\.3\.0 -> 0\.5\.0, ls 0\.3\.0 -> 0\.5\.0, pkgcheck 0\.5\.0, system-list 0\.3\.0 -> 0\.5\.0$' "the update adding pkgcheck was not committed"
has "$L" '^pkg: system update in place: cat 0\.3\.0 -> 0\.5\.0, ls 0\.3\.0 -> 0\.5\.0, pkgcheck 0\.5\.0, system-list 0\.3\.0 -> 0\.5\.0$' "the update adding pkgcheck was not put in place"
text "$L" | sed -n '/^mark added$/,/^mark gone$/p' > "$WORK/added"
grep -aq '^pkgcheck: FAILED: usage: pkgcheck base' "$WORK/added" || fail "$L: pkgcheck did not run with its names after it was added"
grep -aq '^version 0\.5\.0$' "$WORK/added" || fail "$L: no var/packages/pkgcheck 0.5.0"
grep -aq 'started without the file service' "$WORK/added" && fail "$L: pkgcheck ran with no names"
hasnt "$L" '^\[shell\] (cat|ls|pkg|pkgcheck) is not signed' "a program ran with no names"
has "$L" '^pkg: the disk from before the last system update is kept as snapshot sysupdate-4-[0-9]+' "pkg system list did not show the snapshot"
has "$L" '^pkg: system update undone, the versions before back: cat 0\.3\.0 -> 0\.5\.0, ls 0\.3\.0 -> 0\.5\.0, pkgcheck 0\.5\.0' "the update adding pkgcheck was not rolled back"
after "$L" gone | grep -aq 'unknown command: pkgcheck' || fail "$L: pkgcheck still ran after the rollback"
get bin/pkgcheck > /dev/null && fail "bin/pkgcheck left after the rollback"
get var/packages/pkgcheck > /dev/null && fail "var/packages/pkgcheck left after the rollback"
same bin/cat "$WORK/bin.0.3.0/cat" "cat 0.3.0 after the rollback of the add"
same bin/signed "$WORK/signed.0.3.0" "the 0.3.0 list after the rollback of the add"
get etc/pkgcheck.conf > /dev/null && fail "etc/pkgcheck.conf put by the refused update"

boot 10 "$START $(long 'pkg system update /repo5') $(line 'pkg system confirm') $(line 'echo mark kept') $ADDED $(line 'snap list') $(line 'echo == 10 ==') $(keys 'poweroff') ret"
L=$LOG.10
has "$L" '^pkg: system update in place: cat 0\.3\.0 -> 0\.5\.0, ls 0\.3\.0 -> 0\.5\.0, pkgcheck 0\.5\.0' "the update adding pkgcheck was not put in place again"
has "$L" '^pkg: snapshot sysupdate-4-[0-9]+ deleted$' "pkg system confirm did not delete the snapshot"
after "$L" kept | grep -aq '^pkgcheck: FAILED: usage: pkgcheck base' || fail "$L: pkgcheck did not run with its names after the confirm"
same bin/pkgcheck "$WORK/bin.0.5.0/pkgcheck" "pkgcheck 0.5.0"
same bin/signed "$WORK/signed.0.5.0" "the 0.5.0 list"
version_is pkgcheck 0.5.0
get var/sysupdate/snapshot > /dev/null && fail "var/sysupdate/snapshot left after the confirm"
SNAPS=$(after "$L" kept | grep -aE '^  sysupdate-4-[0-9]+  ' | wc -l)
[ "$SNAPS" -eq 1 ] || fail "$L: snap list shows $SNAPS sysupdate-4 snapshots, not one (boot 9's, left by its rollback)"

for name in root line line2 dev; do
    seed=$(od -An -tx1 -v "$KEYS/$name.seed" | tr -d ' \n' | cut -c1-32)
    for n in 1 2 3 4 5 6 7 8 9 10; do
        if grep -aq "$seed" "$LOG.$n"; then fail "$LOG.$n holds $name's private key"; fi
    done
done
rm -rf "$WORK"
echo "sysupdate: /bin's programs updated by pkg system update with the release key's packages alone (a dev key's, a revoked key's, a dev-signed index and an older version refused), rolled back by hand and by pkgboot after a start that never came up, whole after a cut, and a program the release's list adds put in place with the rest and removed by a rollback"
