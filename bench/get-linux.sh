#!/bin/sh
# get-linux.sh DIR - Alpine Linux's virt ISO for the benchmark (bench-1),
# downloaded once into DIR and checked against the SHA-256 pinned here
# (the one Alpine publishes beside it). 71 MB.
set -eu
DIR=${1:?usage: get-linux.sh DIR}
VERSION=3.25.1
ISO=alpine-virt-$VERSION-x86_64.iso
SHA256=898a1dbca84095f8d154feb34c190d2e7d0c158057bf4013b41b666212d57352
URL=https://dl-cdn.alpinelinux.org/alpine/v${VERSION%.*}/releases/x86_64
mkdir -p "$DIR"
if [ ! -f "$DIR/$ISO" ]; then
    rm -f "$DIR/$ISO.part"
    curl -fsSL --max-time 600 -o "$DIR/$ISO.part" "$URL/$ISO"
    # Checked before it takes the ISO's name: a bad download is never kept.
    echo "$SHA256  $DIR/$ISO.part" | sha256sum -c --quiet - || {
        rm -f "$DIR/$ISO.part"
        echo "get-linux: the download is not the ISO pinned here" >&2
        exit 1
    }
    mv "$DIR/$ISO.part" "$DIR/$ISO"
fi
echo "$SHA256  $DIR/$ISO" | sha256sum -c --quiet - || { echo "get-linux: $DIR/$ISO is not the ISO pinned here" >&2; exit 1; }
echo "$DIR/$ISO"
