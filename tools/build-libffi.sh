#!/bin/sh
# build-libffi.sh - libffi (ports/libffi, webkit-1: calls to C functions
# described at run time, for GObject's generic marshaller, which GLib
# cannot be built without) as a static library for TheTaaJ, and its boot
# test.
#
#   usage: build-libffi.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release, patched), OUT/obj,
#            and the results: OUT/include (ffi.h, ffitarget.h),
#            OUT/lib/libffi.a, OUT/lib/pkgconfig/libffi.pc,
#            OUT/libffi-test (ports/libffi/libffi-test.c) and its disk's
#            file, OUT/testdata/ffi-calls: upstream's ffi_call tests
#            (testsuite/libffi.call, all but the ones making closures)
#            in one program, each by its number
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# The release (ports/libffi/UPSTREAM) is downloaded once into host-tools/
# and checked against its SHA-256 every time. Its configure is not run:
# fficonfig.h is ports/libffi/fficonfig.h, ffi.h is made from ffi.h.in
# here, and the sources configure.host names for the machine are
# compiled one by one: prep_cif.c, types.c, raw_api.c, closures.c and
# tramp.c, with x86's ffi64.c, unix64.S, ffiw64.c and win64.S (ffi64.c
# calls the EFI64 ABI's code) or AArch64's ffi.c and sysv.S. Not built:
# java_raw_api.c (deprecated; nothing uses it) and debug.c (FFI_DEBUG).
# ports/libffi/libffi.patch gives TheTaaJ static trampolines made with
# the jit handle, one way, and closures through them alone (__TAAJ__,
# defined for every compile here).
set -eu
PORT_NAME=libffi
. "$(dirname "$0")/port-common.sh"
port_args "$@"
command -v llvm-objcopy > /dev/null || port_fail "no llvm-objcopy on the host (sudo apt install llvm)"
command -v patch > /dev/null || port_fail "no patch on the host (sudo apt install patch)"

VERSION=3.8.3
SHA256=ec4eced49619165c5a18a66b00a0a501250e74eb1b0e7b6547c8beabf95a98e2
TARBALL=$PORT_ROOT/host-tools/libffi-$VERSION.tar.gz
port_fetch "$TARBALL" "https://github.com/libffi/libffi/releases/download/v$VERSION/libffi-$VERSION.tar.gz" "$SHA256" "libffi $VERSION's source"
PATCH=$PORT_ROOT/ports/libffi/libffi.patch
CONFIG=$PORT_ROOT/ports/libffi/fficonfig.h

case $ARCH in
    x86_64) TARGET=X86_64 DIR=x86 SOURCES="src/x86/ffi64.c src/x86/unix64.S src/x86/ffiw64.c src/x86/win64.S" ;;
    aarch64) TARGET=AARCH64 DIR=aarch64 SOURCES="src/aarch64/ffi.c src/aarch64/sysv.S" ;;
esac
SOURCES="src/prep_cif.c src/types.c src/raw_api.c src/closures.c src/tramp.c $SOURCES"

SRC=$OUT/src
find "$PORT_ROOT/libc/include" -name '*.h' > "$OUT/.taaj-headers" || port_fail "cannot list the C library's headers"
LC_ALL=C sort -o "$OUT/.taaj-headers" "$OUT/.taaj-headers"
{ echo "$VERSION $ARCH $CFLAGS $LDFLAGS $PORT_CC $TEST_CFLAGS $MAP" && clang --version &&
    cat "$0" "$PORT_ROOT/tools/port-common.sh" "$PATCH" "$CONFIG" &&
    while IFS= read -r header; do cat "$header" || port_fail "cannot read $header"; done < "$OUT/.taaj-headers" &&
    sha256sum "$LIBC_A"; } > "$OUT/.taaj-stamp-input" || port_fail "cannot read what the build depends on"
stamp=$(sha256sum < "$OUT/.taaj-stamp-input" | cut -d' ' -f1)
rm -f "$OUT/.taaj-stamp-input" "$OUT/.taaj-headers"
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ] || [ ! -f "$OUT/lib/libffi.a" ] ||
    [ ! -f "$OUT/testdata/ffi-calls" ]; then
    echo "build-libffi: building libffi $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$OUT/obj" "$OUT/include" "$OUT/lib" "$OUT/testdata" "$OUT/.taaj-stamp"
    : > "$OUT/warnings.log"
    mkdir -p "$SRC" "$OUT/obj" "$OUT/include" "$OUT/lib/pkgconfig" "$OUT/testdata"
    tar -xzf "$TARBALL" -C "$SRC" --strip-components=1
    patch -d "$SRC" -p1 --no-backup-if-mismatch < "$PATCH" > "$OUT/patch.log" 2>&1 \
        || { cat "$OUT/patch.log" >&2; port_fail "ports/libffi/libffi.patch does not apply"; }
    # ffi.h as configure would make it for this machine: long double
    # wider than double on both, no Apple trampoline table.
    sed -e "s/@VERSION@/$VERSION/g" -e "s/@TARGET@/$TARGET/g" -e 's/@HAVE_LONG_DOUBLE@/1/g' \
        -e 's/@FFI_EXEC_TRAMPOLINE_TABLE@/0/g' -e "s/@FFI_VERSION_STRING@/$VERSION/g" -e 's/@FFI_VERSION_NUMBER@/30803/g' \
        "$SRC/include/ffi.h.in" > "$OUT/include/ffi.h"
    ! grep -q '@[A-Z_]*@' "$OUT/include/ffi.h" || port_fail "ffi.h.in has a substitution this script does not make"
    cp "$SRC/src/$DIR/ffitarget.h" "$OUT/include/"
    FFI_FLAGS="-D__TAAJ__ -I $PORT_ROOT/ports/libffi -I $OUT/include -I $SRC/include -I $SRC/src/$DIR"
    objects=
    for source in $SOURCES; do
        object=$OUT/obj/$(echo "$source" | tr / _).o
        # shellcheck disable=SC2086
        port_compile "$SRC/$source" "$object" $FFI_FLAGS
        objects="$objects $object"
    done
    # shellcheck disable=SC2086
    port_archive "$OUT/lib/libffi.a" $objects
    # TheTaaJ's arms, and nothing of Linux's, in the library: no
    # temporary file, no /proc, no dlmalloc arena.
    syms=$(llvm-nm "$OUT/lib/libffi.a" 2> /dev/null) || port_fail "cannot read libffi.a's symbols"
    for wanted in ffi_tramp_arch trampoline_code_table ffi_closure_alloc ffi_call ffi_prep_cif_var; do
        echo "$syms" | grep -q " [TtDdRr] $wanted\$" || port_fail "libffi.a lacks $wanted"
    done
    for unwanted in open_temp_exec_file dlmalloc mkostemp memfd_create pthread_atfork; do
        ! echo "$syms" | grep -q "$unwanted" || port_fail "libffi.a has $unwanted: a Linux path was compiled"
    done
    {
        echo "prefix=$OUT"
        echo "libdir=\${prefix}/lib"
        echo "includedir=\${prefix}/include"
        echo
        echo "Name: libffi"
        echo "Description: Library supporting Foreign Function Interfaces"
        echo "Version: $VERSION"
        echo "Libs: -L\${libdir} -lffi"
        echo "Cflags: -I\${includedir}"
    } > "$OUT/lib/pkgconfig/libffi.pc"

    # Upstream's ffi_call tests, in one program: each test's main
    # renamed ffi_call_test_N and every other symbol of its object made
    # local, so the tests' own helpers cannot meet. The ones making
    # closures are left out: a test program is given no jit, so they
    # would only find closures refused, which libffi-test.c checks
    # itself. Upstream's code: its warnings are logged, not errors.
    CALLS=$SRC/testsuite/libffi.call
    list=$(cd "$CALLS" && grep -L -e ffi_closure -e ffi_prep_closure -e ffi_go_closure -e ffi_call_go ./*.c | sed 's|^\./||' | LC_ALL=C sort)
    [ "$(echo "$list" | wc -l)" = 100 ] || port_fail "the release has not the 100 ffi_call tests without closures this script expects"
    mkdir -p "$OUT/obj/calls"
    n=0
    : > "$OUT/obj/calls/table.c"
    for test in $list; do
        n=$((n + 1))
        clang $CFLAGS $MAP -w -Dmain=ffi_call_test_$n -I "$OUT/include" -I "$CALLS" -I "$PORT_ROOT/ports/libffi" -I "$SRC/include" -I "$SRC/src/$DIR" \
            -c "$CALLS/$test" -o "$OUT/obj/calls/$n.o" || port_fail "upstream's $test did not compile"
        llvm-objcopy --keep-global-symbol=ffi_call_test_$n "$OUT/obj/calls/$n.o" || port_fail "cannot localise $test's symbols"
        echo "int ffi_call_test_$n(void);" >> "$OUT/obj/calls/table.c"
    done
    {
        echo "#include <stdio.h>"
        echo "#include <stdlib.h>"
        echo "static int (*const tests[])(void) = {"
        i=0
        while [ $i -lt $n ]; do i=$((i + 1)); echo "    ffi_call_test_$i,"; done
        echo "};"
        echo "static const char *const names[] = {"
        for test in $list; do echo "    \"$test\","; done
        echo "};"
        echo "int main(int argc, char **argv) {"
        # (printf, not echo: sh's echo would turn the backslashes into a
        # newline.)
        printf '%s\n' "    if (argc == 2 && argv[1][0] == 'n') { printf(\"%d\\n\", (int)(sizeof tests / sizeof tests[0])); return 0; }"
        echo "    int i = argc == 2 ? atoi(argv[1]) : 0;"
        echo "    if (i < 1 || i > (int)(sizeof tests / sizeof tests[0])) return 2;"
        printf '%s\n' "    printf(\"ffi-calls: %s\\n\", names[i - 1]);"
        echo "    return tests[i - 1]();"
        echo "}"
    } >> "$OUT/obj/calls/table.c"
    clang $CFLAGS $MAP -c "$OUT/obj/calls/table.c" -o "$OUT/obj/calls/table.o" || port_fail "the tests' table did not compile"
    i=0
    callobjs=
    while [ $i -lt $n ]; do i=$((i + 1)); callobjs="$callobjs $OUT/obj/calls/$i.o"; done
    # shellcheck disable=SC2086
    port_link "$OUT/testdata/ffi-calls" "$OUT/obj/calls/table.o" $callobjs "$OUT/lib/libffi.a"
    cp "$SRC/LICENSE" "$OUT/testdata/LICENSE"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

TOBJ=$OUT/obj
TEST=$PORT_ROOT/ports/libffi/libffi-test.c
if [ ! -f "$TOBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$TOBJ/test.o")" ]; then
    echo "  CC      libffi-test.c ($ARCH)"
    clang $TEST_CFLAGS $MAP -I "$OUT/include" -I "$PORT_ROOT/tools" -c "$TEST" -o "$TOBJ/test.o" \
        || port_fail "libffi-test.c did not compile"
fi
port_link "$OUT/libffi-test" "$TOBJ/test.o" "$OUT/lib/libffi.a"
echo "build-libffi: $OUT/lib/libffi.a ($(wc -c < "$OUT/lib/libffi.a") bytes), $OUT/libffi-test ($(wc -c < "$OUT/libffi-test") bytes)"
