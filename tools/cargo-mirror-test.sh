#!/bin/sh
# cargo-mirror-test.sh - cargo on TheTaaJ with a local crate mirror (K261,
# cargo-mirror-1): an ordinary project - a Cargo.toml with
# `[dependencies] taaj-words = "0.3"` and so on, no vendor/ and no
# .cargo/ of its own - builds there with a plain `cargo build`, its
# crates resolved and unpacked from a local registry on the disk
# (/lib/crates, made by tools/cargo-mirror.py), named once for the whole
# system in /.cargo/config.toml (cargo's home there, cargo-1).
#
#   usage: cargo-mirror-test.sh host
#          cargo-mirror-test.sh ARCH IMAGE DISK LOG CARGO RUSTC STD_DIR LLD LIB_DIR
#
# "host": the same mirror and project with the host's cargo 1.100.0
# (rustup), no boot - the mirror's format checked against cargo itself,
# in seconds. Otherwise ARCH (x86_64 or aarch64) and the rest as
# kernel/kernel64/scripts/cargo-test.sh takes them (APPEND not needed;
# STD_STAMP, if given, names std's own files). AArch64 is emulated (TCG):
# each command gets up to nine minutes there, not three.
#
# The mirror:
#   taaj-count 1.0.0, 1.2.0, 1.3.0 (yanked), 2.0.0 - 2.0.0 with a build
#       script, which runs where cargo runs (on TheTaaJ: HOST is
#       ARCH-unknown-taaj) and gives the crate an environment variable
#   taaj-words 0.3.1 - depends on taaj-count "1.1"; a feature, shout
#   lock_api 0.4.14, scopeguard 1.2.0, itoa 1.0.18 - the release's
#       vendored crates, as they are (lock_api depends on scopeguard
#       without its default features; lock_api's and itoa's optional
#       dependencies are not in the mirror and are not needed)
# The project, app, asks for taaj-words 0.3 (with shout), taaj-count 2,
# lock_api 0.4 and itoa 1. So cargo must take taaj-count twice: 1.2.0
# for taaj-words (not 1.0.0, too old, nor 1.3.0, yanked) and 2.0.0 for
# app. TheTaaJ runs, in /app:
#
#   cargo -V                          cargo 1.100.0
#   with programs cargo build         the mirror's crates unpacked and
#                                     compiled (not taaj-count 1.0.0 or
#                                     1.3.0), the build script run, app
#                                     linked
#   target/debug/app                  what each crate says (below)
#   with programs cargo build         nothing compiled again
#   with programs cargo tree ...      taaj-words -> taaj-count 1.2.0,
#                                     lock_api -> scopeguard
#   with programs cargo test          1 passed
# and on the host, from the disk: Cargo.lock names both taaj-counts with
# the mirror's checksums, and cargo's registry has the crates unpacked.

set -u
MODE=$1
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
# The real crates: the rustc release's vendored ones (no network here either).
VENDOR_FROM=${VENDOR_FROM:-$ROOT/host-tools/rustc-1.100.0/vendor}
REAL="lock_api-0.4.14 scopeguard-1.2.0 itoa-1.0.18"

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

if [ "$MODE" = host ]; then
    LOG=${2:?usage: cargo-mirror-test.sh host LOG}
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
for crate in $REAL; do
    [ -f "$VENDOR_FROM/$crate/Cargo.toml" ] || fail "no $crate in $VENDOR_FROM"
done

WORK=$(cd "$(dirname "$LOG")" && pwd)/$(basename "$LOG").work
rm -rf "$WORK"
mkdir -p "$WORK"

# taaj-count VERSION: words counted; 1.0.0 has no VERSION (taaj-words
# needs 1.1), 2.0.0 counts in u64 and has a build script.
count_crate() {
    d=$WORK/crates/taaj-count-$1
    mkdir -p "$d/src"
    printf '[package]\nname = "taaj-count"\nversion = "%s"\nedition = "2021"\n' "$1" > "$d/Cargo.toml"
    case $1 in
    1.0.0) echo 'pub fn count(s: &str) -> usize { s.split_whitespace().count() }' > "$d/src/lib.rs" ;;
    1.*) printf 'pub const VERSION: &str = "%s";\npub fn count(s: &str) -> usize { s.split_whitespace().count() }\n' "$1" > "$d/src/lib.rs" ;;
    2.*)
        printf 'pub const VERSION: &str = "%s";\npub const BUILT: &str = env!("TAAJ_COUNT_BUILT");\n' "$1" > "$d/src/lib.rs"
        echo 'pub fn count(s: &str) -> u64 { s.split_whitespace().count() as u64 }' >> "$d/src/lib.rs"
        cat > "$d/build.rs" <<'EOF'
// Run by cargo where cargo runs: says for which target, and where.
fn main() {
    let target = std::env::var("TARGET").unwrap();
    let host = std::env::var("HOST").unwrap();
    println!("cargo:rustc-env=TAAJ_COUNT_BUILT=for {target} on {host}");
}
EOF
        ;;
    esac
}
for v in 1.0.0 1.2.0 1.3.0 2.0.0; do count_crate $v; done
d=$WORK/crates/taaj-words-0.3.1
mkdir -p "$d/src"
cat > "$d/Cargo.toml" <<'EOF'
[package]
name = "taaj-words"
version = "0.3.1"
edition = "2021"

[dependencies]
taaj-count = "1.1"

[features]
shout = []
EOF
cat > "$d/src/lib.rs" <<'EOF'
pub fn words(s: &str) -> usize {
    taaj_count::count(s)
}

pub fn describe(s: &str) -> String {
    let said = format!("{} words, counted by taaj-count {}", words(s), taaj_count::VERSION);
    if cfg!(feature = "shout") { said.to_uppercase() } else { said }
}
EOF

real_dirs=
for crate in $REAL; do real_dirs="$real_dirs $VENDOR_FROM/$crate"; done
# shellcheck disable=SC2086
python3 -I "$ROOT/tools/cargo-mirror.py" "$WORK/mirror" --yank taaj-count@1.3.0 \
    "$WORK"/crates/taaj-count-* "$WORK/crates/taaj-words-0.3.1" $real_dirs > "$WORK/mirror.out" 2>&1 \
    || fail "cargo-mirror.py did not make the mirror: $(cat "$WORK/mirror.out")"

# The project: nothing but its manifest and sources.
mkdir -p "$WORK/app/src"
cat > "$WORK/app/Cargo.toml" <<'EOF'
[package]
name = "app"
version = "0.1.0"
edition = "2021"

[dependencies]
taaj-words = { version = "0.3", features = ["shout"] }
taaj-count = "2"
lock_api = "0.4"
itoa = "1"
EOF
cat > "$WORK/app/src/main.rs" <<'EOF'
// Each of the mirror's crates says something.
use std::sync::atomic::{AtomicBool, Ordering};

struct Spin(AtomicBool);

unsafe impl lock_api::RawMutex for Spin {
    #[allow(clippy::declare_interior_mutable_const)]
    const INIT: Spin = Spin(AtomicBool::new(false));
    type GuardMarker = lock_api::GuardSend;
    fn lock(&self) {
        while !self.try_lock() {
            std::hint::spin_loop();
        }
    }
    fn try_lock(&self) -> bool {
        self.0.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok()
    }
    unsafe fn unlock(&self) {
        self.0.store(false, Ordering::Release);
    }
}

const TEXT: &str = "a mirror of crates on TheTaaJ";

fn main() {
    println!("words: {}", taaj_words::describe(TEXT));
    println!("count: {} by taaj-count {}", taaj_count::count(TEXT), taaj_count::VERSION);
    println!("built: {}", taaj_count::BUILT);
    let total = lock_api::Mutex::<Spin, u64>::new(0);
    for n in 1..=10 {
        *total.lock() += n;
    }
    println!("lock: {}", *total.lock());
    println!("itoa: {}", itoa::Buffer::new().format(u64::MAX));
}

#[cfg(test)]
mod tests {
    #[test]
    fn both_counts_agree() {
        assert_eq!(taaj_words::words(super::TEXT) as u64, taaj_count::count(super::TEXT));
    }
}
EOF

# What cargo is told: crates.io is the mirror. On TheTaaJ, also the
# linker and what Rust programs are linked with (as cargo-test.sh's
# project says it, here for every project).
config() { # config MIRROR_PATH
    echo '[source.crates-io]'
    echo 'replace-with = "mirror"'
    echo '[source.mirror]'
    echo "local-registry = \"$1\""
    if [ "$MODE" != host ]; then
        echo "[target.$TARGET]"
        echo "linker = \"/lib/rustlib/$TARGET/bin/rust-lld\""
        echo 'rustflags = ["-Clink-arg=-L/lib", "-Clink-arg=-T/lib/cxx.ld"]'
    fi
}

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
    config "$WORK/mirror" > "$WORK/home/config.toml"
    run() { # run NAME COMMAND...: in app, its output kept as NAME
        name=$1
        shift
        (cd "$WORK/app" && CARGO_HOME="$WORK/home" CARGO_TARGET_DIR="$WORK/app/target" "$@") > "$WORK/$name.out" 2>&1
    }
    run version rustup run 1.100.0 cargo -V
    run build sh -c 'rustup run 1.100.0 cargo build && target/debug/app'
    run again rustup run 1.100.0 cargo build
    run tree rustup run 1.100.0 cargo tree --charset ascii -e normal
    run test rustup run 1.100.0 cargo test
    said=$(grep -ah -m1 -A2 '^error' "$WORK/build.out")
    [ -z "$said" ] || fail "cargo build said: $said"
    cp "$WORK/app/Cargo.lock" "$WORK/Cargo.lock" 2> /dev/null || fail "cargo wrote no Cargo.lock"
    ls "$WORK/home/registry/src"/*/taaj-words-0.3.1/src/lib.rs > /dev/null 2>&1 \
        || fail "cargo did not unpack taaj-words into its registry"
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
    for d in bin lib lib/rustlib lib/rustlib/$TARGET lib/rustlib/$TARGET/lib lib/rustlib/$TARGET/bin .cargo; do directory "$d"; done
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
    config /lib/crates > "$WORK/config.toml"
    put .cargo/config.toml "$WORK/config.toml"
    put_tree "$WORK/mirror" lib/crates
    put_tree "$WORK/app" app

    step() { # step NAME COMMAND...
        steps="$steps $(keys "echo == $1 ==") ret ~"
        shift
        for command in "$@"; do steps="$steps $(keys "$command") ret $WAIT"; done
    }
    steps="$(keys 'cd app') ret ~"
    step version 'cargo -V'
    step build 'with programs cargo build' 'target/debug/app'
    step again 'with programs cargo build'
    step tree 'with programs cargo tree --charset ascii -e normal'
    step test 'with programs cargo test'
    steps="$steps $(keys 'echo == end ==') ret ~"

    echo "Booting $ARCH: cargo builds a project from the local crate mirror (log: $LOG)..."
    if [ "$ARCH" = aarch64 ]; then
        KEYS="$steps" SLOTS=3 MEMORY=2G QEMU_ARGS="-smp 2 -drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0" \
            "$SCRIPTS/aarch64-boot.sh" "$IMAGE" "$LOG" 900 > /dev/null 2> "$LOG.err"
    else
        DISK=$DISK KEYS="$steps" SMP=2 MEMORY=2G "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 600 > /dev/null 2> "$LOG.err"
    fi
    tr -d '\r' < "$LOG" > "$WORK/log"
    grep -aq '^== end ==$' "$WORK/log" || fail "the steps did not all run"
    grep -aEq 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$WORK/log" && fail "the kernel stopped"
    # Nothing from the network: with no mirror named, cargo goes for
    # crates.io's index, asks for the network, and its curl panics
    # (cargo-mirror-1's journal, Not done).
    grep -aEq 'Updating crates\.io index|asked for "net"' "$WORK/log" && fail "cargo went for crates.io, not the mirror"
    grep -aq 'panicked at' "$WORK/log" && fail "a program panicked: $(grep -a -A1 'panicked at' "$WORK/log" | tail -1)"
    grep -aE '"(cargo|rustc|rust-lld|app|build-script-build)" killed' "$WORK/log" && fail "a program was killed"
    grep -a 'has not answered for' "$WORK/log" && fail "a service stopped answering during the test"
    "$TFSTOOL" get "$DISK" app/Cargo.lock > "$WORK/Cargo.lock" 2> /dev/null || fail "cargo wrote no Cargo.lock"
    "$TFSTOOL" ls "$DISK" .cargo/registry/src > "$WORK/registry.ls" 2> /dev/null || fail "cargo kept no registry/src in /.cargo"
    # tfstool ls: "  NAME/   dir" for a directory. cargo names it HOST-HASH,
    # and a local registry has no host: "-2c8c85318c7f7437".
    regdir=$(awk '$1 ~ /\/$/ { sub(/\/$/, "", $1); print $1; exit }' "$WORK/registry.ls")
    [ -n "$regdir" ] || fail "nothing in /.cargo/registry/src"
    "$TFSTOOL" get "$DISK" ".cargo/registry/src/$regdir/taaj-words-0.3.1/src/lib.rs" > "$WORK/unpacked.rs" 2> /dev/null \
        || fail "cargo did not unpack taaj-words into /.cargo/registry/src/$regdir"
    cmp -s "$WORK/unpacked.rs" "$WORK/crates/taaj-words-0.3.1/src/lib.rs" || fail "taaj-words unpacked on TheTaaJ is not the crate's"
fi

# The same checks, wherever it ran.
has version '^cargo 1\.100\.0' "cargo -V did not say 1.100.0"
for crate in 'taaj-count v1\.2\.0' 'taaj-count v2\.0\.0' 'taaj-words v0\.3\.1' 'lock_api v0\.4\.14' 'scopeguard v1\.2\.0' 'itoa v1\.0\.18'; do
    has build "Compiling $crate" "cargo did not compile $crate from the mirror"
done
for crate in 'taaj-count v1\.0\.0' 'taaj-count v1\.3\.0'; do
    out build | grep -aEq "$crate" && fail "cargo took $crate (too old, or yanked)"
done
has build 'Compiling app v0\.1\.0' "cargo did not compile app"
has build 'Finished `dev` profile' "cargo build did not finish"
part_err=$(out build | grep -aE '^(error|warning: spurious network)' | head -3)
[ -z "$part_err" ] || fail "cargo said: $part_err"
has build '^words: 6 WORDS, COUNTED BY TAAJ-COUNT 1\.2\.0$' "taaj-words (with shout) did not say it used taaj-count 1.2.0"
has build '^count: 6 by taaj-count 2\.0\.0$' "app did not use taaj-count 2.0.0"
has build "^built: for $TARGET on $TARGET\$" "taaj-count's build script did not run on $TARGET"
has build '^lock: 55$' "lock_api's Mutex did not count"
has build '^itoa: 18446744073709551615$' "itoa did not format"
has again 'Finished `dev` profile' "a second cargo build did not finish"
out again | grep -aq 'Compiling' && fail "a second cargo build compiled something again"
# cargo tree --charset ascii: "|-- " or "`-- " before each crate, four
# more characters for each level down.
under() { # under CRATE: the line after CRATE's in cargo tree's output
    out tree | grep -aA1 -E "^[|\`]-- $1\$" | sed -n 2p
}
has tree '^[|`]-- taaj-count v2\.0\.0$' "cargo tree did not show app on taaj-count 2.0.0"
under 'taaj-words v0\.3\.1' | grep -aEq '^[| ]   [|`]-- taaj-count v1\.2\.0$' || fail "cargo tree did not show taaj-words on taaj-count 1.2.0"
under 'lock_api v0\.4\.14' | grep -aEq '^[| ]   [|`]-- scopeguard v1\.2\.0$' || fail "cargo tree did not show lock_api on scopeguard"
has test 'test tests::both_counts_agree \.\.\. ok' "the test did not pass"
has test '^test result: ok\. 1 passed' "cargo test did not say 1 passed"

# Cargo.lock: both taaj-counts, from crates.io as replaced, with the
# mirror's checksums.
for crate in taaj-count-1.2.0 taaj-count-2.0.0 taaj-words-0.3.1 lock_api-0.4.14 scopeguard-1.2.0 itoa-1.0.18; do
    sum=$(sha256sum "$WORK/mirror/$crate.crate" | cut -d' ' -f1)
    grep -q "^checksum = \"$sum\"" "$WORK/Cargo.lock" || fail "Cargo.lock has not $crate's checksum"
done
grep -Eq '^version = "1\.(0|3)\.0"' "$WORK/Cargo.lock" && fail "Cargo.lock names taaj-count 1.0.0 or 1.3.0"
grep -q '^source = "registry+https://github.com/rust-lang/crates.io-index"' "$WORK/Cargo.lock" \
    || fail "Cargo.lock does not say crates.io (the source the mirror replaces)"

echo "${ARCH:-host}: cargo 1.100.0 built app from the local crate mirror (6 crates, taaj-count 1.2.0 and 2.0.0, the build script run on $TARGET), it ran, nothing built again, cargo tree and cargo test passed"
