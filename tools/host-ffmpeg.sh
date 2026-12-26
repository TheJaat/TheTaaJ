#!/bin/sh
# host-ffmpeg.sh - FFmpeg for this host, with x264 and libvpx (K236,
# k236-video-1): the tool that makes the H.264 and VP9 test films and
# says what their frames are, for video-codecs-test.sh to compare with
# what vplay decodes on TheTaaJ.
#
#   usage: host-ffmpeg.sh       prints the path of the host's ffmpeg,
#                               building it first if need be
#
# $FFMPEG, if set, is used as it is (an ffmpeg with libx264 and
# libvpx-vp9). Otherwise the one built here: FFmpeg 9.1 (the same
# source as ports/ffmpeg's), x264 and libvpx 1.17.0, downloaded once
# into host-tools/ (git ignores it), checked against their SHA-256 and
# built into build/host-ffmpeg, installed into
# host-tools/ffmpeg-host-9.1. None of it goes on TheTaaJ: x264 is GPL
# and is used only to make the test films; libvpx is the VP9 decoder
# the test checks FFmpeg's own against.
#
# The host's FFmpeg is built with its assembly (x86 SIMD) and threads:
# the frames TheTaaJ's plain-C build decodes are compared with the ones
# this one decodes, so a fault in either - the port's C paths, the C
# library's maths or memory - shows as a frame that differs.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
if [ -n "${FFMPEG:-}" ]; then
    echo "$FFMPEG"
    exit 0
fi
TOOLS=$ROOT/host-tools
PREFIX=$TOOLS/ffmpeg-host-9.1
WORK=$ROOT/build/host-ffmpeg
FF_TAR=$TOOLS/ffmpeg-n9.1.tar.gz
FF_SHA=0ac7c9b9806b58eda00a528dcba316a2f33d291d949438900efa811d04b051bd
X264_COMMIT=b35605ace3ddf7c1a5d67a2eb553f034aef41d55
X264_TAR=$TOOLS/x264-b35605ac.tar.bz2
X264_SHA=6eeb82934e69fd51e043bd8c5b0d152839638d1ce7aa4eea65a3fedcf83ff224
VPX_TAR=$TOOLS/libvpx-1.17.0.tar.gz
VPX_SHA=1020f184046187baa2985dbde38e0691f49c44088bca7a1842b0236c6081dc0a
stamp="9.1 $X264_COMMIT 1.17.0"
# A whole build is there: the stamp is written after the install.
built() {
    if [ -x "$PREFIX/bin/ffmpeg" ] && [ "$(cat "$PREFIX/.stamp" 2>/dev/null)" = "$stamp" ]; then
        echo "$PREFIX/bin/ffmpeg"
        exit 0
    fi
}
built

mkdir -p "$TOOLS"
exec 9> "$TOOLS/ffmpeg-host.lock"
flock 9
# Asked again with the lock held: a call that waited here for another
# to build must use that build, not delete it below and build again -
# test64's video-codecs64 and aarch64-video-codecs parts call this at
# once, and the second's `rm -rf "$PREFIX"` took the first's ffmpeg
# away while it ran (stack-night-1's test64).
built
fetch() { # fetch FILE URL SHA256
    if [ ! -f "$1" ]; then
        echo "host-ffmpeg: downloading $(basename "$1")..." >&2
        curl -sSfL -o "$1.part" "$2" \
            || { rm -f "$1.part"; echo "host-ffmpeg: the download failed (no network?): put $(basename "$1") (SHA-256 $3) at $1" >&2; exit 1; }
        mv "$1.part" "$1"
    fi
    echo "$3  $1" | sha256sum -c --quiet - \
        || { echo "host-ffmpeg: $1 is not what it should be (its SHA-256 differs); remove it to download again" >&2; exit 1; }
}
fetch "$FF_TAR" https://github.com/FFmpeg/FFmpeg/archive/refs/tags/n9.1.tar.gz "$FF_SHA"
fetch "$X264_TAR" "https://code.videolan.org/videolan/x264/-/archive/$X264_COMMIT/x264-$X264_COMMIT.tar.bz2" "$X264_SHA"
fetch "$VPX_TAR" https://github.com/webmproject/libvpx/archive/refs/tags/v1.17.0.tar.gz "$VPX_SHA"

JOBS=${JOBS:-6}
rm -rf "$WORK" "$PREFIX"
mkdir -p "$WORK/x264" "$WORK/vpx" "$WORK/ffmpeg" "$PREFIX"
log=$WORK/build.log
: > "$log"
step() { # step WHAT COMMAND...
    what=$1
    shift
    "$@" >> "$log" 2>&1 || { tail -30 "$log" >&2; echo "host-ffmpeg: $what failed (all of it: $log)" >&2; exit 1; }
}
echo "host-ffmpeg: building x264, libvpx and FFmpeg 9.1 for this host into $PREFIX..." >&2
tar -xjf "$X264_TAR" -C "$WORK/x264" --strip-components=1
tar -xzf "$VPX_TAR" -C "$WORK/vpx" --strip-components=1
tar -xzf "$FF_TAR" -C "$WORK/ffmpeg" --strip-components=1
(cd "$WORK/x264" && step "x264's configure" ./configure --prefix="$PREFIX" --enable-static --enable-pic --disable-cli \
    && step x264 make -j"$JOBS" && step "x264's install" make install)
(cd "$WORK/vpx" && step "libvpx's configure" ./configure --prefix="$PREFIX" --enable-static --disable-shared --enable-pic \
    --enable-vp9 --disable-examples --disable-tools --disable-docs --disable-unit-tests \
    && step libvpx make -j"$JOBS" && step "libvpx's install" make install)
(cd "$WORK/ffmpeg" && PKG_CONFIG_PATH=$PREFIX/lib/pkgconfig step "FFmpeg's configure" ./configure --prefix="$PREFIX" \
    --enable-gpl --enable-libx264 --enable-libvpx --disable-autodetect --disable-doc --disable-ffplay \
    --disable-network --disable-shared --enable-static --pkg-config-flags=--static \
    && step FFmpeg env revision=n9.1 make -j"$JOBS" && step "FFmpeg's install" make install)
echo "$stamp" > "$PREFIX/.stamp"
rm -rf "$WORK"
echo "$PREFIX/bin/ffmpeg"
