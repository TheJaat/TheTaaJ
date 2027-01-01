#!/bin/sh
# build-gio-taaj-tls.sh - GIO's TLS backend over taaj/tls.h
# (ports/gio-taaj-tls, webkit-1; docs/design/gio-tls.md) as a static
# library for TheTaaJ, and its boot test's program.
#
#   usage: build-gio-taaj-tls.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/include/gio-taaj-tls.h,
#            OUT/lib/libgio-taaj-tls.a, OUT/gio-taaj-tls-test
#            (ports/gio-taaj-tls/gio-taaj-tls-test.c, on the library,
#            libsoup and GLib), their objects in OUT/obj
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library, whose taaj/tls.h the library is written over
#
# The library is TheTaaJ's own code, so it is compiled as the ports' test
# programs are: every warning, as an error (only unused parameters are
# let be: GObject's virtual functions take what they do not use). No GIO
# module: the program registers the backend (taaj_gio_tls_register).
#
# The build checks the library (docs/design/gio-tls.md section 3): it
# references no g_signal_emit* and not g_tls_connection_emit_accept_certificate,
# and holds no string naming GIO's certificate-acceptance signal - so no
# handler connected to that signal can ever run - nor a host path.
set -eu
PORT_NAME=gio-taaj-tls
. "$(dirname "$0")/port-common.sh"
port_args "$@"
for tool in llvm-nm llvm-strings; do
    command -v $tool > /dev/null || port_fail "no $tool on the host (sudo apt install llvm)"
done

GLIB_DIR=$(port_sibling glib)
PCRE2_DIR=$(port_sibling pcre2)
FFI_DIR=$(port_sibling libffi)
SOUP_DIR=$(port_sibling libsoup)
NGHTTP2_DIR=$(port_sibling nghttp2)
PSL_DIR=$(port_sibling libpsl)
BROTLI_DIR=$(port_sibling brotli)
SQLITE_DIR=$(port_sibling sqlite)
ZLIB_A=$(dirname "$LIBC_A")/libz.a
[ -f "$ZLIB_A" ] || port_fail "no zlib at $ZLIB_A (make zlib64 or zlib-aarch64)"
SRC=$PORT_ROOT/ports/gio-taaj-tls
OBJ=$OUT/obj
mkdir -p "$OBJ" "$OUT/lib" "$OUT/include"
GLIB_INCLUDES="-I $GLIB_DIR/include/glib-2.0 -I $GLIB_DIR/lib/glib-2.0/include -I $GLIB_DIR/include/gio-unix-2.0"
LIB_CFLAGS="$TEST_CFLAGS -Wno-unused-parameter $MAP"

# Made again when the source, a header it reads, the flags or GLib
# changed.
{ echo "$ARCH $TEST_CFLAGS $LDFLAGS $PORT_CC" && cat "$0" "$PORT_ROOT/tools/port-common.sh" "$GLIB_DIR/.taaj-stamp" \
    "$SOUP_DIR/.taaj-stamp" "$PORT_ROOT/libc/include/taaj/tls.h" && sha256sum "$LIBC_A"; } > "$OUT/.taaj-stamp-input" \
    || port_fail "cannot read what the build depends on"
stamp=$(sha256sum < "$OUT/.taaj-stamp-input" | cut -d' ' -f1)
rm -f "$OUT/.taaj-stamp-input"
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ]; then
    rm -f "$OBJ"/*.o "$OUT/lib/libgio-taaj-tls.a" "$OUT/gio-taaj-tls-test"
fi

if [ ! -f "$OBJ/gio-taaj-tls.o" ] || [ -n "$(find "$SRC/gio-taaj-tls.c" "$SRC/gio-taaj-tls.h" -newer "$OBJ/gio-taaj-tls.o")" ]; then
    echo "  CC      gio-taaj-tls.c ($ARCH)"
    # shellcheck disable=SC2086
    clang $LIB_CFLAGS $GLIB_INCLUDES -c "$SRC/gio-taaj-tls.c" -o "$OBJ/gio-taaj-tls.o" \
        || port_fail "gio-taaj-tls.c did not compile"
fi
port_archive "$OUT/lib/libgio-taaj-tls.a" "$OBJ/gio-taaj-tls.o"
cp "$SRC/gio-taaj-tls.h" "$OUT/include/"

# The library's own checks (section 3; and no host path in it).
syms=$(llvm-nm "$OUT/lib/libgio-taaj-tls.a" 2> /dev/null) || port_fail "cannot read libgio-taaj-tls.a's symbols"
echo "$syms" | grep -q ' T taaj_gio_tls_register$' || port_fail "libgio-taaj-tls.a lacks taaj_gio_tls_register"
echo "$syms" | grep -q ' U taaj_tls_client_options$' || port_fail "libgio-taaj-tls.a does not use taaj_tls_client_options"
! echo "$syms" | grep -Eq ' U (g_signal_emit[a-z_]*|g_tls_connection_emit_accept_certificate)$' \
    || port_fail "libgio-taaj-tls.a references g_signal_emit* or g_tls_connection_emit_accept_certificate"
# (The name is put together here so that this script's own text does
# not hold it whole.)
signal_name="accept-""certificate"
strings=$(llvm-strings "$OUT/lib/libgio-taaj-tls.a") && [ -n "$strings" ] || port_fail "cannot read libgio-taaj-tls.a's strings"
echo "$strings" | grep -q 'taaj_gio_tls_register\|TaajTlsBackend' || port_fail "llvm-strings gave libgio-taaj-tls.a's strings wrongly"
! echo "$strings" | grep -q -- "$signal_name" \
    || port_fail "libgio-taaj-tls.a holds the string \"$signal_name\""
! echo "$strings" | grep -E '/home/|/usr/|/tmp/' \
    || port_fail "libgio-taaj-tls.a names a host path"

TEST_INCLUDES="-I $SRC -I $SOUP_DIR/include/libsoup-3.0 $GLIB_INCLUDES -I $PORT_ROOT/tools"
if [ ! -f "$OBJ/test.o" ] || [ -n "$(find "$SRC/gio-taaj-tls-test.c" "$SRC/gio-taaj-tls.h" "$PORT_ROOT/tools/port-test.h" -newer "$OBJ/test.o")" ]; then
    echo "  CC      gio-taaj-tls-test.c ($ARCH)"
    # shellcheck disable=SC2086
    clang $TEST_CFLAGS $MAP $TEST_INCLUDES -c "$SRC/gio-taaj-tls-test.c" -o "$OBJ/test.o" \
        || port_fail "gio-taaj-tls-test.c did not compile"
fi
port_link "$OUT/gio-taaj-tls-test" "$OBJ/test.o" "$OUT/lib/libgio-taaj-tls.a" "$SOUP_DIR/lib/libsoup-3.0.a" \
    "$GLIB_DIR/lib/libgio-2.0.a" "$GLIB_DIR/lib/libgobject-2.0.a" "$GLIB_DIR/lib/libgmodule-2.0.a" \
    "$GLIB_DIR/lib/libglib-2.0.a" "$PCRE2_DIR/lib/libpcre2-8.a" "$FFI_DIR/lib/libffi.a" "$NGHTTP2_DIR/lib/libnghttp2.a" \
    "$PSL_DIR/lib/libpsl.a" "$BROTLI_DIR/lib/libbrotlienc.a" "$BROTLI_DIR/lib/libbrotlidec.a" \
    "$BROTLI_DIR/lib/libbrotlicommon.a" "$SQLITE_DIR/lib/libsqlite3.a" "$ZLIB_A"
echo "$stamp" > "$OUT/.taaj-stamp"
echo "build-gio-taaj-tls: $OUT/lib/libgio-taaj-tls.a ($(wc -c < "$OUT/lib/libgio-taaj-tls.a") bytes), $OUT/gio-taaj-tls-test ($(wc -c < "$OUT/gio-taaj-tls-test") bytes)"
