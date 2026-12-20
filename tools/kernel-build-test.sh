#!/bin/sh
# kernel-build-test.sh: TheTaaJ builds its own kernel with cargo (J22
# step 1, kernel-build-1): TheKernel's kernel64 crate, for
# x86_64-unknown-none, by cargo and rustc 1.100.0 running on TheTaaJ,
# offline, against the release's core and alloc - and the ELF is the one
# the host's cargo 1.100.0 makes of the same tree, byte for byte.
#
#   usage: kernel-build-test.sh IMAGE DISK LOG CARGO RUSTC STD_DIR LLD LIB_DIR
#
# IMAGE boots; DISK is a test disk (make's make-test-disk), on which CARGO
# and RUSTC (TheTaaJ's, make cargo64 and rustc64) go as /bin/cargo and
# /bin/rustc; STD_DIR is std for x86_64-unknown-taaj (for the kernel's
# build script, which runs on TheTaaJ); LLD is lld for TheTaaJ (make
# llvm64), as rust-lld; LIB_DIR's files (libc.a, cxx.ld) go in /lib.
# The release's libraries for x86_64-unknown-none (rustup's, the same
# rlibs rustc64-test compiles against) go in /lib/rustlib.
#
# The tree is at the same place on both: /var/tmp/taaj-kernel-build. It
# has to be. Cargo hashes a path dependency outside the workspace root by
# its absolute path, and every one of the kernel's (../abi, ../../heap,
# console, e1000, virtio, script, edid) is outside kernel64, its root. So
# the same tree at two places makes two kernels, their symbols' crate
# hashes apart (found here: two copies on the host, one directory deeper,
# 5406 lines of `nm` apart). The tree carries: those crates, kernel64 and
# abi, and the 70 programs the kernel holds (programs.rs's include_bytes,
# from user/target - built on the host; step 2 builds them on TheTaaJ).
#
# Both builds without the kernel's rustc wrapper (a shell script that
# adds --remap-path-prefix): the same flags on both sides, and no
# remapping is needed when the place is the same. The host links with
# the lld of LLVM 23.1.5's release source (host-tools), as TheTaaJ's lld
# is: rustup's rust-lld is Rust's fork of it, and names itself so in the
# ELF's .comment.
set -eu

IMAGE=$1
DISK=$2
LOG=$3
CARGO=$4
RUSTC=$5
STD_DIR=$6
LLD=$7
LIB_DIR=$8
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
HOST_LLD=${HOST_LLD:-$ROOT/host-tools/llvm-23.1.5/bin/ld.lld}
TARGET=x86_64-unknown-none
HOST_TARGET=x86_64-unknown-taaj
PLACE=/var/tmp/taaj-kernel-build
# Twelve waits of ninety seconds at most: the build.
WAIT='~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~'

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
for file in "$CARGO" "$RUSTC" "$LLD" "$LIB_DIR/libc.a" "$LIB_DIR/cxx.ld" "$HOST_LLD"; do
    [ -f "$file" ] || fail "no $file"
done
ls "$STD_DIR"/libstd-*.rlib > /dev/null 2>&1 || fail "no std for $HOST_TARGET in $STD_DIR"
SYSROOT=$(rustup run 1.100.0 rustc --print sysroot) || fail "no host rustc 1.100.0 (rustup toolchain install 1.100.0)"
LIBS=$SYSROOT/lib/rustlib/$TARGET/lib
ls "$LIBS"/libcore-*.rlib > /dev/null 2>&1 || fail "the host's rustc 1.100.0 has no $TARGET (rustup target add $TARGET --toolchain 1.100.0)"

WORK=$(cd "$(dirname "$LOG")" && pwd)/$(basename "$LOG").work
rm -rf "$WORK"
mkdir -p "$WORK/tree"

# The tree: the kernel's sources and path dependencies, no build output.
(cd "$ROOT" && tar -cf - --exclude=target kernel/kernel64 kernel/abi heap console e1000 virtio script edid) | (cd "$WORK/tree" && tar -xf -) \
    || fail "cannot copy the kernel's sources"
for dependency in $(grep -ho 'path = "[^"]*"' "$WORK/tree/kernel/kernel64/Cargo.toml" "$WORK/tree"/kernel/abi/Cargo.toml "$WORK/tree"/heap/Cargo.toml \
    "$WORK/tree"/console/Cargo.toml "$WORK/tree"/e1000/Cargo.toml "$WORK/tree"/virtio/Cargo.toml "$WORK/tree"/script/Cargo.toml "$WORK/tree"/edid/Cargo.toml | sed 's/path = "\(.*\)"/\1/'); do
    case $dependency in
    src/*|../abi|../../heap|../../console|../../e1000|../../virtio|../script|../edid) ;;
    *) fail "a path dependency this script does not copy: $dependency (add it to the tar line)" ;;
    esac
done
PROGRAMS=user/target/x86_64-unknown-none-hardfloat/release
mkdir -p "$WORK/tree/$PROGRAMS"
names=$(grep -o 'program!("[^"]*")' "$ROOT/kernel/kernel64/src/programs.rs" | sed 's/program!("\(.*\)")/\1/' | sort -u)
[ -n "$names" ] || fail "programs.rs names no programs"
for name in $names; do
    [ -f "$ROOT/$PROGRAMS/$name" ] || fail "no $PROGRAMS/$name (make user64)"
    cp "$ROOT/$PROGRAMS/$name" "$WORK/tree/$PROGRAMS/"
done
# The kernel's own configuration, without the wrapper (above).
grep -v '^rustc-wrapper = ' "$ROOT/kernel/kernel64/.cargo/config.toml" > "$WORK/tree/kernel/kernel64/.cargo/config.toml"
grep -q '^ *rustc-wrapper *=' "$WORK/tree/kernel/kernel64/.cargo/config.toml" && fail "the kernel's configuration still names a wrapper"

# The host's build, at the place.
case $PLACE in
/var/tmp/taaj-kernel-build) ;;
*) fail "PLACE is not the one this script removes" ;;
esac
rm -rf /var/tmp/taaj-kernel-build
mkdir -p "$PLACE"
cp -r "$WORK/tree/." "$PLACE/"
mkdir -p "$PLACE/.cargo"
# As on TheTaaJ (below): the same unstable settings - they are part of
# what cargo hashes into a build script's -C metadata, and so into the
# kernel's (kernel64 has a build script). [host]'s flags themselves are
# not hashed: none are needed here.
cat > "$PLACE/.cargo/config.toml" <<EOF
target-applies-to-host = false
[unstable]
host-config = true
target-applies-to-host = true
[host]
rustflags = []
[target.$TARGET]
linker = "$HOST_LLD"
EOF
# The host's rustc, as TheTaaJ's says it is. Two things differ, and
# neither is the compiler's work:
# - `rustc -vV`'s "host:" line. Cargo hashes it into every host unit's
#   -C metadata - the build script's - and the kernel's comes from its
#   build script's: two kernels, their symbols' crate hashes apart (the
#   first boot). So -vV says TheTaaJ's host; nothing else asks it.
# - std's sources. With rust-src installed (user/'s toolchain has it)
#   rustc writes their real place on the host into the debug lines, and
#   LLVM's names for local symbols (".llvm.N") are hashed from them;
#   TheTaaJ's rustc, with none, writes /rustc/COMMIT as the release did.
#   So they are named back (as rustc-test.sh does). A wrapper's flags
#   are not seen by cargo, so they change no hash.
REAL_RUSTC=$SYSROOT/bin/rustc
COMMIT=$("$REAL_RUSTC" -vV | sed -n 's/^commit-hash: //p')
[ -n "$COMMIT" ] || fail "the host's rustc -vV has no commit-hash"
cat > "$WORK/rustc-as-taaj" <<EOF
#!/bin/sh
# Written by kernel-build-test.sh: the host's rustc 1.100.0, saying
# TheTaaJ's host, with std's sources named as on TheTaaJ.
if [ "\$*" = "-vV" ]; then
    "$REAL_RUSTC" -vV | sed 's/^host: .*/host: $HOST_TARGET/'
    exit
fi
exec "$REAL_RUSTC" "\$@" "--remap-path-prefix=$SYSROOT/lib/rustlib/src/rust=/rustc/$COMMIT"
EOF
chmod +x "$WORK/rustc-as-taaj"
(cd "$PLACE/kernel/kernel64" && RUSTC="$WORK/rustc-as-taaj" RUSTC_BOOTSTRAP=1 rustup run 1.100.0 cargo build --release --offline -v) > "$WORK/host-build.txt" 2>&1 \
    || fail "the host's cargo did not build the kernel: $(tail -3 "$WORK/host-build.txt")"
cp "$PLACE/kernel/kernel64/target/$TARGET/release/kernel64" "$WORK/host-kernel64"
rm -rf /var/tmp/taaj-kernel-build

# TheTaaJ's disk: the tools, the libraries, the tree at the place.
for d in bin lib lib/rustlib lib/rustlib/$HOST_TARGET lib/rustlib/$HOST_TARGET/lib lib/rustlib/$HOST_TARGET/bin \
    lib/rustlib/$TARGET lib/rustlib/$TARGET/lib var var/tmp; do
    directory "$d"
done
put bin/cargo "$CARGO"
put bin/rustc "$RUSTC"
put "lib/rustlib/$HOST_TARGET/bin/rust-lld" "$LLD"
for file in "$STD_DIR"/*.rlib "$STD_DIR"/*.rmeta; do
    put "lib/rustlib/$HOST_TARGET/lib/$(basename "$file")" "$file"
done
for file in "$LIBS"/*.rlib "$LIBS"/*.rmeta; do
    put "lib/rustlib/$TARGET/lib/$(basename "$file")" "$file"
done
for file in "$LIB_DIR"/*; do
    put "lib/$(basename "$file")" "$file"
done
mkdir -p "$WORK/tree/.cargo"
cat > "$WORK/tree/.cargo/config.toml" <<EOF
# The kernel's build script runs on TheTaaJ: linked as any Rust program
# there is (cargo-test.sh), with its C library and the system's linker
# script. A build script is a host unit, and with a --target (the
# kernel's build.target) cargo gives host units no target's rustflags,
# only its linker: the first boot's build script found no -lc. Its own
# flags come from [host], unstable in cargo 1.100.0 - RUSTC_BOOTSTRAP=1,
# exported before the build: [unstable] turns the two features on, and
# the top-level key (before any table) says the target's settings are not
# the host's. The kernel is linked by the same lld.
target-applies-to-host = false
[unstable]
host-config = true
target-applies-to-host = true
[host]
linker = "/lib/rustlib/$HOST_TARGET/bin/rust-lld"
rustflags = ["-Clink-arg=-L/lib", "-Clink-arg=-T/lib/cxx.ld"]
[target.$TARGET]
linker = "/lib/rustlib/$HOST_TARGET/bin/rust-lld"
EOF
DISK_PLACE=${PLACE#/}
for d in $(cd "$WORK/tree" && find . -type d | sort); do
    d=${d#./}
    [ "$d" = . ] && d=
    directory "$DISK_PLACE${d:+/$d}"
done
for f in $(cd "$WORK/tree" && find . -type f | sort); do
    put "$DISK_PLACE/${f#./}" "$WORK/tree/${f#./}"
done

step() { # step NAME COMMAND...
    out="$(keys "echo == $1 ==") ret ~"
    shift
    for command in "$@"; do out="$out $(keys "$command") ret ~~"; done
    echo "$out"
}
steps="$(keys "cd $PLACE/kernel/kernel64") ret ~"
steps="$steps $(step version 'cargo -V' 'rustc -vV')"
steps="$steps $(keys 'export RUSTC_BOOTSTRAP=1') ret ~"
steps="$steps $(keys 'echo == build ==') ret ~ $(keys 'time with programs cargo build --release --offline -v') ret $WAIT"
steps="$steps $(keys 'echo == end ==') ret ~"

echo "Booting x86_64: cargo builds the kernel there (log: $LOG)..."
DISK=$DISK KEYS="$steps" SMP=4 MEMORY=6G "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 1500 > /dev/null 2> "$LOG.err" || true
tr -d '\r' < "$LOG" > "$WORK/log"
part() { # part NAME: the lines after "== NAME ==", up to the next mark
    awk -v start="== $1 ==" '$0 == start || index($0, "> " start) && substr($0, length($0) - length(start) + 1) == start { on = 1; next } /(^|> )== [a-z-]+ ==$/ { on = 0 } on' "$WORK/log"
}
grep -aq '== end ==$' "$WORK/log" || fail "the steps did not all run (the build took too long, or the machine stopped)"
part version > "$WORK/version.txt"
grep -aq '^cargo 1\.100\.0' "$WORK/version.txt" || fail "cargo -V did not say 1.100.0: $(head -3 "$WORK/version.txt" | tr '\n' ' ')"
# rustc -vV there is what the host's build was told it is: the lines from
# rustc's first to LLVM's, without a service's line between them.
sed -n '/^rustc 1\.100\.0 /,/^LLVM version: /p' "$WORK/version.txt" | grep -avE '^\[[a-z0-9]+\] ' > "$WORK/taaj-vV.txt"
"$WORK/rustc-as-taaj" -vV > "$WORK/host-vV.txt"
cmp -s "$WORK/taaj-vV.txt" "$WORK/host-vV.txt" \
    || fail "rustc -vV on TheTaaJ is not what the host's build was told: $(diff "$WORK/host-vV.txt" "$WORK/taaj-vV.txt" | grep '^[<>]' | head -2 | tr '\n' ' ')"
part build > "$WORK/build.txt"
grep -aE '^error' "$WORK/build.txt" | head -3 > "$WORK/errors.txt" || true
[ -s "$WORK/errors.txt" ] && fail "cargo on TheTaaJ said: $(head -1 "$WORK/errors.txt")"
grep -aq 'Finished `release` profile' "$WORK/build.txt" || fail "cargo on TheTaaJ did not finish the build (see $WORK/build.txt)"
grep -aE '"(cargo|rustc|rust-lld|build-script-build)" killed' "$WORK/log" && fail "cargo, rustc, lld or the build script was killed"

"$TFSTOOL" get "$DISK" "$DISK_PLACE/kernel/kernel64/target/$TARGET/release/kernel64" > "$WORK/kernel64" \
    || fail "no kernel64 in the disk's target directory"
cmp -s "$WORK/kernel64" "$WORK/host-kernel64" \
    || fail "the kernel built on TheTaaJ is not the host's ($(wc -c < "$WORK/kernel64") and $(wc -c < "$WORK/host-kernel64") bytes; both in $WORK)"
took=$(grep -aEo '^took [0-9.]+ s' "$WORK/build.txt" | head -1)
crates=$(grep -aoE 'rustc --crate-name [a-z0-9_]+' "$WORK/build.txt" | sort -u | grep -vc 'build_script_build')
echo "kernel-build: cargo on TheTaaJ built TheKernel's kernel64 ($(find "$ROOT/kernel/kernel64/src" -name '*.rs' | xargs cat | wc -l) lines; $crates crates compiled) for $TARGET offline${took:+ in ${took#took }}; the ELF is the host cargo's, byte for byte ($(wc -c < "$WORK/kernel64") bytes)"
