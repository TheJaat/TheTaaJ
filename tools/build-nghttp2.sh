#!/bin/sh
# build-nghttp2.sh - nghttp2 (ports/nghttp2, webkit-1: libsoup's HTTP/2)
# as a static library for TheTaaJ, and its boot test.
#
#   usage: build-nghttp2.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release), OUT/build (CMake's
#            tree, removed once installed), and the results:
#            OUT/include/nghttp2 (nghttp2.h, nghttp2ver.h),
#            OUT/lib/libnghttp2.a, OUT/nghttp2-test
#            (ports/nghttp2/nghttp2-test.c, its object in OUT/obj) and its
#            disk's files, OUT/testdata: upstream/main and
#            upstream/failmalloc (upstream's unit tests, built for
#            TheTaaJ) and LICENSE
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# The release (ports/nghttp2/UPSTREAM) is downloaded once into
# host-tools/ and checked against its SHA-256 every time. It is built
# unchanged, the library only (ENABLE_LIB_ONLY: no nghttp, nghttpd,
# nghttpx, h2load, HPACK tools or examples), by its own CMake files with
# the host's CMake and Ninja and a toolchain file for TheTaaJ
# (tools/port-common.sh), release build, static, no documentation;
# upstream's tests are built too (BUILD_TESTING, tests/main and
# tests/failmalloc) and go on the test disk. nghttp2's CMakeLists.txt
# keeps assertions in every build type (NDEBUG is taken out).
set -eu
PORT_NAME=nghttp2
. "$(dirname "$0")/port-common.sh"
port_args "$@"
for tool in cmake ninja xz llvm-nm llvm-strings; do
    command -v $tool > /dev/null || port_fail "no $tool on the host (sudo apt install cmake ninja-build xz-utils llvm)"
done
HOST_NINJA=$(command -v ninja)

VERSION=1.72.0
SHA256=19c0d906518f5bdd83d15a682380c5feada51af719ba80060d0d8b770ee7ef6e
TARBALL=$PORT_ROOT/host-tools/nghttp2-$VERSION.tar.xz
port_fetch "$TARBALL" "https://github.com/nghttp2/nghttp2/releases/download/v$VERSION/nghttp2-$VERSION.tar.xz" "$SHA256" \
    "nghttp2 $VERSION's source"
JOBS=${JOBS:-2}

SRC=$OUT/src
BUILD=$OUT/build
headers=$(find "$PORT_ROOT/libc/include" -name '*.h' | LC_ALL=C sort)
# shellcheck disable=SC2086
stamp=$( (echo "$VERSION $ARCH $CFLAGS $LDFLAGS $PORT_CC $TEST_CFLAGS $MAP" && cmake --version && ninja --version &&
    clang --version && cat "$0" "$PORT_ROOT/tools/port-common.sh" $headers && sha256sum "$LIBC_A") | sha256sum | cut -d' ' -f1)
testdata_list() {
    (cd "$OUT/testdata" 2> /dev/null && find . -mindepth 1 \( -type f -exec sha256sum {} + -o -printf '%y %P\n' \)) \
        > "$OUT/.taaj-testdata-list" && LC_ALL=C sort "$OUT/.taaj-testdata-list"
}
if [ ! -f "$OUT/lib/libnghttp2.a" ] || [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ] ||
    [ ! -f "$OUT/.taaj-testdata" ] || [ "$(testdata_list)" != "$(cat "$OUT/.taaj-testdata")" ]; then
    echo "build-nghttp2: building nghttp2 $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$BUILD" "$OUT/include" "$OUT/lib" "$OUT/testdata" "$OUT/obj" "$OUT/.taaj-stamp" "$OUT/.taaj-testdata"
    : > "$OUT/warnings.log"
    mkdir -p "$SRC" "$BUILD" "$OUT/testdata/upstream"
    tar -xJf "$TARBALL" -C "$SRC" --strip-components=1
    port_cmake_toolchain "$OUT/toolchain.cmake"
    (cd "$BUILD" && port_cmake -G Ninja -DCMAKE_MAKE_PROGRAM="$HOST_NINJA" \
        -DCMAKE_TOOLCHAIN_FILE="$OUT/toolchain.cmake" -DCMAKE_BUILD_TYPE=Release \
        -DCMAKE_INSTALL_PREFIX="$OUT" -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_INSTALL_INCLUDEDIR=include \
        -DENABLE_LIB_ONLY=ON -DBUILD_SHARED_LIBS=OFF -DBUILD_STATIC_LIBS=ON -DBUILD_TESTING=ON -DENABLE_FAILMALLOC=ON \
        -DENABLE_DOC=OFF -DENABLE_HTTP3=OFF -DWITH_LIBXML2=OFF -DWITH_JEMALLOC=OFF \
        "$SRC" > "$OUT/configure.log" 2>&1) \
        || { grep -A8 'CMake Error' "$OUT/configure.log" | head -30 >&2; port_fail "CMake's configuration failed ($OUT/configure.log)"; }
    nice "$HOST_NINJA" -C "$BUILD" -j"$JOBS" nghttp2_static main failmalloc > "$OUT/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$OUT/build.log" | head -20 >&2; port_fail "the library or its tests did not build ($OUT/build.log)"; }
    grep -E 'warning:' "$OUT/build.log" >> "$OUT/warnings.log" || true
    port_cmake --install "$BUILD" > "$OUT/install.log" 2>&1 \
        || { tail -20 "$OUT/install.log" >&2; port_fail "the library did not install"; }
    for wanted in lib/libnghttp2.a include/nghttp2/nghttp2.h include/nghttp2/nghttp2ver.h; do
        [ -f "$OUT/$wanted" ] || port_fail "the install made no $wanted"
    done
    grep -q "NGHTTP2_VERSION \"$VERSION\"" "$OUT/include/nghttp2/nghttp2ver.h" || port_fail "nghttp2ver.h is not $VERSION's"
    # The library and nothing else: no programs, no shared library.
    [ ! -e "$OUT/bin" ] || port_fail "the install made programs: ENABLE_LIB_ONLY is off"
    # What is kept: the library and its headers; libsoup is given OUT's
    # include and lib directories.
    rm -rf "$OUT/share" "$OUT/lib/pkgconfig" "$OUT/lib/cmake"
    syms=$(llvm-nm "$OUT/lib/libnghttp2.a" 2> /dev/null) || port_fail "cannot read libnghttp2.a's symbols"
    for wanted in nghttp2_session_client_new3 nghttp2_option_set_max_continuations nghttp2_hd_inflate_hd3; do
        echo "$syms" | grep -q " T $wanted\$" || port_fail "libnghttp2.a lacks $wanted"
    done
    # It reads no environment and opens no file.
    ! echo "$syms" | grep -qE ' U (getenv|secure_getenv|fopen|open|openat|dlopen|dlsym|popen|system)$' \
        || port_fail "libnghttp2.a reads the environment, opens files or runs programs"
    ! llvm-strings "$OUT/lib/libnghttp2.a" | grep -E '/home/|/usr/' || port_fail "libnghttp2.a names a host path"
    for test in main failmalloc; do
        [ -f "$BUILD/tests/$test" ] || port_fail "upstream's tests/$test was not built"
        cp "$BUILD/tests/$test" "$OUT/testdata/upstream/$test"
    done
    cp "$SRC/COPYING" "$OUT/testdata/LICENSE"
    rm -rf "$BUILD"
    testdata_list > "$OUT/.taaj-testdata"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

TOBJ=$OUT/obj
mkdir -p "$TOBJ"
TEST=$PORT_ROOT/ports/nghttp2/nghttp2-test.c
if [ ! -f "$TOBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$TOBJ/test.o")" ]; then
    echo "  CC      nghttp2-test.c ($ARCH)"
    # shellcheck disable=SC2086
    clang $TEST_CFLAGS $MAP -I "$OUT/include" -I "$PORT_ROOT/tools" -c "$TEST" -o "$TOBJ/test.o" \
        || port_fail "nghttp2-test.c did not compile"
fi
port_link "$OUT/nghttp2-test" "$TOBJ/test.o" "$OUT/lib/libnghttp2.a"
echo "build-nghttp2: $OUT/lib/libnghttp2.a ($(wc -c < "$OUT/lib/libnghttp2.a") bytes), $OUT/nghttp2-test ($(wc -c < "$OUT/nghttp2-test") bytes)"
