#!/bin/sh
# build-pcre2.sh - PCRE2 (ports/pcre2, webkit-1: the regular expressions
# behind GLib's GRegex, which GLib cannot be built without) as a static
# library for TheTaaJ, and its boot test.
#
#   usage: build-pcre2.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release), OUT/build (Meson's
#            tree, removed once installed), and the results:
#            OUT/include (pcre2.h), OUT/lib/libpcre2-8.a,
#            OUT/lib/pkgconfig/libpcre2-8.pc, OUT/pcre2-test
#            (ports/pcre2/pcre2-test.c, its object in OUT/obj) and its
#            disk's files, OUT/testdata: upstream's test programs
#            pcre2test and pcre2posix_test, built for TheTaaJ, and the
#            test inputs and expected outputs upstream's RunTest gives
#            them
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# The release (ports/pcre2/UPSTREAM) is downloaded once into host-tools/
# and checked against its SHA-256 every time; it is built by its own
# Meson files with the host's Meson and Ninja and a cross file for
# TheTaaJ (tools/port-common.sh), release build, static, 8-bit code
# units only (GLib's), with Unicode and UTF-8. Off:
#   pcre2_support_jit          never: the JIT writes machine code at run
#                              time, and TheTaaJ gives that only through
#                              the jit handle, one way, to programs that
#                              ask for it; GRegex runs on the interpreter
#   pcre2_build_pcre2_16/32    GLib uses the 8-bit library alone
#   pcre2grep, libz, libbz2,   off: programs and their libraries, not the
#   libreadline, libedit       library
#   valgrind, fuzz support     off, as released
#   symvers, show_report       off (on as released: symbol versions are
#                              for shared libraries; the report is noise)
#   pcre2grep_support_jit      off, though pcre2grep is not built: no
#                              JIT setting anywhere in config.h
# The limits are upstream's defaults (match limit 10 000 000, depth the
# same, heap 20 000 000 KiB, parentheses nesting 250): GRegex sets none
# of its own, so a program's patterns get these. The POSIX wrapper
# library is built for upstream's test programs only and not kept.
# No download at configure time: --wrap-mode=nofallback, and the
# configure log must show no subproject run.
set -eu
PORT_NAME=pcre2
. "$(dirname "$0")/port-common.sh"
port_args "$@"
for tool in bzip2 ninja meson; do
    command -v $tool > /dev/null || port_fail "no $tool on the host (sudo apt install bzip2 ninja-build meson)"
done

VERSION=10.50
SHA256=7fab184d17d8f24f52deb4eb3782af7484541913cbc75295c5d292b1cf9e1a1d
TARBALL=$PORT_ROOT/host-tools/pcre2-$VERSION.tar.bz2
port_fetch "$TARBALL" "https://github.com/PCRE2Project/pcre2/releases/download/pcre2-$VERSION/pcre2-$VERSION.tar.bz2" "$SHA256" "PCRE2 $VERSION's source"
JOBS=${JOBS:-2}

# What config.h may say, all of it: the system's headers and functions
# Meson found (memfd_create and stdatomic.h are read only by the JIT,
# setrlimit by pcre2test's -S, realpath by pcre2grep), Unicode, the
# 8-bit library, LF newlines, the limits, and pcre2grep's settings
# (Meson writes them though pcre2grep is not built); never SUPPORT_JIT,
# nor anything of libz, libbz2, readline or valgrind.
CONFIG_EXPECTED="HAVE_ASSERT_H HAVE_ATTRIBUTE_UNINITIALIZED HAVE_BUILTIN_MUL_OVERFLOW HAVE_BUILTIN_UNREACHABLE HAVE_DIRENT_H
HAVE_MEMFD_CREATE HAVE_REALPATH HAVE_SETRLIMIT HAVE_STDATOMIC_H HAVE_SYS_STAT_H HAVE_SYS_TYPES_H HAVE_UNISTD_H HEAP_LIMIT LINK_SIZE
MATCH_LIMIT MATCH_LIMIT_DEPTH MAX_NAME_COUNT MAX_NAME_SIZE MAX_VARLOOKBEHIND NEWLINE_DEFAULT PARENS_NEST_LIMIT PCRE2GREP_BUFSIZE
PCRE2GREP_MAX_BUFSIZE PCRE2_EXPORT SUPPORT_PCRE2GREP_CALLOUT SUPPORT_PCRE2GREP_CALLOUT_FORK SUPPORT_PCRE2_8
SUPPORT_UNICODE"

SRC=$OUT/src
BUILD=$OUT/build
find "$PORT_ROOT/libc/include" -name '*.h' > "$OUT/.taaj-headers" || port_fail "cannot list the C library's headers"
LC_ALL=C sort -o "$OUT/.taaj-headers" "$OUT/.taaj-headers"
{ echo "$VERSION $ARCH $CFLAGS $LDFLAGS $PORT_CC $TEST_CFLAGS $MAP" && meson --version && ninja --version && clang --version &&
    cat "$0" "$PORT_ROOT/tools/port-common.sh" "$PORT_ROOT/ports/mesa/taaj-cc" &&
    while IFS= read -r header; do cat "$header" || port_fail "cannot read $header"; done < "$OUT/.taaj-headers" &&
    sha256sum "$LIBC_A"; } > "$OUT/.taaj-stamp-input" || port_fail "cannot read what the build depends on"
stamp=$(sha256sum < "$OUT/.taaj-stamp-input" | cut -d' ' -f1)
rm -f "$OUT/.taaj-stamp-input" "$OUT/.taaj-headers"
# The test disk's files as built (each entry's type and name, and each
# file's SHA-256): a tree partly deleted or changed is built again.
testdata_list() {
    (cd "$OUT/testdata" 2> /dev/null && find . -mindepth 1 \( -type f -exec sha256sum {} + -o -printf '%y %P\n' \)) \
        > "$OUT/.taaj-testdata-list" && LC_ALL=C sort "$OUT/.taaj-testdata-list"
}
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ] || [ ! -f "$OUT/.taaj-testdata" ] ||
    [ "$(testdata_list)" != "$(cat "$OUT/.taaj-testdata")" ]; then
    echo "build-pcre2: building PCRE2 $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$BUILD" "$OUT/testdata" "$OUT/include" "$OUT/lib" "$OUT/obj" "$OUT/.taaj-stamp" "$OUT/.taaj-testdata"
    : > "$OUT/warnings.log"
    mkdir -p "$SRC" "$OUT/testdata"
    tar -xjf "$TARBALL" -C "$SRC" --strip-components=1
    rm -rf "$SRC/subprojects"
    port_meson_cross "$OUT/machine.ini"
    port_meson setup "$BUILD" "$SRC" --cross-file="$OUT/machine.ini" --prefix="$OUT" --libdir=lib --includedir=include \
        --buildtype=release --default-library=static --wrap-mode=nofallback -Db_staticpic=false -Db_ndebug=true \
        -Dpcre2_build_pcre2_8=true -Dpcre2_build_pcre2_16=false -Dpcre2_build_pcre2_32=false \
        -Dpcre2_support_jit=disabled -Dpcre2_support_jit_sealloc=false -Dpcre2_support_unicode=true \
        -Dpcre2_build_pcre2grep=false -Dpcre2grep_support_jit=false -Dpcre2_build_tests=true -Dpcre2_support_libz=disabled -Dpcre2_support_libbz2=disabled \
        -Dpcre2_support_libreadline=disabled -Dpcre2_support_libedit=disabled -Dpcre2_support_valgrind=false \
        -Dpcre2_fuzz_support=false -Dpcre2_diff_fuzz_support=false -Dpcre2_symvers=false -Dpcre2_show_report=false \
        -Dpcre2_debug=disabled \
        > "$OUT/configure.log" 2>&1 \
        || { tail -30 "$OUT/configure.log" >&2; port_fail "Meson's configuration failed ($OUT/configure.log)"; }
    ! grep -q 'Executing subproject' "$OUT/configure.log" || port_fail "Meson ran a subproject ($OUT/configure.log)"
    defined=$(sed -n 's/^#define \([A-Z0-9_]*\).*/\1/p' "$BUILD/config.h" | sort | tr '\n' ' ')
    expected=$(echo $CONFIG_EXPECTED | tr ' ' '\n' | sort | tr '\n' ' ')
    [ "$defined" = "$expected" ] || port_fail "the build's config.h defines $defined; expected $expected ($OUT/configure.log)"
    nice ninja -C "$BUILD" -j"$JOBS" > "$OUT/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$OUT/build.log" | head -20 >&2; port_fail "the library did not build ($OUT/build.log)"; }
    grep -E 'warning:' "$OUT/build.log" >> "$OUT/warnings.log" || true
    ! grep -q 'SUPPORT_JIT' "$BUILD/compile_commands.json" || port_fail "a compile defines SUPPORT_JIT"
    port_meson install -C "$BUILD" > "$OUT/install.log" 2>&1 \
        || { tail -20 "$OUT/install.log" >&2; port_fail "the library did not install"; }
    [ -f "$OUT/lib/libpcre2-8.a" ] && [ -f "$OUT/lib/pkgconfig/libpcre2-8.pc" ] && [ -f "$OUT/include/pcre2.h" ] \
        || port_fail "the library, its pkg-config file or pcre2.h was not installed"
    # Upstream's test programs, for TheTaaJ, and the inputs and expected
    # outputs RunTest gives them for this build (8-bit, Unicode, no JIT:
    # tests 1, 2, 4-10, 14-16, 18-22 and 24-27, test 2's base tables,
    # test 3's locale data not, TheTaaJ having only the C locale).
    cp "$BUILD/pcre2test" "$BUILD/pcre2posix_test" "$OUT/testdata/"
    for n in 1 2 4 5 6 7 8 9 10 14 15 16 18 19 20 21 22 24 25 26 27; do
        cp "$SRC/testdata/testinput$n" "$OUT/testdata/" || port_fail "no testinput$n"
    done
    for name in 1 2 4 5 6 7 8-8-2 9 10 14-8 15 16 18 19 20 21 22-8 24 25 26 27; do
        cp "$SRC/testdata/testoutput$name" "$OUT/testdata/" || port_fail "no testoutput$name"
    done
    cp "$SRC/testdata/testbtables" "$SRC/testdata/testinputheap" "$OUT/testdata/"
    cp "$SRC/LICENCE.md" "$OUT/testdata/LICENCE.md"
    # Kept: the library, its header and pkg-config file; the POSIX
    # wrapper (used by the test programs only) and the rest not.
    rm -rf "$BUILD" "$OUT/lib/libpcre2-posix.a" "$OUT/lib/pkgconfig/libpcre2-posix.pc" "$OUT/include/pcre2posix.h" \
        "$OUT/share" "$OUT/bin" "$OUT/lib/cmake"
    testdata_list > "$OUT/.taaj-testdata"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

TOBJ=$OUT/obj
mkdir -p "$TOBJ"
TEST=$PORT_ROOT/ports/pcre2/pcre2-test.c
if [ ! -f "$TOBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$TOBJ/test.o")" ]; then
    echo "  CC      pcre2-test.c ($ARCH)"
    clang $TEST_CFLAGS $MAP -DPCRE2_STATIC -I "$OUT/include" -I "$PORT_ROOT/tools" -c "$TEST" -o "$TOBJ/test.o" \
        || port_fail "pcre2-test.c did not compile"
fi
port_link "$OUT/pcre2-test" "$TOBJ/test.o" "$OUT/lib/libpcre2-8.a"
echo "build-pcre2: $OUT/lib/libpcre2-8.a ($(wc -c < "$OUT/lib/libpcre2-8.a") bytes), $OUT/pcre2-test ($(wc -c < "$OUT/pcre2-test") bytes)"
