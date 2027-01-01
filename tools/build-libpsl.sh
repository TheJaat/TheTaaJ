#!/bin/sh
# build-libpsl.sh - libpsl (ports/libpsl, webkit-1: libsoup's public
# suffix decisions, for cookies and sites) as a static library for
# TheTaaJ, with the Public Suffix List built in, and its boot test.
#
#   usage: build-libpsl.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release, patched), OUT/list
#            (the pinned list and its tests), OUT/build (Meson's tree,
#            removed once installed), and the results:
#            OUT/include/libpsl.h, OUT/lib/libpsl.a, OUT/libpsl-test
#            (ports/libpsl/libpsl-test.c, its object in OUT/obj) and its
#            disk's files, OUT/testdata: public_suffix_list.dat and
#            tests.txt (the pinned list and its vectors), psl.dafsa and
#            psl_ascii.dafsa (made from it, for upstream's tests),
#            upstream/ (upstream's five tests, built for TheTaaJ) and
#            LICENSE
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# The release and the list (ports/libpsl/UPSTREAM) are downloaded once
# into host-tools/ and checked against their SHA-256 every time. The
# list is publicsuffix/list's public_suffix_list.dat at one commit
# (PSL_COMMIT), compiled into the library by upstream's psl-make-dafsa
# with the host's Python; the release's own prebuilt copy
# (src/suffixes_dafsa.h, an older list) is deleted first, or the
# compiler would take it. ports/libpsl/libpsl.patch (__TAAJ__, defined
# for every compile here): the library opens no file - psl_latest gives
# the built-in list, psl_load_file loads nothing, psl_builtin_outdated
# looks at nothing. ports/libpsl/libpsl-tests.patch lets upstream's tests
# open their files themselves. Built by its own Meson files with the
# host's Meson and Ninja and a cross file for TheTaaJ
# (tools/port-common.sh), release build, static, no IDNA library at run
# time (-Druntime=no: libsoup needs none), no distribution file, no
# documentation; upstream's tests are compiled here, with their files
# named relative to the test disk's top.
set -eu
PORT_NAME=libpsl
. "$(dirname "$0")/port-common.sh"
port_args "$@"
for tool in ninja meson patch python3 sha1sum llvm-nm llvm-strings; do
    command -v $tool > /dev/null || port_fail "no $tool on the host (sudo apt install ninja-build meson patch python3 llvm)"
done

VERSION=0.23.3
SHA256=93941f85a1e7bd593fa94f299233cb5dfc91cd144fd9a78a6ceb75001c5b03be
TARBALL=$PORT_ROOT/host-tools/libpsl-$VERSION.tar.gz
port_fetch "$TARBALL" "https://github.com/rockdaboot/libpsl/releases/download/$VERSION/libpsl-$VERSION.tar.gz" "$SHA256" \
    "libpsl $VERSION's source"
# The Public Suffix List at one commit of publicsuffix/list, and the
# time of that commit (the built-in data's time).
PSL_COMMIT=fb7b2f6c14cfb03225337305b59adbc9a0fadc1e
PSL_TIME=2026-12-23T14:21:45Z
LIST_SHA256=7ecd6f01abce58910eafb7c4c6995ef2110c2bb1c492e25744cc0c9f4546d041
TESTS_SHA256=61a3a502cf471d1a919d5e43c10e910023b0c4230e1db506f8e2ff0b47d2234e
LIST=$PORT_ROOT/host-tools/psl-$PSL_COMMIT-public_suffix_list.dat
TESTS=$PORT_ROOT/host-tools/psl-$PSL_COMMIT-tests.txt
port_fetch "$LIST" "https://raw.githubusercontent.com/publicsuffix/list/$PSL_COMMIT/public_suffix_list.dat" \
    "$LIST_SHA256" "the Public Suffix List at $PSL_COMMIT"
port_fetch "$TESTS" "https://raw.githubusercontent.com/publicsuffix/list/$PSL_COMMIT/tests/tests.txt" \
    "$TESTS_SHA256" "the Public Suffix List's tests at $PSL_COMMIT"
PATCH=$PORT_ROOT/ports/libpsl/libpsl.patch
TESTS_PATCH=$PORT_ROOT/ports/libpsl/libpsl-tests.patch
JOBS=${JOBS:-2}
UPSTREAM_TESTS="test-is-public test-is-public-all test-is-cookie-domain-acceptable test-is-public-builtin test-registrable-domain"

SRC=$OUT/src
BUILD=$OUT/build
headers=$(find "$PORT_ROOT/libc/include" -name '*.h' | LC_ALL=C sort)
# shellcheck disable=SC2086
stamp=$( (echo "$VERSION $PSL_COMMIT $PSL_TIME $LIST_SHA256 $TESTS_SHA256 $ARCH $CFLAGS $LDFLAGS $PORT_CC $TEST_CFLAGS $MAP" &&
    meson --version && ninja --version && clang --version && python3 --version &&
    cat "$0" "$PORT_ROOT/tools/port-common.sh" "$PORT_ROOT/ports/mesa/taaj-cc" "$PATCH" "$TESTS_PATCH" $headers &&
    sha256sum "$LIBC_A") | sha256sum | cut -d' ' -f1)
testdata_list() {
    (cd "$OUT/testdata" 2> /dev/null && find . -mindepth 1 \( -type f -exec sha256sum {} + -o -printf '%y %P\n' \)) \
        > "$OUT/.taaj-testdata-list" && LC_ALL=C sort "$OUT/.taaj-testdata-list"
}
if [ ! -f "$OUT/lib/libpsl.a" ] || [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ] ||
    [ ! -f "$OUT/.taaj-testdata" ] || [ "$(testdata_list)" != "$(cat "$OUT/.taaj-testdata")" ]; then
    echo "build-libpsl: building libpsl $VERSION for TheTaaJ ($ARCH), the list at $PSL_COMMIT..."
    rm -rf "$SRC" "$BUILD" "$OUT/list" "$OUT/include" "$OUT/lib" "$OUT/testdata" "$OUT/obj" "$OUT/.taaj-stamp" \
        "$OUT/.taaj-testdata"
    : > "$OUT/warnings.log"
    : > "$OUT/patch.log"
    mkdir -p "$SRC" "$OUT/list" "$OUT/testdata/upstream" "$OUT/obj/upstream"
    tar -xzf "$TARBALL" -C "$SRC" --strip-components=1
    for patch_file in "$PATCH" "$TESTS_PATCH"; do
        patch -d "$SRC" -p1 --fuzz=0 --no-backup-if-mismatch < "$patch_file" >> "$OUT/patch.log" 2>&1 \
            || { cat "$OUT/patch.log" >&2; port_fail "$(basename "$patch_file") does not apply"; }
    done
    # The release's prebuilt list: psl.c's #include "suffixes_dafsa.h"
    # finds it first, beside psl.c, before the one made from the pinned
    # list.
    rm -f "$SRC/src/suffixes_dafsa.h"
    # The list under its own name (the built-in data keeps the file's
    # name and time), its time the commit's.
    cp "$LIST" "$OUT/list/public_suffix_list.dat"
    cp "$TESTS" "$OUT/list/tests.txt"
    touch -d "$PSL_TIME" "$OUT/list/public_suffix_list.dat"
    CFLAGS="$CFLAGS -D__TAAJ__"
    port_meson_cross "$OUT/machine.ini"
    port_meson setup "$BUILD" "$SRC" --cross-file="$OUT/machine.ini" --prefix="$OUT" --libdir=lib --includedir=include \
        --buildtype=release --default-library=static --wrap-mode=nofallback -Db_staticpic=false \
        -Druntime=no -Dbuiltin=true -Dpsl_file="$OUT/list/public_suffix_list.dat" -Dpsl_distfile= \
        -Dpsl_testfile="$OUT/list/tests.txt" -Ddocs=false -Dtests=false \
        > "$OUT/configure.log" 2>&1 \
        || { tail -30 "$OUT/configure.log" >&2; port_fail "Meson's configuration failed ($OUT/configure.log)"; }
    grep -q "runtime *: *no" "$OUT/configure.log" || port_fail "Meson chose an IDNA library: -Druntime=no was not taken"
    python3 -I - "$BUILD/compile_commands.json" << 'EOF' || port_fail "a compile lacks -D__TAAJ__"
import json, shlex, sys
commands = json.load(open(sys.argv[1]))
bad = [c['file'] for c in commands if '-D__TAAJ__' not in shlex.split(c['command'])]
sys.exit(1 if bad or not commands else 0)
EOF
    nice ninja -C "$BUILD" -j"$JOBS" src/libpsl.a > "$OUT/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$OUT/build.log" | head -20 >&2; port_fail "the library did not build ($OUT/build.log)"; }
    grep -E 'warning:' "$OUT/build.log" >> "$OUT/warnings.log" || true
    # The built-in data is the pinned list's.
    list_sha1=$(sha1sum < "$OUT/list/public_suffix_list.dat" | cut -d' ' -f1)
    grep -q "_psl_sha1_checksum\[\] = \"$list_sha1\"" "$BUILD/src/suffixes_dafsa.h" \
        || port_fail "the built-in data is not the pinned list's"
    port_meson install -C "$BUILD" --no-rebuild --tags devel > "$OUT/install.log" 2>&1 \
        || { tail -20 "$OUT/install.log" >&2; port_fail "the library did not install"; }
    for wanted in lib/libpsl.a include/libpsl.h; do
        [ -f "$OUT/$wanted" ] || port_fail "the install made no $wanted"
    done
    rm -rf "$OUT/bin" "$OUT/share" "$OUT/lib/pkgconfig"
    llvm-strings "$OUT/lib/libpsl.a" | grep -qx "$list_sha1" || port_fail "libpsl.a does not hold the pinned list's SHA-1"
    syms=$(llvm-nm "$OUT/lib/libpsl.a" 2> /dev/null) || port_fail "cannot read libpsl.a's symbols"
    for wanted in psl_latest psl_builtin psl_is_public_suffix2 psl_registrable_domain psl_unregistrable_domain; do
        echo "$syms" | grep -q " T $wanted\$" || port_fail "libpsl.a lacks $wanted"
    done
    # It opens no file by name and reads no environment (psl_load_fp
    # reads a stream its caller opened).
    ! echo "$syms" | grep -qE ' U (getenv|secure_getenv|fopen|open|openat|stat|dlopen|popen|system)$' \
        || port_fail "libpsl.a opens files, reads the environment or runs programs: the patch's arms are missing"
    ! llvm-strings "$OUT/lib/libpsl.a" | grep -E '/home/|/usr/|/etc/' || port_fail "libpsl.a names a host path"

    # upstream's tests, their files named from the disk's top; with the
    # library's flags, not the port test's (they are upstream's code).
    for name in $UPSTREAM_TESTS common; do
        # shellcheck disable=SC2086
        clang $CFLAGS $MAP -DHAVE_CONFIG_H -I "$BUILD" -I "$OUT/include" -DSRCDIR='"."' \
            -DPSL_FILE='"public_suffix_list.dat"' -DPSL_TESTFILE='"tests.txt"' -DPSL_DAFSA='"psl.dafsa"' \
            -DPSL_ASCII_DAFSA='"psl_ascii.dafsa"' -c "$SRC/tests/$name.c" -o "$OUT/obj/upstream/$name.o" \
            2>> "$OUT/warnings.log" || { tail -20 "$OUT/warnings.log" >&2; port_fail "upstream's $name.c did not compile"; }
    done
    for name in $UPSTREAM_TESTS; do
        port_link "$OUT/testdata/upstream/$name" "$OUT/obj/upstream/$name.o" "$OUT/obj/upstream/common.o" "$OUT/lib/libpsl.a"
    done
    cp "$OUT/list/public_suffix_list.dat" "$OUT/list/tests.txt" "$OUT/testdata/"
    for kind in utf-8 ascii; do
        file=psl.dafsa
        [ $kind = utf-8 ] || file=psl_ascii.dafsa
        python3 -I "$SRC/src/psl-make-dafsa" --output-format=binary --encoding=$kind \
            "$OUT/list/public_suffix_list.dat" "$OUT/testdata/$file" > /dev/null \
            || port_fail "psl-make-dafsa did not make $file"
    done
    cp "$SRC/COPYING" "$OUT/testdata/LICENSE"
    rm -rf "$BUILD"
    testdata_list > "$OUT/.taaj-testdata"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

TOBJ=$OUT/obj
mkdir -p "$TOBJ"
TEST=$PORT_ROOT/ports/libpsl/libpsl-test.c
list_sha1=$(sha1sum < "$OUT/list/public_suffix_list.dat" | cut -d' ' -f1)
list_time=$(date -u -d "$PSL_TIME" +%s)
if [ ! -f "$TOBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$TOBJ/test.o")" ]; then
    echo "  CC      libpsl-test.c ($ARCH)"
    # shellcheck disable=SC2086
    clang $TEST_CFLAGS $MAP -I "$OUT/include" -I "$PORT_ROOT/tools" -DPSL_SHA1="\"$list_sha1\"" -DPSL_FILE_TIME="$list_time" \
        -c "$TEST" -o "$TOBJ/test.o" || port_fail "libpsl-test.c did not compile"
fi
port_link "$OUT/libpsl-test" "$TOBJ/test.o" "$OUT/lib/libpsl.a"
echo "build-libpsl: $OUT/lib/libpsl.a ($(wc -c < "$OUT/lib/libpsl.a") bytes), $OUT/libpsl-test ($(wc -c < "$OUT/libpsl-test") bytes)"
