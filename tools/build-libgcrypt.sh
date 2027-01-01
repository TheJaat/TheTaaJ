#!/bin/sh
# build-libgcrypt.sh - libgcrypt and libgpg-error (ports/libgcrypt,
# webkit-1: the cryptography behind WebKit's Web Crypto API, which WPE
# always builds with USE_GCRYPT) as static libraries for TheTaaJ, and
# their boot test.
#
#   usage: build-libgcrypt.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src/libgpg-error and OUT/src/libgcrypt
#            (the releases; libgcrypt's patched), OUT/build/* (their
#            configured trees, kept for the tests' objects), and the
#            results: OUT/include (gcrypt.h, gpg-error.h, gpgrt.h),
#            OUT/lib/libgcrypt.a and OUT/lib/libgpg-error.a,
#            OUT/lib/pkgconfig/{libgcrypt,gpg-error}.pc, OUT/libgcrypt-test
#            (ports/libgcrypt/libgcrypt-test.c, its object in OUT/obj)
#            and its disk's files, OUT/testdata: upstream's test
#            programs (tests/), built for TheTaaJ, and the vector files
#            they read
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# The releases (ports/libgcrypt/UPSTREAM) are downloaded once into
# host-tools/ and checked against their SHA-256 every time. Each is
# configured by its own configure script for $ARCH-unknown-linux-musl
# (the host name only chooses configure's defaults: every answer comes
# from compiling, and linking, against TheTaaJ's own headers and C
# library, through OUT/taaj-cc, which links with ld.lld as
# ports/mesa/taaj-cc does) and built static by its own Makefiles.
# libgpg-error: no NLS, no documentation, no language bindings, no
# tests; its lock objects are made for TheTaaJ's pthread_mutex_t
# (src/gen-lock-obj.sh runs TheTaaJ's compiler), and its locks are
# always taken: gl_cv_have_weak=no, since with weak pthread symbols it
# takes them only when pthread_cancel is linked (USE_POSIX_THREADS_WEAK),
# which a static TheTaaJ program need not be.
# libgcrypt, minimal (ports/libgcrypt/UPSTREAM says why each):
#   ciphers      aes
#   public key   rsa ecc
#   digests      sha1 sha256 sha512, and sha3 and blake2: 1.12's kdf.c
#                and md.c refer to them whatever is chosen
#   kdfs         pkdf2
#   random       getentropy only: no jitter entropy (--disable-jent-
#                support), no RDRAND (--disable-drng-support), no
#                /dev/random, no other gatherer; the library must have
#                none of their symbols
#   no Padlock, no HMAC binary check, no documentation.
# Its assembly (AES-NI, SHA-NI, AVX, PCLMUL, and on AArch64 the ARMv8
# crypto extensions and NEON) is kept: it is code in the library's own
# text, chosen at run time by CPU features (x86's cpuid and xgetbv,
# AArch64's getauxval(AT_HWCAP)); nothing of libgcrypt writes code.
# ports/libgcrypt/libgcrypt.patch: tests/random.c's fork checks skipped
# on TheTaaJ, which has no fork (-D__TAAJ__ for every compile here).
set -eu
PORT_NAME=libgcrypt
. "$(dirname "$0")/port-common.sh"
port_args "$@"
for tool in bzip2 make patch llvm-nm cc; do
    command -v $tool > /dev/null || port_fail "no $tool on the host (sudo apt install bzip2 make patch llvm gcc)"
done

GPE_VERSION=1.62
GPE_SHA256=d83366a8b18ed79fcd8225bf5711bf7091edde40728b6a490b8ad0a7c012efd7
GPE_TARBALL=$PORT_ROOT/host-tools/libgpg-error-$GPE_VERSION.tar.bz2
port_fetch "$GPE_TARBALL" "https://gnupg.org/ftp/gcrypt/libgpg-error/libgpg-error-$GPE_VERSION.tar.bz2" "$GPE_SHA256" "libgpg-error $GPE_VERSION's source"
VERSION=1.12.5
SHA256=e44f3071bd66b6b06b7982af42bef28001984f7ea240f9fa74b575202686cbdd
TARBALL=$PORT_ROOT/host-tools/libgcrypt-$VERSION.tar.bz2
port_fetch "$TARBALL" "https://gnupg.org/ftp/gcrypt/libgcrypt/libgcrypt-$VERSION.tar.bz2" "$SHA256" "libgcrypt $VERSION's source"
PATCH=$PORT_ROOT/ports/libgcrypt/libgcrypt.patch
# Project Wycheproof's vectors (ports/libgcrypt/UPSTREAM), at one
# commit, each file checked against its SHA-256; made into
# OUT/testdata/wycheproof.txt by ports/libgcrypt/wycheproof.py.
WYCHEPROOF_COMMIT=cb2308fa39a7451e03405ef4796d62dc9924d82d
WYCHEPROOF=$PORT_ROOT/host-tools/wycheproof-$WYCHEPROOF_COMMIT
WYCHEPROOF_FILES="
aes_cbc_pkcs5_test e45234427e10cf91f27324e52afe8c00906f294dbae061535e2ae13dd300a46a
aes_gcm_test 985e5ecc172e181eaf49e89508b9470dcf478002eb7e8559c707eb42dc97dfe7
aes_wrap_test 2fdb3661fd8823d1ec50e03886b24066415018975677dff83d83e77f5a51562d
ecdh_secp256r1_ecpoint_test 648f16d077caf2400d02331ca51f44744c72c799830c8d0595d0b18b6dd9f886
ecdh_secp384r1_ecpoint_test ffa7835fe1de359dff762c8f1272b98acebd5578e2f855d969051ff956c6dca3
ecdh_secp521r1_ecpoint_test 87aba8739c96de2bde8c75b60ffea09d0493192c4d9543d1d969e5e998931f35
ecdsa_secp256r1_sha256_p1363_test c60de693930e386c3a5472d08081623ef8504decc54b38ac01ec6b2a2575c986
ecdsa_secp384r1_sha384_p1363_test e27344bf6daae75fa19663620883809f91c79fc4b4420eff9eae8036b34476be
ecdsa_secp521r1_sha512_p1363_test d294cbe0485dff0a2c53f6b363103ddb81c444e7e5ee44df56549ea92b873840
ed25519_test ea80ffebac085e21cb9d3e903e7fa2b448d96702da5b31f061d0b83b430b74b3
hmac_sha1_test b521c6180a862247986392d3cb49b511fc7fe790e75bee236f84e36ca290c7c0
hmac_sha256_test 2d201cfa61d1bf95e6f5d07d96634b4a348b31e8eaa277ad7c8d09677b7a743f
hmac_sha384_test 28b9776e979dd755d852ca471043ea6cedce8b15f7a28abdf6ea9efd982b43c0
hmac_sha512_test b6c90477bdb4a6fc8ee3d1f7b2c0b69a8dfffab34718abaa6cabd71cc2ba1207
pbkdf2_hmacsha1_test 5ef5307e119bd118da50ad276426ed3baade2d093e93b643a1d70be0bf0b861a
pbkdf2_hmacsha256_test 1bf37af2cefe40c829ee9ecebb3505bb6424be8824bc97aa3e1c2076e860d192
rsa_oaep_2048_sha1_mgf1sha1_test 2c7b3694cd9265eb88ddb586ca29aefcea02938bde772e19a71a4fa601fc71c5
rsa_oaep_2048_sha256_mgf1sha256_test 83dce701e3d8640ac56e6d7bf37a5a8f9bd6a336e1e932a1e9bfe4ba9c5ea3a9
rsa_pss_2048_sha256_mgf1_32_test 7f6efafc160f4816b96cbf1c12188a31051d7e3f001e27505d9edb5f2a0e325c
rsa_signature_2048_sha256_test 94a917b01ff50fb874cfc05bf29b4af44868d944a6558201cf18380da93fb393
x25519_test 35c3f5231cf25cc640b524d403461deee9e49441d5d915a3a25b2c8ff5adbe7d
"
mkdir -p "$WYCHEPROOF"
echo "$WYCHEPROOF_FILES" | while read -r name hash; do
    [ -n "$name" ] || continue
    port_fetch "$WYCHEPROOF/$name.json" "https://raw.githubusercontent.com/C2SP/wycheproof/$WYCHEPROOF_COMMIT/testvectors_v1/$name.json" \
        "$hash" "Wycheproof's $name.json"
done
JOBS=${JOBS:-2}

# Upstream's test programs, each run by the boot test (libgcrypt-test.c
# lists them too), and the vector files they read.
TESTS="version t-secmem mpitests t-sexp t-convert t-mpi-bit t-mpi-point t-lock prime basic keygen pubkey hmac
hashtest t-kdf keygrip aeswrap random t-kem t-thread-local t-fips-service-ind t-cipher-internal t-sntrup761 pkcs1v2
t-rsa-pss t-rsa-15 t-rsa-testparm curves t-ecdsa t-ed25519 t-cv25519 t-x448 t-ed448"
TEST_INPUTS="t-ecdsa.inp t-ed25519.inp t-ed448.inp t-rsa-15.inp t-rsa-pss.inp"

# OUT/taaj-cc: TheTaaJ's compiler for configure and make - clang with
# CFLAGS (the target, TheTaaJ's headers and nothing of the host's) and
# -D__TAAJ__, linking through ports/mesa/taaj-cc (ld.lld, the C library
# by name, so a function libc.a lacks is found missing). A compile and
# link with no -o (configure's first test) writes a.out, as cc does.
# Every flag is also given to src/gen-lock-obj.sh, which compiles with
# $CC alone.
port_meson_path "$OUT" "$PORT_ROOT" "$LIBC_A" "$(command -v clang)"
port_meson_check_words "$LDFLAGS $CFLAGS $MAP"
{
    echo "#!/bin/sh"
    echo "# Made by tools/build-libgcrypt.sh: TheTaaJ's C compiler for $ARCH."
    echo "TAAJ_CLANG='$(command -v clang)' TAAJ_CLANGXX=false TAAJ_LDFLAGS='$LDFLAGS' TAAJ_CXX_LDFLAGS= TAAJ_LIBCXX_A= TAAJ_LIBC_A='$LIBC_A'"
    echo "export TAAJ_CLANG TAAJ_CLANGXX TAAJ_LDFLAGS TAAJ_CXX_LDFLAGS TAAJ_LIBCXX_A TAAJ_LIBC_A"
    echo "flags='$CFLAGS $MAP -D__TAAJ__'"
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
find "$PORT_ROOT/libc/include" -name '*.h' > "$OUT/.taaj-headers" || port_fail "cannot list the C library's headers"
LC_ALL=C sort -o "$OUT/.taaj-headers" "$OUT/.taaj-headers"
{ echo "$GPE_VERSION $VERSION $ARCH $CFLAGS $LDFLAGS $PORT_CC $TEST_CFLAGS $MAP" && clang --version &&
    cat "$0" "$PORT_ROOT/tools/port-common.sh" "$PORT_ROOT/ports/mesa/taaj-cc" "$PATCH" "$OUT/taaj-cc" \
        "$PORT_ROOT/ports/libgcrypt/wycheproof.py" &&
    while IFS= read -r header; do cat "$header" || port_fail "cannot read $header"; done < "$OUT/.taaj-headers" &&
    sha256sum "$LIBC_A"; } > "$OUT/.taaj-stamp-input" || port_fail "cannot read what the build depends on"
stamp=$(sha256sum < "$OUT/.taaj-stamp-input" | cut -d' ' -f1)
rm -f "$OUT/.taaj-stamp-input" "$OUT/.taaj-headers"
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ] || [ ! -f "$OUT/lib/libgcrypt.a" ] ||
    [ ! -f "$OUT/testdata/basic" ]; then
    echo "build-libgcrypt: building libgpg-error $GPE_VERSION and libgcrypt $VERSION for TheTaaJ ($ARCH)..."
    rm -rf "$SRC" "$OUT/build" "$OUT/include" "$OUT/lib" "$OUT/bin" "$OUT/share" "$OUT/testdata" "$OUT/obj" "$OUT/.taaj-stamp"
    mkdir -p "$SRC/libgpg-error" "$SRC/libgcrypt" "$OUT/build/libgpg-error" "$OUT/build/libgcrypt" "$OUT/testdata" "$OUT/obj"
    tar -xjf "$GPE_TARBALL" -C "$SRC/libgpg-error" --strip-components=1
    tar -xjf "$TARBALL" -C "$SRC/libgcrypt" --strip-components=1
    patch -d "$SRC/libgcrypt" -p1 --fuzz=0 --no-backup-if-mismatch < "$PATCH" > "$OUT/patch.log" 2>&1 \
        || { cat "$OUT/patch.log" >&2; port_fail "ports/libgcrypt/libgcrypt.patch does not apply"; }
    build=$(sh "$SRC/libgcrypt/build-aux/config.guess")
    # The environment's compilers and flags stay out; CFLAGS is empty
    # (OUT/taaj-cc has them), not configure's "-g -O2".
    run_configure() {
        rc_dir=$1
        shift
        (cd "$rc_dir" && env -u CPPFLAGS -u LDFLAGS -u LIBS -u CPATH -u C_INCLUDE_PATH -u LIBRARY_PATH \
            -u PKG_CONFIG_PATH -u GPGRT_CONFIG CC="$OUT/taaj-cc" CFLAGS= AR=llvm-ar RANLIB=llvm-ranlib NM=llvm-nm \
            CC_FOR_BUILD=cc PKG_CONFIG=false "$@" --host="$ARCH-unknown-linux-musl" --build="$build" --prefix="$OUT" \
            --enable-static --disable-shared --disable-doc > configure.log 2>&1) \
            || { tail -30 "$rc_dir/configure.log" >&2; port_fail "configure failed in $rc_dir ($rc_dir/configure.log)"; }
    }
    echo "  CONFIG  libgpg-error $GPE_VERSION ($ARCH)"
    run_configure "$OUT/build/libgpg-error" "$SRC/libgpg-error/configure" gl_cv_have_weak=no \
        --disable-nls --disable-languages --disable-tests --enable-install-gpg-error-config=no
    grep -q '^#define USE_POSIX_THREADS 1' "$OUT/build/libgpg-error/config.h" \
        || port_fail "libgpg-error was not configured with POSIX threads"
    ! grep -q '^#define USE_POSIX_THREADS_WEAK' "$OUT/build/libgpg-error/config.h" \
        || port_fail "libgpg-error was configured to take its locks only when pthread_cancel is linked"
    # The lock object must be TheTaaJ's mutex: as big as pthread_mutex_t,
    # and all zero when free, as gen-lock-obj.sh writes it. A global
    # given PTHREAD_MUTEX_INITIALIZER lands in .bss (nm's B) only if
    # that initializer is all zero.
    echo '#include <pthread.h>
_Static_assert(sizeof(pthread_mutex_t) == MUTEX_SIZE, "size");
pthread_mutex_t taaj_free_mutex = PTHREAD_MUTEX_INITIALIZER;' > "$OUT/obj/mutex.c"
    size=$(sed -n 's/^ *volatile char _priv\[\([0-9]*\)\];/\1/p' "$OUT/build/libgpg-error/src/lock-obj-pub.native.h")
    [ -n "$size" ] || port_fail "libgpg-error's lock object has no size"
    "$OUT/taaj-cc" -DMUTEX_SIZE="$size" -c "$OUT/obj/mutex.c" -o "$OUT/obj/mutex.o" \
        || port_fail "libgpg-error's lock object ($size bytes) is not TheTaaJ's pthread_mutex_t"
    llvm-nm "$OUT/obj/mutex.o" | grep -q ' B taaj_free_mutex$' \
        || port_fail "TheTaaJ's PTHREAD_MUTEX_INITIALIZER is not all zero, as libgpg-error's lock object is"
    grep -q '^#define GPGRT_LOCK_INITIALIZER {1,{{0\(,0\)*}}}$' "$OUT/build/libgpg-error/src/lock-obj-pub.native.h" \
        || port_fail "libgpg-error's lock initializer is not its version and zeros"
    echo "  MAKE    libgpg-error $GPE_VERSION ($ARCH)"
    make -C "$OUT/build/libgpg-error/src" -j"$JOBS" V=1 > "$OUT/build/libgpg-error/make.log" 2>&1 \
        && make -C "$OUT/build/libgpg-error/src" install > "$OUT/build/libgpg-error/install.log" 2>&1 \
        || { grep -E 'error:' "$OUT/build/libgpg-error/make.log" | head -20 >&2; port_fail "libgpg-error did not build ($OUT/build/libgpg-error/make.log)"; }

    echo "  CONFIG  libgcrypt $VERSION ($ARCH)"
    run_configure "$OUT/build/libgcrypt" "$SRC/libgcrypt/configure" --with-libgpg-error-prefix="$OUT" \
        --enable-ciphers=aes --enable-pubkey-ciphers="rsa ecc" --enable-digests="sha1 sha256 sha512 sha3 blake2" \
        --enable-kdfs=pkdf2 --enable-random=getentropy --disable-jent-support --disable-drng-support \
        --disable-padlock-support --disable-dev-random --disable-hmac-binary-check
    summary=$(sed -n '/has been configured as follows/,$p' "$OUT/build/libgcrypt/configure.log")
    for line in "Enabled cipher algorithms: aes\$" "Enabled digest algorithms: sha1 sha256 sha512 sha3 blake2\$" \
        "Enabled kdf algorithms: *pkdf2\$" "Enabled pubkey algorithms: rsa ecc\$" "Random number generator: *getentropy\$" \
        "Try using jitter entropy: *no\$" "Try using DRNG (RDRAND): *\(no\|n/a\)\$" "Try using Padlock crypto: *\(no\|n/a\)\$"; do
        echo "$summary" | grep -q "$line" || port_fail "libgcrypt's configuration lacks \"$line\" ($OUT/build/libgcrypt/configure.log)"
    done
    grep -q '^#define HAVE_GETENTROPY 1' "$OUT/build/libgcrypt/config.h" || port_fail "libgcrypt's configure found no getentropy"
    grep -q '^#define HAVE_MMAP 1' "$OUT/build/libgcrypt/config.h" || port_fail "libgcrypt's configure found no mmap (secure memory)"
    echo "  MAKE    libgcrypt $VERSION ($ARCH)"
    for dir in compat mpi cipher random src; do
        make -C "$OUT/build/libgcrypt/$dir" -j"$JOBS" V=1 >> "$OUT/build/libgcrypt/make.log" 2>&1 \
            || { grep -E 'error:' "$OUT/build/libgcrypt/make.log" | head -20 >&2; port_fail "libgcrypt did not build in $dir ($OUT/build/libgcrypt/make.log)"; }
    done
    make -C "$OUT/build/libgcrypt/src" install-libLTLIBRARIES install-nodist_includeHEADERS install-pkgconfigDATA \
        > "$OUT/build/libgcrypt/install.log" 2>&1 || port_fail "libgcrypt did not install ($OUT/build/libgcrypt/install.log)"
    # Upstream's compiler warnings, kept to be read.
    grep -h 'warning:' "$OUT/build/libgpg-error/make.log" "$OUT/build/libgcrypt/make.log" > "$OUT/warnings.log" || true
    # Only what a program links with: no programs of libgpg-error's
    # (built for TheTaaJ, not the host), no m4 (and, once the tests are
    # linked, no libtool files).
    rm -rf "$OUT/bin" "$OUT/share"
    for wanted in include/gcrypt.h include/gpg-error.h include/gpgrt.h lib/libgcrypt.a lib/libgpg-error.a \
        lib/pkgconfig/libgcrypt.pc lib/pkgconfig/gpg-error.pc; do
        [ -f "$OUT/$wanted" ] || port_fail "the install made no $wanted"
    done

    # What is in the library: the calls WebKit's Web Crypto makes, the
    # one entropy source, and none of the others.
    syms=$(llvm-nm "$OUT/lib/libgcrypt.a" 2> /dev/null) || port_fail "cannot read libgcrypt.a's symbols"
    for wanted in gcry_check_version gcry_control gcry_cipher_open gcry_mac_open gcry_md_open gcry_kdf_derive gcry_pk_genkey \
        gcry_pk_encrypt gcry_pk_sign gcry_mpi_ec_mul _gcry_rndgetentropy_gather_random _gcry_cipher_spec_aes _gcry_cipher_spec_aes256 \
        _gcry_digest_spec_sha1 _gcry_digest_spec_sha256 _gcry_digest_spec_sha384 _gcry_digest_spec_sha512 _gcry_pubkey_spec_rsa \
        _gcry_pubkey_spec_ecc; do
        echo "$syms" | grep -q " [TtDdRrBb] $wanted\$" || port_fail "libgcrypt.a lacks $wanted"
    done
    echo "$syms" | grep -q ' U getentropy$' || port_fail "libgcrypt.a does not take its entropy from getentropy"
    for unwanted in _gcry_rndoldlinux_gather_random _gcry_rndunix_gather_random _gcry_rndegd_gather_random \
        jent_entropy_init jent_read_entropy _gcry_cipher_spec_chacha20 _gcry_digest_spec_md5 _gcry_pubkey_spec_dsa; do
        ! echo "$syms" | grep -q " [TtDdRrBb] $unwanted\$" || port_fail "libgcrypt.a has $unwanted, which this build leaves out"
    done
    # No device is opened for randomness: libgcrypt.a names no device.
    ! grep -a -q -e /dev/random -e /dev/urandom -e /dev/hwrng "$OUT/lib/libgcrypt.a" \
        || port_fail "libgcrypt.a names a random device"

    # Upstream's tests, built for TheTaaJ by upstream's Makefile.
    echo "  MAKE    libgcrypt's tests ($ARCH)"
    # shellcheck disable=SC2086
    make -C "$OUT/build/libgcrypt/tests" -j"$JOBS" V=1 $TESTS > "$OUT/build/libgcrypt/tests.log" 2>&1 \
        || { grep -E 'error' "$OUT/build/libgcrypt/tests.log" | head -20 >&2; port_fail "libgcrypt's tests did not build ($OUT/build/libgcrypt/tests.log)"; }
    rm -f "$OUT/lib"/*.la
    for test in $TESTS; do
        cp "$OUT/build/libgcrypt/tests/$test" "$OUT/testdata/$test" || port_fail "no upstream test $test"
    done
    for input in $TEST_INPUTS; do
        cp "$SRC/libgcrypt/tests/$input" "$OUT/testdata/$input"
    done
    cp "$SRC/libgcrypt/COPYING.LIB" "$OUT/testdata/COPYING.LIB"
    python3 -I "$PORT_ROOT/ports/libgcrypt/wycheproof.py" "$WYCHEPROOF" "$OUT/testdata/wycheproof.txt" \
        || port_fail "Wycheproof's vectors could not be made into testdata/wycheproof.txt"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

TOBJ=$OUT/obj
TEST=$PORT_ROOT/ports/libgcrypt/libgcrypt-test.c
if [ ! -f "$TOBJ/test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$TOBJ/test.o")" ]; then
    echo "  CC      libgcrypt-test.c ($ARCH)"
    clang $TEST_CFLAGS $MAP -I "$OUT/include" -I "$PORT_ROOT/tools" -c "$TEST" -o "$TOBJ/test.o" \
        || port_fail "libgcrypt-test.c did not compile"
fi
port_link "$OUT/libgcrypt-test" "$TOBJ/test.o" "$OUT/lib/libgcrypt.a" "$OUT/lib/libgpg-error.a"
echo "build-libgcrypt: $OUT/lib/libgcrypt.a ($(wc -c < "$OUT/lib/libgcrypt.a") bytes), $OUT/libgcrypt-test ($(wc -c < "$OUT/libgcrypt-test") bytes)"
