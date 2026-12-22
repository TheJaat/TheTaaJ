#!/bin/sh
# user-build-test.sh: TheTaaJ builds its own programs with cargo (J22
# step 2, user-build-1), the way make builds them here (selfbuild-1, J97
# step 1): every program of user/ - the shell, init, the services, the
# drivers, the desktop - by cargo and rustc 1.100.0 running on TheTaaJ,
# offline: core and alloc built from Rust's own sources (build-std, as
# make builds them), crypto's audited C by TheTaaJ's clang and archived by
# its llvm-ar, every path mapped as tools/rustc-remap.sh maps make's.
#
#   usage: user-build-test.sh IMAGE DISK LOG CARGO RUSTC STD_DIR LLVM_BIN LIB_DIR
#
# IMAGE boots; DISK is a test disk (make's make-test-disk), on which CARGO
# and RUSTC (TheTaaJ's, make cargo64 and rustc64) go as /bin/cargo and
# /bin/rustc; STD_DIR is std for x86_64-unknown-taaj (for the build
# scripts, which run on TheTaaJ); LLVM_BIN is TheTaaJ's LLVM (make
# llvm64): its clang and llvm-ar go in the root, its lld as rust-lld, and
# clang's own headers (LLVM_BIN/../lib/clang/23/include) in
# /lib/clang/23/include; LIB_DIR's files (libc.a, cxx.ld) go in /lib.
# PROGRAMS (default user/target/x86_64-unknown-none-hardfloat/release) is
# make's build of the programs - what make puts on every disk and in the
# kernel.
#
# What is compared (the selfbuild-1 journal says why in two steps):
#   1. On this machine, before the boot: the copy TheTaaJ gets, built
#      here as TheTaaJ builds it (tools/user-build-sim.sh: at another
#      place, the mappings as rustflags, Rust's library in a sysroot of
#      its own, the same cargo configuration) - every program make's own
#      bytes. So TheTaaJ's way of building is make's.
#   2. On TheTaaJ: the same copy, built there - every program the bytes
#      of user-build-sim.sh's build told TheTaaJ's host (`rustc -vV`'s
#      "host:" line, which cargo hashes into the build scripts' crates
#      and so into every program's: 159 of 200 programs apart, measured)
#      and linked by the lld of LLVM 23.1.5, as TheTaaJ's lld is (the same
#      bytes as rustup's rust-lld makes, measured). The host's name is all
#      that is left between TheTaaJ's programs and make's; the pass line
#      says how many of TheTaaJ's are make's own bytes.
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
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
HOST_LLVM=${HOST_LLVM:-$ROOT/host-tools/llvm-23.1.5/bin}
HOST_TARGET=x86_64-unknown-taaj
TARGET=x86_64-unknown-none-hardfloat
PROGRAMS=${PROGRAMS:-$ROOT/user/target/$TARGET/release}
PLACE=/var/tmp/taaj-user-build
RESOURCE=$LLVM_BIN/../lib/clang/23/include
# Forty waits of ninety seconds at most: the build (each ends when the
# line has run).
WAIT='~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~'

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
for file in "$CARGO" "$RUSTC" "$LLVM_BIN/clang" "$LLVM_BIN/llvm-ar" "$LLVM_BIN/lld" "$LIB_DIR/libc.a" "$LIB_DIR/cxx.ld" \
    "$HOST_LLVM/clang" "$HOST_LLVM/llvm-ar" "$HOST_LLVM/ld.lld"; do
    [ -f "$file" ] || fail "no $file"
done
[ -f "$RESOURCE/stddef.h" ] || fail "no clang headers in $RESOURCE"
ls "$STD_DIR"/libstd-*.rlib > /dev/null 2>&1 || fail "no std for $HOST_TARGET in $STD_DIR"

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
for file in "$PROGRAMS"/*; do
    if [ -f "$file" ] && [ -x "$file" ]; then
        case $(basename "$file") in *.*) ;; *) cp "$file" "$WORK/make/" ;; esac
    fi
done
programs=$(ls "$WORK/make" | wc -l)
[ "$programs" -gt 100 ] || fail "make's build has only $programs programs in $PROGRAMS (make user64)"

# The copy: the workspace, Rust's library, its crates.io crates.
"$HERE/user-build-tree.sh" "$WORK/copy" > "$WORK/tree.txt" 2>&1 || fail "$(tail -1 "$WORK/tree.txt")"

# 1. Here, as TheTaaJ builds: make's bytes.
echo "Building user/ here as TheTaaJ will, to compare with make's build..."
COMPARE=$WORK/make "$HERE/user-build-sim.sh" "$WORK/copy" "$WORK/sim-make" "$WORK/sim-make.out" > "$WORK/sim-make.txt" 2>&1 \
    || fail "$(tail -1 "$WORK/sim-make.txt")"
rm -rf "$WORK/sim-make" "$WORK/sim-make.out"
# 2's reference: the same, told TheTaaJ's host and linked by LLVM 23.1.5's
# lld. Its stand-in rustc is kept: TheTaaJ's -vV must be what it said.
echo "Building user/ here as TheTaaJ will, told TheTaaJ's host..."
LINKER=$HOST_LLVM/ld.lld PATH="$HOST_LLVM:$PATH" "$HERE/user-build-sim.sh" "$WORK/copy" "$WORK/sim-taaj" "$WORK/host" as-taaj \
    > "$WORK/sim-taaj.txt" 2>&1 || fail "$(tail -1 "$WORK/sim-taaj.txt")"
"$WORK/sim-taaj/rustc" -vV > "$WORK/host-vV.txt"
rm -rf "$WORK/sim-taaj/tree" "$WORK/sim-taaj/sysroot" "$WORK/sim-taaj/vendor"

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
# The build scripts run on TheTaaJ, linked as kernel-build-test.sh's are
# ([host]: the C library and the system's linker script); the programs
# are linked by the same lld.
LLD=/lib/rustlib/$HOST_TARGET/bin/rust-lld
mkdir -p "$WORK/copy/tree/.cargo"
"$HERE/user-build-config.sh" "$PLACE/tree" /lib/rustlib/src/rust "$PLACE/vendor" "$LLD" "$HOST_TARGET" "$LLD" \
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
steps="$steps $(keys 'echo == build ==') ret ~ $(keys 'time with programs cargo build --release --offline') ret $WAIT"
steps="$steps $(keys 'echo == end ==') ret ~"

echo "Booting x86_64: cargo builds user/'s programs there (log: $LOG)..."
DISK=$DISK KEYS="$steps" SMP=4 MEMORY=6G "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 4200 > /dev/null 2> "$LOG.err" || true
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
part build > "$WORK/build.txt"
grep -aE '^error' "$WORK/build.txt" | head -3 > "$WORK/errors.txt" || true
[ -s "$WORK/errors.txt" ] && fail "cargo on TheTaaJ said: $(head -1 "$WORK/errors.txt")"
grep -aq 'Finished `release` profile' "$WORK/build.txt" || fail "cargo on TheTaaJ did not finish the build (see $WORK/build.txt)"
grep -aE '"(cargo|rustc|rust-lld|clang|llvm-ar|build-script-build)" killed' "$WORK/log" && fail "cargo, rustc, lld, clang, llvm-ar or a build script was killed"

mkdir -p "$WORK/taaj"
differ=
same=0
for name in $(ls "$WORK/host"); do
    "$TFSTOOL" get "$DISK" "$DISK_PLACE/tree/user/target/$TARGET/release/$name" > "$WORK/taaj/$name" 2> /dev/null \
        || fail "no $name in the disk's target directory"
    cmp -s "$WORK/taaj/$name" "$WORK/host/$name" || differ="$differ $name"
    cmp -s "$WORK/taaj/$name" "$WORK/make/$name" && same=$((same + 1))
done
[ -z "$differ" ] || fail "built on TheTaaJ, not the host's build told TheTaaJ's host:$(echo $differ | cut -c1-200) ($(echo $differ | wc -w) of $programs; both in $WORK)"
took=$(grep -aEo '^took [0-9.]+ s' "$WORK/build.txt" | head -1)
crates=$(grep -acE '^ *Compiling ' "$WORK/build.txt")
echo "user-build: cargo on TheTaaJ built user/'s $programs programs ($crates crates compiled: core and alloc from source, crypto's C by TheTaaJ's clang and llvm-ar) offline${took:+ in ${took#took }}, every path mapped as make's build maps it. Built here that way, all $programs are make's own bytes; TheTaaJ's are those of the host told TheTaaJ's host, byte for byte ($same of them make's own bytes)"
