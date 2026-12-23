#!/bin/sh
# build-netsurf.sh - NetSurf 3.11's framebuffer browser (ports/netsurf,
# K235) for TheTaaJ.
#
#   usage: build-netsurf.sh ARCH OUT CFLAGS LDFLAGS LIBC_A LIBZ_A
#
#   ARCH     x86_64 (AArch64 comes once x86_64 runs)
#   OUT      where it is built: OUT/netsurf-all-3.11 (NetSurf's tree),
#            OUT/stage (its libraries, installed), OUT/netsurf (the
#            program) and OUT/res (what it reads at run time)
#   CFLAGS   the Makefile's TAAJ_CFLAGS
#   LDFLAGS  its TAAJ_LDFLAGS (for ld.lld)
#   LIBC_A   TheTaaJ's C library for ARCH, LIBZ_A its zlib
#
# NetSurf's "all" release is 9 MB packed and 87 MB unpacked - the browser
# and the libraries it is made of, each with its own Makefile - so it is
# not copied into this repository: it is downloaded once into host-tools/
# (git ignores host-tools), checked against its SHA-256, unpacked into
# OUT and changed by ports/netsurf/netsurf-taaj.patch. Each library's own
# Makefile builds and installs it into OUT/stage, in the order they need
# each other, then NetSurf's Makefile builds the browser against them,
# with ports/netsurf/Makefile.config saying what TheTaaJ has; a new
# patch, Makefile.config or this script unpacks it again. The release's
# top Makefile is not used: it cannot be told where pkg-config looks,
# and it builds libraries this port leaves out (libsvgtiny, librosprite,
# librufl, libpencil, and nsgenbind, which only JavaScript needs).
#
# The compiler the Makefiles are given is OUT/taaj-cc: clang for every
# step but linking, which it hands to ld.lld with LDFLAGS (the clang
# driver would ask the host's gcc to link, which adds what it likes).
# pkg-config is OUT/taaj-pkg-config, which sees only OUT/stage: the
# host's wayland-client.pc and xcb.pc would make libnsfb build surfaces
# for libraries TheTaaJ does not have.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
# The Makefile's flags name files from the repository's top (-isystem
# libc/include, -T user/user.ld); each make runs in its own tree.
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
LIBZ_A=$(cd "$(dirname "$6")" && pwd)/$(basename "$6")
PORT=$ROOT/ports/netsurf
VERSION=3.11
SHA256=4dea880ff3c2f698bfd62c982b259340f9abcd7f67e6c8eb2b32c61f71644b7b
TARBALL=$ROOT/host-tools/netsurf-all-$VERSION.tar.gz

case $ARCH in
    x86_64) ;;
    *) echo "build-netsurf: no such machine: $ARCH (x86_64)" >&2; exit 2 ;;
esac
# The system the libraries' buildsystem is told it builds for. Any name
# that is not the build machine's makes it cross-compile, which is what
# stops it adding the host's include and library directories; the same
# name is given to every make, NetSurf's included (its build directory
# is named after it).
HOST=$ARCH-taaj-none

mkdir -p "$ROOT/host-tools" "$OUT"
OUT=$(cd "$OUT" && pwd)
# One build of this directory at a time (build-lock-1), as git's port.
exec 8> "$OUT/.build.lock"
flock 8
SRC=$OUT/netsurf-all-$VERSION
STAGE=$OUT/stage
# One download at a time, as git's port: two makes of it at once took
# the .part from under each other there (cmake64, night-b7).
exec 9> "$TARBALL.lock"
flock 9
if [ ! -f "$TARBALL" ]; then
    echo "build-netsurf: downloading netsurf-all-$VERSION.tar.gz (9 MB)..."
    curl -sSfL -o "$TARBALL.part" "https://download.netsurf-browser.org/netsurf/releases/source-full/netsurf-all-$VERSION.tar.gz" \
        || { rm -f "$TARBALL.part"
             echo "build-netsurf: the download failed (no network?): put netsurf-all-$VERSION.tar.gz (SHA-256 $SHA256) at $TARBALL to build without one" >&2
             exit 1; }
    mv "$TARBALL.part" "$TARBALL"
fi
exec 9>&-
echo "$SHA256  $TARBALL" | sha256sum -c --quiet - \
    || { echo "build-netsurf: $TARBALL is not NetSurf $VERSION's source (its SHA-256 differs); remove it to download again" >&2; exit 1; }

stamp=$(cat "$PORT/netsurf-taaj.patch" "$PORT/Makefile.config" "$PORT/taaj-input.h" "$PORT/taaj-fetch.c" "$PORT/taaj-image.c" "$PORT/taaj-font.c" "$0" | sha256sum | cut -d' ' -f1)
if [ ! -f "$SRC/.taaj-stamp" ] || [ "$(cat "$SRC/.taaj-stamp")" != "$stamp" ]; then
    echo "build-netsurf: making the tree in $SRC..."
    # The staged libraries were built from the old tree: built again.
    rm -rf "$SRC" "$STAGE"
    mkdir -p "$SRC"
    tar -xzf "$TARBALL" -C "$SRC" --strip-components=1
    patch -p1 -s -d "$SRC" < "$PORT/netsurf-taaj.patch"
    cp "$PORT/Makefile.config" "$SRC/netsurf/Makefile.config"
    # The window's events as libnsfb's, which the surface includes: a
    # file of its own so that the host checks it (netsurf-input-test).
    cp "$PORT/taaj-input.h" "$SRC/libnsfb/src/surface/taaj_input.h"
    # TheTaaJ's http: and https: fetcher and its PNG and JPEG handler
    # (k235-web-1), files of their own beside NetSurf's.
    cp "$PORT/taaj-fetch.c" "$SRC/netsurf/content/fetchers/taaj_http.c"
    cp "$PORT/taaj-image.c" "$SRC/netsurf/content/handlers/image/taaj_image.c"
    # TheTaaJ's TrueType text (k235-fonts-1): the font back end
    # Makefile.config's NETSURF_FB_FONTLIB := taaj builds.
    cp "$PORT/taaj-font.c" "$SRC/netsurf/frontends/framebuffer/font_taaj.c"
    echo "$stamp" > "$SRC/.taaj-stamp"
fi

# The compiler: clang, and ld.lld for a link. Unlike git's, NetSurf's
# Makefiles ask the compiler other things (--version, -dumpmachine) and
# link with options: -Wl,--whole-archive around libnsfb, whose surfaces
# register themselves from constructors that nothing else refers to,
# and -lNAME for each library. So: anything with no -o, or with -c, -E,
# -S or -M, is clang's; a link keeps its files and -Wl, options in
# order, finds -lNAME in the -L directories and OUT/stage/lib, takes -lz
# as TheTaaJ's zlib and drops -lm, -lc and -lpthread (all in libc.a), and
# refuses what it cannot find rather than leave it out.
cat > "$OUT/taaj-cc.new" <<EOF
#!/bin/sh
# Made by tools/build-netsurf.sh: clang, but ld.lld to link.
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
dirs=
while [ \$# -gt 0 ]; do
    case \$1 in
        -o) output=\$2; shift ;;
        *.o | *.a) files="\$files \$1" ;;
        -Wl,*) files="\$files \$(echo "\${1#-Wl,}" | tr , ' ')" ;;
        -L) dirs="\$dirs \$2"; shift ;;
        -L*) dirs="\$dirs \${1#-L}" ;;
        -lz) files="\$files $LIBZ_A" ;;
        -lm | -lc | -lpthread) ;;
        -l*)
            found=
            for dir in \$dirs $STAGE/lib; do
                if [ -f "\$dir/lib\${1#-l}.a" ]; then found=\$dir/lib\${1#-l}.a; break; fi
            done
            [ -n "\$found" ] || { echo "taaj-cc: no library for \$1 (looked in\$dirs $STAGE/lib)" >&2; exit 1; }
            files="\$files \$found" ;;
        # Compiler options a link line may carry; nothing for ld.lld.
        -g* | -O* | -std=* | -D* | -I* | -W* | -f* | -m* | --target=*) ;;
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

cat > "$OUT/taaj-pkg-config.new" <<EOF
#!/bin/sh
# Made by tools/build-netsurf.sh: pkg-config, seeing only the libraries
# built for TheTaaJ.
PKG_CONFIG_LIBDIR=$STAGE/lib/pkgconfig
PKG_CONFIG_PATH=
PKG_CONFIG_SYSROOT_DIR=
export PKG_CONFIG_LIBDIR PKG_CONFIG_PATH PKG_CONFIG_SYSROOT_DIR
exec pkg-config "\$@"
EOF
chmod +x "$OUT/taaj-pkg-config.new"
cmp -s "$OUT/taaj-pkg-config.new" "$OUT/taaj-pkg-config" 2>/dev/null || mv "$OUT/taaj-pkg-config.new" "$OUT/taaj-pkg-config"
rm -f "$OUT/taaj-pkg-config.new"

# GNU's C11; TheTaaJ's -Wextra -Werror are for TheTaaJ's own code, and
# NetSurf's warns there. No -D_GNU_SOURCE: NetSurf's utils/config.h
# then brings its own strcasestr and strchrnul, which TheTaaJ's libc
# does not have. The prefix map takes this machine's directories (and
# so the builder's name) out of __FILE__, which NSLOG and assert keep in
# the program, and makes the bytes the same wherever it is built.
NS_CFLAGS="$(echo "$CFLAGS" | sed -e 's/-std=c11/-std=gnu11/' -e 's/ -Wextra//' -e 's/ -Werror//') -I $ROOT/ports/zlib -DZ_HAVE_UNISTD_H -ffile-prefix-map=$ROOT=."

# Every make: the compiler and archiver, the host's cc for the
# generators the builds run on the host (libcss's gen_parser, NetSurf's
# xxd, split-messages, convert_image and convert_font), no ccache, and
# the confined pkg-config under both names (the libraries' buildsystem
# says PKGCONFIG, NetSurf's framebuffer Makefile PKG_CONFIG). CFLAGS go
# in the environment: the Makefiles add their own to it, and one given
# on make's command line would replace theirs. Perl's hash order fixed:
# libhubbub's make-entities.pl walks a hash to write its entity table,
# and with Perl's random order each build's libhubbub.a differed.
nsmake() {
    env CFLAGS="$NS_CFLAGS" LDFLAGS= PERL_HASH_SEED=0 PERL_PERTURB_KEYS=0 ${MAKE:-make} "$@" \
        HOST="$HOST" CC="$OUT/taaj-cc" AR="${AR:-llvm-ar}" BUILD_CC=cc CCACHE= \
        PKGCONFIG="$OUT/taaj-pkg-config" PKG_CONFIG="$OUT/taaj-pkg-config" \
        >> "$OUT/build.log" 2>&1 \
        || { tail -30 "$OUT/build.log" >&2; echo "build-netsurf: $what did not build (all of it: $OUT/build.log)" >&2; exit 1; }
}

# The host tools the libraries' builds run: said at once, not as make's
# "Error 127" deep in libhubbub (m4-all-1's first test64: no gperf).
for tool in gperf perl; do
    command -v "$tool" > /dev/null || { echo "build-netsurf: no $tool on this host (libhubbub runs gperf; libcss, libdom and libparserutils perl): install it" >&2; exit 1; }
done
: > "$OUT/build.log"
echo "  NETSURF libraries ($ARCH)"
what=buildsystem
nsmake -C "$SRC/buildsystem" install PREFIX="$STAGE"
# In the order they need each other. Warnings stay warnings, as in the
# release's top Makefile: the libraries add -Werror for their own
# development builds. libdom without its expat binding (hubbub's is the
# one NetSurf uses). One job each (-j1): their generated files are not
# all in their Makefiles' prerequisites - under make -j3 libnslog
# compiled its bison parser before flex had written the header it
# includes - and all twelve build in seconds anyway.
for what in libnslog libwapcaplet libparserutils libcss libhubbub libdom \
    libnsbmp libnsgif libnsutils libutf8proc libnspsl libnsfb; do
    nsmake -j1 -C "$SRC/$what" install PREFIX="$STAGE" NSSHARED="$STAGE/share/netsurf-buildsystem" \
        WARNFLAGS='-Wall -W -Wno-error' WITH_EXPAT_BINDING=no
done

echo "  NETSURF netsurf $VERSION ($ARCH)"
# The C library and zlib are not among NetSurf's link prerequisites:
# linked again each time, so a changed libc.a is in it.
what=netsurf
rm -f "$SRC/netsurf/nsfb"
nsmake -C "$SRC/netsurf" TARGET=framebuffer PREFIX=/
cp "$SRC/netsurf/nsfb" "$OUT/netsurf"

# What it reads at run time, as NETSURF_FB_RESPATH finds it: the
# framebuffer front end's installed files (its Makefile's list) and the
# Messages made for it. The front end's res/ has links into
# resources/, so they are copied as files.
rm -rf "$OUT/res"
mkdir -p "$OUT/res"
res=$SRC/netsurf/frontends/framebuffer/res
for file in adblock.css credits.html default.css internal.css licence.html \
    netsurf.png quirks.css welcome.html; do
    cp -L "$res/$file" "$OUT/res/$file"
done
cp -L "$res/en/Messages" "$OUT/res/Messages"
echo "  NETSURF $OUT/netsurf ($(wc -c < "$OUT/netsurf") bytes) and $OUT/res"
