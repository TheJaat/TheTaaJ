#!/bin/sh
# put-samples.sh DISK DIR - the sample pictures, music and film
# (desktop-basics-1) on a TaajFS disk, in /Samples/{Pictures,Music,Videos}:
# DIR's, as tools/make-samples.py made them. A file already there is
# replaced; anything else the user put in /Samples stays.
set -u
export LC_ALL=C
DISK=$1
FROM=$2
TFSTOOL=${TFSTOOL:-tfstool}
"$TFSTOOL" mkdir "$DISK" Samples > /dev/null 2>&1
count=0
for part in Pictures Music Videos; do
    "$TFSTOOL" mkdir "$DISK" "Samples/$part" > /dev/null 2>&1
    for file in "$FROM/$part"/*; do
        [ -f "$file" ] || continue
        name=$(basename "$file")
        "$TFSTOOL" rm "$DISK" "Samples/$part/$name" > /dev/null 2>&1
        "$TFSTOOL" put "$DISK" "Samples/$part/$name" "$file" > /dev/null || { echo "put-samples: cannot put $part/$name on $DISK"; exit 1; }
        count=$((count + 1))
    done
done
echo "put-samples: $count samples in /Samples"
