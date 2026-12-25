#!/bin/sh
# build-ffmpeg.sh - FFmpeg 9.1's libraries, cut down to decoding films
# - H.264, VP9 and Motion JPEG pictures, AAC, Opus, Vorbis and PCM sound,
# from MP4, Matroska/WebM and AVI files - and the film player made of
# them, vplay (ports/ffmpeg, K236, k236-video-1 and -2), for TheTaaJ.
#
#   usage: build-ffmpeg.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/ffmpeg-9.1 (FFmpeg's tree, built in
#            place), OUT/stage (its libraries and headers, installed)
#            and OUT/vplay (the program)
#   CFLAGS   the Makefile's TAAJ_CFLAGS or TAAJ_A64_CFLAGS
#   LDFLAGS  its TAAJ_LDFLAGS or TAAJ_A64_LDFLAGS (for ld.lld)
#   LIBC_A   TheTaaJ's C library for ARCH
#
# FFmpeg's source is 18 MB packed, so it is not copied into this
# repository: the release's tag (n9.1) is downloaded once into
# host-tools/ (git ignores host-tools) and checked against its SHA-256 -
# the same file tools/host-ffmpeg.sh builds the host's FFmpeg from.
#
# What is built (ports/ffmpeg/UPSTREAM says why):
#   - libavutil, libavcodec, libavformat and libswresample (which
#     FFmpeg's Opus decoder needs) only, under the LGPL 2.1 or later: no
#     --enable-gpl, --enable-version3 or --enable-nonfree;
#   - FFmpeg's own decoders (no outside libraries): h264, vp9 and mjpeg
#     for pictures, aac, opus, vorbis, pcm_u8 and pcm_s16le for sound,
#     their parsers and vp9's superframe filter; no encoder at all;
#   - three demuxers, mov (MP4, MOV), matroska (MKV, WebM) and avi, and
#     the file protocol: no network, no devices, no filters, no swscale
#     (vplay turns the frames into the window's pixels itself, and the
#     sound into 16-bit samples);
#   - threads (TheTaaJ's pthreads) and FFmpeg's SIMD assembly - on
#     x86_64 with nasm, on AArch64 its NEON (k236-video-3) - position-
#     independent as TheTaaJ's programs are.
# A new UPSTREAM, C library header or this script configures it again;
# vplay.c is compiled and linked on every build.
#
# The compiler configure and make are given is OUT/taaj-cc: clang for
# every step but linking, which it hands to ld.lld with LDFLAGS and the C
# library, as build-netsurf.sh's.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
# The Makefile's flags name files from the repository's top (-isystem
# libc/include, -T user/user.ld); configure runs in its own tree.
absolute() {
    after=
    for word in $1; do
        case $after$word in
            option/*) printf '%s ' "$word" ;;
            option*) printf '%s ' "$ROOT/$word" ;;
            *) printf '%s ' "$word" ;;
        esac
        case $word in -T | -I | -isystem) after=option ;; *) after= ;; esac
    done
}
ARCH=$1
OUT=$2
CFLAGS=$(absolute "$3")
LDFLAGS=$(absolute "$4")
LIBC_A=$(cd "$(dirname "$5")" && pwd)/$(basename "$5")
PORT=$ROOT/ports/ffmpeg
VERSION=9.1
SHA256=0ac7c9b9806b58eda00a528dcba316a2f33d291d949438900efa811d04b051bd
TARBALL=$ROOT/host-tools/ffmpeg-n$VERSION.tar.gz

case $ARCH in
    x86_64) ASM="--enable-x86asm --x86asmexe=nasm" ;;
    # AArch64's NEON (k236-video-3): FFmpeg's GNU assembler source,
    # assembled by clang's integrated assembler through taaj-cc. NEON is
    # in every AArch64 CPU; the later extensions FFmpeg has paths for
    # (dotprod, i8mm) it turns on only where the CPU says it has them.
    aarch64) ASM="--enable-asm --enable-neon" ;;
    *) echo "build-ffmpeg: no such machine: $ARCH (x86_64, aarch64)" >&2; exit 2 ;;
esac

mkdir -p "$ROOT/host-tools" "$OUT"
OUT=$(cd "$OUT" && pwd)
exec 8> "$OUT/.build.lock"
flock 8
SRC=$OUT/ffmpeg-$VERSION
STAGE=$OUT/stage
exec 9> "$TARBALL.lock"
flock 9
if [ ! -f "$TARBALL" ]; then
    echo "build-ffmpeg: downloading FFmpeg $VERSION (18 MB)..."
    curl -sSfL -o "$TARBALL.part" "https://github.com/FFmpeg/FFmpeg/archive/refs/tags/n$VERSION.tar.gz" \
        || { rm -f "$TARBALL.part"
             echo "build-ffmpeg: the download failed (no network?): put ffmpeg-n$VERSION.tar.gz (SHA-256 $SHA256) at $TARBALL to build without one" >&2
             exit 1; }
    mv "$TARBALL.part" "$TARBALL"
fi
exec 9>&-
echo "$SHA256  $TARBALL" | sha256sum -c --quiet - \
    || { echo "build-ffmpeg: $TARBALL is not FFmpeg $VERSION's source (its SHA-256 differs); remove it to download again" >&2; exit 1; }

cat > "$OUT/taaj-cc.new" <<EOF
#!/bin/sh
# Made by tools/build-ffmpeg.sh: clang, but ld.lld to link.
link=
for argument; do
    case \$argument in
        -c | -E | -S | -M | -MM) exec clang "\$@" ;;
        -o) link=yes ;;
    esac
done
[ -n "\$link" ] || exec clang "\$@"
output=
files=
while [ \$# -gt 0 ]; do
    case \$1 in
        -o) output=\$2; shift ;;
        *.o | *.a) files="\$files \$1" ;;
        -Wl,*) files="\$files \$(echo "\${1#-Wl,}" | tr , ' ')" ;;
        -L*) ;;
        -lm | -lc | -lpthread) ;;
        -l*) echo "taaj-cc: no library \$1 on TheTaaJ" >&2; exit 1 ;;
        -g* | -O* | -std=* | -D* | -I* | -W* | -f* | -m* | --target=* | -isystem | -nostdlibinc | -pie | -static) ;;
        */include) ;;
        -c | -E | -S | -M | -MM) ;;
        *.c) echo "taaj-cc: compile and link at once: \$1" >&2; exit 1 ;;
        *) echo "taaj-cc: a link argument it does not know: \$1" >&2; exit 1 ;;
    esac
    shift
done
[ -n "\$output" ] || { echo "taaj-cc: a link with no -o" >&2; exit 1; }
exec ld.lld $LDFLAGS \$files $LIBC_A -o "\$output"
EOF
chmod +x "$OUT/taaj-cc.new"
cmp -s "$OUT/taaj-cc.new" "$OUT/taaj-cc" 2>/dev/null || mv "$OUT/taaj-cc.new" "$OUT/taaj-cc"
rm -f "$OUT/taaj-cc.new"

# GNU's C11 is FFmpeg's own; TheTaaJ's -Wextra -Werror are for its own
# code. Hosted, not freestanding: libc.a is a hosted C library, and
# FFmpeg's speed rests on memcpy and the maths being the compiler's
# builtins. The prefix map takes this machine's directories out of
# __FILE__ (av_assert's messages).
FF_CFLAGS="$(echo "$CFLAGS" | sed -e 's/-std=c11 //' -e 's/-O2 //' -e 's/-Wextra //' -e 's/-Werror //' -e 's/-ffreestanding //') -ffile-prefix-map=$ROOT=."

# The C library's headers too: configure's answers come from them. Not
# libc.a, which every libc build writes again: vplay is linked with it
# afresh each time, below, and FFmpeg's libraries hold none of it.
stamp=$( (cat "$PORT/UPSTREAM" "$0"; find "$ROOT/libc/include" -type f -name '*.h' | LC_ALL=C sort | xargs cat) | sha256sum | cut -d' ' -f1)
if [ ! -f "$SRC/.taaj-stamp" ] || [ "$(cat "$SRC/.taaj-stamp")" != "$stamp" ]; then
    echo "  FFMPEG configure ($ARCH)"
    rm -rf "$SRC" "$STAGE"
    mkdir -p "$SRC"
    tar -xzf "$TARBALL" -C "$SRC" --strip-components=1
    # shellcheck disable=SC2086 # ASM is two words
    (cd "$SRC" && ./configure --prefix="$STAGE" \
        --enable-cross-compile --arch="$ARCH" --target-os=none \
        --cc="$OUT/taaj-cc" --ld="$OUT/taaj-cc" --ar="${AR:-llvm-ar}" --ranlib=llvm-ranlib \
        --nm=llvm-nm --strip=llvm-strip --pkg-config=false \
        --extra-cflags="$FF_CFLAGS" --enable-pic \
        --disable-everything --disable-autodetect --disable-programs --disable-doc \
        --disable-network --disable-avdevice --disable-avfilter --disable-swscale \
        --disable-debug --disable-iconv \
        --enable-pthreads $ASM \
        --enable-decoder=h264,vp9,mjpeg,aac,opus,vorbis,pcm_u8,pcm_s16le \
        --enable-parser=h264,vp9,mjpeg,aac,opus,vorbis \
        --enable-bsf=vp9_superframe_split \
        --enable-demuxer=mov,matroska,avi --enable-protocol=file \
        > "$OUT/configure.log" 2>&1) \
        || { tail -30 "$OUT/configure.log" >&2; tail -40 "$SRC/ffbuild/config.log" >&2 2>/dev/null; echo "build-ffmpeg: configure failed (all of it: $OUT/configure.log, $SRC/ffbuild/config.log)" >&2; exit 1; }
    # Under the LGPL, as asked for: configure says which.
    grep -q '^License: LGPL version 2.1 or later' "$OUT/configure.log" \
        || { echo "build-ffmpeg: configure did not choose the LGPL 2.1 (see $OUT/configure.log)" >&2; exit 1; }
    echo "$stamp" > "$SRC/.taaj-stamp"
fi

echo "  FFMPEG libavutil libavcodec libavformat libswresample ($ARCH)"
# revision: the release's name in the libraries' version string, not
# `git describe` of the repository FFmpeg's tree is built inside.
(cd "$SRC" && revision=n$VERSION ${MAKE:-make} install-libs install-headers > "$OUT/build.log" 2>&1) \
    || { tail -30 "$OUT/build.log" >&2; echo "build-ffmpeg: FFmpeg did not build (all of it: $OUT/build.log)" >&2; exit 1; }

echo "  CC vplay ($ARCH)"
# shellcheck disable=SC2086 # the flags are words
clang $CFLAGS -I "$STAGE/include" -c "$PORT/vplay.c" -o "$OUT/vplay.o"
ld.lld $LDFLAGS "$OUT/vplay.o" "$STAGE/lib/libavformat.a" "$STAGE/lib/libavcodec.a" "$STAGE/lib/libswresample.a" "$STAGE/lib/libavutil.a" "$LIBC_A" -o "$OUT/vplay"
echo "  FFMPEG $OUT/vplay ($(wc -c < "$OUT/vplay") bytes)"
