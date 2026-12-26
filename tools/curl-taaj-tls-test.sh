#!/bin/sh
# curl-taaj-tls-test.sh - curl's TLS for TheTaaJ (ports/cargo/
# curl-taaj-tls.c, k261-tls-1) tested on the host, no boot: the backend
# compiled into the host's build of the same curl (curl-sys's, as
# tools/build-cargo.sh patched it), over the tls crate's own C names
# (tls/src/c.rs: the code TheTaaJ's C library has) and
# ports/cargo/curl-taaj-tls-host.c for the two calls that need the
# machine; ports/cargo/curl-taaj-tls-test.c drives it through libcurl
# against tools/cargo-https-host.py with a test CA made here.
#
#   usage: curl-taaj-tls-test.sh CURL_SRC LOG
#
# CURL_SRC: curl's source in tools/build-cargo.sh's tree
# (OUT/patched/curl-sys-0.4.90+curl-8.21.0/curl). libcurl (CMake, no
# TLS library, static) and the tls crate are built once into
# $(dirname LOG)/curl-taaj-tls-host and kept; the backend, the shim and
# the test program each run. TAAJ_C, in the environment: another backend
# to compile in curl-taaj-tls.c's place (a mutant).

set -u
CURL_SRC=$1
LOG=$2
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
TAAJ_C=${TAAJ_C:-$ROOT/ports/cargo/curl-taaj-tls.c}
VENDOR_FROM=${VENDOR_FROM:-$ROOT/host-tools/rustc-1.100.0/vendor}

fail() {
    [ -n "${peer:-}" ] && kill "$peer" 2> /dev/null
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}
[ -f "$CURL_SRC/lib/vtls/vtls.c" ] || fail "no curl source in $CURL_SRC (tools/build-cargo.sh makes it)"
grep -q USE_TAAJTLS "$CURL_SRC/lib/vtls/vtls.c" || fail "$CURL_SRC is not patched for TheTaaJ's TLS"
for tool in cmake cc openssl; do
    command -v $tool > /dev/null || fail "no $tool on this host"
done

LOG_DIR=$(cd "$(dirname "$LOG")" && pwd)
KEEP=$LOG_DIR/curl-taaj-tls-host
WORK=$LOG_DIR/$(basename "$LOG").work
rm -rf "$WORK"
mkdir -p "$WORK" "$KEEP"
: > "$LOG"

# 1. Kept: libcurl for the host, and the tls crate as a static library.
if [ ! -f "$KEEP/curl/lib/libcurl.a" ]; then
    echo "  CMAKE   libcurl for the host (once)"
    cmake -S "$CURL_SRC" -B "$KEEP/curl" -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DBUILD_STATIC_LIBS=ON \
        -DBUILD_CURL_EXE=OFF -DBUILD_TESTING=OFF -DBUILD_LIBCURL_DOCS=OFF -DBUILD_MISC_DOCS=OFF -DENABLE_CURL_MANUAL=OFF \
        -DCURL_ENABLE_SSL=OFF -DUSE_NGHTTP2=OFF -DCURL_USE_LIBPSL=OFF -DCURL_USE_LIBSSH2=OFF -DUSE_LIBIDN2=OFF \
        -DCURL_ZLIB=OFF -DCURL_BROTLI=OFF -DCURL_ZSTD=OFF -DCURL_DISABLE_LDAP=ON -DCURL_USE_GSSAPI=OFF -DBUILD_EXAMPLES=OFF -DCMAKE_DISABLE_FIND_PACKAGE_Perl=ON \
        -DCMAKE_C_FLAGS="-DUSE_TAAJTLS" >> "$LOG" 2>&1 \
        || fail "cmake could not configure curl"
    cmake --build "$KEEP/curl" -j4 >> "$LOG" 2>&1 || fail "curl did not build"
fi
# (tls is no_std: a crate of std's around it makes the static library,
# every C name of tls's in it.)
TLS_A=$KEEP/tlsc/target/release/libtlsc.a
mkdir -p "$KEEP/tlsc/src"
printf '[package]\nname = "tlsc"\nversion = "0.1.0"\nedition = "2021"\npublish = false\n[lib]\ncrate-type = ["staticlib"]\n[dependencies]\ntls = { path = "%s/tls", features = ["c"] }\n[workspace]\n' "$ROOT" > "$KEEP/tlsc/Cargo.toml"
echo 'pub use tls;' > "$KEEP/tlsc/src/lib.rs"
echo "  CARGO   tls (--features c) as a static library"
(cd "$KEEP/tlsc" && RUSTFLAGS="-L native=$ROOT/build/crypto-c/host" cargo build -q --release) >> "$LOG" 2>&1 \
    || fail "the tls crate did not build (make crypto-c-host first)"
[ -f "$TLS_A" ] || fail "no $TLS_A"

# 2. Each run: the backend, the shim, the test, linked. taaj/tls.h alone
#    from the C library's headers (the rest of them are TheTaaJ's).
mkdir -p "$WORK/include/taaj"
cp "$ROOT/libc/include/taaj/tls.h" "$WORK/include/taaj/"
FLAGS="-O1 -g -Wall -Wextra -Werror=implicit-function-declaration -I$WORK/include"
CURL_FLAGS="-DHAVE_CONFIG_H -DBUILDING_LIBCURL -DCURL_STATICLIB -DUSE_TAAJTLS -I$CURL_SRC/include -I$CURL_SRC/lib -I$KEEP/curl/lib"
# shellcheck disable=SC2086
cc $FLAGS $CURL_FLAGS -c "$TAAJ_C" -o "$WORK/taaj.o" >> "$LOG" 2>&1 || fail "the backend did not compile"
# shellcheck disable=SC2086
cc $FLAGS -c "$ROOT/ports/cargo/curl-taaj-tls-host.c" -o "$WORK/host.o" >> "$LOG" 2>&1 || fail "the shim did not compile"
# shellcheck disable=SC2086
cc $FLAGS -DCURL_STATICLIB -I"$CURL_SRC/include" -c "$ROOT/ports/cargo/curl-taaj-tls-test.c" -o "$WORK/test.o" >> "$LOG" 2>&1 \
    || fail "the test did not compile"
cc -o "$WORK/test" "$WORK/test.o" "$WORK/host.o" "$WORK/taaj.o" "$KEEP/curl/lib/libcurl.a" "$TLS_A" -lpthread -ldl -lm >> "$LOG" 2>&1 \
    || fail "the test did not link"

# 3. The certificates (as cargo-https-test.sh makes them), the files.
FROM=$(date -u -d '-1 day' +%Y%m%d%H%M%SZ)
TO=$(date -u -d '+2 days' +%Y%m%d%H%M%SZ)
cat > "$WORK/ext.cnf" <<'EOF'
[ca]
basicConstraints = critical, CA:TRUE
keyUsage = critical, keyCertSign, cRLSign
[leaf]
basicConstraints = critical, CA:FALSE
keyUsage = critical, digitalSignature
extendedKeyUsage = serverAuth
subjectAltName = DNS:index.taaj.test, DNS:static.taaj.test
EOF
(
    cd "$WORK" &&
    for ca in ca other; do
        openssl genpkey -algorithm ec -pkeyopt ec_paramgen_curve:P-256 -out $ca.key.pem &&
        openssl req -new -key $ca.key.pem -subj "/CN=curl-taaj-tls-test $ca" -out $ca.csr &&
        openssl x509 -req -in $ca.csr -key $ca.key.pem -sha256 -not_before "$FROM" -not_after "$TO" -extfile ext.cnf -extensions ca -out $ca.pem || exit 1
    done &&
    openssl genpkey -algorithm ec -pkeyopt ec_paramgen_curve:P-256 -out leaf.key.pem &&
    openssl req -new -key leaf.key.pem -subj "/CN=index.taaj.test" -out leaf.csr &&
    openssl x509 -req -in leaf.csr -CA ca.pem -CAkey ca.key.pem -sha256 -not_before "$FROM" -not_after "$TO" \
        -set_serial "0x$(openssl rand -hex 8)" -extfile ext.cnf -extensions leaf -out leaf.pem &&
    mkdir certs empty && openssl x509 -in ca.pem -outform DER -out certs/ca.der
) >> "$LOG" 2>&1 || fail "openssl could not make the test certificates"
printf -- '-----BEGIN CERTIFICATE-----\nbm90IGEgY2VydGlmaWNhdGU=\n-----END CERTIFICATE-----\n' > "$WORK/garbage.pem"
d=$WORK/crates/taaj-greet-0.1.0
mkdir -p "$d/src"
printf '[package]\nname = "taaj-greet"\nversion = "0.1.0"\nedition = "2021"\n' > "$d/Cargo.toml"
echo 'pub fn greet() {}' > "$d/src/lib.rs"
python3 -I "$ROOT/tools/cargo-mirror.py" "$WORK/registry" "$d" "$VENDOR_FROM/itoa-1.0.18" >> "$LOG" 2>&1 \
    || fail "cargo-mirror.py did not make the registry"
# 2 MiB that are not one byte repeated (a record cut or a byte lost shows).
python3 -I -c 'import hashlib, sys; open(sys.argv[1], "wb").write(b"".join(hashlib.sha256(i.to_bytes(4, "little")).digest() for i in range(65536)))' "$WORK/big.bin"
cp "$WORK/big.bin" "$WORK/registry/big-1.0.0.crate"

# 4. The server, and the test.
python3 -I "$HERE/cargo-https-host.py" "$WORK/port" "$WORK/host.log" "$WORK/leaf.pem" "$WORK/leaf.key.pem" "$WORK/registry" 2> "$WORK/host.err" &
peer=$!
ticks=0
until [ -s "$WORK/port" ] || [ $ticks -ge 50 ]; do
    sleep 0.1
    ticks=$((ticks + 1))
done
[ -s "$WORK/port" ] || fail "the server did not start: $(head -3 "$WORK/host.err")"
read -r port < "$WORK/port"
timeout 120 "$WORK/test" "$port" "$WORK" > "$WORK/test.out" 2>&1
status=$?
kill "$peer" 2> /dev/null
wait "$peer" 2> /dev/null
peer=
cat "$WORK/test.out" >> "$LOG"
sed 's/^/  /' "$WORK/test.out"
[ $status -eq 0 ] || fail "curl over TheTaaJ's TLS: $(grep -c '^FAIL' "$WORK/test.out") case(s) failed (exit $status)"
grep -q 'TLS-FAILED' "$WORK/host.log" || fail "the server was not told of a refused certificate"
grep -q '^GET [^ ]* wrong.taaj.test' "$WORK/host.log" && fail "a request was made under wrong.taaj.test"
echo "curl over TheTaaJ's TLS on the host: $(grep -c '^ok' "$WORK/test.out") cases passed"
