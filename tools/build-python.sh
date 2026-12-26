#!/bin/sh
# build-python.sh - CPython 3.14.4 (ports/python, K264) for TheTaaJ.
#
#   usage: build-python.sh ARCH OUT CFLAGS LDFLAGS LIBC_A LIBZ_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/Python-3.14.4 (CPython's tree) and
#            OUT/root, what goes on TheTaaJ's disk: bin/python3 and the
#            standard library in lib/python3.14
#   CFLAGS   the Makefile's TAAJ_CFLAGS or TAAJ_A64_CFLAGS
#   LDFLAGS  its TAAJ_LDFLAGS or TAAJ_A64_LDFLAGS (for ld.lld)
#   LIBC_A   TheTaaJ's C library for ARCH, LIBZ_A its zlib
#
# CPython's release is 23 MB packed and 125 MB unpacked, most of it
# tests and documentation, so it is not copied into this repository: it
# is downloaded once into host-tools/ (git ignores host-tools), checked
# against its SHA-256, unpacked into OUT and changed by
# ports/python/python-taaj.patch. CPython's own configure and Makefile
# build it, cross-compiling: ports/python/config.site answers what
# configure cannot find out by running what it built. A new patch,
# config.site, C library header or this script unpacks and configures
# it again.
#
# Cross-building needs a Python of the same version on the host, to run
# CPython's own build steps (freezing modules, writing sysconfig's
# data): the host's python3, if it is 3.14.
#
# Every module is built into the one program (MODULE_BUILDTYPE=static):
# TheTaaJ has no shared libraries yet (K216). The standard library is
# CPython's Lib/ without its tests and the parts that need what TheTaaJ
# has not (Tk, IDLE, pip's installer), each file with its bytecode beside
# it (made on the host, checked by nothing but its presence: unchecked-
# hash .pyc files, since the disk's times are not the host's).
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
# The Makefile's flags name files from the repository's top (-isystem
# libc/include, -T user/user.ld); CPython's make runs in its own tree.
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
PORT=$ROOT/ports/python
VERSION=3.14.4
SHORT=3.14
SHA256=d923c51303e38e249136fc1bdf3568d56ecb03214efdef48516176d3d7faaef8
TARBALL=$ROOT/host-tools/Python-$VERSION.tar.xz

case $ARCH in
    x86_64 | aarch64) ;;
    *) echo "build-python: no such machine: $ARCH (x86_64 or aarch64)" >&2; exit 2 ;;
esac
HOST_PYTHON=$(command -v "python$SHORT" || command -v python3 || true)
[ -n "$HOST_PYTHON" ] && [ "$("$HOST_PYTHON" -c 'import sys; print("%d.%d" % sys.version_info[:2])')" = "$SHORT" ] \
    || { echo "build-python: cross-building CPython $VERSION needs Python $SHORT on the host (python$SHORT or python3)" >&2; exit 1; }

mkdir -p "$ROOT/host-tools" "$OUT"
OUT=$(cd "$OUT" && pwd)
SRC=$OUT/Python-$VERSION
# One at a time: make -j builds it for both CPUs at once, and the two
# downloaded into the same .part - the first mv took it from under the
# second (cmake64, night-b7).
exec 9> "$TARBALL.lock"
flock 9
if [ ! -f "$TARBALL" ]; then
    echo "build-python: downloading Python-$VERSION.tar.xz (23 MB)..."
    curl -sSfL -o "$TARBALL.part" "https://www.python.org/ftp/python/$VERSION/Python-$VERSION.tar.xz" \
        || { echo "build-python: the download failed" >&2; exit 1; }
    mv "$TARBALL.part" "$TARBALL"
fi
exec 9>&-
echo "$SHA256  $TARBALL" | sha256sum -c --quiet - \
    || { echo "build-python: $TARBALL is not CPython $VERSION's source (its SHA-256 differs); remove it to download again" >&2; exit 1; }

# The compiler: clang, with TheTaaJ's flags, for every step; a link
# (no -c, -E, -S or -M) goes to ld.lld instead, with TheTaaJ's zlib and
# C library - the clang driver would ask the host's gcc to link, which
# cannot link for AArch64 and adds what it likes. configure links
# conftest.c in one step, so C files given to a link are compiled first.
# __TAAJ__ says TheTaaJ to CPython's C (the patch's getpath.c), as to
# the other ports. GNU's C11 and CPython's own warnings: TheTaaJ's -Wextra -Werror are
# for TheTaaJ's own code. (-O2 too: CPython says -O3.)
CC_FLAGS=$(echo "$CFLAGS" | sed -e 's/-std=c11 //' -e 's/-O2 //' -e 's/-Wall //' -e 's/-Wextra //' -e 's/-Werror //')
cat > "$OUT/taaj-cc.new" <<EOF
#!/bin/sh
# Made by tools/build-python.sh: clang for TheTaaJ ($ARCH), but ld.lld to link.
FLAGS="$CC_FLAGS -D__TAAJ__ -I $ROOT/ports/zlib -DZ_HAVE_UNISTD_H"
for argument; do
    case \$argument in -c | -E | -S | -M | -MM) exec clang \$FLAGS "\$@" ;; esac
done
output=a.out
files=
compile=
temp=\$(mktemp -d)
trap 'rm -rf "\$temp"' EXIT
n=0
while [ \$# -gt 0 ]; do
    case \$1 in
        -o) output=\$2; shift ;;
        *.o | *.a) files="\$files \$1" ;;
        *.c) n=\$((n + 1)); clang \$FLAGS \$compile -c "\$1" -o "\$temp/\$n.o" || exit 1; files="\$files \$temp/\$n.o" ;;
        # The C library is the one library: -lm, -lpthread and the like
        # are in it.
        -l* | -L* | -Wl,* | -pthread | -static | -shared | -rdynamic) ;;
        *) compile="\$compile \$1" ;;
    esac
    shift
done
exec ld.lld $LDFLAGS \$files $LIBZ_A $LIBC_A -o "\$output"
EOF
chmod +x "$OUT/taaj-cc.new"
cmp -s "$OUT/taaj-cc.new" "$OUT/taaj-cc" 2>/dev/null || mv "$OUT/taaj-cc.new" "$OUT/taaj-cc"
rm -f "$OUT/taaj-cc.new"

# The C library's headers too: configure's answers and every object are
# made from them, and CPython's Makefile does not know they are there. A
# tree configured before a header changed kept building with what it
# found then - CPython did not build once a fresh tree met cmake-2's
# ttyname_r (python-tty-1), and os.sysconf did not learn _SC_IOV_MAX
# when unistd.h gained it (k264-1).
stamp=$( (cat "$PORT/python-taaj.patch" "$PORT/config.site" "$0" &&
    find "$ROOT/libc/include" -type f | LC_ALL=C sort | xargs cat) | sha256sum | cut -d' ' -f1)
if [ ! -f "$SRC/.taaj-stamp" ] || [ "$(cat "$SRC/.taaj-stamp")" != "$stamp" ]; then
    echo "build-python: making the tree in $SRC..."
    rm -rf "$SRC"
    mkdir -p "$SRC"
    tar -xJf "$TARBALL" -C "$SRC" --strip-components=1
    patch -p1 -s -d "$SRC" < "$PORT/python-taaj.patch"
    echo "  CONFIG  python $VERSION ($ARCH)"
    # PKG_CONFIG: the host's libraries (libffi, bzip2, xz) must not be
    # found - they are the host's, not TheTaaJ's.
    (cd "$SRC" && CONFIG_SITE="$PORT/config.site" PKG_CONFIG=/bin/false MODULE_BUILDTYPE=static \
        CC="$OUT/taaj-cc" AR="${AR:-llvm-ar}" RANLIB=llvm-ranlib READELF=llvm-readelf \
        ./configure --host="$ARCH-unknown-none" --build="$(sh ./config.guess)" --with-build-python="$HOST_PYTHON" \
            --prefix=/ --disable-shared --disable-ipv6 --without-ensurepip --disable-test-modules --without-mimalloc \
        > "$OUT/configure.log" 2>&1) \
        || { tail -30 "$OUT/configure.log" >&2; echo "build-python: configure failed (all of it: $OUT/configure.log)" >&2; exit 1; }
    echo "$stamp" > "$SRC/.taaj-stamp"
fi

echo "  PYTHON  python $VERSION ($ARCH)"
# Linked again each time: CPython's Makefile does not know the program
# depends on TheTaaJ's C library.
rm -f "$SRC/python"
${MAKE:-make} -C "$SRC" python pybuilddir.txt build-details.json > "$OUT/build.log" 2>&1 \
    || { grep -E 'error:' "$OUT/build.log" | head -30 >&2; echo "build-python: CPython did not build (all of it: $OUT/build.log)" >&2; exit 1; }

# What goes on the disk: OUT/root, made again each time.
LIB=$OUT/root/lib/python$SHORT
rm -rf "$OUT/root"
mkdir -p "$OUT/root/bin" "$LIB"
cp "$SRC/python" "$OUT/root/bin/python3"
(cd "$SRC/Lib" && find . -name __pycache__ -prune -o -type f -name '*.py' -print \
    | grep -Ev '^\./(test|idlelib|tkinter|turtledemo|ensurepip|_pyrepl/windows|venv/scripts/nt)(/|$)|^\./(turtle|__phello__)' \
    | while read -r file; do mkdir -p "$LIB/$(dirname "$file")" && cp "$file" "$LIB/$file"; done)
# Where shared extension modules would be: none, but getpath looks for
# the directory to find exec_prefix, and warns at every start without it.
mkdir -p "$LIB/lib-dynload"
# sysconfig's facts about this build (make pybuilddir.txt wrote them),
# its _sysconfig_vars JSON and PEP 739's build-details.json, which make
# install puts beside them
# (k264-4: test_build_details looked for it there).
cp "$SRC/$(cat "$SRC/pybuilddir.txt")"/_sysconfigdata_*.py "$SRC/$(cat "$SRC/pybuilddir.txt")"/_sysconfig_vars_*.json "$SRC/$(cat "$SRC/pybuilddir.txt")"/build-details.json "$LIB/"
"$HOST_PYTHON" -I -m compileall -q -j 0 --invalidation-mode unchecked-hash -d "/lib/python$SHORT" "$LIB" > "$OUT/compileall.log" 2>&1 \
    || { tail -20 "$OUT/compileall.log" >&2; echo "build-python: the standard library did not compile" >&2; exit 1; }
echo "  PYTHON  $OUT/root/bin/python3 ($(wc -c < "$OUT/root/bin/python3") bytes); lib/python$SHORT: $(find "$LIB" -type f | wc -l) files, $(du -sk "$LIB" | cut -f1) KiB"
