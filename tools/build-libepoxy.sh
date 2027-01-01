#!/bin/sh
# build-libepoxy.sh - libepoxy (ports/libepoxy, webkit-1: the GL and EGL
# dispatch WPE WebKit is built on, USE_LIBEPOXY) as a static library for
# TheTaaJ, and its boot test.
#
#   usage: build-libepoxy.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release with the Khronos
#            headers, patched), OUT/build (Meson's tree, removed once
#            installed), and the results: OUT/include (epoxy/, and the
#            EGL/eglplatform.h and KHR/khrplatform.h its egl.h includes),
#            OUT/lib/libepoxy.a, OUT/lib/pkgconfig/epoxy.pc,
#            OUT/libepoxy-test (ports/libepoxy/libepoxy-test.c, its
#            object in OUT/obj) and its disk's files, OUT/testdata:
#            upstream's four tests that need no display, built for
#            TheTaaJ, and epoxy-child, a copy of the test program it
#            starts for the cases that must abort
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# The release (ports/libepoxy/UPSTREAM) is downloaded once into
# host-tools/ and checked against its SHA-256 every time, as are the two
# Khronos headers its EGL header includes (the EGL registry at one
# commit), which are put into its include/ before the patch.
# ports/libepoxy/libepoxy.patch (__TAAJ__, defined for every compile
# here): only libEGL.so.1, libGLESv1_CM.so.1 and libGLESv2.so.2 can ever
# be loaded - no GLX and no desktop OpenGL library (libGL, libOpenGL) -
# and eglplatform.h gets TheTaaJ's arm. It is built by its own Meson
# files with the host's Meson and Ninja and a cross file for TheTaaJ
# (tools/port-common.sh), release build, static: EGL on, GLX and X11
# off, no documentation, no tests (upstream's four that need no display
# are built here, for the boot test). In the static programs of
# docs/design/webkit.md decision 4 the C library refuses every named
# dlopen, so no GL library can be loaded at all: a GL call aborts, as
# section 5 wants ("a missed path shows").
set -eu
PORT_NAME=libepoxy
. "$(dirname "$0")/port-common.sh"
port_args "$@"
for tool in xz ninja meson patch python3 llvm-strings; do
    command -v $tool > /dev/null || port_fail "no $tool on the host (sudo apt install xz-utils ninja-build meson patch python3 llvm)"
done

VERSION=1.5.10
SHA256=072cda4b59dd098bba8c2363a6247299db1fa89411dc221c8b81b8ee8192e623
TARBALL=$PORT_ROOT/host-tools/libepoxy-$VERSION.tar.xz
port_fetch "$TARBALL" "https://download.gnome.org/sources/libepoxy/1.5/libepoxy-$VERSION.tar.xz" "$SHA256" "libepoxy $VERSION's source"
# The Khronos headers epoxy/egl.h includes (EGL/eglplatform.h, which
# includes KHR/khrplatform.h), from the EGL registry at one commit.
KHRONOS_COMMIT=aa39a34729e6d20b0b982e279c351976a5c91075
KHRONOS=$PORT_ROOT/host-tools/egl-registry-$KHRONOS_COMMIT
mkdir -p "$KHRONOS"
port_fetch "$KHRONOS/eglplatform.h" "https://raw.githubusercontent.com/KhronosGroup/EGL-Registry/$KHRONOS_COMMIT/api/EGL/eglplatform.h" \
    25b5391655effcf363a38fa00c3154f356a3eab3d35dc067847875513cf1e441 "the EGL registry's eglplatform.h"
port_fetch "$KHRONOS/khrplatform.h" "https://raw.githubusercontent.com/KhronosGroup/EGL-Registry/$KHRONOS_COMMIT/api/KHR/khrplatform.h" \
    7b1e01aaa7ad8f6fc34b5c7bdf79ebf5189bb09e2c4d2e79fc5d350623d11e83 "the EGL registry's khrplatform.h"
PATCH=$PORT_ROOT/ports/libepoxy/libepoxy.patch
JOBS=${JOBS:-2}
# Upstream's tests that run with no display and no GL library (the
# "unconditionally built" ones in test/meson.build): the rest need X11,
# GLX, a GL library, Windows or macOS.
UPSTREAM_TESTS="headerguards miscdefines khronos_typedefs gl_version"

SRC=$OUT/src
BUILD=$OUT/build
find "$PORT_ROOT/libc/include" -name '*.h' > "$OUT/.taaj-headers" || port_fail "cannot list the C library's headers"
LC_ALL=C sort -o "$OUT/.taaj-headers" "$OUT/.taaj-headers"
{ echo "$VERSION $ARCH $CFLAGS $LDFLAGS $PORT_CC $TEST_CFLAGS $MAP $JOBS" && meson --version && ninja --version && clang --version &&
    cat "$0" "$PORT_ROOT/tools/port-common.sh" "$PORT_ROOT/ports/mesa/taaj-cc" "$PATCH" &&
    while IFS= read -r header; do cat "$header" || port_fail "cannot read $header"; done < "$OUT/.taaj-headers" &&
    sha256sum "$LIBC_A"; } > "$OUT/.taaj-stamp-input" || port_fail "cannot read what the build depends on"
stamp=$(sha256sum < "$OUT/.taaj-stamp-input" | cut -d' ' -f1)
rm -f "$OUT/.taaj-stamp-input" "$OUT/.taaj-headers"
# The test disk's files as built (each entry's type and name, and each
# file's SHA-256): a tree partly deleted or changed is built again.
# (epoxy-child is copied after the test program is linked, below.)
testdata_list() {
    (cd "$OUT/testdata" 2> /dev/null && find . -mindepth 1 ! -name epoxy-child \( -type f -exec sha256sum {} + -o -printf '%y %P\n' \)) \
        > "$OUT/.taaj-testdata-list" && LC_ALL=C sort "$OUT/.taaj-testdata-list"
}
if [ ! -f "$OUT/lib/libepoxy.a" ] || [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ] ||
    [ ! -f "$OUT/.taaj-testdata" ] || [ "$(testdata_list)" != "$(cat "$OUT/.taaj-testdata")" ]; then
    echo "build-libepoxy: building libepoxy $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$BUILD" "$OUT/include" "$OUT/lib" "$OUT/testdata" "$OUT/obj" "$OUT/tobj" "$OUT/.taaj-stamp" "$OUT/.taaj-testdata"
    : > "$OUT/warnings.log"
    mkdir -p "$SRC/include/EGL" "$SRC/include/KHR" "$OUT/testdata" "$OUT/tobj"
    tar -xJf "$TARBALL" -C "$SRC" --strip-components=1
    [ ! -e "$SRC/include/EGL/eglplatform.h" ] && [ ! -e "$SRC/include/KHR/khrplatform.h" ] \
        || port_fail "the release carries its own Khronos headers now: look again at how they are put in"
    cp "$KHRONOS/eglplatform.h" "$SRC/include/EGL/eglplatform.h"
    cp "$KHRONOS/khrplatform.h" "$SRC/include/KHR/khrplatform.h"
    patch -d "$SRC" -p1 --fuzz=0 --no-backup-if-mismatch < "$PATCH" > "$OUT/patch.log" 2>&1 \
        || { cat "$OUT/patch.log" >&2; port_fail "ports/libepoxy/libepoxy.patch does not apply"; }
    # The Khronos headers where Meson's check finds them (upstream's
    # khronos_typedefs test compares epoxy's types with khrplatform.h's).
    CFLAGS="$CFLAGS -D__TAAJ__ -I$SRC/include"
    port_meson_cross "$OUT/machine.ini"
    port_meson setup "$BUILD" "$SRC" --cross-file="$OUT/machine.ini" --prefix="$OUT" --libdir=lib --includedir=include \
        --buildtype=release --default-library=static --wrap-mode=nofallback -Db_staticpic=false \
        -Degl=yes -Dglx=no -Dx11=false -Ddocs=false -Dtests=false \
        > "$OUT/configure.log" 2>&1 \
        || { tail -30 "$OUT/configure.log" >&2; port_fail "Meson's configuration failed ($OUT/configure.log)"; }
    nice ninja -C "$BUILD" -j"$JOBS" > "$OUT/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$OUT/build.log" | head -20 >&2; port_fail "the library did not build ($OUT/build.log)"; }
    grep -E 'warning:' "$OUT/build.log" >> "$OUT/warnings.log" || true
    grep -q '^#define ENABLE_EGL 1$' "$BUILD/src/config.h" && grep -q '^#define ENABLE_GLX 0$' "$BUILD/src/config.h" &&
        grep -q '^#define ENABLE_X11 0$' "$BUILD/src/config.h" && grep -q '^#define HAVE_KHRPLATFORM_H$' "$BUILD/src/config.h" \
        || port_fail "config.h is not EGL on, GLX and X11 off, with khrplatform.h ($OUT/configure.log)"
    # No compile of the library runs without __TAAJ__ (the patch's arms).
    python3 -I - "$BUILD/compile_commands.json" << 'EOF' || port_fail "a compile lacks -D__TAAJ__"
import json, shlex, sys
commands = json.load(open(sys.argv[1]))
bad = [c['file'] for c in commands if '-D__TAAJ__' not in shlex.split(c['command'])]
sys.exit(1 if bad or not commands else 0)
EOF
    port_meson install -C "$BUILD" > "$OUT/install.log" 2>&1 \
        || { tail -20 "$OUT/install.log" >&2; port_fail "the library did not install"; }
    for wanted in lib/libepoxy.a lib/pkgconfig/epoxy.pc include/epoxy/gl.h include/epoxy/egl.h include/epoxy/gl_generated.h \
        include/epoxy/egl_generated.h; do
        [ -f "$OUT/$wanted" ] || port_fail "the install made no $wanted"
    done
    [ ! -e "$OUT/include/epoxy/glx.h" ] || port_fail "epoxy/glx.h was installed: GLX is off"
    grep -q '^epoxy_has_egl=1$' "$OUT/lib/pkgconfig/epoxy.pc" && grep -q '^epoxy_has_glx=0$' "$OUT/lib/pkgconfig/epoxy.pc" \
        || port_fail "epoxy.pc does not say EGL and no GLX"
    # epoxy/egl.h includes EGL/eglplatform.h: the patched copy goes with
    # it, and the KHR header that includes.
    mkdir -p "$OUT/include/EGL" "$OUT/include/KHR"
    cp "$SRC/include/EGL/eglplatform.h" "$OUT/include/EGL/eglplatform.h"
    cp "$SRC/include/KHR/khrplatform.h" "$OUT/include/KHR/khrplatform.h"
    # The libraries the library can name to dlopen: EGL and OpenGL ES,
    # never GLX or desktop GL (the test checks its own program too).
    names=$(llvm-strings "$OUT/lib/libepoxy.a") || port_fail "cannot read libepoxy.a's strings"
    for wanted in libEGL.so.1 libGLESv1_CM.so.1 libGLESv2.so.2; do
        echo "$names" | grep -qx "$wanted" || port_fail "libepoxy.a does not name $wanted"
    done
    ! echo "$names" | grep -E 'libGL\.so|libOpenGL|libGLX|\.dylib|\.dll' || port_fail "libepoxy.a names a GLX or desktop GL library"
    syms=$(llvm-nm "$OUT/lib/libepoxy.a" 2> /dev/null) || port_fail "cannot read libepoxy.a's symbols"
    for wanted in epoxy_has_egl epoxy_egl_version epoxy_has_egl_extension epoxy_gl_version epoxy_has_gl_extension \
        epoxy_is_desktop_gl epoxy_glsl_version; do
        echo "$syms" | grep -q " T $wanted\$" || port_fail "libepoxy.a lacks $wanted"
    done
    ! echo "$syms" | grep -q ' T epoxy_has_glx$' || port_fail "libepoxy.a has GLX's functions"

    # Upstream's tests that need no display, compiled with the library's
    # flags (not upstream's warning flags), each linked whole.
    EPOXY_TEST_FLAGS="-D__TAAJ__ -I $OUT/include -I $SRC/include -I $SRC/src -I $BUILD/src -I $BUILD/include -Wno-int-conversion"
    for name in $UPSTREAM_TESTS; do
        case $name in
            khronos_typedefs) sources="khronos_typedefs.c khronos_typedefs_nonepoxy.c" ;;
            *) sources="$name.c" ;;
        esac
        objects=
        for source in $sources; do
            # shellcheck disable=SC2086
            clang $CFLAGS $MAP $EPOXY_TEST_FLAGS -c "$SRC/test/$source" -o "$OUT/tobj/$source.o" >> "$OUT/tests-build.log" 2>&1 \
                || port_fail "upstream's test/$source did not compile ($OUT/tests-build.log)"
            objects="$objects $OUT/tobj/$source.o"
        done
        # shellcheck disable=SC2086
        ld.lld $LDFLAGS --gc-sections $objects "$OUT/lib/libepoxy.a" "$LIBC_A" -o "$OUT/testdata/$name" >> "$OUT/tests-build.log" 2>&1 \
            || port_fail "upstream's test $name did not link ($OUT/tests-build.log)"
    done
    grep -E 'warning:' "$OUT/tests-build.log" >> "$OUT/warnings.log" || true
    cp "$SRC/COPYING" "$OUT/testdata/COPYING"
    rm -rf "$BUILD" "$OUT/tobj"
    testdata_list > "$OUT/.taaj-testdata"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

TOBJ=$OUT/obj
mkdir -p "$TOBJ"
TEST=$PORT_ROOT/ports/libepoxy/libepoxy-test.c
if [ ! -f "$TOBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$TOBJ/test.o")" ]; then
    echo "  CC      libepoxy-test.c ($ARCH)"
    # shellcheck disable=SC2086
    clang $TEST_CFLAGS $MAP -D__TAAJ__ -I "$OUT/include" -I "$PORT_ROOT/tools" -c "$TEST" -o "$TOBJ/test.o" \
        || port_fail "libepoxy-test.c did not compile"
fi
port_link "$OUT/libepoxy-test" "$TOBJ/test.o" "$OUT/lib/libepoxy.a"
# The cases that must abort run in a copy of the program under another
# name, so that the boot's log tells its ends by signal from the test's.
cmp -s "$OUT/libepoxy-test" "$OUT/testdata/epoxy-child" || cp "$OUT/libepoxy-test" "$OUT/testdata/epoxy-child"
echo "build-libepoxy: $OUT/lib/libepoxy.a ($(wc -c < "$OUT/lib/libepoxy.a") bytes), $OUT/libepoxy-test ($(wc -c < "$OUT/libepoxy-test") bytes)"
