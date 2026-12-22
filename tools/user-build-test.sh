#!/bin/sh
# user-build-test.sh: TheTaaJ builds its own programs with cargo (J22
# step 2, user-build-1): every program of user/ - the shell, init, the
# services, the drivers, the desktop - by cargo and rustc 1.100.0 running
# on TheTaaJ, offline: core and alloc built from Rust's own sources
# (build-std, as the host builds them), crypto's audited C by TheTaaJ's
# clang and archived by its llvm-ar. Each program is the one the host's
# cargo 1.100.0 makes of the same tree, byte for byte. With step 1
# (kernel-build-test.sh: the kernel from the same programs, byte for byte),
# TheTaaJ's kernel and programs are built on TheTaaJ as on the host.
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
#
# The tree is at the same place on both: /var/tmp/taaj-user-build. Cargo
# hashes a path dependency outside the workspace root by its absolute path
# (kernel-build-test.sh), and user/'s are all outside it (../crypto,
# ../net, ...). So are Rust's own sources: build-std's crates are path
# packages of the library/ workspace, hashed by where it is - and rustup's
# copy on the host and TheTaaJ's sysroot are not one place. So the tree
# carries library/ (rust-src's, the release's) and both builds name it,
# by cargo's one way to: __CARGO_TESTS_ONLY_SRC_ROOT. The library's own
# dependencies (31 crates of its Cargo.lock: compiler_builtins' and std's)
# come from the release's vendored crates, named as crates.io's
# replacement in CARGO_HOME's config, the same file on both.
#
# The tree carries: the crates user/ depends on (cargo metadata's list,
# 63), the files they take from outside themselves (include_bytes! and
# #[path]: fonts, tools/hosts.default, three modules of libc/src), what
# crypto's build script compiles (ports/: Monocypher, BearSSL,
# mlkem-native, mldsa-native, HACL's BLAKE2s; libc/include), and
# targets/. The host's build of it is the check that nothing is missing.
#
# Both builds without user/'s rustc wrapper (rustc-remap.sh, a shell
# script adding --remap-path-prefix): the place is the same, so nothing
# needs naming apart, and the flags are the same on both sides. The host
# compiles crypto's C with LLVM 23.1.5's clang and llvm-ar (host-tools,
# first on PATH as make has them), as TheTaaJ's are; it links with
# host-tools' lld, as TheTaaJ's lld is.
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
VENDOR=$ROOT/host-tools/rustc-1.100.0/vendor
HOST_TARGET=x86_64-unknown-taaj
TARGET=x86_64-unknown-none-hardfloat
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
for file in "$CARGO" "$RUSTC" "$LLVM_BIN/clang" "$LLVM_BIN/llvm-ar" "$LLVM_BIN/lld" "$LIB_DIR/libc.a" "$LIB_DIR/cxx.ld" \
    "$HOST_LLVM/clang" "$HOST_LLVM/llvm-ar" "$HOST_LLVM/ld.lld"; do
    [ -f "$file" ] || fail "no $file"
done
[ -f "$RESOURCE/stddef.h" ] || fail "no clang headers in $RESOURCE"
ls "$STD_DIR"/libstd-*.rlib > /dev/null 2>&1 || fail "no std for $HOST_TARGET in $STD_DIR"
[ -d "$VENDOR" ] || fail "no $VENDOR (the release's vendored crates: make rustc64)"
SYSROOT=$(rustup run 1.100.0 rustc --print sysroot) || fail "no host rustc 1.100.0 (rustup toolchain install 1.100.0)"
LIBRARY=$SYSROOT/lib/rustlib/src/rust/library
[ -f "$LIBRARY/Cargo.lock" ] || fail "no Rust sources in $LIBRARY (rustup component add rust-src --toolchain 1.100.0)"

# What the programs say they were built from (user/src/machine.rs's
# option_env!: sysinfo, proc, settings): the Makefile exports them; both
# builds get the same, "unknown" when not given. The first full build:
# 194 of 197 alike, those three apart - the host's build had make's
# values, TheTaaJ's none.
STAMP="TAAJ_COMMIT=${TAAJ_COMMIT:-unknown} TAAJ_KERNEL_COMMIT=${TAAJ_KERNEL_COMMIT:-unknown} TAAJ_BUILD_DATE=${TAAJ_BUILD_DATE:-unknown}"
case $STAMP in *[!A-Za-z0-9_=.\ -]*) fail "a build stamp with characters the keys cannot type: $STAMP" ;; esac

WORK=$(cd "$(dirname "$LOG")" && pwd)/$(basename "$LOG").work
rm -rf "$WORK"
mkdir -p "$WORK/tree/rust" "$WORK/tree/vendor" "$WORK/tree/home"

# The tree: user/'s crates and what they read, no build output.
(cd "$ROOT/user" && RUSTC_BOOTSTRAP=1 rustup run 1.100.0 cargo metadata --offline --format-version 1) > "$WORK/metadata.json" 2> "$WORK/metadata.err" \
    || fail "cargo metadata failed in user/: $(tail -2 "$WORK/metadata.err")"
python3 -I -c '
import json, os, sys
root = os.path.realpath(sys.argv[1])
metadata = json.load(open(sys.argv[2]))
# user/ is one member of the top workspace (repro-1): only what user/
# depends on, not the other members (kernel64, taaj-libc) it never builds.
nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
needed, stack = set(), [metadata["resolve"]["root"]]
while stack:
    one = stack.pop()
    if one not in needed:
        needed.add(one)
        stack += nodes[one]["dependencies"]
for package in metadata["packages"]:
    if package["id"] not in needed:
        continue
    if package["source"]:
        sys.exit("not a path package: " + package["name"])
    print(os.path.relpath(os.path.dirname(os.path.realpath(package["manifest_path"])), root))
' "$ROOT" "$WORK/metadata.json" | sort -u > "$WORK/crates.txt" || fail "user/ depends on a crate not in this tree"
CRATES=$(cat "$WORK/crates.txt")
(cd "$ROOT" && tar -cf - --exclude=target $CRATES fonts targets tools/hosts.default libc/include libc/src/imaged.rs \
    libc/src/sh.rs libc/src/symbols.rs ports/monocypher ports/bearssl ports/mlkem-native ports/mldsa-native ports/hacl-blake2s) \
    | (cd "$WORK/tree" && tar -xf -) || fail "cannot copy user/'s sources"
(cd "$SYSROOT/lib/rustlib/src/rust" && tar -cf - library) | (cd "$WORK/tree/rust" && tar -xf -) || fail "cannot copy Rust's library/"
# The library's dependencies: its Cargo.lock's crates.io packages, each
# a directory of the release's vendor/ (NAME-VERSION, or NAME for the
# one version vendored).
python3 -I -c '
import os, re, sys
lock, vendor = open(sys.argv[1]).read(), sys.argv[2]
for name, version in re.findall(r"\[\[package\]\]\nname = \"([^\"]+)\"\nversion = \"([^\"]+)\"\nsource = \"registry", lock):
    for directory in (name + "-" + version, name):
        toml = os.path.join(vendor, directory, "Cargo.toml")
        if os.path.isfile(toml) and re.search(r"(?m)^version = \"%s\"" % re.escape(version), open(toml).read()):
            print(directory)
            break
    else:
        sys.exit("not vendored: %s %s" % (name, version))
' "$LIBRARY/Cargo.lock" "$VENDOR" > "$WORK/vendored.txt" || fail "the library needs a crate the release did not vendor"
(cd "$VENDOR" && tar -cf - $(cat "$WORK/vendored.txt")) | (cd "$WORK/tree/vendor" && tar -xf -) || fail "cannot copy the vendored crates"
cat > "$WORK/tree/home/config.toml" <<EOF
[source.crates-io]
replace-with = "release"
[source.release]
directory = "$PLACE/vendor"
EOF
# user/'s own configuration, without the wrapper (above).
grep -v '^rustc-wrapper = ' "$ROOT/user/.cargo/config.toml" > "$WORK/tree/user/.cargo/config.toml"
grep -q '^ *rustc-wrapper *=' "$WORK/tree/user/.cargo/config.toml" && fail "user/'s configuration still names a wrapper"

# The host's build, at the place.
case $PLACE in
/var/tmp/taaj-user-build) ;;
*) fail "PLACE is not the one this script removes" ;;
esac
rm -rf /var/tmp/taaj-user-build
mkdir -p "$PLACE"
cp -r "$WORK/tree/." "$PLACE/"
mkdir -p "$PLACE/.cargo"
# As on TheTaaJ (below): the same unstable settings, which cargo hashes
# into the build scripts' -C metadata (user/ and crypto have one).
cat > "$PLACE/.cargo/config.toml" <<EOF
target-applies-to-host = false
[unstable]
host-config = true
target-applies-to-host = true
[host]
rustflags = []
[target.$TARGET]
linker = "$HOST_LLVM/ld.lld"
EOF
# The host's rustc, as TheTaaJ's says it is (kernel-build-test.sh): its
# -vV says TheTaaJ's host, which cargo hashes into the build scripts'
# -C metadata; std's sources in the host's sysroot named as the release
# names them. And its sysroot is TheTaaJ's, "/": cargo hashes a
# build-std crate's place relative to the sysroot (so that where rustc is
# installed does not matter), and core at the same place from two
# sysroots was two cores - every program apart (the first full build,
# all but one of 197; the one, stepee, uses nothing of core). Cargo takes
# the sysroot from its first question to rustc (--print=sysroot among
# others) and uses it for that hash and to find Rust's sources, which
# __CARGO_TESTS_ONLY_SRC_ROOT names here; rustc itself still finds its
# own host libraries where they are.
TAAJ_SYSROOT=/
REAL_RUSTC=$SYSROOT/bin/rustc
COMMIT=$("$REAL_RUSTC" -vV | sed -n 's/^commit-hash: //p')
[ -n "$COMMIT" ] || fail "the host's rustc -vV has no commit-hash"
cat > "$WORK/rustc-as-taaj" <<EOF
#!/bin/sh
# Written by user-build-test.sh: the host's rustc 1.100.0, saying
# TheTaaJ's host, with std's sources named as on TheTaaJ.
if [ "\$*" = "-vV" ]; then
    "$REAL_RUSTC" -vV | sed 's/^host: .*/host: $HOST_TARGET/'
    exit
fi
case " \$* " in
*" --print=sysroot "*)
    out=\$("$REAL_RUSTC" "\$@") || exit \$?
    printf '%s\\n' "\$out" | sed 's|^$SYSROOT\$|$TAAJ_SYSROOT|'
    exit
    ;;
esac
exec "$REAL_RUSTC" "\$@" "--remap-path-prefix=$SYSROOT/lib/rustlib/src/rust=/rustc/$COMMIT"
EOF
chmod +x "$WORK/rustc-as-taaj"
(cd "$PLACE/user" && export $STAMP && PATH="$HOST_LLVM:$PATH" CARGO_HOME="$PLACE/home" __CARGO_TESTS_ONLY_SRC_ROOT="$PLACE/rust/library" \
    RUSTC="$WORK/rustc-as-taaj" RUSTC_BOOTSTRAP=1 CARGO_BUILD_JOBS=4 rustup run 1.100.0 cargo build --release --offline) \
    > "$WORK/host-build.txt" 2>&1 || fail "the host's cargo did not build user/: $(grep -a '^error' "$WORK/host-build.txt" | head -2 | tr '\n' ' ')"
OUT=user/target/$TARGET/release
mkdir -p "$WORK/host"
for file in "$PLACE/$OUT"/*; do
    if [ -f "$file" ] && [ -x "$file" ]; then
        case $(basename "$file") in *.*) ;; *) cp "$file" "$WORK/host/" ;; esac
    fi
done
programs=$(ls "$WORK/host" | wc -l)
[ "$programs" -gt 100 ] || fail "the host's build made only $programs programs"
rm -rf /var/tmp/taaj-user-build

# TheTaaJ's disk: the tools, the libraries, the tree at the place.
for d in bin lib lib/clang lib/clang/23 lib/clang/23/include lib/rustlib lib/rustlib/$HOST_TARGET lib/rustlib/$HOST_TARGET/lib \
    lib/rustlib/$HOST_TARGET/bin var var/tmp; do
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
for d in $(cd "$RESOURCE" && find . -mindepth 1 -type d | sort); do
    directory "lib/clang/23/include/${d#./}"
done
for f in $(cd "$RESOURCE" && find . -type f | sort); do
    put "lib/clang/23/include/${f#./}" "$RESOURCE/${f#./}"
done
mkdir -p "$WORK/tree/.cargo"
# The build scripts run on TheTaaJ, linked as kernel-build-test.sh's is
# ([host]: the C library and the system's linker script); the programs
# are linked by the same lld.
cat > "$WORK/tree/.cargo/config.toml" <<EOF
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
steps="$(keys "cd $PLACE/user") ret ~"
steps="$steps $(step version 'cargo -V' 'rustc -vV' 'clang --version')"
steps="$steps $(step sysroot 'rustc --print sysroot')"
for setting in RUSTC_BOOTSTRAP=1 "CARGO_HOME=$PLACE/home" "__CARGO_TESTS_ONLY_SRC_ROOT=$PLACE/rust/library" CARGO_BUILD_JOBS=4 $STAMP; do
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
"$WORK/rustc-as-taaj" -vV > "$WORK/host-vV.txt"
cmp -s "$WORK/taaj-vV.txt" "$WORK/host-vV.txt" \
    || fail "rustc -vV on TheTaaJ is not what the host's build was told: $(diff "$WORK/host-vV.txt" "$WORK/taaj-vV.txt" | grep '^[<>]' | head -2 | tr '\n' ' ')"
part sysroot | grep -avE '^\[[a-z0-9]+\] ' | grep -aq "^$TAAJ_SYSROOT\$" \
    || fail "rustc --print sysroot on TheTaaJ is not $TAAJ_SYSROOT, which the host's build was told"
grep -aq 'clang version 23\.1\.5' "$WORK/version.txt" || fail "TheTaaJ's clang is not 23.1.5: $(grep -a 'clang' "$WORK/version.txt" | head -1)"
part build > "$WORK/build.txt"
grep -aE '^error' "$WORK/build.txt" | head -3 > "$WORK/errors.txt" || true
[ -s "$WORK/errors.txt" ] && fail "cargo on TheTaaJ said: $(head -1 "$WORK/errors.txt")"
grep -aq 'Finished `release` profile' "$WORK/build.txt" || fail "cargo on TheTaaJ did not finish the build (see $WORK/build.txt)"
grep -aE '"(cargo|rustc|rust-lld|clang|llvm-ar|build-script-build)" killed' "$WORK/log" && fail "cargo, rustc, lld, clang, llvm-ar or a build script was killed"

mkdir -p "$WORK/taaj"
differ=
for name in $(ls "$WORK/host"); do
    "$TFSTOOL" get "$DISK" "$DISK_PLACE/$OUT/$name" > "$WORK/taaj/$name" 2> /dev/null || fail "no $name in the disk's target directory"
    cmp -s "$WORK/taaj/$name" "$WORK/host/$name" || differ="$differ $name"
done
[ -z "$differ" ] || fail "built on TheTaaJ, not the host's:$(echo $differ | cut -c1-200) ($(echo $differ | wc -w) of $programs; both in $WORK)"
took=$(grep -aEo '^took [0-9.]+ s' "$WORK/build.txt" | head -1)
crates=$(grep -acE '^ *Compiling ' "$WORK/build.txt")
echo "user-build: cargo on TheTaaJ built user/'s $programs programs ($crates crates compiled: core and alloc from source, crypto's C by TheTaaJ's clang and llvm-ar) offline${took:+ in ${took#took }}; every one is the host cargo's, byte for byte"
