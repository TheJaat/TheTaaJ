#!/bin/sh
# build-cmake.sh - CMake 4.2.3 (ports/cmake, K263) for TheTaaJ.
#
#   usage: build-cmake.sh ARCH OUT CFLAGS CXXFLAGS LDFLAGS LIBCXX_A LIBC_A
#
#   ARCH      x86_64 or aarch64
#   OUT       where this CPU's cmake is built (OUT/cmake); the source and
#             the host's half are kept beside it, in OUT/..
#   CFLAGS    the Makefile's TAAJ_CFLAGS or TAAJ_A64_CFLAGS
#   CXXFLAGS  its TAAJ_CXXFLAGS or TAAJ_A64_CXXFLAGS
#   LDFLAGS   its TAAJ_CXX_LDFLAGS or TAAJ_A64_CXX_LDFLAGS (for ld.lld)
#   LIBCXX_A  the C++ port's libc++.a for ARCH, LIBC_A the C library
#
# CMake is built the way its own bootstrap builds its first cmake: the
# sources the bootstrap names (CMake's own, kwsys, a small libuv, librhash,
# jsoncpp) and nothing more - no curl, no archives, no ctest or cpack.
# That cmake configures projects and writes their builds (with the Ninja
# generator), runs scripts (-P) and its -E commands; it is what CMake's
# bootstrap then builds the rest of CMake with.
#
#   1. The release, downloaded once into host-tools/ (git ignores it) and
#      checked against its SHA-256, is unpacked into OUT/.. and changed by
#      ports/cmake/cmake-taaj.patch.
#   2. CMake's bootstrap script, cut before it compiles anything, runs on
#      the host with the host's clang: it writes the configured headers
#      (cmConfigure.h, cmsys/) and a build.ninja of every source. Its
#      checks are of the host's library; the two that differ on TheTaaJ
#      are set here (no <ext/stdio_filebuf.h>: libc++; setenv and
#      unsetenv, which TheTaaJ has too). It needs a ninja on the host: one
#      is built from ports/ninja.
#   3. That build.ninja, with TheTaaJ's compilers, flags and ld.lld in
#      place of the host's, builds OUT/cmake.
#
# A new patch, or a change to this script, unpacks the release again.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
absolute() { # the Makefile's relative -isystem and -T paths, from ROOT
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
CXXFLAGS=$(absolute "$4")
LDFLAGS=$(absolute "$5")
LIBCXX_A=$(cd "$(dirname "$6")" && pwd)/$(basename "$6")
LIBC_A=$(cd "$(dirname "$7")" && pwd)/$(basename "$7")
PORT=$ROOT/ports/cmake
VERSION=4.2.3
SHA256=7efaccde8c5a6b2968bad6ce0fe60e19b6e10701a12fce948c2bf79bac8a11e9
TARBALL=$ROOT/host-tools/cmake-$VERSION.tar.gz

case $ARCH in
    x86_64 | aarch64) ;;
    *) echo "build-cmake: no such machine: $ARCH (x86_64 or aarch64)" >&2; exit 2 ;;
esac

mkdir -p "$ROOT/host-tools" "$OUT"
OUT=$(cd "$OUT" && pwd)
TOP=$(dirname "$OUT")
SRC=$TOP/cmake-$VERSION
# Steps 1 and 2 are both CPUs' (the tarball, the tree, the host's ninja
# and configuration), and make -j runs this for both at once: one at a
# time, the second finding them made. Without this the first mv took the
# download from under the second, and the next time the two would have
# unpacked into one tree (cmake64 and cmake-aarch64, night-b7).
exec 9> "$TARBALL.lock"
flock 9
if [ ! -f "$TARBALL" ]; then
    echo "build-cmake: downloading cmake-$VERSION.tar.gz (12 MB)..."
    curl -sSfL -o "$TARBALL.part" "https://github.com/Kitware/CMake/releases/download/v$VERSION/cmake-$VERSION.tar.gz" \
        || { echo "build-cmake: the download failed" >&2; exit 1; }
    mv "$TARBALL.part" "$TARBALL"
fi
echo "$SHA256  $TARBALL" | sha256sum -c --quiet - \
    || { echo "build-cmake: $TARBALL is not CMake $VERSION's source (its SHA-256 differs); remove it to download again" >&2; exit 1; }

# 1. The source, changed for TheTaaJ.
stamp=$(cat "$PORT/cmake-taaj.patch" "$0" | sha256sum | cut -d' ' -f1)
if [ ! -f "$SRC/.taaj-stamp" ] || [ "$(cat "$SRC/.taaj-stamp")" != "$stamp" ]; then
    echo "build-cmake: making the tree in $SRC..."
    rm -rf "$SRC" "$TOP/host"
    mkdir -p "$SRC"
    tar -xzf "$TARBALL" -C "$SRC" --strip-components=1
    patch -p1 -s -d "$SRC" < "$PORT/cmake-taaj.patch"
    echo "$stamp" > "$SRC/.taaj-stamp"
fi

# 2. The bootstrap's configuration, on the host, with a host ninja.
HOST_NINJA=$TOP/host-ninja
if [ ! -x "$HOST_NINJA/ninja" ]; then
    echo "  NINJA   ninja for the host (ports/ninja)"
    mkdir -p "$HOST_NINJA"
    for source in "$ROOT"/ports/ninja/*.cc; do
        clang++ -std=c++17 -O1 -DUSE_PPOLL -DNINJA_PYTHON=\"python3\" -w -c "$source" \
            -o "$HOST_NINJA/$(basename "$source" .cc).o" || exit 1
    done
    clang++ "$HOST_NINJA"/*.o -o "$HOST_NINJA/ninja"
    rm -f "$HOST_NINJA"/*.o
fi
HOST=$TOP/host
if [ ! -f "$HOST/Bootstrap.cmk/build.ninja" ]; then
    echo "  CMAKE   the bootstrap's configuration, on the host"
    line=$(grep -n '^# Run make to build bootstrap cmake' "$SRC/bootstrap" | cut -d: -f1)
    [ -n "$line" ] || { echo "build-cmake: the bootstrap script has changed: no build step found" >&2; exit 1; }
    head -n $((line - 1)) "$SRC/bootstrap" > "$SRC/bootstrap-configure"
    echo 'exit 0' >> "$SRC/bootstrap-configure"
    chmod +x "$SRC/bootstrap-configure"
    rm -rf "$HOST"
    mkdir -p "$HOST"
    # MAKE said: the bootstrap takes the caller's over the ninja it finds on
    # PATH, and make test64 has MAKE=/usr/bin/make in its environment ("Cannot
    # find appropriate Ninja processor": cmake-aarch64, night-b7).
    (cd "$HOST" && PATH="$HOST_NINJA:$PATH" MAKE="$HOST_NINJA/ninja" CC=clang CXX=clang++ "$SRC/bootstrap-configure" --generator=Ninja > configure.log 2>&1) \
        || { tail -20 "$HOST/configure.log" >&2; echo "build-cmake: the bootstrap's configuration failed ($HOST/configure.log)" >&2; exit 1; }
fi
exec 9>&-

# 3. The same build, for TheTaaJ.
python3 -I - "$HOST" "$OUT" "$CFLAGS -std=gnu11 -D__TAAJ__ -w" \
    "$CXXFLAGS -std=c++17 -w -DCMAKE_TAAJ_DATA_DIR=\\\"/share/cmake-${VERSION%.*}\\\"" \
    "$LDFLAGS" "$LIBCXX_A $LIBC_A" <<'PYTHON'
import os, re, shutil, sys
host, out, cflags, cxxflags, ldflags, libs = sys.argv[1:7]
made = os.path.join(host, 'Bootstrap.cmk')
for name in ['cmConfigure.h', 'cmVersionConfig.h', 'cmThirdParty.h', 'cmSTL.hxx']:
    shutil.copy(os.path.join(made, name), out)
shutil.copytree(os.path.join(made, 'cmsys'), os.path.join(out, 'cmsys'), dirs_exist_ok=True)
# libc++ has no <ext/stdio_filebuf.h> (libstdc++'s, which the host has).
path = os.path.join(out, 'cmsys', 'Configure.hxx')
text = open(path).read()
text, n = re.subn(r'(#define cmsys_CXX_HAS_EXT_STDIO_FILEBUF_H\s*\\\s*)[01]', r'\g<1>0', text)
assert n == 1, 'Configure.hxx has changed'
open(path, 'w').write(text)
text = open(os.path.join(made, 'build.ninja')).read().replace(os.path.abspath(made), os.path.abspath(out))
lines = []
for line in text.splitlines():
    if line.startswith('cc = ') or line.startswith('cxx = '):
        line = line.split(' = ')[0] + ' = clang'
    elif line.startswith('cflags = '):
        line = 'cflags = ' + cflags + ' ' + line[len('cflags = '):]
    elif line.startswith('cxxflags = '):
        line = 'cxxflags = ' + cxxflags + ' ' + line[len('cxxflags = '):]
    elif line.startswith('ldflags = '):
        line = 'ldflags = ' + ldflags
    elif line.strip().startswith('command = $cxx $ldflags'):
        line = '  command = ld.lld $ldflags $in $libs -o $out'
    elif line.strip().startswith('libs = '):
        line = '  libs = ' + libs
    elif line.startswith('rule rebuild_cache') or line.startswith('build build.ninja') or \
            ('bootstrap' in line and 'command = cd' in line) or line.strip() == 'generator = 1':
        line = '# ' + line  # the bootstrap's own re-run: not here
    elif '-DKWSYS_CXX_HAS_SETENV=' in line or '-DKWSYS_CXX_HAS_UNSETENV=' in line:
        line = re.sub(r'-DKWSYS_CXX_HAS_(UN)?SETENV=0', r'-DKWSYS_CXX_HAS_\1SETENV=1', line)
    lines.append(line)
open(os.path.join(out, 'build.ninja.new'), 'w').write('\n'.join(lines) + '\n')
PYTHON
cmp -s "$OUT/build.ninja.new" "$OUT/build.ninja" 2>/dev/null && rm -f "$OUT/build.ninja.new" || mv "$OUT/build.ninja.new" "$OUT/build.ninja"
echo "  CMAKE   cmake $VERSION ($ARCH)"
"$HOST_NINJA/ninja" -C "$OUT" -j"${JOBS:-4}" cmake > "$OUT/build.log" 2>&1 \
    || { grep -E 'error|FAILED' "$OUT/build.log" | head -30 >&2; echo "build-cmake: cmake did not build (all of it: $OUT/build.log)" >&2; exit 1; }
echo "  CMAKE   $OUT/cmake ($(wc -c < "$OUT/cmake") bytes)"
