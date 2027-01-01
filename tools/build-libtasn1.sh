#!/bin/sh
# build-libtasn1.sh - libtasn1 (ports/libtasn1, webkit-1: the DER
# encoder and decoder behind WebKit's Web Crypto key formats, SPKI and
# PKCS #8, in PAL's tasn1 code) as a static library for TheTaaJ, and its
# boot test.
#
#   usage: build-libtasn1.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (the release), OUT/build (its
#            configured tree), and the results: OUT/include (libtasn1.h),
#            OUT/lib/libtasn1.a, OUT/lib/pkgconfig/libtasn1.pc,
#            OUT/libtasn1-test (ports/libtasn1/libtasn1-test.c, its
#            object in OUT/obj) and its disk's files, OUT/testdata:
#            upstream's test programs, built for TheTaaJ, the files they
#            and its shell tests read, WebKit's WebCrypto.asn and the
#            Wycheproof keys (keys.txt)
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# The release (ports/libtasn1/UPSTREAM) is downloaded once into
# host-tools/ and checked against its SHA-256 every time. It is
# configured by its own configure script for $ARCH-unknown-linux-musl
# (the host name only chooses configure's defaults: every answer comes
# from compiling, and linking, against TheTaaJ's own headers and C
# library, through OUT/taaj-cc, which links with ld.lld as
# ports/mesa/taaj-cc does) and built static by its own Makefiles:
# the library alone - no documentation, no shared library, no symbol
# map, and no tools: asn1Parser, asn1Coding and asn1Decoding are not
# built at all (their gnulib wants stdio internals TheTaaJ's C library
# does not give, __fseterr), and the library calls upstream's shell
# tests make through them are made by the boot test itself. The ASN.1
# grammar's parser is the release's lib/ASN1.c, never made again by
# bison.
# ports/libtasn1/libtasn1.patch (ports/libtasn1/UPSTREAM says why):
# decoding (strict or not) refuses an empty SEQUENCE whose members must
# be there, a length whose own bytes are cut off, and an identifier whose
# last arc is cut short; and upstream's later fix to a name buffer one
# byte short.
set -eu
PORT_NAME=libtasn1
. "$(dirname "$0")/port-common.sh"
port_args "$@"
for tool in make patch llvm-nm llvm-ar llvm-ranlib cc python3; do
    command -v $tool > /dev/null || port_fail "no $tool on the host (sudo apt install make patch llvm gcc python3)"
done

VERSION=4.21.0
SHA256=1d8a444a223cc5464240777346e125de51d8e6abf0b8bac742ac84609167dc87
TARBALL=$PORT_ROOT/host-tools/libtasn1-$VERSION.tar.gz
port_fetch "$TARBALL" "https://ftp.gnu.org/gnu/libtasn1/libtasn1-$VERSION.tar.gz" "$SHA256" "libtasn1 $VERSION's source"
PATCH=$PORT_ROOT/ports/libtasn1/libtasn1.patch
# Project Wycheproof's files with DER keys (the libgcrypt port's commit,
# ports/libgcrypt/UPSTREAM): SPKI of P-256, P-384, P-521, Ed25519 and
# RSA (rsaEncryption; the PSS file's key is the same, so dropped as a
# duplicate), PKCS #8 of RSA, each with the key's
# numbers beside it. Made into OUT/testdata/keys.txt by
# ports/libtasn1/keys.py.
WYCHEPROOF_COMMIT=cb2308fa39a7451e03405ef4796d62dc9924d82d
WYCHEPROOF=$PORT_ROOT/host-tools/wycheproof-$WYCHEPROOF_COMMIT
WYCHEPROOF_FILES="
ecdsa_secp256r1_sha256_p1363_test c60de693930e386c3a5472d08081623ef8504decc54b38ac01ec6b2a2575c986
ecdsa_secp384r1_sha384_p1363_test e27344bf6daae75fa19663620883809f91c79fc4b4420eff9eae8036b34476be
ecdsa_secp521r1_sha512_p1363_test d294cbe0485dff0a2c53f6b363103ddb81c444e7e5ee44df56549ea92b873840
ed25519_test ea80ffebac085e21cb9d3e903e7fa2b448d96702da5b31f061d0b83b430b74b3
rsa_oaep_2048_sha1_mgf1sha1_test 2c7b3694cd9265eb88ddb586ca29aefcea02938bde772e19a71a4fa601fc71c5
rsa_oaep_2048_sha256_mgf1sha256_test 83dce701e3d8640ac56e6d7bf37a5a8f9bd6a336e1e932a1e9bfe4ba9c5ea3a9
rsa_pss_2048_sha256_mgf1_32_test 7f6efafc160f4816b96cbf1c12188a31051d7e3f001e27505d9edb5f2a0e325c
rsa_signature_2048_sha256_test 94a917b01ff50fb874cfc05bf29b4af44868d944a6558201cf18380da93fb393
"
mkdir -p "$WYCHEPROOF"
echo "$WYCHEPROOF_FILES" | while read -r name hash; do
    [ -n "$name" ] || continue
    port_fetch "$WYCHEPROOF/$name.json" "https://raw.githubusercontent.com/C2SP/wycheproof/$WYCHEPROOF_COMMIT/testvectors_v1/$name.json" \
        "$hash" "Wycheproof's $name.json"
done
JOBS=${JOBS:-2}

# Upstream's C tests ("ctests" in tests/Makefile.am), each run by the
# boot test (libtasn1-test.c lists them too), and the files its tests
# read (TESTS_ENVIRONMENT's, and the shell tests').
TESTS="Test_parser Test_tree Test_encoding Test_indefinite Test_errors Test_simple Test_overflow Test_strings Test_choice
Test_encdec copynode coding-decoding2 strict-der Test_choice_ocsp ocsp-basic-response octet-string coding-long-oid
object-id-decoding spc_pe_image_data setof CVE-2018-1000654 reproducers object-id-encoding version"
TEST_INPUTS="Test_parser.asn Test_tree.asn choice.asn coding-decoding2.asn pkix.asn setof.asn crl.der TestIndef.p12
TestIndef2.p12 TestIndef3.der Test_encoding.asn ocsp.der ocsp-basic-response.der mscat.asn spc_pe_image_data.der
TestCertOctetOverflow.der cert-invalid-time.der crlf.cer invalid-assignments1.txt invalid-assignments2.txt
assignments.asn.out pkix.asn.out Test_oid_invalid.asn invalid-oid-assignments.txt CVE-2018-1000654-1.asn
CVE-2018-1000654-2.asn"

# OUT/taaj-cc: TheTaaJ's compiler for configure and make - clang with
# CFLAGS (the target, TheTaaJ's headers and nothing of the host's),
# linking through ports/mesa/taaj-cc (ld.lld, the C library by name, so
# a function libc.a lacks is found missing). A compile and link with no
# -o (configure's first test) writes a.out, as cc does. (The libgcrypt
# port's, the same.)
port_meson_path "$OUT" "$PORT_ROOT" "$LIBC_A" "$(command -v clang)"
port_meson_check_words "$LDFLAGS $CFLAGS $MAP"
{
    echo "#!/bin/sh"
    echo "# Made by tools/build-libtasn1.sh: TheTaaJ's C compiler for $ARCH."
    echo "TAAJ_CLANG='$(command -v clang)' TAAJ_CLANGXX=false TAAJ_LDFLAGS='$LDFLAGS' TAAJ_CXX_LDFLAGS= TAAJ_LIBCXX_A= TAAJ_LIBC_A='$LIBC_A'"
    echo "export TAAJ_CLANG TAAJ_CLANGXX TAAJ_LDFLAGS TAAJ_CXX_LDFLAGS TAAJ_LIBCXX_A TAAJ_LIBC_A"
    echo "flags='$CFLAGS $MAP'"
    echo "output="
    echo "for argument; do"
    echo "    case \$argument in"
    echo "        -o) output=given ;;"
    echo "        -c | -E | -S | -M | -MM | --version | -V | -qversion | -version | -v | -dumpversion | -dumpmachine | -print-*) output=none ;;"
    echo "    esac"
    echo "done"
    echo "case \$output in"
    echo "    none) exec '$(command -v clang)' \$flags \"\$@\" ;;"
    echo "    given) exec '$PORT_ROOT/ports/mesa/taaj-cc' c \$flags \"\$@\" ;;"
    echo "    *) exec '$PORT_ROOT/ports/mesa/taaj-cc' c \$flags \"\$@\" -o a.out ;;"
    echo "esac"
} > "$OUT/taaj-cc.new"
chmod +x "$OUT/taaj-cc.new"
if cmp -s "$OUT/taaj-cc.new" "$OUT/taaj-cc"; then rm -f "$OUT/taaj-cc.new"; else mv "$OUT/taaj-cc.new" "$OUT/taaj-cc"; fi

SRC=$OUT/src
BUILD=$OUT/build
find "$PORT_ROOT/libc/include" -name '*.h' > "$OUT/.taaj-headers" || port_fail "cannot list the C library's headers"
LC_ALL=C sort -o "$OUT/.taaj-headers" "$OUT/.taaj-headers"
{ echo "$VERSION $ARCH $CFLAGS $LDFLAGS $PORT_CC $TEST_CFLAGS $MAP" && clang --version &&
    cat "$0" "$PORT_ROOT/tools/port-common.sh" "$PORT_ROOT/ports/mesa/taaj-cc" "$OUT/taaj-cc" "$PATCH" \
        "$PORT_ROOT/ports/libtasn1/keys.py" "$PORT_ROOT/ports/libtasn1/WebCrypto.asn" &&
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
if [ ! -f "$OUT/lib/libtasn1.a" ] || [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ] || [ ! -f "$OUT/.taaj-testdata" ] ||
    [ "$(testdata_list)" != "$(cat "$OUT/.taaj-testdata")" ]; then
    echo "build-libtasn1: building libtasn1 $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$BUILD" "$OUT/include" "$OUT/lib" "$OUT/bin" "$OUT/share" "$OUT/testdata" "$OUT/obj" "$OUT/.taaj-stamp" \
        "$OUT/.taaj-testdata"
    mkdir -p "$SRC" "$BUILD" "$OUT/testdata" "$OUT/obj"
    tar -xzf "$TARBALL" -C "$SRC" --strip-components=1
    patch -d "$SRC" -p1 --fuzz=0 --no-backup-if-mismatch < "$PATCH" > "$OUT/patch.log" 2>&1 \
        || { cat "$OUT/patch.log" >&2; port_fail "ports/libtasn1/libtasn1.patch does not apply"; }
    # The grammar's parser as released: bison is never run (the release's
    # lib/ASN1.c is not older than lib/ASN1.y - the tarball gives every
    # file one time - and YACC is false).
    [ ! "$SRC/lib/ASN1.y" -nt "$SRC/lib/ASN1.c" ] || port_fail "the release's lib/ASN1.c is older than its grammar"
    # Upstream's check for calls that are not thread safe, on the
    # library's sources, run here on the host (tests/threadsafety.sh).
    (cd "$SRC/tests" && EGREP="grep -E" sh ./threadsafety.sh $(find ../lib -name '*.c' | LC_ALL=C sort)) > "$OUT/threadsafety.log" 2>&1 \
        || { cat "$OUT/threadsafety.log" >&2; port_fail "libtasn1's sources call a function that is not thread safe"; }
    build=$(sh "$SRC/build-aux/config.guess")
    # The environment's compilers and flags stay out; CFLAGS is empty
    # (OUT/taaj-cc has them), not configure's "-g -O2".
    echo "  CONFIG  libtasn1 $VERSION ($ARCH)"
    (cd "$BUILD" && env -u CPPFLAGS -u LDFLAGS -u LIBS -u CPATH -u C_INCLUDE_PATH -u LIBRARY_PATH -u PKG_CONFIG_PATH \
        CC="$OUT/taaj-cc" CFLAGS= AR=llvm-ar RANLIB=llvm-ranlib NM=llvm-nm YACC=false CC_FOR_BUILD=cc PKG_CONFIG=false \
        "$SRC/configure" --host="$ARCH-unknown-linux-musl" --build="$build" --prefix="$OUT" --enable-static --disable-shared \
        --disable-doc --disable-gtk-doc --disable-valgrind-tests --disable-ld-version-script --disable-gcc-warnings \
        --disable-fuzzing > configure.log 2>&1) \
        || { tail -30 "$BUILD/configure.log" >&2; port_fail "configure failed ($BUILD/configure.log)"; }
    echo "  MAKE    libtasn1 $VERSION ($ARCH)"
    make -C "$BUILD/lib" -j"$JOBS" V=1 > "$BUILD/make.log" 2>&1 \
        || { grep -E 'error' "$BUILD/make.log" | head -20 >&2; port_fail "the library did not build ($BUILD/make.log)"; }
    ! grep -q -E '(^| )(bison|yacc|false) ' "$BUILD/make.log" || port_fail "make ran the grammar's parser generator ($BUILD/make.log)"
    make -C "$BUILD/lib" install-libLTLIBRARIES install-includeHEADERS install-pkgconfigDATA > "$BUILD/install.log" 2>&1 \
        || port_fail "the library did not install ($BUILD/install.log)"
    rm -f "$OUT/lib"/*.la
    for wanted in include/libtasn1.h lib/libtasn1.a lib/pkgconfig/libtasn1.pc; do
        [ -f "$OUT/$wanted" ] || port_fail "the install made no $wanted"
    done
    # What is in the library: the calls WebKit's PAL makes, and nothing of
    # a shared library's.
    syms=$(llvm-nm "$OUT/lib/libtasn1.a" 2> /dev/null) || port_fail "cannot read libtasn1.a's symbols"
    for wanted in asn1_array2tree asn1_create_element asn1_der_decoding2 asn1_read_value asn1_read_value_type asn1_der_coding \
        asn1_write_value asn1_delete_structure asn1_parser2tree asn1_check_version; do
        echo "$syms" | grep -q " T $wanted\$" || port_fail "libtasn1.a lacks $wanted"
    done

    # Upstream's tests, built for TheTaaJ by upstream's Makefile, for the
    # test disk only.
    echo "  MAKE    libtasn1's tests ($ARCH)"
    # shellcheck disable=SC2086
    make -C "$BUILD/tests" -j"$JOBS" V=1 $TESTS > "$BUILD/tests.log" 2>&1 \
        || { grep -E 'error' "$BUILD/tests.log" | head -20 >&2; port_fail "libtasn1's tests did not build ($BUILD/tests.log)"; }
    ! grep -q 'asn1Parser' "$BUILD/tests.log" || port_fail "the tests' build ran asn1Parser ($BUILD/tests.log)"
    # Upstream's compiler warnings, kept to be read.
    grep -h 'warning:' "$BUILD/make.log" "$BUILD/tests.log" > "$OUT/warnings.log" || true
    for test in $TESTS; do
        cp "$BUILD/tests/$test" "$OUT/testdata/$test" || port_fail "no upstream test $test"
    done
    for input in $TEST_INPUTS; do
        cp "$SRC/tests/$input" "$OUT/testdata/$input" || port_fail "no upstream test file $input"
    done
    mkdir -p "$OUT/testdata/invalid-x509" "$OUT/testdata/invalid-pkcs7" "$OUT/testdata/examples"
    cp "$SRC/tests/invalid-x509/"*.der "$OUT/testdata/invalid-x509/"
    cp "$SRC/tests/invalid-pkcs7/"*.der "$OUT/testdata/invalid-pkcs7/"
    [ "$(ls "$OUT/testdata/invalid-x509" | wc -l)" = 36 ] && [ "$(ls "$OUT/testdata/invalid-pkcs7" | wc -l)" = 3 ] \
        || port_fail "upstream's invalid-x509 and invalid-pkcs7 corpora are not 36 and 3 files"
    # crlf.sh's definitions are examples/pkix.asn.
    cp "$SRC/examples/pkix.asn" "$OUT/testdata/examples/pkix.asn"
    cp "$PORT_ROOT/ports/libtasn1/WebCrypto.asn" "$OUT/testdata/WebCrypto.asn"
    cp "$SRC/COPYING.LESSERv2" "$OUT/testdata/COPYING.LESSERv2"
    python3 -I "$PORT_ROOT/ports/libtasn1/keys.py" "$WYCHEPROOF" "$OUT/testdata/keys.txt" \
        || port_fail "Wycheproof's keys could not be made into testdata/keys.txt"
    testdata_list > "$OUT/.taaj-testdata"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

TOBJ=$OUT/obj
mkdir -p "$TOBJ"
TEST=$PORT_ROOT/ports/libtasn1/libtasn1-test.c
if [ ! -f "$TOBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$TOBJ/test.o")" ]; then
    echo "  CC      libtasn1-test.c ($ARCH)"
    clang $TEST_CFLAGS $MAP -I "$OUT/include" -I "$PORT_ROOT/tools" -c "$TEST" -o "$TOBJ/test.o" \
        || port_fail "libtasn1-test.c did not compile"
fi
port_link "$OUT/libtasn1-test" "$TOBJ/test.o" "$OUT/lib/libtasn1.a"
echo "build-libtasn1: $OUT/lib/libtasn1.a ($(wc -c < "$OUT/lib/libtasn1.a") bytes), $OUT/libtasn1-test ($(wc -c < "$OUT/libtasn1-test") bytes)"
