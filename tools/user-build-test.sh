#!/bin/sh
# user-build-test.sh: TheTaaJ builds its own programs with cargo (J22
# step 2, user-build-1), the way make builds them here (selfbuild-1, J97
# step 1): every program of user/ - the shell, init, the services, the
# drivers, the desktop - by cargo and rustc 1.100.0 running on TheTaaJ,
# offline: core and alloc built from Rust's own sources (build-std, as
# make builds them), crypto's audited C by TheTaaJ's clang and archived by
# its llvm-ar (tools/crypto-c.sh's script, run by TheTaaJ's sh before
# cargo, as make runs it), every path mapped as tools/rustc-remap.sh maps
# make's. And the programs are make's own, byte for byte (buildrs-1).
#
#   usage: user-build-test.sh IMAGE DISK LOG CARGO RUSTC STD_DIR LLVM_BIN LIB_DIR
#
# IMAGE boots; DISK is a test disk (make's make-test-disk), on which CARGO
# and RUSTC (TheTaaJ's, make cargo64 and rustc64) go as /bin/cargo and
# /bin/rustc; STD_DIR is std for x86_64-unknown-taaj (on the disk as a
# TheTaaJ with cargo has it; nothing of it is linked: the build has no
# build scripts since buildrs-1); LLVM_BIN is TheTaaJ's LLVM (make
# llvm64): its clang and llvm-ar go in the root, its lld as rust-lld, and
# clang's own headers (LLVM_BIN/../lib/clang/23/include) in
# /lib/clang/23/include; LIB_DIR's files (libc.a, cxx.ld) go in /lib.
# PROGRAMS (default user/target/x86_64-unknown-none-hardfloat/release) is
# make's build of the programs - what make puts on every disk and in the
# kernel.
#
# ARCH=aarch64 in the environment (selfbuild-a64-1; make
# aarch64-user-build-test): the same for AArch64's programs, on an
# AArch64 TheTaaJ - IMAGE the kernel's Image, CARGO and RUSTC cargo-
# and rustc-aarch64's, STD_DIR std for aarch64-unknown-taaj, LLVM_BIN
# llvm-aarch64's, PROGRAMS user/target/aarch64-unknown-none/release by
# default, and BINS (the Makefile's USER_A64_BINS) the programs cargo is
# asked for one by one, as user-aarch64 asks: a few of user/'s are the
# PC's alone and do not compile for AArch64. What differs between the
# two is tools/selfbuild-arch.sh's (the boot, the host's name, the
# limits); the rest is this script's, for both.
#
# HOST_ONLY=1 stops after step 1 (below): the copy built here as
# TheTaaJ builds it, compared with make's - no disk, no boot. What can be
# checked of this test on a day without boots.
#
# What is compared:
#   1. On this machine, before the boot: the copy TheTaaJ gets, built
#      here as TheTaaJ builds it (tools/user-build-sim.sh: at another
#      place, the mappings as rustflags, Rust's library in a sysroot of
#      its own, the same cargo configuration, told TheTaaJ's host - its
#      `rustc -vV` says x86_64-unknown-taaj - and linked by the lld of
#      LLVM 23.1.5, as TheTaaJ's lld is) - every program make's own
#      bytes. So TheTaaJ's way of building is make's, and a failure here
#      is the host's, not TheTaaJ's: found before the boot.
#   2. On TheTaaJ: the same copy, built there - every program make's own
#      bytes.
# Until buildrs-1, step 2 compared with a build told TheTaaJ's host, not
# with make's: cargo hashes `rustc -vV`'s "host:" line into every build
# script's crate (a host unit's), and from there into every program's -
# user/'s, crypto's, and compiler_builtins's (Rust's library): 159 of
# 200 programs apart (selfbuild-1). buildrs-1 took the three out (the
# first two to the configuration, the source and the Makefile;
# compiler_builtins's output said by a `links` override in user/'s
# configuration): no host unit is left in the build, so the builder's
# name is in nothing, and the programs can be make's.
#
# The places on TheTaaJ: the tree in $PLACE/tree, the crates.io crates in
# $PLACE/vendor, CARGO_HOME $PLACE/home; Rust's library where it is in
# TheTaaJ's sysroot ("/"), /lib/rustlib/src/rust/library - where cargo
# looks for build-std's sources, and what it hashes their places relative
# to (make's build: rustup's sysroot, the same relative place). Any place
# would do for the tree: its crates are hashed relative to the workspace's
# root (repro-1), and the mappings name it ".".
set -eu

IMAGE=$1
DISK=$2
LOG=$3
CARGO=$4
RUSTC=$5
STD_DIR=$6
LLVM_BIN=$7
LIB_DIR=$8
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
. "$HERE/selfbuild-arch.sh"
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
HOST_LLVM=${HOST_LLVM:-$ROOT/host-tools/llvm-23.1.5/bin}
case $ARCH in
x86_64) TARGET=x86_64-unknown-none-hardfloat ;;
aarch64) TARGET=aarch64-unknown-none ;;
esac
PROGRAMS=${PROGRAMS:-$ROOT/user/target/$TARGET/release}
BINS=${BINS:-}
[ "$ARCH" = x86_64 ] || [ -n "$BINS" ] || { echo "FAIL: ARCH=$ARCH needs BINS, the programs to build (make's USER_A64_BINS)"; exit 1; }
PLACE=/var/tmp/taaj-user-build
RESOURCE=$LLVM_BIN/../lib/clang/23/include
# The build's waits, ninety seconds at most each (each ends when the
# line has run), and the time limit. The PC: forty waits (user/'s 197
# programs took 537 s there under KVM, user-build-1), 4200 s. AArch64,
# under TCG (selfbuild-arch.sh's rule): the host built crypto's C and
# user/ in 110 s, so about 4950 s there; five times that, 25200 s (7
# hours), and 270 waits. crypto's C: ten waits; twenty on AArch64 (3.4 s
# on the host, about 150 s there).
WAIT=$(limit "$(waits 40)" "$(waits 270)")
CRYPTO_WAIT=$(limit "$(waits 10)" "$(waits 20)")
TIME_LIMIT=$(limit 4200 25200)
HOST_ONLY=${HOST_ONLY:-}

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}
keys() {
    python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"
}
put() {
    "$TFSTOOL" put "$DISK" "$1" "$2" > /dev/null || fail "cannot put $1 on the disk"
}
directory() {
    "$TFSTOOL" ls "$DISK" "$1" > /dev/null 2>&1 || "$TFSTOOL" mkdir "$DISK" "$1" > /dev/null || fail "cannot make $1 on the disk"
}
# puttree FROM TO: a directory of this machine's, as TO on the disk.
puttree() {
    for d in $(cd "$1" && find . -type d | sort); do
        d=${d#./}
        [ "$d" = . ] && d=
        directory "$2${d:+/$d}"
    done
    for f in $(cd "$1" && find . -type f | sort); do
        put "$2/${f#./}" "$1/${f#./}"
    done
}
for file in "$HOST_LLVM/clang" "$HOST_LLVM/llvm-ar" "$HOST_LLVM/ld.lld"; do
    [ -f "$file" ] || fail "no $file"
done
if [ -z "$HOST_ONLY" ]; then
    for file in "$CARGO" "$RUSTC" "$LLVM_BIN/clang" "$LLVM_BIN/llvm-ar" "$LLVM_BIN/lld" "$LIB_DIR/libc.a" "$LIB_DIR/cxx.ld"; do
        [ -f "$file" ] || fail "no $file"
    done
    [ -f "$RESOURCE/stddef.h" ] || fail "no clang headers in $RESOURCE"
    ls "$STD_DIR"/libstd-*.rlib > /dev/null 2>&1 || fail "no std for $HOST_TARGET in $STD_DIR"
fi

# What the programs say they were built from (user/src/machine.rs's
# option_env!: sysinfo, proc, settings): make exports them and built its
# programs with them, so every build here gets the same (user-build-1,
# bug 6).
for name in TAAJ_COMMIT TAAJ_KERNEL_COMMIT TAAJ_BUILD_DATE; do
    eval "value=\${$name:-}"
    [ -n "$value" ] || fail "$name is not set: run this from make (make user-build-test), which built the programs with it"
done
STAMP="TAAJ_COMMIT=$TAAJ_COMMIT TAAJ_KERNEL_COMMIT=$TAAJ_KERNEL_COMMIT TAAJ_BUILD_DATE=$TAAJ_BUILD_DATE"
case $STAMP in *[!A-Za-z0-9_=.\ -]*) fail "a build stamp with characters the keys cannot type: $STAMP" ;; esac

WORK=$(cd "$(dirname "$LOG")" && pwd)/$(basename "$LOG").work
rm -rf "$WORK"
mkdir -p "$WORK/make"
if [ -n "$BINS" ]; then
    # The programs asked for, not every file there: an AArch64 target
    # directory may keep a program no longer in the list.
    for name in $BINS; do
        cp "$PROGRAMS/$name" "$WORK/make/" || fail "make's build has no $name in $PROGRAMS (make user-aarch64)"
    done
else
    for file in "$PROGRAMS"/*; do
        if [ -f "$file" ] && [ -x "$file" ]; then
            case $(basename "$file") in *.*) ;; *) cp "$file" "$WORK/make/" ;; esac
        fi
    done
fi
programs=$(ls "$WORK/make" | wc -l)
[ "$programs" -gt 100 ] || fail "make's build has only $programs programs in $PROGRAMS (make user64, or user-aarch64)"

# The copy: the workspace, Rust's library, its crates.io crates.
"$HERE/user-build-tree.sh" "$WORK/copy" > "$WORK/tree.txt" 2>&1 || fail "$(tail -1 "$WORK/tree.txt")"

# 1. Here, as TheTaaJ builds - told TheTaaJ's host, linked by LLVM
# 23.1.5's lld: make's bytes. Its stand-in rustc is kept: TheTaaJ's -vV
# must be what it said.
echo "Building user/ here as TheTaaJ will (told TheTaaJ's host, $HOST_TARGET), to compare with make's build..."
ARCH=$ARCH BINS=$BINS COMPARE=$WORK/make LINKER=$HOST_LLVM/ld.lld PATH="$HOST_LLVM:$PATH" "$HERE/user-build-sim.sh" "$WORK/copy" "$WORK/sim-taaj" "$WORK/host" as-taaj \
    > "$WORK/sim-taaj.txt" 2>&1 || fail "$(tail -1 "$WORK/sim-taaj.txt")"
"$WORK/sim-taaj/rustc" -vV > "$WORK/host-vV.txt"
rm -rf "$WORK/sim-taaj/tree" "$WORK/sim-taaj/sysroot" "$WORK/sim-taaj/vendor" "$WORK/host"
if [ -n "$HOST_ONLY" ]; then
    echo "user-build (host only, $ARCH): $(tail -1 "$WORK/sim-taaj.txt" | sed 's/^user-build-sim: //')"
    rm -rf "$WORK"
    exit 0
fi

# TheTaaJ's disk: the tools, the libraries, the copy.
for d in bin lib lib/clang lib/clang/23 lib/rustlib lib/rustlib/$HOST_TARGET lib/rustlib/$HOST_TARGET/lib \
    lib/rustlib/$HOST_TARGET/bin lib/rustlib/src var var/tmp; do
    directory "$d"
done
put bin/cargo "$CARGO"
put bin/rustc "$RUSTC"
# clang in the root, as on every TheTaaJ (its headers are lib/clang/23
# from where it is: ports/llvm/taaj/clang-config.txt), llvm-ar beside it.
put clang "$LLVM_BIN/clang"
put llvm-ar "$LLVM_BIN/llvm-ar"
put "lib/rustlib/$HOST_TARGET/bin/rust-lld" "$LLVM_BIN/lld"
for file in "$STD_DIR"/*.rlib "$STD_DIR"/*.rmeta; do
    put "lib/rustlib/$HOST_TARGET/lib/$(basename "$file")" "$file"
done
for file in "$LIB_DIR"/*; do
    put "lib/$(basename "$file")" "$file"
done
puttree "$RESOURCE" lib/clang/23/include
puttree "$WORK/copy/rust" lib/rustlib/src/rust
# The programs are linked by TheTaaJ's lld. [host] (the C library and
# the system's linker script, as kernel-build-1's build script had) is
# still written: it links nothing now (no build scripts), and keeps the
# one configuration the sim and TheTaaJ share.
LLD=/lib/rustlib/$HOST_TARGET/bin/rust-lld
mkdir -p "$WORK/copy/tree/.cargo"
# crypto's C: tools/crypto-c.sh's script for the tree's place on
# TheTaaJ, which TheTaaJ's sh runs there before cargo (below), into the
# directory user/'s rustflags name (build/crypto-c/x86_64, from the
# tree's top). Written here, by the same crypto-c.sh as make's: what it
# writes is one plain line a command (clang, rm, llvm-ar, echo), while
# crypto-c.sh itself also needs uname, sed and tr, which a TheTaaJ that
# builds need not have.
mkdir -p "$WORK/copy/tree/build/crypto-c/$ARCH"
"$HERE/crypto-c.sh" "$ARCH" "$PLACE/tree" "$PLACE/tree/build/crypto-c/$ARCH" > "$WORK/copy/tree/build/crypto-c/$ARCH/crypto-c.sh" \
    || fail "no crypto-c script for TheTaaJ's place"
# cargo's command: the PC's is typed; AArch64's names each program
# (BINS, about 3 KB), so it is a script on the disk, run by TheTaaJ's sh.
BUILD='cargo build --release --offline'
if [ -n "$BINS" ]; then
    {
        echo "# Written by tools/user-build-test.sh: user-aarch64's cargo command."
        echo "cd $PLACE/tree/user"
        printf 'cargo build --release --offline --target %s' "$TARGET"
        for name in $BINS; do printf ' --bin %s' "$name"; done
        echo
    } > "$WORK/copy/tree/build/user-cargo.sh"
    BUILD="sh $PLACE/tree/build/user-cargo.sh"
fi
TARGET=$TARGET "$HERE/user-build-config.sh" "$PLACE/tree" /lib/rustlib/src/rust "$PLACE/vendor" "$LLD" "$HOST_TARGET" "$LLD" \
    '["-Clink-arg=-L/lib", "-Clink-arg=-T/lib/cxx.ld"]' > "$WORK/copy/tree/.cargo/config.toml" || fail "no configuration for TheTaaJ"
mkdir -p "$WORK/copy/home"
cat > "$WORK/copy/home/config.toml" <<EOF
[source.crates-io]
replace-with = "release"
[source.release]
directory = "$PLACE/vendor"
EOF
DISK_PLACE=${PLACE#/}
directory "$DISK_PLACE"
puttree "$WORK/copy/tree" "$DISK_PLACE/tree"
puttree "$WORK/copy/vendor" "$DISK_PLACE/vendor"
puttree "$WORK/copy/home" "$DISK_PLACE/home"

step() { # step NAME COMMAND...
    out="$(keys "echo == $1 ==") ret ~"
    shift
    for command in "$@"; do out="$out $(keys "$command") ret ~~"; done
    echo "$out"
}
steps="$(keys "cd $PLACE/tree/user") ret ~"
steps="$steps $(step version 'cargo -V' 'rustc -vV' 'clang --version')"
steps="$steps $(step sysroot 'rustc --print sysroot')"
for setting in RUSTC_BOOTSTRAP=1 "CARGO_HOME=$PLACE/home" CARGO_BUILD_JOBS=4 $STAMP; do
    steps="$steps $(keys "export $setting") ret ~"
done
# crypto's C (55 clang runs and llvm-ar): ten waits of ninety seconds at
# most, each ending when the line has run.
steps="$steps $(keys 'echo == crypto-c ==') ret ~ $(keys "with programs sh $PLACE/tree/build/crypto-c/$ARCH/crypto-c.sh") ret$CRYPTO_WAIT"
steps="$steps $(keys 'echo == build ==') ret ~ $(keys "time with programs $BUILD") ret$WAIT"
steps="$steps $(keys 'echo == end ==') ret ~"

echo "Booting $MACHINE_NAME: cargo builds user/'s programs there (log: $LOG; at most $TIME_LIMIT s)..."
DISK=$DISK KEYS="$steps" SMP=4 MEMORY=6G "$BOOT" "$IMAGE" "$LOG" "$TIME_LIMIT" > /dev/null 2> "$LOG.err" || true
tr -d '\r' < "$LOG" > "$WORK/log"
part() { # part NAME: the lines after "== NAME ==", up to the next mark
    awk -v start="== $1 ==" '$0 == start || index($0, "> " start) && substr($0, length($0) - length(start) + 1) == start { on = 1; next } /(^|> )== [a-z-]+ ==$/ { on = 0 } on' "$WORK/log"
}
grep -aq '== end ==$' "$WORK/log" || fail "the steps did not all run (the build took too long, or the machine stopped)"
part version > "$WORK/version.txt"
grep -aq '^cargo 1\.100\.0' "$WORK/version.txt" || fail "cargo -V did not say 1.100.0: $(head -3 "$WORK/version.txt" | tr '\n' ' ')"
sed -n '/^rustc 1\.100\.0 /,/^LLVM version: /p' "$WORK/version.txt" | grep -avE '^\[[a-z0-9]+\] ' > "$WORK/taaj-vV.txt"
cmp -s "$WORK/taaj-vV.txt" "$WORK/host-vV.txt" \
    || fail "rustc -vV on TheTaaJ is not what the host's build was told: $(diff "$WORK/host-vV.txt" "$WORK/taaj-vV.txt" | grep '^[<>]' | head -2 | tr '\n' ' ')"
part sysroot | grep -avE '^\[[a-z0-9]+\] ' | grep -aq '^/$' \
    || fail "rustc --print sysroot on TheTaaJ is not /, where its library was put"
grep -aq 'clang version 23\.1\.5' "$WORK/version.txt" || fail "TheTaaJ's clang is not 23.1.5: $(grep -a 'clang' "$WORK/version.txt" | head -1)"
part crypto-c > "$WORK/crypto-c.txt"
grep -aq "^crypto-c: $PLACE/tree/build/crypto-c/$ARCH/libtaaj_audited.a made" "$WORK/crypto-c.txt" \
    || fail "crypto's C was not built on TheTaaJ: $(grep -a 'crypto-c:\|rror' "$WORK/crypto-c.txt" | head -2 | tr '\n' ' ')"
part build > "$WORK/build.txt"
grep -aE '^error' "$WORK/build.txt" | head -3 > "$WORK/errors.txt" || true
[ -s "$WORK/errors.txt" ] && fail "cargo on TheTaaJ said: $(head -1 "$WORK/errors.txt")"
grep -aq 'Finished `release` profile' "$WORK/build.txt" || fail "cargo on TheTaaJ did not finish the build (see $WORK/build.txt)"
grep -aE '"(cargo|rustc|rust-lld|clang|llvm-ar)" killed' "$WORK/log" && fail "cargo, rustc, lld, clang or llvm-ar was killed"

mkdir -p "$WORK/taaj"
differ=
for name in $(ls "$WORK/make"); do
    "$TFSTOOL" get "$DISK" "$DISK_PLACE/tree/user/target/$TARGET/release/$name" > "$WORK/taaj/$name" 2> /dev/null \
        || fail "no $name in the disk's target directory"
    cmp -s "$WORK/taaj/$name" "$WORK/make/$name" || differ="$differ $name"
done
[ -z "$differ" ] || fail "built on TheTaaJ, not make's programs:$(echo $differ | cut -c1-200) ($(echo $differ | wc -w) of $programs; both in $WORK)"
took=$(grep -aEo '^took [0-9.]+ s' "$WORK/build.txt" | head -1)
crates=$(grep -acE '^ *Compiling ' "$WORK/build.txt")
echo "user-build ($ARCH): cargo on TheTaaJ built user/'s $programs programs ($crates crates compiled: core and alloc from source; crypto's C by TheTaaJ's clang and llvm-ar) offline${took:+ in ${took#took }}, every path mapped as make's build maps it: all $programs are make's own programs, byte for byte"
