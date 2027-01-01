#!/bin/sh
# gio-taaj-tls-test.sh - GIO's TLS backend over taaj/tls.h (webkit-1,
# ports/gio-taaj-tls; docs/design/gio-tls.md section 10) against servers
# on this host (ports/gio-taaj-tls/gio-taaj-tls-host.py): on TheTaaJ, or
# on the host itself.
#
#   usage: gio-taaj-tls-test.sh ARCH IMAGE DISK LOG SCRIPTS PROGRAM
#          gio-taaj-tls-test.sh host LOG
#
# ARCH x86_64 or aarch64; IMAGE the ISO or the AArch64 kernel; DISK the
# test disk make made, gio-taaj-tls-test signed into its list
# (sign-disk-for); SCRIPTS the kernel's boot scripts; PROGRAM
# tools/build-gio-taaj-tls.sh's gio-taaj-tls-test. On the disk:
# /bin/gio-taaj-tls-test, /etc/hosts (good, refuse, expired and
# other.taaj.test: 10.0.2.2, this host as the machine sees it), the run's
# CA in /etc/tls, and /gio-tls (the servers' ports, the CA and the good
# leaf as DER and PEM). The program is typed in the terminal by name, so
# its manifest's names are its own (net; files, read).
#
# host: the library and the same program compiled for this host with
# AddressSanitizer and UBSan, over host builds of GLib 2.90.3 and
# libsoup 3.8.2 (the ports' patches; built once into
# $(dirname LOG)/gio-taaj-tls-host and kept), the tls crate's C names
# (tls/src/c.rs: the code TheTaaJ's C library has) and
# ports/cargo/curl-taaj-tls-host.c for the two calls that need the
# machine. The CA is trusted from a directory of this run's. Then the
# host's own cases too (GIO_TAAJ_TLS_TEST_HOST), and two more runs:
# registration after GIO's default was chosen (--late), and with
# GIO_USE_TLS=dummy (--dummy). TAAJ_C, in the environment: another
# library source to compile in gio-taaj-tls.c's place (a mutant).
#
# The certificates: made here, each run, with openssl - a test CA (P-256,
# its key never leaving this run's directory) and under it a leaf for
# good.taaj.test and one for expired.taaj.test that expired yesterday;
# another CA, not trusted, and a leaf for other.taaj.test under it. The
# CA goes in /etc/tls on this test's own disk only.
#
# The servers' logs are checked after the program: every connection to
# refuse, expired and other ended in the client's alert (no handshake
# done there, no request); s_server saw TLS 1.3 and TLS 1.2; the HTTP/2
# responder answered requests over TLS 1.3 and 1.2 with ALPN h2; the
# KeyUpdate was sent and answered (host).
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
MODE=$1
if [ "$MODE" = host ]; then
    [ $# -eq 2 ] || { echo "usage: gio-taaj-tls-test.sh host LOG"; exit 2; }
    LOG=$2
else
    [ $# -eq 6 ] || { echo "usage: gio-taaj-tls-test.sh ARCH IMAGE DISK LOG SCRIPTS PROGRAM"; exit 2; }
    ARCH=$1
    IMAGE=$2
    DISK=$3
    LOG=$4
    SCRIPTS=$5
    PROGRAM=$6
fi
TAAJ_C=${TAAJ_C:-$ROOT/ports/gio-taaj-tls/gio-taaj-tls.c}
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
peer=
WORK=
stop_servers() {
    if [ -n "$peer" ]; then
        kill "$peer" 2> /dev/null
        wait "$peer" 2> /dev/null
    fi
    peer=
    # (Its openssl s_server children too, if it could not stop them.)
    [ -n "$WORK" ] && pkill -f -- "-cert $WORK/certs/" 2> /dev/null
    true
}
trap stop_servers EXIT
trap 'exit 1' INT TERM HUP
fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}
for tool in openssl python3; do
    command -v $tool > /dev/null || fail "no $tool on this host"
done
LOG_DIR=$(cd "$(dirname "$LOG")" && pwd)
WORK=$LOG_DIR/$(basename "$LOG").work
rm -rf "$WORK"
mkdir -p "$WORK/certs" "$WORK/dir" "$WORK/trust"
: > "$LOG"

# 1. The certificates: valid from yesterday (the machine's clock is this
#    host's) to the day after tomorrow; the expired leaf until yesterday.
FROM=$(date -u -d '-1 day' +%Y%m%d%H%M%SZ)
TO=$(date -u -d '+2 days' +%Y%m%d%H%M%SZ)
OLD=$(date -u -d '-3 days' +%Y%m%d%H%M%SZ)
cat > "$WORK/certs/ext.cnf" <<'EOF'
[ca]
basicConstraints = critical, CA:TRUE
keyUsage = critical, keyCertSign, cRLSign
[good]
basicConstraints = critical, CA:FALSE
keyUsage = critical, digitalSignature
extendedKeyUsage = serverAuth
subjectAltName = DNS:good.taaj.test
[expired]
basicConstraints = critical, CA:FALSE
keyUsage = critical, digitalSignature
extendedKeyUsage = serverAuth
subjectAltName = DNS:expired.taaj.test
[other]
basicConstraints = critical, CA:FALSE
keyUsage = critical, digitalSignature
extendedKeyUsage = serverAuth
subjectAltName = DNS:other.taaj.test
EOF
(
    cd "$WORK/certs" &&
    for ca in ca other-ca; do
        openssl genpkey -algorithm ec -pkeyopt ec_paramgen_curve:P-256 -out $ca.key.pem &&
        openssl req -new -key $ca.key.pem -subj "/CN=gio-taaj-tls-test $ca" -out $ca.csr &&
        openssl x509 -req -in $ca.csr -key $ca.key.pem -sha256 -not_before "$FROM" -not_after "$TO" -extfile ext.cnf -extensions ca -out $ca.pem || exit 1
    done &&
    leaf() { # leaf NAME CA NOT_BEFORE NOT_AFTER
        openssl genpkey -algorithm ec -pkeyopt ec_paramgen_curve:P-256 -out $1.key.pem &&
        openssl req -new -key $1.key.pem -subj "/CN=$1.taaj.test" -out $1.csr &&
        openssl x509 -req -in $1.csr -CA $2.pem -CAkey $2.key.pem -sha256 -not_before "$3" -not_after "$4" \
            -set_serial "0x$(openssl rand -hex 8)" -extfile ext.cnf -extensions $1 -out $1.pem
    } &&
    leaf good ca "$FROM" "$TO" &&
    leaf expired ca "$OLD" "$FROM" &&
    leaf other other-ca "$FROM" "$TO" &&
    openssl verify -CAfile ca.pem good.pem &&
    openssl x509 -in ca.pem -outform DER -out ca.der &&
    openssl x509 -in good.pem -outform DER -out good.der
) > "$WORK/openssl.log" 2>&1 || fail "openssl could not make the test certificates ($WORK/openssl.log)"
for file in ca.der ca.pem good.der good.pem; do
    cp "$WORK/certs/$file" "$WORK/dir/$file"
done
cp "$WORK/certs/ca.der" "$WORK/trust/gio-taaj-tls-test-ca.der"

# 2. The servers.
start_servers() { # start_servers [host]
    : > "$LOG.host"
    python3 -I "$ROOT/ports/gio-taaj-tls/gio-taaj-tls-host.py" "$WORK/dir/ports" "$LOG.host" "$WORK/certs" "$@" \
        2> "$LOG.host.err" &
    peer=$!
    ticks=0
    until [ -s "$WORK/dir/ports" ] || [ $ticks -ge 150 ]; do
        kill -0 "$peer" 2> /dev/null || break
        sleep 0.1
        ticks=$((ticks + 1))
    done
    [ -s "$WORK/dir/ports" ] || fail "the servers did not start: $(head -3 "$LOG.host.err")"
}

if [ "$MODE" = host ]; then
    for tool in clang meson ninja cargo pkg-config patch; do
        command -v $tool > /dev/null || fail "no $tool on this host"
    done
    KEEP=$LOG_DIR/gio-taaj-tls-host
    P=$KEEP/prefix
    SAN="-fsanitize=address,undefined -fno-sanitize-recover=undefined -fno-omit-frame-pointer"
    for file in glib-2.90.3.tar.xz nghttp2-1.72.0.tar.xz libpsl-0.23.3.tar.gz libsoup-3.8.2.tar.xz \
        psl-fb7b2f6c14cfb03225337305b59adbc9a0fadc1e-public_suffix_list.dat; do
        [ -f "$ROOT/host-tools/$file" ] || fail "no host-tools/$file (make glib64 nghttp264 libpsl64 libsoup64 fetch it)"
    done
    mkdir -p "$KEEP"
    # 3. Kept: GLib, nghttp2, libpsl and libsoup for the host, static,
    #    with the sanitizers, each with the port's patch (and -D__TAAJ__,
    #    the code TheTaaJ compiles).
    if [ ! -f "$P/lib/libgio-2.0.a" ]; then
        echo "  MESON   GLib 2.90.3 for the host (once)"
        rm -rf "$KEEP/glib" && mkdir -p "$KEEP/glib/src" &&
        tar -xJf "$ROOT/host-tools/glib-2.90.3.tar.xz" -C "$KEEP/glib/src" --strip-components=1 &&
        patch -d "$KEEP/glib/src" -p1 --fuzz=0 < "$ROOT/ports/glib/glib.patch" >> "$LOG" &&
        rm -rf "$KEEP/glib/src/subprojects/"*.wrap &&
        meson setup "$KEEP/glib/build" "$KEEP/glib/src" --prefix="$P" --libdir=lib --buildtype=debugoptimized \
            --default-library=static --wrap-mode=nofallback -Db_sanitize=address,undefined -Db_lundef=false \
            "-Dc_args=-D__TAAJ__ -Dposix_spawn_file_actions_addchdir=posix_spawn_file_actions_addchdir_np -fno-sanitize-recover=undefined" \
            -Dselinux=disabled -Dxattr=false -Dlibmount=disabled -Dman-pages=disabled -Ddtrace=disabled -Dsystemtap=disabled \
            -Dsysprof=disabled -Ddocumentation=false -Dtests=false -Dnls=disabled -Dintrospection=disabled >> "$LOG" 2>&1 &&
        nice ninja -C "$KEEP/glib/build" -j2 install >> "$LOG" 2>&1 || fail "GLib did not build for the host"
        rm -rf "$KEEP/glib"
    fi
    export PKG_CONFIG_PATH="$P/lib/pkgconfig"
    if [ ! -f "$P/lib/libnghttp2.a" ]; then
        echo "  MAKE    nghttp2 1.72.0 for the host (once)"
        rm -rf "$KEEP/ng" && mkdir -p "$KEEP/ng" &&
        tar -xJf "$ROOT/host-tools/nghttp2-1.72.0.tar.xz" -C "$KEEP/ng" --strip-components=1 &&
        (cd "$KEEP/ng" && ./configure --prefix="$P" --libdir="$P/lib" --enable-lib-only --disable-shared --enable-static \
            CFLAGS="-g -O1 $SAN" && nice make -j2 && make install) >> "$LOG" 2>&1 || fail "nghttp2 did not build for the host"
        rm -rf "$KEEP/ng"
    fi
    if [ ! -f "$P/lib/libpsl.a" ]; then
        echo "  MESON   libpsl 0.23.3 for the host (once)"
        rm -rf "$KEEP/psl" && mkdir -p "$KEEP/psl" &&
        tar -xzf "$ROOT/host-tools/libpsl-0.23.3.tar.gz" -C "$KEEP/psl" --strip-components=1 &&
        meson setup "$KEEP/psl/b" "$KEEP/psl" --prefix="$P" --libdir=lib --default-library=static -Druntime=no -Dbuiltin=true \
            -Dtests=false -Ddocs=false "-Dpsl_file=$ROOT/host-tools/psl-fb7b2f6c14cfb03225337305b59adbc9a0fadc1e-public_suffix_list.dat" \
            >> "$LOG" 2>&1 &&
        nice ninja -C "$KEEP/psl/b" -j2 install >> "$LOG" 2>&1 || fail "libpsl did not build for the host"
        rm -rf "$KEEP/psl"
    fi
    if [ ! -f "$P/lib/libsoup-3.0.a" ]; then
        echo "  MESON   libsoup 3.8.2 for the host (once)"
        rm -rf "$KEEP/soup" && mkdir -p "$KEEP/soup/src" &&
        tar -xJf "$ROOT/host-tools/libsoup-3.8.2.tar.xz" -C "$KEEP/soup/src" --strip-components=1 &&
        patch -d "$KEEP/soup/src" -p1 --fuzz=0 < "$ROOT/ports/libsoup/libsoup.patch" >> "$LOG" &&
        rm -rf "$KEEP/soup/src/subprojects" &&
        meson setup "$KEEP/soup/b" "$KEEP/soup/src" --prefix="$P" --libdir=lib --buildtype=debugoptimized --default-library=static \
            --wrap-mode=nofallback -Db_sanitize=address,undefined -Db_lundef=false "-Dc_args=-D__TAAJ__ -fno-sanitize-recover=undefined" \
            -Dgssapi=disabled -Dntlm=disabled -Dzstd=disabled -Dbrotli=disabled -Dtls_check=false -Dintrospection=disabled \
            -Dvapi=disabled -Ddocs=disabled -Dtests=false -Dsysprof=disabled -Dpkcs11_tests=disabled -Dautobahn=disabled >> "$LOG" 2>&1 &&
        nice ninja -C "$KEEP/soup/b" -j2 install >> "$LOG" 2>&1 || fail "libsoup did not build for the host"
        rm -rf "$KEEP/soup"
    fi
    # The tls crate as a static library (as curl-taaj-tls-test.sh makes
    # it: tls is no_std, a crate of std's around it).
    TLS_A=$KEEP/tlsc/target/release/libtlsc.a
    mkdir -p "$KEEP/tlsc/src"
    printf '[package]\nname = "tlsc"\nversion = "0.1.0"\nedition = "2021"\npublish = false\n[lib]\ncrate-type = ["staticlib"]\n[dependencies]\ntls = { path = "%s/tls", features = ["c"] }\n[workspace]\n' "$ROOT" > "$KEEP/tlsc/Cargo.toml"
    echo 'pub use tls;' > "$KEEP/tlsc/src/lib.rs"
    echo "  CARGO   tls (--features c) as a static library"
    (cd "$KEEP/tlsc" && RUSTFLAGS="-L native=$ROOT/build/crypto-c/host" nice cargo build -q --release) >> "$LOG" 2>&1 \
        || fail "the tls crate did not build (make crypto-c-host first)"
    [ -f "$TLS_A" ] || fail "no $TLS_A"

    # 4. Each run: the library (or TAAJ_C), the shim, the test.
    mkdir -p "$WORK/include/taaj" "$WORK/modules"
    cp "$ROOT/libc/include/taaj/tls.h" "$WORK/include/taaj/"
    DEPS=$(pkg-config --cflags libsoup-3.0 gio-2.0) || fail "pkg-config does not know the host builds"
    LIBS=$(pkg-config --static --libs libsoup-3.0 gio-2.0) || fail "pkg-config does not know the host builds"
    FLAGS="-std=c11 -O1 -g $SAN -Wall -Wextra -Werror -Wno-unused-parameter -I$WORK/include -I$ROOT/ports/gio-taaj-tls -I$ROOT/tools"
    echo "  CC      gio-taaj-tls.c, gio-taaj-tls-test.c (host, ASan, UBSan)"
    # shellcheck disable=SC2086
    clang $FLAGS $DEPS "-DGIO_TAAJ_TLS_TRUST_DIR=\"$WORK/trust\"" -c "$TAAJ_C" -o "$WORK/lib.o" >> "$LOG" 2>&1 \
        || fail "the library did not compile"
    # shellcheck disable=SC2086
    clang $FLAGS $DEPS -D_GNU_SOURCE -DGIO_TAAJ_TLS_TEST_HOST -c "$ROOT/ports/gio-taaj-tls/gio-taaj-tls-test.c" -o "$WORK/test.o" >> "$LOG" 2>&1 \
        || fail "the test did not compile"
    # shellcheck disable=SC2086
    clang -O1 -g -I"$WORK/include" -c "$ROOT/ports/cargo/curl-taaj-tls-host.c" -o "$WORK/host.o" >> "$LOG" 2>&1 \
        || fail "the shim did not compile"
    # shellcheck disable=SC2086
    clang $SAN -o "$WORK/test" "$WORK/test.o" "$WORK/lib.o" "$WORK/host.o" $LIBS "$TLS_A" -lpthread -ldl -lm >> "$LOG" 2>&1 \
        || fail "the test did not link"

    # 5. The runs. No proxy from this host's environment; no GIO module.
    start_servers host
    run() { # run OUT ARGS...
        out=$1
        shift
        env -u http_proxy -u https_proxy -u HTTP_PROXY -u HTTPS_PROXY -u all_proxy -u ALL_PROXY -u no_proxy -u NO_PROXY \
            GIO_MODULE_DIR="$WORK/modules" G_DEBUG=fatal-warnings,fatal-criticals \
            ASAN_OPTIONS=detect_leaks=1:abort_on_error=0 UBSAN_OPTIONS=print_stacktrace=1 \
            timeout 600 "$@" > "$WORK/$out" 2>&1
        status=$?
        cat "$WORK/$out" >> "$LOG"
        return $status
    }
    run test.out "$WORK/test" "$WORK/dir"
    status=$?
    stop_servers
    sed 's/^/  /' "$WORK/test.out"
    [ $status -eq 0 ] || fail "gio-taaj-tls-test on the host: $(grep -c ': FAILED ' "$WORK/test.out") check(s) failed (exit $status)"
    run late.out "$WORK/test" --late || fail "--late: $(grep -a -m1 'FAIL\|ERROR' "$WORK/late.out")"
    GIO_USE_TLS=dummy run dummy.out "$WORK/test" --dummy || fail "--dummy: $(grep -a -m1 'FAIL\|ERROR' "$WORK/dummy.out")"
    grep -aq 'all passed' "$WORK/late.out" || fail "--late did not pass"
    grep -aq 'all passed' "$WORK/dummy.out" || fail "--dummy did not pass"
    TEST_OUT=$WORK/test.out
else
    # 3. The disk.
    [ -f "$PROGRAM" ] || fail "no $PROGRAM (make gio-taaj-tls64 or gio-taaj-tls-aarch64)"
    keys() {
        python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"
    }
    put() {
        "$TFSTOOL" put "$DISK" "$1" "$2" > /dev/null || fail "cannot put $1 on the disk"
    }
    directory() {
        "$TFSTOOL" ls "$DISK" "$1" > /dev/null 2>&1 || "$TFSTOOL" mkdir "$DISK" "$1" > /dev/null || fail "cannot make $1 on the disk"
    }
    start_servers
    for d in bin etc etc/tls gio-tls; do directory "$d"; done
    put bin/gio-taaj-tls-test "$PROGRAM"
    printf '# gio-taaj-tls-test: this host, as the machine sees it\n10.0.2.2 good.taaj.test refuse.taaj.test expired.taaj.test other.taaj.test\n' > "$WORK/hosts"
    put etc/hosts "$WORK/hosts"
    put etc/tls/gio-taaj-tls-test-ca.der "$WORK/trust/gio-taaj-tls-test-ca.der"
    for file in ports ca.der ca.pem good.der good.pem; do
        put "gio-tls/$file" "$WORK/dir/$file"
    done
    KEYS="$(keys 'gio-taaj-tls-test /gio-tls; echo said $?') ret next~~:gio-taaj-tls-test:,checks next~~:said ~"
    echo "Booting $ARCH: GIO and libsoup over TheTaaJ's TLS to this host (log: $LOG)..."
    if [ "$MODE" = aarch64 ]; then
        KEYS="$KEYS" MEMORY=1G QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -netdev user,id=n0 -device virtio-net-device,netdev=n0" \
            "$SCRIPTS/aarch64-boot.sh" "$IMAGE" "$LOG" 600 > /dev/null 2> "$LOG.err"
    else
        DISK=$DISK KEYS="$KEYS" SMP=2 MEMORY=1G QEMU_ARGS="-netdev user,id=n0 -device virtio-net-pci,netdev=n0" \
            "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 600 > /dev/null 2> "$LOG.err"
    fi
    stop_servers
    tr -d '\r' < "$LOG" > "$WORK/log"
    grep -aEq 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$WORK/log" && fail "the kernel stopped"
    grep -aq '"gio-taaj-tls-test" killed' "$WORK/log" && fail "gio-taaj-tls-test was killed"
    grep -aq 'asked for "net"' "$WORK/log" && fail "gio-taaj-tls-test was not given the network"
    grep -a '^gio-taaj-tls-test' "$WORK/log" | sed 's/^/  /'
    grep -aq '^said 0$' "$WORK/log" || fail "gio-taaj-tls-test did not end with 0: $(grep -a -m3 ': FAILED ' "$WORK/log")"
    TEST_OUT=$WORK/log
fi

# 6. The same checks, wherever it ran: the pass line and its count -
#    every check( of the program's run (the host's own ones only there).
line=$(grep -a '^gio-taaj-tls-test: [0-9]* checks, all passed$' "$TEST_OUT" | tail -1)
[ -n "$line" ] || fail "no pass line"
count=$(echo "$line" | sed 's/^gio-taaj-tls-test: \([0-9]*\) checks.*/\1/')
sum=$(sed -n 's/^gio-taaj-tls-test: [a-z_ ]*: \([0-9]*\) checks, [0-9]* ms$/\1/p' "$TEST_OUT" | awk '{ s += $1 } END { print s + 0 }')
# (The two registration checks before the parts.)
[ "$count" -eq $((sum + 2)) ] || fail "the pass line says $count checks, the parts $sum and 2"
grep -aq ': FAILED ' "$TEST_OUT" && fail "a check failed"
# The counts this program makes (the same on x86_64 and aarch64; the
# host's own parts on the host only): a part that ran fewer shows.
if [ "$MODE" = host ]; then expected=281; else expected=263; fi
[ "$count" -eq "$expected" ] || fail "$count checks, not $expected (a part ran fewer, or the test changed: pin the new count)"

# The servers' side.
heard() { # heard PATTERN WHY
    grep -aEq "$1" "$LOG.host" || fail "$2"
}
never() { # never PATTERN WHY
    grep -aEq "$1" "$LOG.host" && fail "$2"
    true
}
for name in refuse expired other; do
    accepts=$(grep -ac "^ACCEPT $name\$" "$LOG.host")
    alerts=$(grep -aEc "^TLS-FAILED $name .*ALERT" "$LOG.host")
    [ "$accepts" -gt 0 ] || fail "no connection to $name"
    [ "$accepts" -eq "$alerts" ] || fail "$name: $accepts connections, $alerts ended in the client's alert ($LOG.host)"
    never "^(TLS|HTTP) $name " "a handshake finished, or a request was made, with $name"
done
heard '^TLS h2-13 TLSv1\.3 [A-Z0-9_]* h2$' "no HTTP/2 over TLS 1.3 with ALPN h2"
heard '^TLS h2-12 TLSv1\.2 [A-Z0-9-]* h2$' "no HTTP/2 over TLS 1.2 with ALPN h2"
heard '^H2 h2-13 ' "the HTTP/2 responder answered nothing over TLS 1.3"
heard '^H2 h2-12 ' "the HTTP/2 responder answered nothing over TLS 1.2"
heard '^TLS h1 TLSv1\.3 [A-Z0-9_]* -$' "no HTTP/1.1 handshake"
heard '^HTTP h1 GET /page HTTP/1\.1$' "no HTTP/1.1 request"
heard '^SENT greet12 greeting with Finished$' "the greeting was not sent with the Finished"
heard '^SENT trunc-len cut$' "trunc-len was not cut"
heard '^SENT clean close_notify$' "clean sent no close_notify"
heard '^SENT trunc-close cut$' "trunc-close was not cut"
if [ "$MODE" = host ]; then
    heard '^H2 h2-12 [0-9]* 8388608$' "the HTTP/2 POST of 8 MiB was not answered"
    heard '^SENT keyupdate K$' "no KeyUpdate was asked for"
    grep -aq '^write to .*KeyUpdate\|>>> .*KeyUpdate' "$LOG.host.keyupdate" || fail "s_server sent no KeyUpdate ($LOG.host.keyupdate)"
    grep -aq '<<< .*KeyUpdate' "$LOG.host.keyupdate" || fail "the client did not answer the KeyUpdate ($LOG.host.keyupdate)"
    grep -aq '^done after the update$' "$LOG.host.keyupdate" || fail "s_server did not get the client's line after the KeyUpdate"
fi
echo "gio-taaj-tls-test ($MODE): $count checks passed"
