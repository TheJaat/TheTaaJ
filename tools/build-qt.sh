#!/bin/sh
# build-qt.sh - Qt 6.8.3's qtbase (ports/qt, K275, qt-1) for TheTaaJ:
# QtCore, QtGui and QtWidgets as static libraries, with what qtbase
# bundles; then TheTaaJ's platform plugin and the widgets demo on it.
#
#   usage: build-qt.sh ARCH OUT CFLAGS CXXFLAGS LDFLAGS LIBCXX_A LIBC_A
#
#   ARCH      x86_64
#   OUT       where this CPU's Qt is built: OUT/build is Qt's build tree
#             (removed once installed), OUT/qt the installed Qt - its
#             static libraries, headers, CMake packages and mkspec -
#             which programs and the platform plugin are built against;
#             the source and the host's tools are kept beside it, in OUT/..
#   CFLAGS    the Makefile's TAAJ_CFLAGS
#   CXXFLAGS  its TAAJ_CXXFLAGS
#   LDFLAGS   its TAAJ_CXX_LDFLAGS (for ld.lld)
#   LIBCXX_A  the C++ port's libc++.a for ARCH, LIBC_A the C library
#
# Qt cross-compiles in two halves (the user chose Qt 6 first, 6.8 LTS,
# static, on 2026-12-26; 6.8.3 is the 6.8 series' last open-source
# release):
#
#   1. The release's qtbase, downloaded once into host-tools/ (git
#      ignores it) and checked against its SHA-256, is unpacked into
#      OUT/.. and changed by ports/qt/qtbase-taaj.patch (Q_OS_TAAJ, the
#      mkspec taaj-clang, and what TheTaaJ's C library lacks).
#   2. Qt for the host - QtCore and its tools only: moc, rcc, uic,
#      qlalr, qvkgen, syncqt, qtpaths - built by the host's compiler and
#      CMake with a host ninja (ports/ninja), installed into OUT/../host.
#      A cross build of Qt runs these on the build machine
#      (QT_HOST_PATH).
#   3. qtbase for TheTaaJ: OUT/toolchain.cmake says CMAKE_SYSTEM_NAME
#      TheTaaJ (ports/qt/cmake/Platform/TheTaaJ.cmake), TheTaaJ's
#      compilers and flags, ld.lld with libc++ and the C library, the
#      host's llvm-ar. Core, Gui and Widgets, static, with the bundled
#      FreeType, HarfBuzz, libpng, PCRE2 and zlib (nothing of the
#      host's: each -qt-* or off), no OpenGL, Vulkan, D-Bus, ICU, GLib,
#      network, SQL, XML, printing, tests or examples. Off for what
#      TheTaaJ has not: QLibrary (static: no plugin is loaded from a
#      file, and libc's elf.h has no Elf64_Ehdr for Qt's ELF reader),
#      QProcess (it forks; TheTaaJ starts programs with posix_spawn
#      only), the *64 large-file names (off_t is 64 bits already).
#      qtbase's own minimal and offscreen platform plugins are built
#      (small, unused); "taaj" is Qt's default platform
#      (QT_QPA_DEFAULT_PLATFORM), the plugin in ports/qt/qpa. Installed
#      into OUT/qt (~85 MB), and Qt's build tree (~1 GB) removed.
#   4. TheTaaJ's own half (ports/qt/CMakeLists.txt), built against the
#      installed Qt with the same toolchain: the platform plugin
#      (ports/qt/qpa, a static library) and qtdemo, linked with it -
#      OUT/qtdemo (~15 MB).
#
# A new patch, or a change to this script, unpacks the release again
# (the host's tools are kept: the patch is TheTaaJ's side only); a
# newer C library, or other flags, configures Qt for TheTaaJ again.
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
plain() { # flags without -std=, -Werror and the warnings: Qt chooses each target's standard
    for word in $1; do
        case $word in -std=* | -Werror | -Wall | -Wextra) ;; *) printf '%s ' "$word" ;; esac
    done
}
ARCH=$1
OUT=$2
CFLAGS=$(absolute "$3")
CXXFLAGS=$(absolute "$4")
LDFLAGS=$(absolute "$5")
LIBCXX_A=$(cd "$(dirname "$6")" && pwd)/$(basename "$6")
LIBC_A=$(cd "$(dirname "$7")" && pwd)/$(basename "$7")
PORT=$ROOT/ports/qt
VERSION=6.8.3
SHA256=56001b905601bb9023d399f3ba780d7fa940f3e4861e496a7c490331f49e0b80
NAME=qtbase-everywhere-src-$VERSION
TARBALL=$ROOT/host-tools/$NAME.tar.xz
JOBS=${JOBS:-6}

case $ARCH in
    x86_64) ;;
    *) echo "build-qt: no such machine: $ARCH (x86_64; AArch64 once x86_64 runs)" >&2; exit 2 ;;
esac
LLVM_AR=$(command -v llvm-ar) || { echo "build-qt: no llvm-ar on the host (sudo apt install llvm)" >&2; exit 1; }
LLVM_RANLIB=$(command -v llvm-ranlib) || { echo "build-qt: no llvm-ranlib on the host (sudo apt install llvm)" >&2; exit 1; }
HOST_CMAKE=$(command -v cmake) || { echo "build-qt: no cmake on the host (sudo apt install cmake; 3.22 or later)" >&2; exit 1; }
# The host's own compilers for the host's Qt: the system's, not the
# LLVM 23 the Makefile puts first on PATH (it has no libstdc++ setup of
# its own to trust, and the host's half needs nothing of 23's).
HOST_CC=${HOST_CC:-/usr/bin/cc}
HOST_CXX=${HOST_CXX:-/usr/bin/c++}
[ -x "$HOST_CXX" ] || { echo "build-qt: no C++ compiler for the host at $HOST_CXX (sudo apt install g++)" >&2; exit 1; }

mkdir -p "$ROOT/host-tools" "$OUT"
OUT=$(cd "$OUT" && pwd)
TOP=$(dirname "$OUT")
SRC=$TOP/qtbase-$VERSION
# One build at a time, from the download to the last step: steps 3 and 4
# read the tree step 1 makes (and the port's files), which another build
# of the same tree would unpack again under them. Let go at the exit.
exec 9> "$TARBALL.lock"
flock 9
if [ ! -f "$TARBALL" ]; then
    echo "build-qt: downloading $NAME.tar.xz (48 MB)..."
    curl -sSfL -o "$TARBALL.part" "https://download.qt.io/archive/qt/6.8/$VERSION/submodules/$NAME.tar.xz" \
        || { echo "build-qt: the download failed" >&2; exit 1; }
    mv "$TARBALL.part" "$TARBALL"
fi
echo "$SHA256  $TARBALL" | sha256sum -c --quiet - \
    || { echo "build-qt: $TARBALL is not qtbase $VERSION's source (its SHA-256 differs); remove it to download again" >&2; exit 1; }

# 1. The source, changed for TheTaaJ.
stamp=$(cat "$PORT/qtbase-taaj.patch" "$0" | sha256sum | cut -d' ' -f1)
if [ ! -f "$SRC/.taaj-stamp" ] || [ "$(cat "$SRC/.taaj-stamp")" != "$stamp" ]; then
    echo "build-qt: making the tree in $SRC..."
    rm -rf "$SRC" "$TOP/host-build"
    mkdir -p "$SRC"
    tar -xJf "$TARBALL" -C "$SRC" --strip-components=1
    patch -p1 -s -d "$SRC" < "$PORT/qtbase-taaj.patch"
    echo "$stamp" > "$SRC/.taaj-stamp"
fi

# 2. Qt's tools, for the host.
HOST_NINJA=$TOP/host-ninja
if [ ! -x "$HOST_NINJA/ninja" ]; then
    echo "  NINJA   ninja for the host (ports/ninja)"
    mkdir -p "$HOST_NINJA"
    for source in "$ROOT"/ports/ninja/*.cc; do
        "$HOST_CXX" -std=c++17 -O1 -DUSE_PPOLL -DNINJA_PYTHON=\"python3\" -w -c "$source" \
            -o "$HOST_NINJA/$(basename "$source" .cc).o" || exit 1
    done
    "$HOST_CXX" "$HOST_NINJA"/*.o -o "$HOST_NINJA/ninja"
    rm -f "$HOST_NINJA"/*.o
fi
HOST=$TOP/host
# Kept across new patches: they change TheTaaJ's side only (__TAAJ__,
# the mkspec), never what the host builds. A new release builds it again.
if [ ! -x "$HOST/libexec/moc" ] || [ "$(cat "$HOST/.taaj-version" 2>/dev/null)" != "$VERSION" ]; then
    echo "  QT      Qt $VERSION's tools, for the host (moc, rcc, uic, ...)"
    rm -rf "$TOP/host-build" "$HOST"
    mkdir -p "$TOP/host-build"
    (cd "$TOP/host-build" && "$HOST_CMAKE" -G Ninja -DCMAKE_MAKE_PROGRAM="$HOST_NINJA/ninja" \
        -DCMAKE_C_COMPILER="$HOST_CC" -DCMAKE_CXX_COMPILER="$HOST_CXX" \
        -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$HOST" -DBUILD_SHARED_LIBS=OFF \
        -DQT_BUILD_EXAMPLES=OFF -DQT_BUILD_TESTS=OFF -DQT_BUILD_BENCHMARKS=OFF \
        -DFEATURE_gui=OFF -DFEATURE_widgets=OFF -DFEATURE_network=OFF -DFEATURE_sql=OFF \
        -DFEATURE_testlib=OFF -DFEATURE_xml=OFF -DFEATURE_dbus=OFF -DFEATURE_concurrent=OFF \
        -DFEATURE_printsupport=OFF -DFEATURE_opengl=OFF -DFEATURE_icu=OFF -DFEATURE_glib=OFF \
        -DFEATURE_system_pcre2=OFF -DFEATURE_system_zlib=OFF -DFEATURE_zstd=OFF \
        -DFEATURE_backtrace=OFF -DFEATURE_journald=OFF -DFEATURE_libudev=OFF \
        "$SRC" > configure.log 2>&1) \
        || { grep -A8 'CMake Error' "$TOP/host-build/configure.log" | head -30 >&2; echo "build-qt: the host's configuration failed ($TOP/host-build/configure.log)" >&2; exit 1; }
    "$HOST_NINJA/ninja" -C "$TOP/host-build" -j"$JOBS" > "$TOP/host-build/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$TOP/host-build/build.log" | head -20 >&2; echo "build-qt: the host's Qt did not build ($TOP/host-build/build.log)" >&2; exit 1; }
    "$HOST_NINJA/ninja" -C "$TOP/host-build" install > "$TOP/host-build/install.log" 2>&1 \
        || { tail -20 "$TOP/host-build/install.log" >&2; echo "build-qt: the host's Qt did not install" >&2; exit 1; }
    echo "$VERSION" > "$HOST/.taaj-version"
    rm -rf "$TOP/host-build"
fi

# 3. qtbase for TheTaaJ.
{
    echo "# TheTaaJ ($ARCH), for Qt's build: tools/build-qt.sh writes this."
    echo "list(APPEND CMAKE_MODULE_PATH $PORT/cmake)"
    echo "set(CMAKE_SYSTEM_NAME TheTaaJ)"
    echo "set(CMAKE_SYSTEM_PROCESSOR $ARCH)"
    echo "set(CMAKE_C_COMPILER clang)"
    echo "set(CMAKE_CXX_COMPILER clang++)"
    echo "set(CMAKE_C_FLAGS_INIT \"$(plain "$CFLAGS")-D__TAAJ__ -w\")"
    echo "set(CMAKE_CXX_FLAGS_INIT \"$(plain "$CXXFLAGS")-w\")"
    echo "set(CMAKE_AR $LLVM_AR)"
    echo "set(CMAKE_RANLIB $LLVM_RANLIB)"
    echo "set(CMAKE_C_LINK_EXECUTABLE \"ld.lld ${LDFLAGS}<LINK_FLAGS> <OBJECTS> -o <TARGET> --start-group <LINK_LIBRARIES> $LIBCXX_A $LIBC_A --end-group\")"
    echo "set(CMAKE_CXX_LINK_EXECUTABLE \"\${CMAKE_C_LINK_EXECUTABLE}\")"
    echo "# Nothing of the host's: no library, header or package is looked for"
    echo "# but in a root that does not exist. Programs (the host's tools) are."
    echo "set(CMAKE_FIND_ROOT_PATH $OUT/no-root)"
    echo "set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)"
    echo "set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)"
    echo "set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)"
    echo "set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE ONLY)"
} > "$OUT/toolchain.cmake.new"
BUILD=$OUT/build
INSTALL=$OUT/qt
if ! cmp -s "$OUT/toolchain.cmake.new" "$OUT/toolchain.cmake" || [ ! -f "$INSTALL/.taaj-stamp" ] \
    || [ "$(cat "$INSTALL/.taaj-stamp")" != "$stamp" ] || [ "$LIBC_A" -nt "$INSTALL/.taaj-stamp" ]; then
    mv "$OUT/toolchain.cmake.new" "$OUT/toolchain.cmake"
    echo "  QT      configuring qtbase $VERSION for TheTaaJ ($ARCH)"
    rm -rf "$BUILD" "$INSTALL"
    mkdir -p "$BUILD"
    (cd "$BUILD" && "$HOST_CMAKE" -G Ninja -DCMAKE_MAKE_PROGRAM="$HOST_NINJA/ninja" \
        -DCMAKE_TOOLCHAIN_FILE="$OUT/toolchain.cmake" -DQT_HOST_PATH="$HOST" \
        -DQT_QMAKE_TARGET_MKSPEC=taaj-clang \
        -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$INSTALL" -DBUILD_SHARED_LIBS=OFF \
        -DQT_BUILD_EXAMPLES=OFF -DQT_BUILD_TESTS=OFF -DQT_BUILD_BENCHMARKS=OFF \
        -DFEATURE_gui=ON -DFEATURE_widgets=ON \
        -DFEATURE_network=OFF -DFEATURE_sql=OFF -DFEATURE_testlib=OFF -DFEATURE_xml=OFF \
        -DFEATURE_dbus=OFF -DFEATURE_concurrent=OFF -DFEATURE_printsupport=OFF \
        -DINPUT_opengl=no -DFEATURE_vulkan=OFF -DFEATURE_egl=OFF -DFEATURE_icu=OFF -DFEATURE_glib=OFF \
        -DFEATURE_xcb=OFF -DFEATURE_xlib=OFF -DFEATURE_wayland=OFF -DFEATURE_linuxfb=OFF -DFEATURE_vnc=OFF \
        -DFEATURE_eglfs=OFF -DFEATURE_directfb=OFF -DFEATURE_kms=OFF -DFEATURE_evdev=OFF \
        -DFEATURE_libinput=OFF -DFEATURE_tslib=OFF -DFEATURE_mtdev=OFF -DFEATURE_xkbcommon=OFF \
        -DFEATURE_fontconfig=OFF -DFEATURE_system_freetype=OFF -DFEATURE_freetype=ON \
        -DFEATURE_harfbuzz=ON -DFEATURE_system_harfbuzz=OFF -DFEATURE_png=ON -DFEATURE_system_png=OFF \
        -DFEATURE_jpeg=OFF -DFEATURE_gif=ON -DFEATURE_ico=ON \
        -DFEATURE_system_pcre2=OFF -DFEATURE_system_zlib=OFF -DFEATURE_zstd=OFF \
        -DFEATURE_backtrace=OFF -DFEATURE_journald=OFF -DFEATURE_libudev=OFF -DFEATURE_sessionmanager=OFF \
        -DFEATURE_cups=OFF -DFEATURE_openssl=OFF -DFEATURE_androiddeployqt=OFF \
        -DFEATURE_library=OFF -DFEATURE_largefile=OFF -DFEATURE_process=OFF \
        -DQT_QPA_DEFAULT_PLATFORM=taaj \
        "$SRC" > configure.log 2>&1) \
        || { grep -A8 'CMake Error' "$BUILD/configure.log" | head -40 >&2; echo "build-qt: Qt's configuration failed ($BUILD/configure.log)" >&2; exit 1; }
    echo "  QT      qtbase $VERSION: QtCore, QtGui, QtWidgets ($ARCH)"
    "$HOST_NINJA/ninja" -C "$BUILD" -j"$JOBS" > "$OUT/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$OUT/build.log" | head -40 >&2; echo "build-qt: qtbase did not build (all of it: $OUT/build.log)" >&2; exit 1; }
    "$HOST_NINJA/ninja" -C "$BUILD" install > "$OUT/install.log" 2>&1 \
        || { tail -20 "$OUT/install.log" >&2; echo "build-qt: qtbase did not install ($OUT/install.log)" >&2; exit 1; }
    echo "$stamp" > "$INSTALL/.taaj-stamp"
    rm -rf "$BUILD"
else
    rm -f "$OUT/toolchain.cmake.new"
fi
echo "  QT      $INSTALL: $(ls "$INSTALL"/lib/libQt6*.a | wc -l) static libraries ($(du -sh "$INSTALL/lib" | cut -f1))"

# 4. TheTaaJ's own half (ports/qt/CMakeLists.txt): the platform plugin
# (ports/qt/qpa) and the widgets demo, built against the installed Qt
# with the same toolchain - configured again when the Qt under it is new.
APPS=$OUT/apps
# The same toolchain, its root the installed Qt: packages are found
# there and nowhere else.
{
    echo "# TheTaaJ ($ARCH), for programs built with its Qt: tools/build-qt.sh writes this."
    echo "include($OUT/toolchain.cmake)"
    echo "set(CMAKE_FIND_ROOT_PATH $INSTALL)"
    echo "# Qt's packages ask for -lm: the maths are in TheTaaJ's libc.a."
    echo "set(CMAKE_EXE_LINKER_FLAGS_INIT \"-L$OUT/no-libm\")"
} > "$OUT/apps-toolchain.cmake"
# An empty libm.a: what Qt's link interface names as -lm is libc's.
mkdir -p "$OUT/no-libm"
[ -f "$OUT/no-libm/libm.a" ] || "$LLVM_AR" rcs "$OUT/no-libm/libm.a"
if [ ! -f "$APPS/build.ninja" ] || [ "$INSTALL/.taaj-stamp" -nt "$APPS/build.ninja" ]; then
    echo "  QT      configuring the platform plugin and qtdemo ($ARCH)"
    rm -rf "$APPS"
    mkdir -p "$APPS"
    (cd "$APPS" && "$HOST_CMAKE" -G Ninja -DCMAKE_MAKE_PROGRAM="$HOST_NINJA/ninja" \
        -DCMAKE_TOOLCHAIN_FILE="$OUT/apps-toolchain.cmake" -DQT_HOST_PATH="$HOST" \
        -DCMAKE_PREFIX_PATH="$INSTALL" -DCMAKE_BUILD_TYPE=Release \
        "$PORT" > configure.log 2>&1) \
        || { grep -A8 'CMake Error' "$APPS/configure.log" | head -30 >&2; echo "build-qt: the plugin's configuration failed ($APPS/configure.log)" >&2; exit 1; }
fi
"$HOST_NINJA/ninja" -C "$APPS" -j"$JOBS" > "$APPS/build.log" 2>&1 \
    || { grep -E 'error|FAILED|undefined' "$APPS/build.log" | head -30 >&2; echo "build-qt: the plugin or qtdemo did not build ($APPS/build.log)" >&2; exit 1; }
cmp -s "$APPS/qtdemo" "$OUT/qtdemo" || cp "$APPS/qtdemo" "$OUT/qtdemo"
echo "  QT      $OUT/qtdemo ($(wc -c < "$OUT/qtdemo") bytes)"
