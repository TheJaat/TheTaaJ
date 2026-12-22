#!/bin/sh
# libc-build-test.sh: TheTaaJ builds its own C library (J97 step 2,
# selfbuild-2): libc.a and the C programs, by clang, llvm-objcopy,
# llvm-nm, llvm-ar and ld.lld running on TheTaaJ (LLVM 23.1.5, llvm64's)
# and, for the Rust half, cargo and rustc 1.100.0 there - with exactly
# the Makefile's commands: build/selfbuild/libc-build-x86_64.sh, which
# tools/selfbuild-libc.py writes from the Makefile's variables, run by
# TheTaaJ's sh. Every file it makes is the host's, byte for byte.
#
#   usage: libc-build-test.sh IMAGE DISK LOG SCRIPT CARGO RUSTC STD_DIR LLVM_BIN LIB_DIR C_BIN
#
# IMAGE boots; DISK is a test disk (make's make-test-disk), on which
# CARGO and RUSTC (TheTaaJ's: make cargo64, rustc64) go as /bin/cargo
# and /bin/rustc; STD_DIR is std for x86_64-unknown-taaj (crypto's build
# script runs on TheTaaJ); LLVM_BIN is TheTaaJ's LLVM (make llvm64): its
# clang, llvm-ar, llvm-objcopy, llvm-nm and lld (as ld.lld, and as
# rust-lld for cargo) go in the root, clang's headers in
# /lib/clang/23/include; LIB_DIR's files (libc.a, cxx.ld: what the build
# script is linked with) in /lib. C_BIN is where make built this CPU's C
# library (the C objects are compared with those too).
#
# The tree is at one place on both sides: /var/tmp/taaj-libc-build.
# Cargo hashes a path crate outside the workspace root by its absolute
# path (libc/'s crates are ../user, ../crypto, ...), and build-std's
# crates by where Rust's library/ is; the tree carries library/ and
# names it by __CARGO_TESTS_ONLY_SRC_ROOT on both sides, with the
# release's vendored crates for its dependencies, and the host's rustc
# says TheTaaJ's host and sysroot - all as user-build-test.sh does,
# which says why. Both sides build without libc/'s rustc wrapper
# (rustc-remap.sh, a shell script: cargo would have to start it with
# sh, a step of its own on TheTaaJ): the place is the same, so nothing
# needs mapping, and only the panic places and Rust's source paths in
# the Rust half then differ from make's libc.a - which is why the host's
# side here is the script run at the place, not make's build. The C
# objects do not depend on the place: they are compared with make's
# too.
#
# The host runs the script with LLVM 23.1.5 (host-tools: the release
# TheTaaJ's LLVM is) and rustup's cargo 1.100.0; TheTaaJ runs it under
# `time with programs sh`, offline (CARGO_FLAGS=--offline).
#
# ARCH=aarch64 in the environment (selfbuild-a64-1; make
# aarch64-libc-build-test): the same on an AArch64 TheTaaJ, with
# build/selfbuild/libc-build-aarch64.sh (AArch64's libc and C programs,
# against cprogs-aarch64's), IMAGE the kernel's Image, CARGO, RUSTC,
# STD_DIR and LLVM_BIN cargo-, rustc- and llvm-aarch64's, C_BIN
# build/c-aarch64. tools/selfbuild-arch.sh says what differs (the boot,
# the host's name, the limits).
#
# HOST_ONLY=1 stops after the host's side: the tree, the host's build at
# the place, its C objects compared with make's - no disk, no boot. What
# can be checked of this test on a day without boots.
set -eu

IMAGE=$1
DISK=$2
LOG=$3
SCRIPT=$4
CARGO=$5
RUSTC=$6
STD_DIR=$7
LLVM_BIN=$8
LIB_DIR=$9
C_BIN=${10}
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
. "$HERE/selfbuild-arch.sh"
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
HOST_LLVM=${HOST_LLVM:-$ROOT/host-tools/llvm-23.1.5/bin}
VENDOR=$ROOT/host-tools/rustc-1.100.0/vendor
OUTPUTS=${SCRIPT%.sh}.outputs
case $SCRIPT in
*-$ARCH.sh) ;;
*) echo "FAIL: $SCRIPT is not the script for $ARCH (libc-build-$ARCH.sh)"; exit 1 ;;
esac
PLACE=/var/tmp/taaj-libc-build
RESOURCE=$LLVM_BIN/../lib/clang/23/include
# Sixty waits of ninety seconds at most: the build (each ends when the
# line has run). cargo's part alone was 537 s for user/'s 65 crates in
# user-build-test; here core, alloc, compiler_builtins and libc's 25
# crates, libc's link-time optimisation, then 306 compiles and 29
# programs one at a time. On AArch64, under TCG (selfbuild-arch.sh's
# rule): the host ran crypto's C and the script in 42 s, so about 1900 s
# there; five times that, 9600 s, and a hundred waits (twenty for
# crypto's C).
WAIT=$(limit "$(waits 60)" "$(waits 100)")
CRYPTO_WAIT=$(limit "$(waits 10)" "$(waits 20)")
TIME_LIMIT=$(limit 6000 9600)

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
HOST_ONLY=${HOST_ONLY:-}
for file in "$SCRIPT" "$OUTPUTS" "$C_BIN/libc.a"; do
    [ -f "$file" ] || fail "no $file"
done
for tool in clang ld.lld llvm-ar llvm-objcopy llvm-nm; do
    [ -x "$HOST_LLVM/$tool" ] || fail "no $HOST_LLVM/$tool (make host-llvm)"
done
if [ -z "$HOST_ONLY" ]; then
    for file in "$CARGO" "$RUSTC" "$LIB_DIR/libc.a" "$LIB_DIR/cxx.ld"; do
        [ -f "$file" ] || fail "no $file"
    done
    for tool in clang lld llvm-ar llvm-objcopy llvm-nm; do
        [ -f "$LLVM_BIN/$tool" ] || fail "no $LLVM_BIN/$tool (make llvm64: LLVM_TOOLS has llvm-objcopy and llvm-nm since selfbuild-2)"
    done
    [ -f "$RESOURCE/stddef.h" ] || fail "no clang headers in $RESOURCE"
    ls "$STD_DIR"/libstd-*.rlib > /dev/null 2>&1 || fail "no std for $HOST_TARGET in $STD_DIR"
fi
[ -d "$VENDOR" ] || fail "no $VENDOR (the release's vendored crates: make rustc64)"
SYSROOT=$(rustup run 1.100.0 rustc --print sysroot) || fail "no host rustc 1.100.0 (rustup toolchain install 1.100.0)"
LIBRARY=$SYSROOT/lib/rustlib/src/rust/library
[ -f "$LIBRARY/Cargo.lock" ] || fail "no Rust sources in $LIBRARY (rustup component add rust-src --toolchain 1.100.0)"

WORK=$(cd "$(dirname "$LOG")" && pwd)/$(basename "$LOG").work
rm -rf "$WORK"
mkdir -p "$WORK/tree/rust" "$WORK/tree/vendor" "$WORK/tree/home" "$WORK/host" "$WORK/taaj"

# The tree: libc/'s crates (cargo metadata's list) and what they read -
# crypto's C (ports/), the fonts and hosts.default the user library
# includes, targets/, user/user.ld (in user/) - thin-archive.awk, and the
# script, at the top as libc-build.sh. No build output.
(cd "$ROOT/libc" && RUSTC_BOOTSTRAP=1 rustup run 1.100.0 cargo metadata --offline --format-version 1) > "$WORK/metadata.json" 2> "$WORK/metadata.err" \
    || fail "cargo metadata failed in libc/: $(tail -2 "$WORK/metadata.err")"
python3 -I -c '
import json, os, sys
root = os.path.realpath(sys.argv[1])
for package in json.load(open(sys.argv[2]))["packages"]:
    if package["source"]:
        sys.exit("not a path package: " + package["name"])
    print(os.path.relpath(os.path.dirname(os.path.realpath(package["manifest_path"])), root))
' "$ROOT" "$WORK/metadata.json" | sort -u > "$WORK/crates.txt" || fail "libc/ depends on a crate not in this tree"
# A top Cargo workspace, where there is one (repro-1's: libc/ a member,
# its crates hashed by their places relative to the top), comes too,
# with its Cargo.lock: the build is then the one make does in the tree,
# and the place no longer matters. (Its members and their crates are
# in cargo metadata's list.)
TOP=
for file in Cargo.toml Cargo.lock; do
    [ -f "$ROOT/$file" ] && TOP="$TOP $file"
done
(cd "$ROOT" && tar -cf - --exclude=target $TOP $(cat "$WORK/crates.txt") targets fonts tools/hosts.default tools/thin-archive.awk \
    ports/monocypher ports/bearssl ports/mlkem-native ports/mldsa-native ports/hacl-blake2s) \
    | (cd "$WORK/tree" && tar -xf -) || fail "cannot copy libc/'s sources"
cp "$SCRIPT" "$WORK/tree/libc-build.sh"
# crypto's audited C (buildrs-1: no longer crypto/build.rs's), which
# libc's Rust half links: tools/crypto-c.sh's script for the place, run
# by sh before the script on both sides, into build/crypto-c/ARCH,
# where libc/.cargo/config.toml's rustflags find it (self-build-7: the
# merge of selfbuild-2 with buildrs-1 left this test without it).
mkdir -p "$WORK/tree/build/crypto-c/$ARCH"
"$HERE/crypto-c.sh" "$ARCH" "$PLACE" "$PLACE/build/crypto-c/$ARCH" > "$WORK/tree/build/crypto-c/$ARCH/crypto-c.sh" \
    || fail "no crypto-c script for $PLACE"
(cd "$SYSROOT/lib/rustlib/src/rust" && tar -cf - library) | (cd "$WORK/tree/rust" && tar -xf -) || fail "cannot copy Rust's library/"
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
# libc/'s own configuration, without the wrapper (above).
grep -v '^rustc-wrapper = ' "$ROOT/libc/.cargo/config.toml" > "$WORK/tree/libc/.cargo/config.toml"
grep -q '^ *rustc-wrapper *=' "$WORK/tree/libc/.cargo/config.toml" && fail "libc/'s configuration still names a wrapper"

# The host's build, at the place: the script, run by the host's sh.
case $PLACE in
/var/tmp/taaj-libc-build) ;;
*) fail "PLACE is not the one this script removes" ;;
esac
rm -rf "$PLACE"
mkdir -p "$PLACE"
cp -r "$WORK/tree/." "$PLACE/"
mkdir -p "$PLACE/.cargo"
# The same unstable settings as on TheTaaJ (below): cargo hashes them
# into the build scripts' -C metadata (crypto's).
cat > "$PLACE/.cargo/config.toml" <<EOF
target-applies-to-host = false
[unstable]
host-config = true
target-applies-to-host = true
[host]
rustflags = []
EOF
# The host's rustc, as TheTaaJ's says it is (user-build-test.sh says why:
# its -vV, its sysroot "/", std's sources named as the release names them).
TAAJ_SYSROOT=/
REAL_RUSTC=$SYSROOT/bin/rustc
COMMIT=$("$REAL_RUSTC" -vV | sed -n 's/^commit-hash: //p')
[ -n "$COMMIT" ] || fail "the host's rustc -vV has no commit-hash"
cat > "$WORK/rustc-as-taaj" <<EOF
#!/bin/sh
# Written by libc-build-test.sh: the host's rustc 1.100.0, saying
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
echo "  the host's build at $PLACE (the script, LLVM 23.1.5, cargo 1.100.0)"
(cd "$PLACE" && PATH="$HOST_LLVM:$PATH" CARGO_HOME="$PLACE/home" __CARGO_TESTS_ONLY_SRC_ROOT="$PLACE/rust/library" \
    RUSTC="$WORK/rustc-as-taaj" CARGO_BUILD_JOBS=4 CARGO="rustup run 1.100.0 cargo" CARGO_FLAGS=--offline \
    CLANG="$HOST_LLVM/clang" LLD="$HOST_LLVM/ld.lld" AR="$HOST_LLVM/llvm-ar" OBJCOPY="$HOST_LLVM/llvm-objcopy" \
    NM="$HOST_LLVM/llvm-nm" AWK=awk CC="$HOST_LLVM/clang" sh -c "sh build/crypto-c/$ARCH/crypto-c.sh && sh libc-build.sh") \
    > "$WORK/host-build.txt" 2>&1 \
    || fail "the host's run of the script stopped: $(grep -av '^ *\(CC\|Compiling\) ' "$WORK/host-build.txt" | tail -2 | tr '\n' ' ')"
grep -aq '^== libc-build: done' "$WORK/host-build.txt" || fail "the host's run of the script did not finish"
while read -r kind path; do
    mkdir -p "$WORK/host/$(dirname "$path")"
    cp "$PLACE/$path" "$WORK/host/$path" || fail "the host's build made no $path"
done < "$OUTPUTS"
rm -rf "$PLACE"
if [ -n "$HOST_ONLY" ]; then
    python3 -I "$HERE/selfbuild-compare.py" --kinds c-object,program-object "$OUTPUTS" "$ROOT" "$WORK/host" > "$WORK/compare-make.txt" \
        || fail "the host's build at $PLACE: its C objects are not make's: $(head -3 "$WORK/compare-make.txt" | tr '\n' ' ')"
    echo "libc-build (host only): the script built libc.a and the C programs at $PLACE as the boot's host side does ($WORK/host); $(tail -1 "$WORK/compare-make.txt" | sed 's/^selfbuild-compare: //') with make's"
    exit 0
fi

# TheTaaJ's disk: the tools, the libraries, the tree at the place.
for d in bin lib lib/clang lib/clang/23 lib/clang/23/include lib/rustlib lib/rustlib/$HOST_TARGET lib/rustlib/$HOST_TARGET/lib \
    lib/rustlib/$HOST_TARGET/bin var var/tmp; do
    directory "$d"
done
put bin/cargo "$CARGO"
put bin/rustc "$RUSTC"
# The LLVM tools in the root, as on every TheTaaJ (clang finds its
# headers at lib/clang/23 from where it is); lld by the name the script
# runs (ld.lld: lld picks the ELF linker by it) and as cargo's rust-lld.
for tool in clang llvm-ar llvm-objcopy llvm-nm; do
    put $tool "$LLVM_BIN/$tool"
done
put ld.lld "$LLVM_BIN/lld"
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
# crypto's build script runs on TheTaaJ, linked as user-build-test.sh's
# are ([host]: the C library and the system's linker script).
cat > "$WORK/tree/.cargo/config.toml" <<EOF
target-applies-to-host = false
[unstable]
host-config = true
target-applies-to-host = true
[host]
linker = "/lib/rustlib/$HOST_TARGET/bin/rust-lld"
rustflags = ["-Clink-arg=-L/lib", "-Clink-arg=-T/lib/cxx.ld"]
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
steps="$(keys "cd $PLACE") ret ~"
steps="$steps $(step version 'cargo -V' 'rustc -vV' 'clang --version' 'llvm-objcopy --version' 'llvm-nm --version')"
steps="$steps $(step sysroot 'rustc --print sysroot')"
for setting in "CARGO_HOME=$PLACE/home" "__CARGO_TESTS_ONLY_SRC_ROOT=$PLACE/rust/library" CARGO_BUILD_JOBS=4 CARGO_FLAGS=--offline; do
    steps="$steps $(keys "export $setting") ret ~"
done
steps="$steps $(keys 'echo == crypto-c ==') ret ~ $(keys "with programs sh build/crypto-c/$ARCH/crypto-c.sh") ret$CRYPTO_WAIT"
steps="$steps $(keys 'echo == build ==') ret ~ $(keys 'time with programs sh libc-build.sh') ret$WAIT"
steps="$steps $(keys 'echo == end ==') ret ~"

echo "Booting $MACHINE_NAME: TheTaaJ builds its C library and C programs (log: $LOG; at most $TIME_LIMIT s)..."
DISK=$DISK KEYS="$steps" SMP=4 MEMORY=6G "$BOOT" "$IMAGE" "$LOG" "$TIME_LIMIT" > /dev/null 2> "$LOG.err" || true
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
[ "$(grep -ac 'LLVM version 23\.1\.5' "$WORK/version.txt")" -ge 2 ] \
    || fail "llvm-objcopy and llvm-nm on TheTaaJ did not both say LLVM 23.1.5: $(grep -a 'version' "$WORK/version.txt" | tr '\n' ' ' | cut -c1-200)"
part build > "$WORK/build.txt"
grep -aE '^(error|FAIL|thin-archive.awk:)' "$WORK/build.txt" | head -3 > "$WORK/errors.txt" || true
[ -s "$WORK/errors.txt" ] && fail "the build on TheTaaJ said: $(head -1 "$WORK/errors.txt")"
grep -aq '^== libc-build: done' "$WORK/build.txt" \
    || fail "the script did not finish on TheTaaJ; its last lines: $(grep -av '^ *\(CC\|Compiling\) ' "$WORK/build.txt" | tail -3 | tr '\n' ' ')"
grep -aE '"(cargo|rustc|rust-lld|ld.lld|clang|llvm-ar|llvm-objcopy|llvm-nm|awk|sh|build-script-build)" killed' "$WORK/log" \
    && fail "a program of the build was killed"

# Every file, TheTaaJ's against the host's; the C objects and the
# programs' objects against make's own too.
while read -r kind path; do
    mkdir -p "$WORK/taaj/$(dirname "$path")"
    "$TFSTOOL" get "$DISK" "$DISK_PLACE/$path" > "$WORK/taaj/$path" 2> /dev/null || fail "TheTaaJ's build made no $path"
done < "$OUTPUTS"
python3 -I "$HERE/selfbuild-compare.py" "$OUTPUTS" "$WORK/host" "$WORK/taaj" > "$WORK/compare.txt" \
    || fail "built on TheTaaJ, not the host's: $(head -3 "$WORK/compare.txt" | tr '\n' ' ') (all: $WORK/compare.txt; both builds in $WORK)"
python3 -I "$HERE/selfbuild-compare.py" --kinds c-object,program-object "$OUTPUTS" "$ROOT" "$WORK/taaj" > "$WORK/compare-make.txt" \
    || fail "TheTaaJ's C objects are not make's: $(head -3 "$WORK/compare-make.txt" | tr '\n' ' ') (all: $WORK/compare-make.txt)"
took=$(grep -aEo '^took [0-9.]+ s' "$WORK/build.txt" | head -1)
crates=$(grep -acE '^ *Compiling ' "$WORK/build.txt")
echo "libc-build ($ARCH): TheTaaJ built libc.a and the C programs with the Makefile's commands (its sh, clang, llvm-objcopy, llvm-nm, llvm-ar, ld.lld; cargo for the Rust half, $crates crates)${took:+ in ${took#took }}: $(tail -1 "$WORK/compare.txt" | sed 's/^selfbuild-compare: //'), as the host built them; the C objects are make's own"
