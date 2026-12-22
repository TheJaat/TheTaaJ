#!/bin/sh
# diskbuild-plan.sh - the inputs of a test disk and the script that makes
# it from them, with tfstool and pkgtool only (selfbuild-5, J97/J25 step
# 5): what TheTaaJ runs to make the disk the host's `repro-disks` makes
# as test.disk, so that the two can be compared byte for byte.
#
#   usage: diskbuild-plan.sh DIR USER_BIN C_BIN SIGNING_KEY BLOCKS VERSION \
#              "DISK_PROGRAMS" "C_PROGRAMS" "ZONES"
#
# The Makefile's make-test-disk-from, step by step, with its host tools'
# work (head, seq, sed, tac, awk, sort, the tz database) done here, once:
# DIR gets the programs (user/, c/), their manifests, the signing key,
# the small files the recipe makes, the zone files and hosts - and
# make-disk.sh, every tfstool and pkgtool command of the recipe in its
# order, written out with its arguments (no loops, no substitutions: the
# least of TheTaaJ's sh). Run in DIR, it makes test.disk there:
#
#   cd DIR && TAAJ_REPRODUCIBLE=1 SOURCE_DATE_EPOCH=... sh make-disk.sh
#
# with TFSTOOL and PKGTOOL naming the tools (tfstool and pkgtool from
# the PATH if not). The disk's name must be test.disk: in the
# reproducible mode a new volume's id is made from its file's name.
#
# Commands that fail in the recipe fail here too and are not checked (an
# rm of what is not there yet, a mkdir of what is): tfstool opens the
# image for them, and whatever that writes is the recipe's. Each other
# command stops the script on failure, saying which. What the tools say
# goes to make-disk.log beside the disk, not to /dev/null: TheTaaJ's
# /dev is a service, and a redirection that cannot be opened would skip
# its command - the disk would quietly be another.
#
# The recipe and this script are two copies of one list: `make
# diskbuild-plan-test` runs this one on the host and compares its disk
# with repro-disks' test.disk, so the two cannot drift apart unseen.
set -eu
[ $# -eq 9 ] || { echo "usage: diskbuild-plan.sh DIR USER_BIN C_BIN SIGNING_KEY BLOCKS VERSION DISK_PROGRAMS C_PROGRAMS ZONES" >&2; exit 2; }
DIR=$1 USER_BIN=$2 C_BIN=$3 KEY=$4 BLOCKS=$5 VERSION=$6 DISK_PROGRAMS=$7 C_PROGRAMS=$8 ZONES=$9
ROOT=$(cd "$(dirname "$0")/.." && pwd)
ZONEINFO=${ZONEINFO_SOURCE:-/usr/share/zoneinfo}
export LC_ALL=C
fail() {
    echo "diskbuild-plan: $1" >&2
    exit 1
}
case $BLOCKS in '' | *[!0-9]*) fail "BLOCKS is not a number: $BLOCKS" ;; esac
for word in $DISK_PROGRAMS $C_PROGRAMS $ZONES; do
    # Every name goes into the script unquoted: nothing the shell would read.
    case $word in *[!A-Za-z0-9_./+-]*) fail "a name the script cannot hold: $word" ;; esac
done

rm -rf "$DIR"
mkdir -p "$DIR/user" "$DIR/c" "$DIR/manifests" "$DIR/zoneinfo"
for name in $DISK_PROGRAMS; do
    cp "$USER_BIN/$name" "$DIR/user/" || fail "no $USER_BIN/$name (make user64)"
done
for name in $C_PROGRAMS; do
    cp "$C_BIN/$name" "$DIR/c/" || fail "no $C_BIN/$name (make cprogs64)"
done
for name in $DISK_PROGRAMS $C_PROGRAMS; do
    [ ! -f "$ROOT/user/manifests/$name.manifest" ] || cp "$ROOT/user/manifests/$name.manifest" "$DIR/manifests/"
done
cp "$KEY.seed" "$DIR/signing.seed" && cp "$KEY.pub" "$DIR/signing.pub" || fail "no key $KEY.seed and .pub"
# make-test-disk-from's own files, made as it makes them.
printf 'Hello from the host\n' > "$DIR/welcome"
head -c 300 "$USER_BIN/primes" > "$DIR/broken"
seq 300 | sed 's/.*/line & of 300/' > "$DIR/long"
printf 'Read me, from the host\n' > "$DIR/readme"
cp "$ROOT/tools/hosts.default" "$DIR/hosts"

{
    echo "# make-disk.sh - written by tools/diskbuild-plan.sh: a test disk,"
    echo "# test.disk, as the Makefile's make-test-disk-from makes it."
    echo 'T=${TFSTOOL:-tfstool}'
    echo 'P=${PKGTOOL:-pkgtool}'
    echo 'D=test.disk'
    echo 'step() { echo "make-disk: $1 failed"; exit 1; }'
    echo 'rm -f $D make-disk.log'
    echo "\$T mkfs \$D $BLOCKS >> make-disk.log 2>&1 || step mkfs"
    echo '$T put $D welcome welcome >> make-disk.log 2>&1 || step welcome'
    # The packages: one call for the programs of each CPU's two kinds, as
    # the recipe's two, then installed in make's $(sort) order.
    echo "\$P programs \$D.packages --key signing.seed --version $VERSION --bin user --manifests manifests $(echo $DISK_PROGRAMS) || step programs"
    echo "\$P programs \$D.packages --key signing.seed --version $VERSION --bin c --manifests manifests $(echo $C_PROGRAMS) || step c-programs"
    packages=$(printf '%s\n' $DISK_PROGRAMS $C_PROGRAMS | sort -u | sed 's|^\(.*\)$|$D.packages/\1.pkg|' | tr '\n' ' ')
    echo "\$P install \$D --trust signing.pub ${packages% } >> make-disk.log 2>&1 || step install"
    # sign-run-disk.
    echo '$T mkdir $D packages >> make-disk.log 2>&1'
    echo '$T mkdir $D packages/trusted >> make-disk.log 2>&1'
    echo '$T rm $D packages/trusted/build.pub >> make-disk.log 2>&1'
    echo '$T put $D packages/trusted/build.pub signing.pub >> make-disk.log 2>&1 || step build.pub'
    # The recipe's DISK.tosign, then `tac | awk -F/ '!seen[$NF]++'`: each
    # name's last file, the list read from its end.
    signed=$({ for name in $DISK_PROGRAMS; do echo "user/$name"; done; for name in $C_PROGRAMS; do echo "c/$name"; done; } \
        | tac | awk -F/ '!seen[$NF]++' | tr '\n' ' ')
    echo "\$P sign-bin \$D.signed --key signing.seed ${signed% } >> make-disk.log 2>&1 || step sign-bin"
    echo '$T rm $D bin/signed >> make-disk.log 2>&1'
    echo '$T put $D bin/signed $D.signed >> make-disk.log 2>&1 || step bin/signed'
    echo '$T put $D broken broken >> make-disk.log 2>&1 || step broken'
    echo '$T put $D long long >> make-disk.log 2>&1 || step long'
    echo '$T mkdir $D docs >> make-disk.log 2>&1 || step docs'
    echo '$T put $D docs/readme readme >> make-disk.log 2>&1 || step docs/readme'
    echo '$T mkdir $D tools >> make-disk.log 2>&1 || step tools'
    echo '$T put $D tools/given user/given >> make-disk.log 2>&1 || step tools/given'
    # put-zoneinfo.sh with the test's zones: a zone that is not a TZif
    # file on the host is left out there, and so here.
    echo '$T mkdir $D share >> make-disk.log 2>&1'
    echo '$T mkdir $D share/zoneinfo >> make-disk.log 2>&1'
    for zone in $ZONES; do
        head -c 4 "$ZONEINFO/$zone" 2>/dev/null | grep -q TZif || continue
        mkdir -p "$DIR/zoneinfo/$(dirname "$zone")"
        cp "$ZONEINFO/$zone" "$DIR/zoneinfo/$zone"
        case $zone in */*) echo "\$T mkdir \$D share/zoneinfo/${zone%/*} >> make-disk.log 2>&1" ;; esac
        echo "\$T rm \$D share/zoneinfo/$zone >> make-disk.log 2>&1"
        echo "\$T put \$D share/zoneinfo/$zone zoneinfo/$zone >> make-disk.log 2>&1 || step zoneinfo/$zone"
    done
    # put-hosts.sh: its get first (a new disk has none).
    echo '$T get $D etc/hosts >> make-disk.log 2>&1 && step "etc/hosts already there:"'
    echo '$T mkdir $D etc >> make-disk.log 2>&1'
    echo '$T put $D etc/hosts hosts >> make-disk.log 2>&1 || step etc/hosts'
    echo 'echo "make-disk: test.disk made"'
} > "$DIR/make-disk.sh"
echo "diskbuild-plan: $DIR/make-disk.sh ($(wc -l < "$DIR/make-disk.sh") lines), $(du -sk "$DIR" | cut -f1) KiB of inputs"
