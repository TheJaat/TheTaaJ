#!/bin/sh
# opus-vectors.sh - the official Opus test vectors (RFC 6716 as RFC 8251
# updated them) for the opus/ crate's tests (K238).
#
#   usage: tools/opus-vectors.sh [test]
#
# The vectors are 72 MB packed and 121 MB unpacked, so they are not in
# this repository: they are downloaded once into host-tools/opus-vectors
# (git ignores host-tools), checked against the SHA-256 recorded here
# (opus-codec.org publishes none; this is the archive's as downloaded on
# 2026-12-15) and unpacked beside it. The script then prints the
# directory to give the tests as OPUS_VECTORS; with "test" it also runs
# the opus crate's tests with it, two build jobs at low priority.
#
# Each vector is testvectorNN.bit (packets: a 4-byte big-endian length,
# the encoder's 4-byte big-endian final range, the packet) with
# testvectorNN.dec and testvectorNNm.dec, the two reference outputs
# (16-bit stereo, 48 kHz) a decoder must match by opus_compare's measure.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
NAME=opus_testvectors-rfc8251.tar.gz
URL=https://opus-codec.org/static/testvectors/$NAME
SHA256=6b26a22f9ba87b2b836906a9bb7afec5f8e54d49553b1200382520ee6fedfa55
DIR=$ROOT/host-tools/opus-vectors
TARBALL=$DIR/$NAME

mkdir -p "$DIR"
exec 9> "$TARBALL.lock"
flock 9
if [ ! -f "$TARBALL" ]; then
    echo "opus-vectors: downloading $NAME (72 MB)..."
    curl -sSfL -o "$TARBALL.part" "$URL" \
        || { echo "opus-vectors: the download failed" >&2; exit 1; }
    mv "$TARBALL.part" "$TARBALL"
fi
echo "$SHA256  $TARBALL" | sha256sum -c --quiet - \
    || { echo "opus-vectors: $TARBALL is not the RFC 8251 vectors (its SHA-256 differs); remove it to download again" >&2; exit 1; }
VECTORS=$DIR/opus_newvectors
if [ ! -f "$VECTORS/testvector12m.dec" ]; then
    echo "opus-vectors: unpacking..."
    rm -rf "$VECTORS"
    tar -xzf "$TARBALL" -C "$DIR"
fi
exec 9>&-
[ -f "$VECTORS/testvector01.bit" ] \
    || { echo "opus-vectors: $NAME did not unpack to opus_newvectors/" >&2; exit 1; }
echo "OPUS_VECTORS=$VECTORS"

if [ "${1:-}" = test ]; then
    cd "$ROOT/opus"
    OPUS_VECTORS=$VECTORS CARGO_BUILD_JOBS=2 nice -n 19 \
        cargo test --release -- --test-threads=2 --nocapture
fi
