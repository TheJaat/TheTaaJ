#!/bin/sh
# build-git.sh - Git 2.56.1 (ports/git, K260) for TheTaaJ.
#
#   usage: build-git.sh ARCH OUT CFLAGS LDFLAGS LIBC_A LIBZ_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/git-2.56.1 (git's tree) and OUT/git
#   CFLAGS   the Makefile's TAAJ_CFLAGS or TAAJ_A64_CFLAGS
#   LDFLAGS  its TAAJ_LDFLAGS or TAAJ_A64_LDFLAGS (for ld.lld)
#   LIBC_A   TheTaaJ's C library for ARCH, LIBZ_A its zlib
#
# Git's release is 11 MB packed and 62 MB unpacked, most of it tests,
# documentation and translations, so it is not copied into this
# repository: it is downloaded once into host-tools/ (git ignores
# host-tools), checked against its SHA-256, unpacked into OUT and
# changed by ports/git/git-taaj.patch. Git's own Makefile builds it, with
# ports/git/config.mak saying what TheTaaJ is; a new patch, config.mak
# or this script unpacks it again.
#
# The compiler git's Makefile is given is OUT/taaj-cc: clang for every
# step but linking, which it hands to ld.lld with LDFLAGS (the clang
# driver would ask the host's gcc to link, which cannot link for
# AArch64 and adds what it likes).
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
# The Makefile's flags name files from the repository's top (-isystem
# libc/include, -T user/user.ld); git's make runs in its own tree.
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
PORT=$ROOT/ports/git
VERSION=2.56.1
SHA256=f0b0bf89264b9bd2e1c640363e7529643989da76281600473c50745cd34a607f
TARBALL=$ROOT/host-tools/git-$VERSION.tar.xz

case $ARCH in
    x86_64 | aarch64) ;;
    *) echo "build-git: no such machine: $ARCH (x86_64 or aarch64)" >&2; exit 2 ;;
esac

mkdir -p "$ROOT/host-tools" "$OUT"
OUT=$(cd "$OUT" && pwd)
# One build of this directory at a time (build-lock-1): make test64
# builds it for a part while another part's own `$(MAKE) run-disk`
# (stick64-test, llvm64-test) builds it in a second make, in the same
# directory - one run's rm took what the other was copying (full-1217:
# git64 and git-aarch64 failed, and the four git tests never ran).
exec 8> "$OUT/.build.lock"
flock 8
SRC=$OUT/git-$VERSION
# One at a time: make -j builds it for both CPUs at once, and the two
# downloaded into the same .part - the first mv took it from under the
# second (cmake64, night-b7).
exec 9> "$TARBALL.lock"
flock 9
if [ ! -f "$TARBALL" ]; then
    echo "build-git: downloading git-$VERSION.tar.xz (8 MB)..."
    curl -sSfL -o "$TARBALL.part" "https://www.kernel.org/pub/software/scm/git/git-$VERSION.tar.xz" \
        || { echo "build-git: the download failed" >&2; exit 1; }
    mv "$TARBALL.part" "$TARBALL"
fi
exec 9>&-
echo "$SHA256  $TARBALL" | sha256sum -c --quiet - \
    || { echo "build-git: $TARBALL is not git $VERSION's source (its SHA-256 differs); remove it to download again" >&2; exit 1; }

stamp=$(cat "$PORT/git-taaj.patch" "$PORT/config.mak" "$0" | sha256sum | cut -d' ' -f1)
if [ ! -f "$SRC/.taaj-stamp" ] || [ "$(cat "$SRC/.taaj-stamp")" != "$stamp" ]; then
    echo "build-git: making the tree in $SRC..."
    rm -rf "$SRC"
    mkdir -p "$SRC"
    tar -xJf "$TARBALL" -C "$SRC" --strip-components=1
    patch -p1 -s -d "$SRC" < "$PORT/git-taaj.patch"
    cp "$PORT/config.mak" "$SRC/config.mak"
    echo "$stamp" > "$SRC/.taaj-stamp"
fi

# The compiler: clang, and ld.lld for a link (no -c, -E, -S or -M:
# git's Makefile links with $(CC) ... -o git FILES.o LIBS.a).
cat > "$OUT/taaj-cc.new" <<EOF
#!/bin/sh
# Made by tools/build-git.sh: clang, but ld.lld to link.
for argument; do
    case \$argument in -c | -E | -S | -M | -MM) exec clang "\$@" ;; esac
done
output=
files=
while [ \$# -gt 0 ]; do
    case \$1 in
        -o) output=\$2; shift ;;
        *.o | *.a) files="\$files \$1" ;;
    esac
    shift
done
[ -n "\$output" ] || { echo "taaj-cc: a link with no -o" >&2; exit 1; }
exec ld.lld $LDFLAGS \$files -o "\$output"
EOF
chmod +x "$OUT/taaj-cc.new"
cmp -s "$OUT/taaj-cc.new" "$OUT/taaj-cc" 2>/dev/null || mv "$OUT/taaj-cc.new" "$OUT/taaj-cc"
rm -f "$OUT/taaj-cc.new"

# GNU's C11 (git uses typeof); TheTaaJ's -Wextra -Werror are for
# TheTaaJ's own code - git's warns there (unused parameters, signed
# comparisons) and is checked by git's own DEVELOPER flags instead.
GIT_CFLAGS="$(echo "$CFLAGS" | sed -e 's/-std=c11/-std=gnu11/' -e 's/ -Wextra//' -e 's/ -Werror//') -I $ROOT/ports/zlib -DZ_HAVE_UNISTD_H"

echo "  GIT     git $VERSION ($ARCH)"
# The C library and zlib are not among git's Makefile's prerequisites:
# linked again each time, so a changed libc.a is in it.
rm -f "$SRC/git"
${MAKE:-make} -C "$SRC" git \
    uname_S=TheTaaJ uname_M="$ARCH" uname_O=TheTaaJ uname_R=0.6 \
    TAAJ_CC="$OUT/taaj-cc" TAAJ_AR="${AR:-llvm-ar}" \
    TAAJ_CFLAGS="$GIT_CFLAGS" TAAJ_LIBS="$LIBZ_A $LIBC_A" \
    V= > "$OUT/build.log" 2>&1 \
    || { tail -30 "$OUT/build.log" >&2; echo "build-git: git did not build (all of it: $OUT/build.log)" >&2; exit 1; }
cp "$SRC/git" "$OUT/git"
echo "  GIT     $OUT/git ($(wc -c < "$OUT/git") bytes)"
