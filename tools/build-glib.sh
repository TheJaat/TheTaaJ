#!/bin/sh
# build-glib.sh - GLib (ports/glib, webkit-1: GLib, GObject, GIO and
# GModule, which WPE WebKit is written on) as static libraries for
# TheTaaJ, and its boot test.
#
#   usage: build-glib.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release, patched), OUT/build
#            (Meson's tree, removed once installed), and the results:
#            OUT/include, OUT/lib/lib{glib,gobject,gio,gmodule,gthread}-2.0.a
#            (and gio's own libgiounix-2.0 headers), OUT/lib/pkgconfig,
#            OUT/glib-test (ports/glib/glib-test.c, its object in
#            OUT/obj) and its disk's files, OUT/testdata: upstream's
#            glib/tests and gobject/tests programs built for TheTaaJ
#            (the list below) with the files they read
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# The release (ports/glib/UPSTREAM) is downloaded once into host-tools/
# and checked against its SHA-256 every time, patched by
# ports/glib/glib.patch (__TAAJ__, defined for every compile here, and
# the host system `taaj` in Meson's files):
#   DNS records     g_resolver_lookup_records gives
#                   G_IO_ERROR_NOT_SUPPORTED, no arpa/nameser.h or
#                   resolv.h is looked for; names go through getaddrinfo
#   mounts          no mount table: empty lists, no fstab, no monitor
#                   and no poller, a timestamp that never changes
#   D-Bus           compiled (GIO cannot be built without it) but every
#                   bus address lookup is refused and dbus-launch never
#                   run: nothing connects to a bus
#   GIO modules     none is ever loaded from a file: no directory read,
#                   GIO_MODULE_DIR and GIO_EXTRA_MODULES ignored
#   spawning        no fork: every spawn by posix_spawn (PATH searched
#                   as the fork path does, addchdir, addclosefrom_np, a
#                   child watch to reap); a child_setup function refused
#   fd paths        g_unix_fd_query_path gives G_FILE_ERROR_NOSYS
# It is built by its own Meson files with the host's Meson and Ninja and
# a cross file for TheTaaJ (tools/port-common.sh), release build,
# static, on PCRE2 and libffi (their ports) and zlib (ports/zlib). Off:
# introspection, documentation, man pages, NLS (libintl's messages are
# the C library's: each its own translation), SELinux, xattr, libmount,
# dtrace, systemtap, sysprof, libelf, the fuzzers, installed tests.
# File monitoring has no backend on TheTaaJ, so GIO's own polling
# monitor is used. No download at configure time: --wrap-mode=nofallback,
# the wraps are removed, and the configure log must show no subproject
# but gvdb, whose source the release carries.
set -eu
PORT_NAME=glib
. "$(dirname "$0")/port-common.sh"
port_args "$@"
for tool in xz ninja meson patch python3; do
    command -v $tool > /dev/null || port_fail "no $tool on the host (sudo apt install xz-utils ninja-build meson patch python3)"
done

VERSION=2.90.3
SHA256=03210c169b2e5f122fd7e12070c7423f4fbf9139cecdeb9c6a11ef4d46773574
TARBALL=$PORT_ROOT/host-tools/glib-$VERSION.tar.xz
port_fetch "$TARBALL" "https://download.gnome.org/sources/glib/2.90/glib-$VERSION.tar.xz" "$SHA256" "GLib $VERSION's source"
PATCH=$PORT_ROOT/ports/glib/glib.patch
PCRE2_DIR=$(port_sibling pcre2)
FFI_DIR=$(port_sibling libffi)
ZLIB_A=$(dirname "$LIBC_A")/libz.a
[ -f "$ZLIB_A" ] || port_fail "no zlib at $ZLIB_A (make zlib64 or zlib-aarch64)"
JOBS=${JOBS:-2}
# Upstream's test programs built for the boot test: every one of
# glib/tests/meson.build's and gobject/tests/meson.build's that builds
# for TheTaaJ, with their helper programs (the variants with their own
# sources or flags are built below). Left out: Windows's, the C and C++
# standard variants (the same tests, compiled again), constructor
# (shared libraries), gutils-user-database and messages-low-memory
# (preloaded libraries), and the Python tests.
GLIB_TESTS="array-test asyncqueue atomic base64 bitlock bookmarkfile bytes cache charset checksum collate completion cond
convert dataset date dir environment error fileutils guuid gvariant hash hmac hook hostutils io-channel-basic io-channel
keyfile list logging macros mainloop mappedfile mapping markup markup-parse markup-collect markup-escape markup-subparser
max-version memchunk mem-overflow monotonic-time mutex node once onceinit option-context option-argv0 overflow pathbuf
pattern print private protocol queue rand rcbox rec-mutex refcount refstring regex relation rwlock scannerapi search-utils
sequence shell slice slist sort spawn-multithreaded spawn-path-search spawn-singlethread spawn-test strfuncs string
strvbuilder testing testing-nonfatal test-printf thread thread-deprecated thread-pool timeout timer tree
types utf8-performance utf8-pointer utf8-private utf8-validate utf8-misc utils utils-isolated utils-unisolated unicode
unicode-encoding unicode-normalize uri 1bit-mutex 642026 autoptr include poll-fdset unix
assert-msg-test spawn-path-search-helper spawn-test-helper testing-helper test-spawn-echo"
GOBJECT_TESTS="notify-init notify-init2 custom-dispatch qdata basics-gobject boxed deftype deprecated-properties enums
max-version override param references basic-signals singleton threadtests dynamictests binding bindinggroup properties
properties-introspection reference flags value type closure closure-refcount object signal-handler ifaceproperties
signalgroup testing type-flags objects-refcount2 properties-refcount1 properties-refcount2 properties-refcount3
properties-refcount4 autoptr"

SRC=$OUT/src
BUILD=$OUT/build
find "$PORT_ROOT/libc/include" -name '*.h' > "$OUT/.taaj-headers" || port_fail "cannot list the C library's headers"
LC_ALL=C sort -o "$OUT/.taaj-headers" "$OUT/.taaj-headers"
{ echo "$VERSION $ARCH $CFLAGS $LDFLAGS $PORT_CC $TEST_CFLAGS $MAP $JOBS" && meson --version && ninja --version && clang --version &&
    cat "$0" "$PORT_ROOT/tools/port-common.sh" "$PORT_ROOT/ports/mesa/taaj-cc" "$PATCH" \
        "$PORT_ROOT/ports/zlib/zlib.h" "$PORT_ROOT/ports/zlib/zconf.h" "$PCRE2_DIR/.taaj-stamp" "$FFI_DIR/.taaj-stamp" &&
    while IFS= read -r header; do cat "$header" || port_fail "cannot read $header"; done < "$OUT/.taaj-headers" &&
    sha256sum "$LIBC_A" "$ZLIB_A"; } > "$OUT/.taaj-stamp-input" || port_fail "cannot read what the build depends on"
stamp=$(sha256sum < "$OUT/.taaj-stamp-input" | cut -d' ' -f1)
rm -f "$OUT/.taaj-stamp-input" "$OUT/.taaj-headers"
testdata_list() {
    (cd "$OUT/testdata" 2> /dev/null && find . -mindepth 1 \( -type f -exec sha256sum {} + -o -printf '%y %P\n' \)) \
        > "$OUT/.taaj-testdata-list" && LC_ALL=C sort "$OUT/.taaj-testdata-list"
}
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ] || [ ! -f "$OUT/.taaj-testdata" ] ||
    [ "$(testdata_list)" != "$(cat "$OUT/.taaj-testdata")" ]; then
    echo "build-glib: building GLib $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$BUILD" "$OUT/testdata" "$OUT/include" "$OUT/lib" "$OUT/obj" "$OUT/zpc" "$OUT/.taaj-stamp" "$OUT/.taaj-testdata"
    : > "$OUT/warnings.log"
    mkdir -p "$SRC" "$OUT/testdata" "$OUT/zpc"
    tar -xJf "$TARBALL" -C "$SRC" --strip-components=1
    patch -d "$SRC" -p1 --no-backup-if-mismatch < "$PATCH" > "$OUT/patch.log" 2>&1 \
        || { cat "$OUT/patch.log" >&2; port_fail "ports/glib/glib.patch does not apply"; }
    # The wraps (downloads) go; gvdb, whose source the release carries
    # (GSettings' and GResource's database format), stays.
    rm -rf "$SRC/subprojects/"*.wrap "$SRC/subprojects/packagefiles"
    [ "$(ls "$SRC/subprojects")" = gvdb ] || port_fail "the release's subprojects are not gvdb alone"
    # zlib's pkg-config file: ports/zlib's headers, the libz.a beside
    # the C library (GIO's GZlibCompressor).
    zversion=$(sed -n 's/^#define ZLIB_VERSION "\([0-9.]*\)".*/\1/p' "$PORT_ROOT/ports/zlib/zlib.h")
    [ -n "$zversion" ] || port_fail "no ZLIB_VERSION in ports/zlib/zlib.h"
    printf 'Name: zlib\nDescription: zlib (ports/zlib)\nVersion: %s\nLibs: %s\nCflags: -DZ_HAVE_UNISTD_H -I%s/ports/zlib\n' \
        "$zversion" "$ZLIB_A" "$PORT_ROOT" > "$OUT/zpc/zlib.pc"
    CFLAGS="$CFLAGS -D__TAAJ__"
    port_meson_cross "$OUT/machine.ini" "$PCRE2_DIR/lib/pkgconfig" "$FFI_DIR/lib/pkgconfig" "$OUT/zpc"
    port_meson setup "$BUILD" "$SRC" --cross-file="$OUT/machine.ini" --prefix="$OUT" --libdir=lib --includedir=include \
        --buildtype=release --default-library=static --wrap-mode=nofallback -Db_staticpic=false \
        -Dselinux=disabled -Dxattr=false -Dlibmount=disabled -Dman-pages=disabled -Ddtrace=disabled -Dsystemtap=disabled \
        -Dsysprof=disabled -Ddocumentation=false -Dtests=false -Dinstalled_tests=false -Dnls=disabled -Doss_fuzz=disabled \
        -Dglib_debug=disabled -Dlibelf=disabled -Dintrospection=disabled -Dfile_monitor_backend=auto \
        > "$OUT/configure.log" 2>&1 \
        || { tail -30 "$OUT/configure.log" >&2; port_fail "Meson's configuration failed ($OUT/configure.log)"; }
    [ "$(grep 'Executing subproject' "$OUT/configure.log" | sed 's/ *$//')" = "Executing subproject gvdb" ] \
        || port_fail "Meson ran a subproject other than gvdb ($OUT/configure.log)"
    nice ninja -C "$BUILD" -j"$JOBS" glib/libglib-2.0.a gobject/libgobject-2.0.a gio/libgio-2.0.a gmodule/libgmodule-2.0.a \
        > "$OUT/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$OUT/build.log" | head -20 >&2; port_fail "the libraries did not build ($OUT/build.log)"; }
    grep -E 'warning:' "$OUT/build.log" >> "$OUT/warnings.log" || true
    # What the configuration must have found, and must not have.
    for define in HAVE_POSIX_SPAWN HAVE_PIPE2 THREADS_POSIX USE_STATVFS; do
        grep -q "^#define $define 1" "$BUILD/config.h" || port_fail "config.h lacks $define ($OUT/configure.log)"
    done
    ! grep -E '^#define (HAVE_RES_|HAVE_DN_COMP|HAVE_LIBMOUNT|HAVE_SELINUX|HAVE_XATTR|FILE_MONITOR_BACKEND|HAVE_NETLINK|HAVE_SYSPROF|HAVE_DTRACE|USE_SYSTEMTAP|HAVE_SYSTEMTAP|HAVE_MNTENT_H|HAVE_SYS_MNTTAB_H|HAVE_GETVFSSTAT|HAVE_GETFSSTAT|HAVE_GETFSENT|HAVE_GETMNTENT_R)' \
        "$BUILD/config.h" || port_fail "config.h defines what TheTaaJ's build must not have"
    grep -Eq '^#define[[:space:]]+G_MODULE_IMPL[[:space:]]+G_MODULE_IMPL_DL$' "$BUILD/gmodule/gmoduleconf.h" \
        || port_fail "GModule is not built on the C library's dlopen"
    # No compile of the libraries runs without __TAAJ__ (the patch's arms).
    python3 -I - "$BUILD/compile_commands.json" << 'EOF' || port_fail "a compile lacks -D__TAAJ__"
import json, shlex, sys
bad = [c['file'] for c in json.load(open(sys.argv[1])) if '-D__TAAJ__' not in shlex.split(c['command'])]
sys.exit(1 if bad else 0)
EOF
    port_meson install -C "$BUILD" --tags devel > "$OUT/install.log" 2>&1 \
        || { tail -20 "$OUT/install.log" >&2; port_fail "the libraries did not install"; }
    for library in glib gobject gio gmodule gthread; do
        [ -f "$OUT/lib/lib$library-2.0.a" ] && [ -f "$OUT/lib/pkgconfig/$library-2.0.pc" ] \
            || port_fail "lib$library-2.0.a or its pkg-config file was not installed"
    done
    [ -f "$OUT/lib/pkgconfig/gio-unix-2.0.pc" ] && [ -f "$OUT/include/glib-2.0/glib.h" ] && [ -f "$OUT/lib/glib-2.0/include/glibconfig.h" ] \
        || port_fail "gio-unix-2.0.pc, glib.h or glibconfig.h was not installed"
    ! grep -q '#include <resolv.h>\|#include <arpa/nameser.h>' "$OUT/include/glib-2.0/gio/gnetworking.h" \
        || port_fail "gio/gnetworking.h includes resolv.h or arpa/nameser.h"
    rm -rf "$OUT/bin" "$OUT/share" "$OUT/libexec"
    # libgirepository (GLib builds it whatever introspection says) is
    # GLib's only libffi closure maker: not installed, so nothing here
    # can link it (docs/design/webkit.md section 9, item 16).
    rm -rf "$OUT/lib/libgirepository-2.0.a" "$OUT/lib/pkgconfig/girepository-2.0.pc" "$OUT/include/glib-2.0/girepository"
    ! ls "$OUT/lib" "$OUT/lib/pkgconfig" "$OUT/include/glib-2.0" | grep -q girepository \
        || port_fail "libgirepository is still installed"

    # Upstream's test programs (glib/tests, gobject/tests), compiled as
    # Meson would (the library's own flags, without GLIB_COMPILATION),
    # each linked whole; their data beside them.
    python3 -I - "$BUILD/compile_commands.json" "$OUT/test-cflags.rsp" << 'EOF' || port_fail "no compile of glib/gstring.c to copy"
import json, shlex, sys
for c in json.load(open(sys.argv[1])):
    if c['file'].endswith('/glib/gstring.c'):
        a = shlex.split(c['command'])
        a = a[1:a.index('-MD')]
        a = [x for x in a if not x.startswith('-Iglib/libglib') and not x.startswith('-DG_LOG_DOMAIN')
             and x not in ('-DGLIB_COMPILATION', '-fdiagnostics-color=always')]
        open(sys.argv[2], 'w').write(' '.join(shlex.quote(x) for x in a) + '\n')
        sys.exit(0)
sys.exit(1)
EOF
    mkdir -p "$OUT/tobj/glib" "$OUT/tobj/gobject" "$OUT/testdata/glib" "$OUT/testdata/gobject"
    for part in header body; do
        python3 -I "$BUILD/gobject/glib-genmarshal" --prefix=test --valist-marshallers --include-header=marshalers.h \
            --output="$OUT/tobj/gobject/marshalers.$([ $part = header ] && echo h || echo c)" --quiet --$part \
            "$SRC/gobject/tests/marshalers.list" || port_fail "glib-genmarshal failed"
    done
    TLIBS="$OUT/lib/libgio-2.0.a $OUT/lib/libgobject-2.0.a $OUT/lib/libgmodule-2.0.a $OUT/lib/libglib-2.0.a $PCRE2_DIR/lib/libpcre2-8.a $FFI_DIR/lib/libffi.a $ZLIB_A"
    upstream_test() { # DIRECTORY NAME SOURCES EXTRA-FLAGS
        ut_objects=
        for ut_source in $3; do
            case $ut_source in /*) ut_file=$ut_source ;; *) ut_file=$SRC/$1/tests/$ut_source ;; esac
            ut_object=$OUT/tobj/$1/$2.$(basename "$ut_source" .c).o
            (cd "$BUILD" && clang @"$OUT/test-cflags.rsp" -I "$SRC/$1/tests" -I "$SRC/$1" -I "$BUILD/$1" -I "$OUT/tobj/$1" \
                "-DG_LOG_DOMAIN=\"$([ "$1" = glib ] && echo GLib || echo GLib-GObject)\"" -UG_DISABLE_ASSERT $4 -c "$ut_file" -o "$ut_object") >> "$OUT/tests-build.log" 2>&1 \
                || port_fail "upstream's $1/tests/$ut_source did not compile ($OUT/tests-build.log)"
            ut_objects="$ut_objects $ut_object"
        done
        # shellcheck disable=SC2086
        ld.lld $LDFLAGS --gc-sections $ut_objects $TLIBS "$LIBC_A" -o "$OUT/testdata/$1/$2" >> "$OUT/tests-build.log" 2>&1 \
            || port_fail "upstream's $1/tests/$2 did not link ($OUT/tests-build.log)"
    }
    echo "build-glib: upstream's test programs ($ARCH)..."
    for name in $GLIB_TESTS; do
        upstream_test glib "$name" "$name.c" ""
    done
    upstream_test glib gdatetime "gdatetime.c ../gdatetime-private.c" ""
    # spawn-path-search's second helper, of the same name, in its own
    # directory.
    mkdir -p "$OUT/tobj/glib/path-test-subdir" "$OUT/testdata/glib/path-test-subdir"
    upstream_test glib path-test-subdir/spawn-test-helper path-test-subdir/spawn-test-helper.c ""
    upstream_test glib gwakeup "gwakeuptest.c ../gwakeup.c" ""
    upstream_test glib overflow-fallback overflow.c -D_GLIB_TEST_OVERFLOW_FALLBACK
    upstream_test glib refcount-macro refcount.c -DG_DISABLE_CHECKS
    upstream_test glib 1bit-emufutex 1bit-mutex.c -DTEST_EMULATED_FUTEX
    upstream_test glib 642026-ec 642026.c -DG_ERRORCHECK_MUTEXES
    for name in $GOBJECT_TESTS; do
        upstream_test gobject "$name" "$name.c" ""
    done
    upstream_test gobject accumulator "accumulator.c $OUT/tobj/gobject/marshalers.c" ""
    upstream_test gobject signals "signals.c $OUT/tobj/gobject/marshalers.c" ""
    upstream_test gobject defaultiface "defaultiface.c testmodule.c" ""
    upstream_test gobject dynamictype "dynamictype.c testmodule.c" ""
    upstream_test gobject gobject-private private.c ""
    upstream_test gobject objects-refcount1 objects-refcount1.c "-DG_DISABLE_CAST_CHECKS -Werror"
    for n in 1 2 3 4; do
        upstream_test gobject signals-refcount$n signals-refcount.c -DTESTNUM=$n
    done
    grep -E 'warning:' "$OUT/tests-build.log" >> "$OUT/warnings.log" || true
    # The files glib/tests reads (as Meson installs them for its
    # installed tests).
    for file in 4096-random-bytes casefold.txt casemap.txt echo-script empty iochannel-test-infile keyfile.c keyfiletest.ini \
        NormalizationTest.txt pages.ini utf8.txt; do
        cp "$SRC/glib/tests/$file" "$OUT/testdata/glib/" || port_fail "no glib/tests/$file"
    done
    for dir in bookmarks markups time-zones; do
        cp -R "$SRC/glib/tests/$dir" "$OUT/testdata/glib/" || port_fail "no glib/tests/$dir"
    done
    cp "$SRC/LICENSES/LGPL-2.1-or-later.txt" "$OUT/testdata/LICENCE" || port_fail "no LGPL-2.1-or-later.txt"
    # The zones gdatetime reads, where TheTaaJ keeps them (the patch's
    # gtimezone.c), from the host's tz database (public domain).
    for zone in America/Los_Angeles America/Recife America/Tijuana America/Toronto Europe/London; do
        head -c 4 "/usr/share/zoneinfo/$zone" 2> /dev/null | grep -q TZif \
            || port_fail "no zone file /usr/share/zoneinfo/$zone on the host (the tzdata package)"
        mkdir -p "$OUT/testdata/share/zoneinfo/${zone%/*}"
        cp "/usr/share/zoneinfo/$zone" "$OUT/testdata/share/zoneinfo/$zone"
    done
    rm -rf "$BUILD" "$OUT/tobj"
    testdata_list > "$OUT/.taaj-testdata"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

TOBJ=$OUT/obj
mkdir -p "$TOBJ"
TEST=$PORT_ROOT/ports/glib/glib-test.c
GLIB_CFLAGS="-I $OUT/include/glib-2.0 -I $OUT/lib/glib-2.0/include -I $OUT/include/gio-unix-2.0"
if [ ! -f "$TOBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$TOBJ/test.o")" ]; then
    echo "  CC      glib-test.c ($ARCH)"
    # shellcheck disable=SC2086
    clang $TEST_CFLAGS $MAP $GLIB_CFLAGS -I "$PORT_ROOT/tools" -c "$TEST" -o "$TOBJ/test.o" || port_fail "glib-test.c did not compile"
fi
port_link "$OUT/glib-test" "$TOBJ/test.o" "$OUT/lib/libgio-2.0.a" "$OUT/lib/libgobject-2.0.a" "$OUT/lib/libgmodule-2.0.a" \
    "$OUT/lib/libglib-2.0.a" "$PCRE2_DIR/lib/libpcre2-8.a" "$FFI_DIR/lib/libffi.a" "$ZLIB_A"
echo "build-glib: $OUT/lib/libglib-2.0.a ($(wc -c < "$OUT/lib/libglib-2.0.a") bytes), $OUT/glib-test ($(wc -c < "$OUT/glib-test") bytes)"
