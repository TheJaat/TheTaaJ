#!/bin/sh
# cargo-https-test.sh - cargo fetching crates over HTTPS (K261,
# k261-tls-1): a registry served the way crates.io serves one - a sparse
# index and .crate downloads, over HTTPS (TLS 1.3), from two host names
# (index.taaj.test and static.taaj.test, as index.crates.io and
# static.crates.io) - by tools/cargo-https-host.py on this host, with a
# certificate from a test CA made here, each run. No internet.
#
#   usage: cargo-https-test.sh host LOG
#          cargo-https-test.sh ARCH IMAGE DISK LOG CARGO RUSTC STD_DIR LLD LIB_DIR
#
# "host": the same registry and project with the host's cargo 1.100.0
# (rustup; its curl's OpenSSL, the CA given as CARGO_HTTP_CAINFO), no
# boot - the server and its index checked against cargo itself, in
# seconds. There the registry is https://127.0.0.1:PORT (the leaf names
# that address too). Otherwise ARCH (x86_64 or aarch64) and the rest as
# tools/cargo-mirror-test.sh takes them; DISK made and signed for cargo
# and rustc by the Makefile (cargo64-https-test, aarch64-cargo-https-test:
# AArch64 under TCG, a virtio-net card in memory as lldb-native-test's).
#
# The registry (tools/cargo-mirror.py): itoa 1.0.18 (the release's
# vendored crate) and taaj-greet 0.1.0 (made here; it depends on itoa
# "1"). The project, app, asks for taaj-greet "0.1" and itoa "1".
#
# On TheTaaJ: /etc/hosts names index.taaj.test, static.taaj.test and
# wrong.taaj.test 10.0.2.2 (this host, as QEMU's user network gives it);
# the test CA is /etc/tls/cargo-https-test-ca.der, on this test's disk
# only; /.cargo/config.toml (cargo's home there) replaces crates.io with
# sparse+https://index.taaj.test:PORT/. cargo runs by name, so with its
# manifest's names (user/manifests/cargo.manifest: net among them):
#
#   cargo -V                    cargo 1.100.0
#   cargo fetch                 the index's config.json and two crates'
#                               files fetched over HTTPS, the two
#                               .crate files downloaded from
#                               static.taaj.test, their checksums checked
#   cargo build --offline       compiled from what was fetched, linked
#   target/debug/app            what the crates say
#   in /wrong: cargo generate-lockfile
#                               a registry at wrong.taaj.test, the same
#                               server: its certificate is not for that
#                               name - refused, the server told (an
#                               alert), no request made
#   in /other: cargo generate-lockfile
#                               http.cainfo names a PEM file with another
#                               CA only: the server's chain leads to no
#                               root trusted - refused
#   in /pem: cargo generate-lockfile
#                               http.cainfo names a PEM file with the
#                               test CA: resolved over HTTPS (the roots
#                               from the file, not /etc/tls)
#
# Git dependencies over HTTPS (k261-rest-1): the same server serves a
# bare repository, taaj-gitdep.git, by the host's `git http-backend`
# under /git/, at git.taaj.test (on the host 127.0.0.1); cargo fetches
# it through libgit2 and git2-curl - curl with TheTaaJ's TLS, cargo's
# http.cainfo and /etc/tls as for the registry:
#
#   in /gitapp: cargo fetch     the repository fetched over HTTPS
#   cargo build --offline       taaj-gitdep compiled from it, linked
#   target/debug/gitapp         what it says
#   in /gitwrong: cargo generate-lockfile
#                               the repository at wrong.taaj.test: its
#                               certificate not for that name - refused
#   in /gitother: cargo generate-lockfile
#                               http.cainfo names another CA only -
#                               refused
#   in /gitredir: cargo generate-lockfile
#                               the repository's https address answers
#                               301 to http:// (a clear-text server of
#                               the same repository): not followed

set -u
MODE=$1
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
VENDOR_FROM=${VENDOR_FROM:-$ROOT/host-tools/rustc-1.100.0/vendor}

fail() {
    [ -n "${peer:-}" ] && kill "$peer" 2> /dev/null
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

if [ "$MODE" = host ]; then
    LOG=${2:?usage: cargo-https-test.sh host LOG}
    TARGET=$(rustup run 1.100.0 rustc -vV 2> /dev/null | sed -n 's/^host: //p')
    [ -n "$TARGET" ] || fail "no rustup 1.100.0 on the host"
else
    ARCH=$MODE
    IMAGE=$2
    DISK=$3
    LOG=$4
    CARGO=$5
    RUSTC=$6
    STD_DIR=$7
    LLD=$8
    LIB_DIR=$9
    case $ARCH in
    x86_64) WAIT='~~ ~~' ;;
    aarch64) WAIT='~~ ~~ ~~ ~~ ~~ ~~' ;;
    *) fail "ARCH is host, x86_64 or aarch64, not $ARCH" ;;
    esac
    TARGET=$ARCH-unknown-taaj
    for file in "$CARGO" "$RUSTC" "$LLD" "$LIB_DIR/libc.a" "$LIB_DIR/cxx.ld"; do
        [ -f "$file" ] || fail "no $file"
    done
    ls "$STD_DIR"/libstd-*.rlib > /dev/null 2>&1 || fail "no std for $TARGET in $STD_DIR"
fi
[ -f "$VENDOR_FROM/itoa-1.0.18/Cargo.toml" ] || fail "no itoa-1.0.18 in $VENDOR_FROM"
command -v openssl > /dev/null || fail "no openssl on this host: the test makes its certificates with it"

WORK=$(cd "$(dirname "$LOG")" && pwd)/$(basename "$LOG").work
rm -rf "$WORK"
mkdir -p "$WORK"

# The test CA and the leaf (P-256, ECDSA with SHA-256), valid from
# yesterday (the machine's clock is this host's) to the day after
# tomorrow; and another CA, which signed nothing here.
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
subjectAltName = DNS:index.taaj.test, DNS:static.taaj.test, DNS:git.taaj.test, IP:127.0.0.1
EOF
(
    cd "$WORK" &&
    for ca in ca other; do
        openssl genpkey -algorithm ec -pkeyopt ec_paramgen_curve:P-256 -out $ca.key.pem &&
        openssl req -new -key $ca.key.pem -subj "/CN=cargo-https-test $ca" -out $ca.csr &&
        openssl x509 -req -in $ca.csr -key $ca.key.pem -sha256 -not_before "$FROM" -not_after "$TO" -extfile ext.cnf -extensions ca -out $ca.pem &&
        openssl x509 -in $ca.pem -outform DER -out $ca.der || exit 1
    done &&
    openssl genpkey -algorithm ec -pkeyopt ec_paramgen_curve:P-256 -out leaf.key.pem &&
    openssl req -new -key leaf.key.pem -subj "/CN=index.taaj.test" -out leaf.csr &&
    openssl x509 -req -in leaf.csr -CA ca.pem -CAkey ca.key.pem -sha256 -not_before "$FROM" -not_after "$TO" \
        -set_serial "0x$(openssl rand -hex 8)" -extfile ext.cnf -extensions leaf -out leaf.pem &&
    openssl verify -CAfile ca.pem leaf.pem
) > "$WORK/openssl.log" 2>&1 || fail "openssl could not make the test certificates ($WORK/openssl.log)"

# The registry: itoa as the release has it, and taaj-greet made here.
d=$WORK/crates/taaj-greet-0.1.0
mkdir -p "$d/src"
cat > "$d/Cargo.toml" <<'EOF'
[package]
name = "taaj-greet"
version = "0.1.0"
edition = "2021"

[dependencies]
itoa = "1"
EOF
cat > "$d/src/lib.rs" <<'EOF'
pub fn greet(n: u64) -> String {
    format!("{} crates fetched over HTTPS", itoa::Buffer::new().format(n))
}
EOF
python3 -I "$ROOT/tools/cargo-mirror.py" "$WORK/registry" "$d" "$VENDOR_FROM/itoa-1.0.18" > "$WORK/registry.out" 2>&1 \
    || fail "cargo-mirror.py did not make the registry: $(cat "$WORK/registry.out")"

# The projects: app, and three that only resolve one dependency.
mkdir -p "$WORK/app/src"
cat > "$WORK/app/Cargo.toml" <<'EOF'
[package]
name = "app"
version = "0.1.0"
edition = "2021"

[dependencies]
taaj-greet = "0.1"
itoa = "1"
EOF
cat > "$WORK/app/src/main.rs" <<'EOF'
fn main() {
    println!("greet: {}", taaj_greet::greet(2));
    println!("itoa: {}", itoa::Buffer::new().format(u64::MAX));
}
EOF
for p in wrong other pem; do
    mkdir -p "$WORK/$p/src" "$WORK/$p/.cargo"
    printf '[package]\nname = "%s"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\nitoa = "1"\n' "$p" > "$WORK/$p/Cargo.toml"
    echo 'fn main() {}' > "$WORK/$p/src/main.rs"
done

# The git dependency: a bare repository with one commit, taaj-gitdep.
command -v git > /dev/null || fail "no git on this host: it serves the git dependency"
GITH="git -c user.name=Host -c user.email=host@thetaaj.invalid -c init.defaultBranch=main"
mkdir -p "$WORK/gitdep/src" "$WORK/git"
printf '[package]\nname = "taaj-gitdep"\nversion = "0.1.0"\nedition = "2021"\n' > "$WORK/gitdep/Cargo.toml"
printf 'pub fn line() -> &%sstatic str {\n    "fetched by git over HTTPS"\n}\n' "'" > "$WORK/gitdep/src/lib.rs"
{
    $GITH init -q "$WORK/gitdep" &&
    $GITH -C "$WORK/gitdep" add Cargo.toml src/lib.rs &&
    $GITH -C "$WORK/gitdep" commit -q -m "taaj-gitdep 0.1.0" &&
    $GITH clone -q --bare "$WORK/gitdep" "$WORK/git/taaj-gitdep.git"
} > "$WORK/git.log" 2>&1 || fail "cannot make the git dependency's repository ($WORK/git.log)"
GIT_COMMIT=$(git -C "$WORK/git/taaj-gitdep.git" rev-parse main)

# The server.
rm -f "$LOG.port" "$LOG.port.plain" "$LOG.host"
: > "$LOG.host"
python3 -I "$HERE/cargo-https-host.py" "$LOG.port" "$LOG.host" "$WORK/leaf.pem" "$WORK/leaf.key.pem" "$WORK/registry" "$WORK/git" 2> "$LOG.host.err" &
peer=$!
ticks=0
until [ -s "$LOG.port" ] || [ $ticks -ge 50 ]; do
    sleep 0.1
    ticks=$((ticks + 1))
done
[ -s "$LOG.port" ] || fail "the registry (cargo-https-host.py) did not start: $(head -3 "$LOG.host.err")"
read -r port < "$LOG.port"

if [ "$MODE" = host ]; then
    INDEX=127.0.0.1
    WRONG=localhost
    GITHOST=127.0.0.1
else
    INDEX=index.taaj.test
    WRONG=wrong.taaj.test
    GITHOST=git.taaj.test
fi
# The projects with the git dependency, now that the port is known.
for p in gitapp gitwrong gitother gitredir; do
    mkdir -p "$WORK/$p/src" "$WORK/$p/.cargo"
    case $p in gitwrong) at=$WRONG ;; *) at=$GITHOST ;; esac
    case $p in gitredir) under=gitredir ;; *) under=git ;; esac
    printf '[package]\nname = "%s"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\ntaaj-gitdep = { git = "https://%s:%s/%s/taaj-gitdep.git" }\n' "$p" "$at" "$port" "$under" > "$WORK/$p/Cargo.toml"
    echo 'fn main() { println!("gitdep: {}", taaj_gitdep::line()); }' > "$WORK/$p/src/main.rs"
done
# What cargo is told: crates.io is the registry over HTTPS. On TheTaaJ,
# also the linker and what Rust programs are linked with (as
# cargo-mirror-test.sh says it).
source_config() { # source_config NAME HOST
    echo '[source.crates-io]'
    echo "replace-with = \"$1\""
    echo "[source.$1]"
    echo "registry = \"sparse+https://$2:$port/\""
}
config() {
    source_config taaj-test "$INDEX"
    if [ "$MODE" != host ]; then
        echo "[target.$TARGET]"
        echo "linker = \"/lib/rustlib/$TARGET/bin/rust-lld\""
        echo 'rustflags = ["-Clink-arg=-L/lib", "-Clink-arg=-T/lib/cxx.ld"]'
    fi
}
source_config wrong-test "$WRONG" > "$WORK/wrong/.cargo/config.toml"
if [ "$MODE" = host ]; then
    PEMS=$WORK
else
    PEMS=
fi
# (The same registry as cargo's home names: only the roots differ.)
printf '[http]\ncainfo = "%s/other.pem"\n' "${PEMS:-/other}" > "$WORK/other/.cargo/config.toml"
printf '[http]\ncainfo = "%s/ca.pem"\n' "${PEMS:-/pem}" > "$WORK/pem/.cargo/config.toml"
cp "$WORK/other.pem" "$WORK/other/other.pem"
cp "$WORK/ca.pem" "$WORK/pem/ca.pem"
printf '[http]\ncainfo = "%s/other.pem"\n' "${PEMS:-/gitother}" > "$WORK/gitother/.cargo/config.toml"
cp "$WORK/other.pem" "$WORK/gitother/other.pem"

out() { # out NAME: the lines of one step's output
    if [ "$MODE" = host ]; then
        cat "$WORK/$1.out"
    else
        awk -v start="== $1 ==" '$0 == start || index($0, "> " start) && substr($0, length($0) - length(start) + 1) == start { on = 1; next } /(^|> )== [a-z-]+ ==$/ { on = 0 } on' "$WORK/log"
    fi
}
has() { # has NAME PATTERN WHY
    out "$1" | grep -aEq "$2" || fail "$3"
}

if [ "$MODE" = host ]; then
    mkdir -p "$WORK/home"
    config > "$WORK/home/config.toml"
    run() { # run NAME DIR COMMAND...: in DIR, its output kept as NAME
        name=$1
        dir=$2
        shift 2
        (cd "$WORK/$dir" && CARGO_HOME="$WORK/home" CARGO_TARGET_DIR="$WORK/$dir/target" CARGO_HTTP_CAINFO="$WORK/ca.pem" "$@") > "$WORK/$name.out" 2>&1
        echo "said $?" >> "$WORK/$name.out"
    }
    run version app rustup run 1.100.0 cargo -V
    run fetch app rustup run 1.100.0 cargo fetch
    run build app sh -c 'rustup run 1.100.0 cargo build --offline && target/debug/app'
    run wrong wrong rustup run 1.100.0 cargo generate-lockfile
    # (The project's http.cainfo is below CARGO_HTTP_CAINFO: unset it.)
    run other other env -u CARGO_HTTP_CAINFO rustup run 1.100.0 cargo generate-lockfile
    run pem pem env -u CARGO_HTTP_CAINFO rustup run 1.100.0 cargo generate-lockfile
    run git-fetch gitapp rustup run 1.100.0 cargo fetch
    run git-build gitapp sh -c 'rustup run 1.100.0 cargo build --offline && target/debug/gitapp'
    run git-wrong gitwrong rustup run 1.100.0 cargo generate-lockfile
    run git-other gitother env -u CARGO_HTTP_CAINFO rustup run 1.100.0 cargo generate-lockfile
    run git-redir gitredir rustup run 1.100.0 cargo generate-lockfile
    cp "$WORK/app/Cargo.lock" "$WORK/Cargo.lock" 2> /dev/null || fail "cargo wrote no Cargo.lock"
    cp "$WORK/gitapp/Cargo.lock" "$WORK/git-Cargo.lock" 2> /dev/null || fail "cargo wrote no Cargo.lock for gitapp"
else
    keys() {
        python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"
    }
    put() {
        "$TFSTOOL" put "$DISK" "$1" "$2" > /dev/null || fail "cannot put $1 on the disk"
    }
    directory() {
        "$TFSTOOL" ls "$DISK" "$1" > /dev/null 2>&1 || "$TFSTOOL" mkdir "$DISK" "$1" > /dev/null || fail "cannot make $1 on the disk"
    }
    put_tree() { # put_tree FROM TO: a host directory, all of it
        for dir in $(cd "$1" && find . -type d | sort); do
            dir=${dir#./}
            [ "$dir" = . ] && dir=
            directory "$2${dir:+/$dir}"
        done
        for file in $(cd "$1" && find . -type f | sort); do
            put "$2/${file#./}" "$1/${file#./}"
        done
    }
    for d in bin lib lib/rustlib lib/rustlib/$TARGET lib/rustlib/$TARGET/lib lib/rustlib/$TARGET/bin .cargo etc etc/tls; do directory "$d"; done
    put bin/cargo "$CARGO"
    put bin/rustc "$RUSTC"
    put "lib/rustlib/$TARGET/bin/rust-lld" "$LLD"
    if [ -n "${STD_STAMP:-}" ]; then
        [ -f "$STD_STAMP" ] || fail "no $STD_STAMP"
        std_files=$(tr '\0' '\n' < "$STD_STAMP" | sed -n 's|^t.*/\(lib[^/]*\.r[a-z]*\)$|\1|p' | sort -u)
        [ -n "$std_files" ] || fail "$STD_STAMP names no files"
    else
        std_files=$(cd "$STD_DIR" && ls *.rlib *.rmeta)
    fi
    for name in $std_files; do
        [ -f "$STD_DIR/$name" ] || fail "no $name in $STD_DIR"
        put "lib/rustlib/$TARGET/lib/$name" "$STD_DIR/$name"
    done
    for file in "$LIB_DIR"/*; do
        put "lib/$(basename "$file")" "$file"
    done
    config > "$WORK/config.toml"
    put .cargo/config.toml "$WORK/config.toml"
    printf '# cargo-https-test: this host, as the machine sees it\n10.0.2.2 index.taaj.test static.taaj.test git.taaj.test wrong.taaj.test\n' > "$WORK/hosts"
    put etc/hosts "$WORK/hosts"
    put etc/tls/cargo-https-test-ca.der "$WORK/ca.der"
    for p in app wrong other pem gitapp gitwrong gitother gitredir; do put_tree "$WORK/$p" "$p"; done

    steps=
    step() { # step NAME COMMAND...
        steps="$steps $(keys "echo == $1 ==") ret ~"
        shift
        for command in "$@"; do steps="$steps $(keys "$command") ret $WAIT"; done
        steps="$steps $(keys 'echo said $?') ret ~"
    }
    steps="$(keys 'cd /app') ret ~"
    step version 'cargo -V'
    step fetch 'cargo fetch'
    step build 'cargo build --offline' 'target/debug/app'
    steps="$steps $(keys 'cd /wrong') ret ~"
    step wrong 'cargo generate-lockfile'
    steps="$steps $(keys 'cd /other') ret ~"
    step other 'cargo generate-lockfile'
    steps="$steps $(keys 'cd /pem') ret ~"
    step pem 'cargo generate-lockfile'
    steps="$steps $(keys 'cd /gitapp') ret ~"
    step git-fetch 'cargo fetch'
    step git-build 'cargo build --offline' 'target/debug/gitapp'
    steps="$steps $(keys 'cd /gitwrong') ret ~"
    step git-wrong 'cargo generate-lockfile'
    steps="$steps $(keys 'cd /gitother') ret ~"
    step git-other 'cargo generate-lockfile'
    steps="$steps $(keys 'cd /gitredir') ret ~"
    step git-redir 'cargo generate-lockfile'
    steps="$steps $(keys 'echo == end ==') ret ~"

    echo "Booting $ARCH: cargo fetches crates over HTTPS from this host (log: $LOG)..."
    if [ "$ARCH" = aarch64 ]; then
        # The disk and the network card in memory (virtio-mmio), as
        # cargo-mirror-test.sh's disk and lldb-native-test.sh's card.
        KEYS="$steps" SLOTS=3 MEMORY=2G QEMU_ARGS="-smp 2 -drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -netdev user,id=n0 -device virtio-net-device,netdev=n0" \
            "$SCRIPTS/aarch64-boot.sh" "$IMAGE" "$LOG" 2400 > /dev/null 2> "$LOG.err"
    else
        DISK=$DISK KEYS="$steps" SMP=2 MEMORY=2G QEMU_ARGS="-netdev user,id=n0 -device virtio-net-pci,netdev=n0" \
            "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 600 > /dev/null 2> "$LOG.err"
    fi
    tr -d '\r' < "$LOG" > "$WORK/log"
    grep -aq '^== end ==$' "$WORK/log" || fail "the steps did not all run"
    grep -aEq 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$WORK/log" && fail "the kernel stopped"
    grep -aq 'panicked at' "$WORK/log" && fail "a program panicked: $(grep -a -A1 'panicked at' "$WORK/log" | tail -1)"
    grep -aE '"(cargo|rustc|rust-lld|app|gitapp)" killed' "$WORK/log" && fail "a program was killed"
    grep -aq 'asked for "net"' "$WORK/log" && fail "cargo was not given the network: $(grep -a 'asked for "net"' "$WORK/log" | head -1)"
    "$TFSTOOL" get "$DISK" app/Cargo.lock > "$WORK/Cargo.lock" 2> /dev/null || fail "cargo wrote no Cargo.lock"
    "$TFSTOOL" get "$DISK" gitapp/Cargo.lock > "$WORK/git-Cargo.lock" 2> /dev/null || fail "cargo wrote no Cargo.lock for gitapp"
fi
kill "$peer" 2> /dev/null
wait "$peer" 2> /dev/null
peer=

echo "  the registry was asked:"
sed 's/^/    /' "$LOG.host"
for name in fetch build wrong other pem git-fetch git-build git-wrong git-other git-redir; do
    echo "  $name:"
    out $name | grep -av '^\[' | head -12 | sed 's/^/    /'
done

# The same checks, wherever it ran.
has version '^cargo 1\.100\.0' "cargo -V did not say 1.100.0"
has fetch 'Updating `taaj-test` index' "cargo did not go for the registry's index"
has fetch 'Downloaded taaj-greet v0\.1\.0' "cargo did not download taaj-greet"
has fetch 'Downloaded itoa v1\.0\.18' "cargo did not download itoa"
has fetch '^said 0$' "cargo fetch failed"
has build 'Compiling taaj-greet v0\.1\.0' "cargo did not compile taaj-greet"
has build 'Compiling app v0\.1\.0' "cargo did not compile app"
has build '^greet: 2 crates fetched over HTTPS$' "taaj-greet did not say its line"
has build '^itoa: 18446744073709551615$' "itoa did not format"
has build '^said 0$' "cargo build or app failed"
grep -q "^GET /config.json $INDEX:$port 200\$" "$LOG.host" || fail "the index's config.json was not fetched from $INDEX"
grep -q "^GET /ta/aj/taaj-greet $INDEX:$port 200\$" "$LOG.host" || fail "taaj-greet's index file was not fetched"
grep -q "^GET /4/i/itoa $INDEX:$port 200\$\|^GET /2/it/itoa\|^GET /it/oa/itoa $INDEX:$port 200\$" "$LOG.host" || fail "itoa's index file was not fetched"
[ "$MODE" = host ] && DL=$INDEX || DL=static.taaj.test
grep -q "^GET /crates/taaj-greet/0.1.0/download $DL:$port 200\$" "$LOG.host" || fail "taaj-greet's .crate was not downloaded from $DL"
grep -q "^GET /crates/itoa/1.0.18/download $DL:$port 200\$" "$LOG.host" || fail "itoa's .crate was not downloaded from $DL"
for crate in taaj-greet-0.1.0 itoa-1.0.18; do
    sum=$(sha256sum "$WORK/registry/$crate.crate" | cut -d' ' -f1)
    grep -q "^checksum = \"$sum\"" "$WORK/Cargo.lock" || fail "Cargo.lock has not $crate's checksum"
done
# Refused: the name, and the roots.
has wrong '^said 101$' "cargo did not fail on a certificate for another name"
grep -q "^GET [^ ]* $WRONG:" "$LOG.host" && fail "a request was made under $WRONG, whose certificate was refused"
has other '^said 101$' "cargo did not fail with only another CA trusted"
if [ "$MODE" != host ]; then
    has wrong 'certificate was refused' "cargo did not say the certificate for $WRONG was refused"
    has wrong 'not for this name' "cargo did not say the certificate is not for $WRONG"
    has other 'certificate was refused' "cargo did not say the certificate was refused with only another CA trusted"
fi
grep -q '^TLS-FAILED' "$LOG.host" || fail "the server was not told of a refused certificate (no TLS failure in its log)"
has pem '^said 0$' "cargo did not resolve with the test CA from http.cainfo's PEM file"
# The git dependency (k261-rest-1).
GITURL="https://$GITHOST:$port/git/taaj-gitdep.git"
has git-fetch "Updating git repository \`$GITURL\`" "cargo did not go for the git dependency"
has git-fetch '^said 0$' "cargo fetch of the git dependency failed"
# (libgit2 names the host without the port in its requests.)
grep -Eq "^GET /git/taaj-gitdep.git/info/refs\\?service=git-upload-pack $GITHOST(:$port)? 200\$" "$LOG.host" || fail "the git dependency's refs were not asked for over HTTPS"
grep -Eq "^POST /git/taaj-gitdep.git/git-upload-pack $GITHOST(:$port)? 200\$" "$LOG.host" || fail "the git dependency was not fetched over HTTPS"
has git-build "Compiling taaj-gitdep v0\\.1\\.0 \\($GITURL#" "cargo did not compile taaj-gitdep from the repository"
has git-build '^gitdep: fetched by git over HTTPS$' "taaj-gitdep did not say its line"
has git-build '^said 0$' "cargo build of the git dependency or gitapp failed"
grep -q "^source = \"git+$GITURL#$GIT_COMMIT\"" "$WORK/git-Cargo.lock" || fail "gitapp's Cargo.lock has not the repository's commit $GIT_COMMIT"
has git-wrong '^said 101$' "cargo did not fail on a git repository whose certificate is for another name"
grep -Eq "^[A-Z]+ /git/[^ ]* $WRONG(:| )" "$LOG.host" && fail "a git request was made under $WRONG, whose certificate was refused"
has git-other '^said 101$' "cargo did not fail on the git repository with only another CA trusted"
grep -Eq "^GET /gitredir/taaj-gitdep.git/info/refs\\?service=git-upload-pack [^ ]* 301\$" "$LOG.host" || fail "the redirecting address was not asked for"
if [ "$MODE" = host ]; then
    # The host's cargo (libgit2's own HTTPS) follows https to http: what
    # TheTaaJ's must not do, and the proof that this test sees it.
    grep -q '^PLAIN GET /git/taaj-gitdep.git/info/refs' "$LOG.host" || fail "the host's cargo did not follow the redirect to http (so the test could not see one followed)"
else
    has git-redir '^said 101$' "cargo did not fail on a git repository whose https address redirects to http"
    grep -q '^PLAIN ' "$LOG.host" && fail "cargo followed an https address's redirect to http: $(grep '^PLAIN ' "$LOG.host" | head -1)"
fi
if [ "$MODE" != host ]; then
    has git-wrong 'not for this name' "cargo did not say the git repository's certificate is not for $WRONG"
    has git-other 'signed by no one trusted' "cargo did not say the git repository's certificate was refused with only another CA trusted"
    has git-redir 'Protocol "http" is disabled \(in redirect\)' "cargo did not say the redirect to http was refused"
fi

echo "${ARCH:-host}: cargo fetched 2 crates over HTTPS (TLS 1.3, sparse index on $INDEX, downloads from $DL), built app from them, and refused a certificate for another name and one from a CA not trusted"
echo "${ARCH:-host}: cargo fetched a git dependency over HTTPS ($GITURL, libgit2 through curl), built gitapp with it, and refused the repository under another name and with another CA alone trusted; $([ "$MODE" = host ] && echo "the host's cargo followed https to http (seen)" || echo "a redirect from https to http refused")"
