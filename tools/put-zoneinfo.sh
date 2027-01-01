#!/bin/sh
# put-zoneinfo.sh DISK [ZONE...] - the tz database's zone files (TZif) on
# a TaajFS disk, in /share/zoneinfo, where libc looks for TZ=Asia/Kolkata
# (libc/c/time.c, J103). From the host's /usr/share/zoneinfo (Debian and
# Ubuntu: the tzdata package; the database is in the public domain).
#
# With ZONEs, those only (a test disk: a few); without, every zone - not
# the tables (zone.tab, tzdata.zi, ...), not posix/ and right/ (the same
# zones again, and with leap seconds). A file already there is replaced.
set -u
# Byte order for every sort and glob below (repro-2): the order files go
# on the disk is where each lands, and a locale's collation (en_US sorts
# Etc/GMT+1 and Etc/GMT-1, or a-b and a_b, its own way) would make two
# hosts' disks differ.
export LC_ALL=C
DISK=$1
shift
SOURCE=${ZONEINFO_SOURCE:-/usr/share/zoneinfo}
TFSTOOL=${TFSTOOL:-tools/tfstool-rs/target/release/tfstool}
# No database on the host: a warning, and the disk without zone files - a
# TZ naming one is then UTC there, and clib says it could not check.
[ -d "$SOURCE" ] || { echo "put-zoneinfo: no $SOURCE (the tzdata package): no zone files on $DISK"; exit 0; }
if [ $# -eq 0 ]; then
    set -- $(cd "$SOURCE" && find . -type f ! -path './posix/*' ! -path './right/*' ! -name '*.tab' ! -name '*.zi' \
        ! -name '*.list' ! -name 'leapseconds' ! -name 'localtime' ! -name 'posixrules' ! -name 'Factory' | sed 's|^\./||' | sort)
fi
"$TFSTOOL" mkdir "$DISK" share > /dev/null 2>&1
"$TFSTOOL" mkdir "$DISK" share/zoneinfo > /dev/null 2>&1
count=0
for zone in "$@"; do
    head -c 4 "$SOURCE/$zone" 2>/dev/null | grep -q TZif || continue
    case $zone in */*) "$TFSTOOL" mkdir "$DISK" "share/zoneinfo/${zone%/*}" > /dev/null 2>&1 ;; esac
    "$TFSTOOL" rm "$DISK" "share/zoneinfo/$zone" > /dev/null 2>&1
    "$TFSTOOL" put "$DISK" "share/zoneinfo/$zone" "$SOURCE/$zone" > /dev/null || { echo "put-zoneinfo: cannot put $zone"; exit 1; }
    count=$((count + 1))
done
echo "put-zoneinfo: $count zones in /share/zoneinfo"
