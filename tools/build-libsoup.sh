#!/bin/sh
# build-libsoup.sh - libsoup 3 (ports/libsoup, webkit-1: the network
# process's HTTP/1.1, HTTP/2, cookies, HSTS and WebSockets) as a static
# library for TheTaaJ, and its boot test.
#
#   usage: build-libsoup.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release, patched), OUT/pc
#            (pkg-config files for the other ports, which install none),
#            OUT/build (Meson's tree, removed once installed), and the
#            results: OUT/include/libsoup-3.0, OUT/lib/libsoup-3.0.a,
#            OUT/libsoup-test (ports/libsoup/libsoup-test.c, its object
#            in OUT/obj) and its disk's files, OUT/testdata: upstream/
#            (upstream's tests that run without a network, built for
#            TheTaaJ, with the files they read) and LICENSE
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# The release (ports/libsoup/UPSTREAM) is downloaded once into
# host-tools/ and checked against its SHA-256 every time. Built by its
# own Meson files with the host's Meson, Ninja and glib-mkenums and a
# cross file for TheTaaJ (tools/port-common.sh), release build, static,
# on the GLib, nghttp2, libpsl, Brotli and SQLite ports and ports/zlib.
# Off: GSSAPI, NTLM's helper program (ntlm_auth), zstd, sysprof,
# introspection, Vala, documentation, installed tests, the TLS check
# (TheTaaJ has no TLS backend for GIO yet), the fuzzers. Upstream's
# tests are built (not installed) for the test disk.
# ports/libsoup/libsoup.patch (__TAAJ__, defined for every compile
# here): HTTP/2's header list is limited, as HTTP/1's header block
# already is; a fatal HTTP/2 error fails the connection's requests
# (upstream leaves them waiting); a Content-Encoding of more than 8
# codings is not decoded; an HTTP/2 request cancelled before its
# response headers ends at once, its stream reset (upstream waits for
# the read timeout, which then fails the connection). ports/libsoup/libsoup-tests.patch lets
# upstream's tests run with no network: their servers listen on named
# AF_UNIX sockets.
set -eu
PORT_NAME=libsoup
. "$(dirname "$0")/port-common.sh"
port_args "$@"
for tool in xz ninja meson patch python3 glib-mkenums llvm-nm llvm-strings pkg-config; do
    command -v $tool > /dev/null || port_fail "no $tool on the host (sudo apt install xz-utils ninja-build meson patch python3 libglib2.0-dev-bin llvm pkg-config)"
done

VERSION=3.8.2
SHA256=9e15633566bf262f052a7cd5b873538df83477b966ac5c7ca9705b2d0bad9570
TARBALL=$PORT_ROOT/host-tools/libsoup-$VERSION.tar.xz
port_fetch "$TARBALL" "https://download.gnome.org/sources/libsoup/3.8/libsoup-$VERSION.tar.xz" "$SHA256" "libsoup $VERSION's source"
PATCH=$PORT_ROOT/ports/libsoup/libsoup.patch
TESTS_PATCH=$PORT_ROOT/ports/libsoup/libsoup-tests.patch
GLIB_DIR=$(port_sibling glib)
PCRE2_DIR=$(port_sibling pcre2)
FFI_DIR=$(port_sibling libffi)
NGHTTP2_DIR=$(port_sibling nghttp2)
PSL_DIR=$(port_sibling libpsl)
BROTLI_DIR=$(port_sibling brotli)
SQLITE_DIR=$(port_sibling sqlite)
ZLIB_A=$(dirname "$LIBC_A")/libz.a
[ -f "$ZLIB_A" ] || port_fail "no zlib at $ZLIB_A (make zlib64 or zlib-aarch64)"
JOBS=${JOBS:-2}
# Upstream's tests that need no network and no TLS, with their servers
# on named AF_UNIX sockets (libsoup-tests.patch); see UPSTREAM for the
# ones left out and why.
UPSTREAM_TESTS="cache chunk-io coding context continue cookies date decompressor digest-algorithms digest-nonce-replay
forms header-parsing hsts hsts-db http2-body-stream logger misc multipart multithread no-ssl ntlm range
request-body samesite server session sniffing streaming timeout tld unix-socket uri-parsing"

SRC=$OUT/src
BUILD=$OUT/build
find "$PORT_ROOT/libc/include" -name '*.h' > "$OUT/.taaj-headers" || port_fail "cannot list the C library's headers"
LC_ALL=C sort -o "$OUT/.taaj-headers" "$OUT/.taaj-headers"
{ echo "$VERSION $ARCH $CFLAGS $LDFLAGS $PORT_CC $TEST_CFLAGS $MAP $JOBS $UPSTREAM_TESTS" && meson --version && ninja --version &&
    clang --version && glib-mkenums --version && python3 --version &&
    cat "$0" "$PORT_ROOT/tools/port-common.sh" "$PORT_ROOT/ports/mesa/taaj-cc" "$PATCH" "$TESTS_PATCH" \
        "$PORT_ROOT/ports/zlib/zlib.h" "$PORT_ROOT/ports/zlib/zconf.h" "$GLIB_DIR/.taaj-stamp" "$NGHTTP2_DIR/.taaj-stamp" \
        "$PSL_DIR/.taaj-stamp" "$BROTLI_DIR/.taaj-stamp" "$SQLITE_DIR/.taaj-stamp" &&
    while IFS= read -r header; do cat "$header" || port_fail "cannot read $header"; done < "$OUT/.taaj-headers" &&
    sha256sum "$LIBC_A" "$ZLIB_A"; } > "$OUT/.taaj-stamp-input" || port_fail "cannot read what the build depends on"
stamp=$(sha256sum < "$OUT/.taaj-stamp-input" | cut -d' ' -f1)
rm -f "$OUT/.taaj-stamp-input" "$OUT/.taaj-headers"
testdata_list() {
    (cd "$OUT/testdata" 2> /dev/null && find . -mindepth 1 \( -type f -exec sha256sum {} + -o -printf '%y %P\n' \)) \
        > "$OUT/.taaj-testdata-list" && LC_ALL=C sort "$OUT/.taaj-testdata-list"
}
if [ ! -f "$OUT/lib/libsoup-3.0.a" ] || [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ] ||
    [ ! -f "$OUT/.taaj-testdata" ] || [ "$(testdata_list)" != "$(cat "$OUT/.taaj-testdata")" ]; then
    echo "build-libsoup: building libsoup $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$BUILD" "$OUT/pc" "$OUT/include" "$OUT/lib" "$OUT/testdata" "$OUT/obj" "$OUT/.taaj-stamp" \
        "$OUT/.taaj-testdata"
    : > "$OUT/warnings.log"
    : > "$OUT/patch.log"
    mkdir -p "$SRC" "$OUT/pc" "$OUT/testdata/upstream"
    tar -xJf "$TARBALL" -C "$SRC" --strip-components=1
    for patch_file in "$PATCH" "$TESTS_PATCH"; do
        patch -d "$SRC" -p1 --fuzz=0 --no-backup-if-mismatch < "$patch_file" >> "$OUT/patch.log" 2>&1 \
            || { cat "$OUT/patch.log" >&2; port_fail "$(basename "$patch_file") does not apply"; }
    done
    # No download at configure time: the wraps go.
    rm -rf "$SRC/subprojects"
    # pkg-config files for the ports that install none: their headers
    # and libraries by path, their versions from their headers.
    pc() { # NAME VERSION CFLAGS LIBS
        [ -n "$2" ] || port_fail "no version for $1"
        printf 'Name: %s\nDescription: %s (TheTaaJ port)\nVersion: %s\nLibs: %s\nCflags: %s\n' "$1" "$1" "$2" "$4" "$3" \
            > "$OUT/pc/$1.pc"
    }
    version_of() { # FILE MACRO
        sed -n "s/^#define $2 *\"\([0-9.]*\)\".*/\1/p" "$1"
    }
    brotli_version=$(for part in MAJOR MINOR PATCH; do
        sed -n "s/^#define BROTLI_VERSION_$part \([0-9]*\)$/\1/p" "$BROTLI_DIR/src/c/common/version.h"; done | paste -sd.)
    pc zlib "$(version_of "$PORT_ROOT/ports/zlib/zlib.h" ZLIB_VERSION)" "-DZ_HAVE_UNISTD_H -I$PORT_ROOT/ports/zlib" "$ZLIB_A"
    pc libnghttp2 "$(version_of "$NGHTTP2_DIR/include/nghttp2/nghttp2ver.h" NGHTTP2_VERSION)" "-I$NGHTTP2_DIR/include" \
        "$NGHTTP2_DIR/lib/libnghttp2.a"
    pc libpsl "$(version_of "$PSL_DIR/include/libpsl.h" PSL_VERSION)" "-I$PSL_DIR/include" "$PSL_DIR/lib/libpsl.a"
    pc sqlite3 "$(version_of "$SQLITE_DIR/include/sqlite3.h" SQLITE_VERSION)" "-I$SQLITE_DIR/include" \
        "$SQLITE_DIR/lib/libsqlite3.a"
    pc libbrotlidec "$brotli_version" "-I$BROTLI_DIR/include" \
        "$BROTLI_DIR/lib/libbrotlidec.a $BROTLI_DIR/lib/libbrotlicommon.a"
    pc libbrotlienc "$brotli_version" "-I$BROTLI_DIR/include" \
        "$BROTLI_DIR/lib/libbrotlienc.a $BROTLI_DIR/lib/libbrotlicommon.a"
    CFLAGS="$CFLAGS -D__TAAJ__"
    port_meson_cross "$OUT/machine.ini" "$GLIB_DIR/lib/pkgconfig" "$PCRE2_DIR/lib/pkgconfig" "$FFI_DIR/lib/pkgconfig" "$OUT/pc"
    port_meson setup "$BUILD" "$SRC" --cross-file="$OUT/machine.ini" --prefix=/system --libdir=lib --includedir=include \
        --buildtype=release --default-library=static --wrap-mode=nofallback -Db_staticpic=false \
        -Dgssapi=disabled -Dntlm=disabled -Dbrotli=enabled -Dzstd=disabled -Dtls_check=false -Dintrospection=disabled \
        -Dvapi=disabled -Ddocs=disabled -Ddoc_tests=false -Dtests=true -Dautobahn=disabled -Dinstalled_tests=false \
        "-Dc_link_args=['$PCRE2_DIR/lib/libpcre2-8.a', '$FFI_DIR/lib/libffi.a', '$ZLIB_A']" \
        -Dsysprof=disabled -Dfuzzing=disabled -Dpkcs11_tests=disabled \
        > "$OUT/configure.log" 2>&1 \
        || { tail -30 "$OUT/configure.log" >&2; port_fail "Meson's configuration failed ($OUT/configure.log)"; }
    ! grep -q 'Executing subproject' "$OUT/configure.log" || port_fail "Meson ran a subproject ($OUT/configure.log)"
    python3 -I - "$BUILD/compile_commands.json" << 'EOF' || port_fail "a compile lacks -D__TAAJ__"
import json, shlex, sys
commands = json.load(open(sys.argv[1]))
bad = [c['file'] for c in commands if '-D__TAAJ__' not in shlex.split(c['command'])]
sys.exit(1 if bad or not commands else 0)
EOF
    # The library, upstream's tests (linked with GIO's own dependencies,
    # which glib's pkg-config files leave to Libs.private: c_link_args)
    # and their resource bundle.
    targets="libsoup/libsoup-3.0.a tests/soup-tests.gresource"
    for name in $UPSTREAM_TESTS; do targets="$targets tests/$name-test"; done
    # shellcheck disable=SC2086
    nice ninja -C "$BUILD" -j"$JOBS" $targets > "$OUT/build.log" 2>&1 \
        || { grep -E 'error|FAILED' "$OUT/build.log" | head -20 >&2; port_fail "the library or its tests did not build ($OUT/build.log)"; }
    grep -E 'warning:' "$OUT/build.log" >> "$OUT/warnings.log" || true
    # What the configuration must have found, and must not have.
    for define in WITH_BROTLI HAVE_NGHTTP2_OPTION_SET_NO_RFC9113_LEADING_AND_TRAILING_WS_VALIDATION HAVE_GMTIME_R; do
        grep -Eq "^#define $define( 1)?\$" "$BUILD/config.h" || port_fail "config.h lacks $define ($OUT/configure.log)"
    done
    ! grep -Eq '^#define (WITH_ZSTD|HAVE_SYSPROF 1|USE_NTLM_AUTH|LIBSOUP_HAVE_GSSAPI)' "$BUILD/config.h" \
        || port_fail "config.h has zstd, sysprof, NTLM's helper or GSSAPI"
    # Upstream's tests with Apache would name the host's httpd.
    ! grep -Eq '^#define (HAVE_APACHE|APACHE_)' "$BUILD/config.h" || port_fail "config.h found the host's Apache"
    ! grep -q -- '-DUSE_NTLM_AUTH\|-DLIBSOUP_HAVE_GSSAPI' "$BUILD/compile_commands.json" \
        || port_fail "a compile has NTLM's helper or GSSAPI"
    mkdir -p "$OUT/lib" "$OUT/include/libsoup-3.0/libsoup"
    cp "$BUILD/libsoup/libsoup-3.0.a" "$OUT/lib/"
    # The public headers, as `meson install` would put them (the
    # install would also write host paths into a pkg-config file).
    python3 -I - "$BUILD/meson-info/intro-installed.json" "$OUT/include/libsoup-3.0/libsoup" << 'EOF' \
        || port_fail "the public headers could not be copied"
import json, os, shutil, sys
installed = json.load(open(sys.argv[1]))
headers = [src for src, dst in installed.items() if dst.endswith('.h') and '/include/libsoup-3.0/libsoup/' in dst]
if len(headers) < 40:
    sys.exit(1)
for h in headers:
    shutil.copy(h, sys.argv[2])
EOF
    [ -f "$OUT/include/libsoup-3.0/libsoup/soup.h" ] && [ -f "$OUT/include/libsoup-3.0/libsoup/soup-version.h" ] \
        && [ -f "$OUT/include/libsoup-3.0/libsoup/soup-enum-types.h" ] || port_fail "soup.h or its generated headers are missing"
    syms=$(llvm-nm "$OUT/lib/libsoup-3.0.a" 2> /dev/null) || port_fail "cannot read libsoup-3.0.a's symbols"
    for wanted in soup_session_new_with_options soup_session_send_async soup_session_websocket_connect_async \
        soup_cookie_jar_db_new soup_hsts_enforcer_db_new soup_tld_get_base_domain soup_brotli_decompressor_new \
        soup_client_message_io_http2_new soup_websocket_connection_send_message soup_multipart_input_stream_new; do
        echo "$syms" | grep -q " T $wanted\$" || port_fail "libsoup-3.0.a lacks $wanted"
    done
    # It starts no program and reads no environment but the two switches
    # upstream reads (SOUP_FORCE_HTTP1, SOUP_SERVER_HTTP2; UPSTREAM).
    ! echo "$syms" | grep -qE ' U (g_spawn_[a-z_]*|posix_spawn[a-z_]*|execv[a-z]*|system|popen|getenv|secure_getenv)$' \
        || port_fail "libsoup-3.0.a starts programs or reads the environment by getenv: NTLM's helper is built"
    ! llvm-strings "$OUT/lib/libsoup-3.0.a" | grep -E '/home/|/usr/|/etc/|(^|[^a-z_])ntlm_auth([^a-z_]|$)|NTLMUSER' \
        || port_fail "libsoup-3.0.a names a host path or NTLM's helper"
    # Upstream's tests and the files they read (G_TEST_SRCDIR and
    # G_TEST_BUILDDIR are both upstream/ on the disk).
    for name in $UPSTREAM_TESTS; do
        [ -f "$BUILD/tests/$name-test" ] || port_fail "upstream's $name-test was not built"
        cp "$BUILD/tests/$name-test" "$OUT/testdata/upstream/$name-test"
    done
    for file in index.txt test-cert.pem test-key.pem test-cert-2.pem test-key-2.pem; do
        cp "$SRC/tests/$file" "$OUT/testdata/upstream/" || port_fail "no tests/$file"
    done
    cp "$BUILD/tests/soup-tests.gresource" "$OUT/testdata/upstream/" || port_fail "no soup-tests.gresource"
    mkdir -p "$OUT/testdata/upstream/compressed-data"
    for file in uncompressed.txt compressed.br corrupt.br; do
        cp "$SRC/tests/compressed-data/$file" "$OUT/testdata/upstream/compressed-data/" || port_fail "no compressed-data/$file"
    done
    cp "$SRC/COPYING" "$OUT/testdata/LICENSE"
    rm -rf "$BUILD"
    testdata_list > "$OUT/.taaj-testdata"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi
TOBJ=$OUT/obj
mkdir -p "$TOBJ"
TEST=$PORT_ROOT/ports/libsoup/libsoup-test.c
TEST_INCLUDES="-I $OUT/include/libsoup-3.0 -I $GLIB_DIR/include/glib-2.0 -I $GLIB_DIR/lib/glib-2.0/include -I $GLIB_DIR/include/gio-unix-2.0 -I $NGHTTP2_DIR/include -I $BROTLI_DIR/include -I $PORT_ROOT/ports/zlib -I $PORT_ROOT/tools"
if [ ! -f "$TOBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$TOBJ/test.o")" ]; then
    echo "  CC      libsoup-test.c ($ARCH)"
    # shellcheck disable=SC2086
    clang $TEST_CFLAGS $MAP -DZ_HAVE_UNISTD_H $TEST_INCLUDES -c "$TEST" -o "$TOBJ/test.o" || port_fail "libsoup-test.c did not compile"
fi
port_link "$OUT/libsoup-test" "$TOBJ/test.o" "$OUT/lib/libsoup-3.0.a" "$GLIB_DIR/lib/libgio-2.0.a" \
    "$GLIB_DIR/lib/libgobject-2.0.a" "$GLIB_DIR/lib/libgmodule-2.0.a" "$GLIB_DIR/lib/libglib-2.0.a" \
    "$PCRE2_DIR/lib/libpcre2-8.a" "$FFI_DIR/lib/libffi.a" "$NGHTTP2_DIR/lib/libnghttp2.a" "$PSL_DIR/lib/libpsl.a" \
    "$BROTLI_DIR/lib/libbrotlienc.a" "$BROTLI_DIR/lib/libbrotlidec.a" "$BROTLI_DIR/lib/libbrotlicommon.a" \
    "$SQLITE_DIR/lib/libsqlite3.a" "$ZLIB_A"
echo "build-libsoup: $OUT/lib/libsoup-3.0.a ($(wc -c < "$OUT/lib/libsoup-3.0.a") bytes), $OUT/libsoup-test ($(wc -c < "$OUT/libsoup-test") bytes)"
