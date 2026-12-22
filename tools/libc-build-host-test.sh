#!/bin/sh
# libc-build-host-test.sh: the C library's build for TheTaaJ (selfbuild-2,
# tools/selfbuild-libc.py's script) run on the host, by TheTaaJ's own
# shell language, in another directory - and every file it makes compared
# with what make libc64 and cprogs64 made in this tree, byte for byte.
#
#   usage: libc-build-host-test.sh ARCH SCRIPT SH_HOST AWK C_BIN WORK
#
# SCRIPT is build/selfbuild/libc-build-ARCH.sh (with its .outputs beside
# it); SH_HOST is tools/taaj-sh-host.rs built (libc/src/sh.rs, the
# language TheTaaJ's sh is made of, with the host's programs under it);
# AWK is TheTaaJ's awk (libc/programs/awk.c) built for the host;
# C_BIN is where make put this CPU's C library and programs; WORK
# (/var/tmp/taaj-libc-host-test) is made again, and holds the copy of
# the tree.
#
# What it shows, before any boot: that the script is the Makefile's
# build - the same commands, in an order that gives the same archive -
# and that TheTaaJ's sh reads it as the host's sh would; that
# thin-archive.awk keeps the members thin-archive.py does (the archive
# before thinning, thinned again by thin-archive.py, is the script's
# libc.a); and that nothing the build makes depends on where the tree
# is. The copy is built as make builds: libc/'s own .cargo/config.toml,
# with its rustc wrapper (rustc-remap.sh), the host's LLVM 23.1.5 (first
# on PATH, as make has it) and the host's cargo.
set -eu

ARCH=$1
SCRIPT=$2
SH_HOST=$3
AWK=$4
C_BIN=$5
WORK=$6
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
absolute() { echo "$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"; }
SCRIPT=$(absolute "$SCRIPT")
SH_HOST=$(absolute "$SH_HOST")
AWK=$(absolute "$AWK")
OUTPUTS=${SCRIPT%.sh}.outputs
LLVM_OBJCOPY=${LLVM_OBJCOPY:-llvm-objcopy}
LLVM_NM=${LLVM_NM:-llvm-nm}
LLVM_AR=${LLVM_AR:-llvm-ar}

fail() {
    echo "FAIL: libc-build-host-test: $1"
    exit 1
}
for file in "$SCRIPT" "$OUTPUTS" "$SH_HOST" "$AWK" "$C_BIN/libc.a"; do
    [ -f "$file" ] || fail "no $file"
done
case $ARCH in
x86_64 | aarch64) ;;
*) fail "no such CPU: $ARCH" ;;
esac
# Outside this tree: inside it, cargo would take a workspace of the
# tree's (a Cargo.toml above the copy) for the copy's own.
case $WORK in
*/taaj-libc-host-test | */taaj-libc-host-test-*) ;;
*) fail "WORK must be a directory named taaj-libc-host-test(-...), which this removes: $WORK" ;;
esac
case $WORK/ in
"$ROOT"/*) fail "WORK must be outside the tree: $WORK" ;;
esac
rm -rf "$WORK"
mkdir -p "$WORK/tree"
WORK=$(cd "$WORK" && pwd)

# thin-archive.awk against thin-archive.py first, on an archive made for
# it: the C library's own exercises little of the rule today (on both
# CPUs the support library is one object, which is kept). Members a.o (needs
# n1), b.o; of the support library's, in this order: one defining n4
# (needed only once x.o is taken: a second pass), one defining n1 (needs
# n2), one nothing needs, x.o defining n2 (needs n4), y.o defining
# memcpy (ALWAYS). Then an archive where a kept member and the support
# library both define one name: both must refuse it.
thin_case() { # thin_case NAME [MEMBER=C-SOURCE]...: the archive WORK/thin/NAME.a
    mkdir -p "$WORK/thin/$1"
    name=$1
    shift
    list=
    for member in "$@"; do
        printf '%s\n' "${member#*=}" > "$WORK/thin/$name/${member%%=*}.c"
        clang --target=x86_64-unknown-none-elf -O1 -ffreestanding -c "$WORK/thin/$name/${member%%=*}.c" \
            -o "$WORK/thin/$name/${member%%=*}" || fail "cannot compile the case $name's ${member%%=*}"
        list="$list ${member%%=*}"
    done
    (cd "$WORK/thin/$name" && "$LLVM_AR" rcs "../$name.a" $list) || fail "cannot archive the case $name"
}
thin_both() { # thin_both NAME: thin-archive.py's members and the awk's; the awk's status
    "$LLVM_NM" --defined-only -g -A "$WORK/thin/$1.a" > "$WORK/thin/$1.defined"
    "$LLVM_NM" -u -A "$WORK/thin/$1.a" > "$WORK/thin/$1.undefined"
    "$LLVM_AR" t "$WORK/thin/$1.a" > "$WORK/thin/$1.names"
    set +e
    "$AWK" -v archive="$WORK/thin/$1.a" -v always="$ALWAYS" -f "$HERE/thin-archive.awk" "$WORK/thin/$1.names" \
        "$WORK/thin/$1.defined" "$WORK/thin/$1.undefined" > "$WORK/thin/$1.awk" 2> "$WORK/thin/$1.awk-said"
    awk_status=$?
    cp "$WORK/thin/$1.a" "$WORK/thin/$1-py.a"
    python3 -I "$HERE/thin-archive.py" "$LLVM_NM" "$LLVM_AR" "$WORK/thin/$1-py.a" > "$WORK/thin/$1.py-said" 2>&1
    py_status=$?
    set -e
    "$LLVM_AR" t "$WORK/thin/$1-py.a" > "$WORK/thin/$1.py"
}
ALWAYS=$(sed -n "s/.* -v always='\([^']*\)' .*/\1/p" "$SCRIPT")
[ -n "$ALWAYS" ] || fail "no always='...' in $SCRIPT"
thin_case rule 'a.o=extern void n1(void); void a(void) { n1(); }' \
    'b.o=int b(void) { return 2; }' \
    'compiler_builtins-0.o=void n4(void) {}' \
    'compiler_builtins-1.o=extern void n2(void); void n1(void) { n2(); }' \
    'compiler_builtins-9.o=void unwanted(void) {}' \
    '0123456789abcdef-x.o=extern void n4(void); void n2(void) { n4(); }' \
    'fedcba9876543210-y.o=void *memcpy(void *d, const void *s, unsigned long n) { (void)s; (void)n; return d; }'
thin_both rule
[ "$awk_status" = 0 ] && [ "$py_status" = 0 ] || fail "the rule case: awk $awk_status, thin-archive.py $py_status ($WORK/thin)"
printf '%s\n' a.o b.o compiler_builtins-0.o compiler_builtins-1.o 0123456789abcdef-x.o fedcba9876543210-y.o > "$WORK/thin/rule.want"
cmp -s "$WORK/thin/rule.py" "$WORK/thin/rule.want" || fail "thin-archive.py did not keep what the case expects: $(tr '\n' ' ' < "$WORK/thin/rule.py")"
cmp -s "$WORK/thin/rule.awk" "$WORK/thin/rule.want" || fail "thin-archive.awk did not keep what thin-archive.py keeps: $(tr '\n' ' ' < "$WORK/thin/rule.awk")"
thin_case both 'a.o=void sqrtl(void) {}' 'compiler_builtins-0.o=void sqrtl(void) {}'
thin_both both
[ "$py_status" != 0 ] && [ "$awk_status" != 0 ] || fail "a name both halves define: thin-archive.py $py_status, awk $awk_status (both must refuse)"
grep -q 'sqrtl' "$WORK/thin/both.awk-said" || fail "thin-archive.awk refused, without naming sqrtl: $(cat "$WORK/thin/both.awk-said")"
echo "  thin-archive.awk keeps what thin-archive.py keeps (a case of two passes, ALWAYS and a member left out), and refuses what it refuses"

# The tree: the crates libc/ is built from (cargo metadata's list, every
# one a path in this tree), what crypto's build script compiles (ports/),
# the targets, the linker script, the rustc wrapper and thin-archive.awk.
# No build output: every target/ is left out.
(cd "$ROOT/libc" && RUSTC_BOOTSTRAP=1 cargo metadata --offline --format-version 1) \
    > "$WORK/metadata.json" 2> "$WORK/metadata.err" || fail "cargo metadata failed in libc/: $(tail -2 "$WORK/metadata.err")"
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
(cd "$ROOT" && tar -cf - --exclude=target $TOP $(cat "$WORK/crates.txt") targets fonts tools/hosts.default \
    tools/rustc-remap.sh tools/thin-archive.awk ports/monocypher ports/bearssl ports/mlkem-native ports/mldsa-native \
    ports/hacl-blake2s) | (cd "$WORK/tree" && tar -xf -) || fail "cannot copy the tree"
cp "$SCRIPT" "$WORK/tree/libc-build.sh"

# crypto's audited C first (buildrs-1 took it out of crypto/build.rs):
# libc's Rust half links crypto, which finds libtaaj_audited.a where
# libc/.cargo/config.toml's rustflags say, build/crypto-c/ARCH from the
# tree's top. tools/crypto-c.sh's script for this copy's place, run by
# TheTaaJ's sh language, as TheTaaJ's own build runs it (self-build-7's
# driver: its step 1). Not in libc-build-ARCH.sh: crypto-c.sh writes
# the tree's absolute place into its commands, and that script is the
# same wherever it runs.
mkdir -p "$WORK/tree/build/crypto-c/$ARCH"
"$HERE/crypto-c.sh" "$ARCH" "$WORK/tree" "$WORK/tree/build/crypto-c/$ARCH" > "$WORK/tree/crypto-c.sh" \
    || fail "no crypto-c script for $WORK/tree"
(cd "$WORK/tree" && CC=clang AR="$LLVM_AR" "$SH_HOST" crypto-c.sh) > "$WORK/crypto-c.txt" 2>&1 \
    || fail "crypto's C did not build: $(tail -2 "$WORK/crypto-c.txt" | tr '\n' ' ')"
cmp -s "$WORK/tree/build/crypto-c/$ARCH/libtaaj_audited.a" "$ROOT/build/crypto-c/$ARCH/libtaaj_audited.a" \
    || fail "crypto's C built by the script is not make's build/crypto-c/$ARCH/libtaaj_audited.a"

# The build, by TheTaaJ's shell language.
echo "  the build in $WORK/tree, by TheTaaJ's sh language (taaj-sh-host)"
(cd "$WORK/tree" && CLANG=clang LLD=ld.lld AR="$LLVM_AR" OBJCOPY="$LLVM_OBJCOPY" NM="$LLVM_NM" CARGO=cargo AWK="$AWK" \
    CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-4} "$SH_HOST" libc-build.sh) > "$WORK/build.txt" 2>&1 \
    || fail "the script stopped: $(grep -av '^ *\(CC\|Compiling\) ' "$WORK/build.txt" | tail -3 | tr '\n' ' ') (all of it: $WORK/build.txt)"
grep -aq '^== libc-build: done' "$WORK/build.txt" || fail "the script did not say it was done ($WORK/build.txt)"

# Everything the script made, against make's: C objects, cargo's half,
# libc.a, the programs and their objects. (The archive before thinning
# is the script's own.) Without a top Cargo workspace (repro-1's, on its
# way to main), cargo hashes libc/'s crates (../user, ../crypto, ...) by
# their absolute paths, into every symbol of the Rust half: built in
# another directory it is another Rust half, and so another libc.a and
# other programs (selfbuild-2's bug 1). Then only what does not depend
# on the place is held to make's - the C objects, the programs' objects
# - and the rest is said; with the workspace, everything is.
if grep -qs '^\[workspace\]' "$ROOT/Cargo.toml"; then
    KINDS=c-object,rust-half,libc,program-object,program
else
    KINDS=c-object,program-object
    python3 -I "$HERE/selfbuild-compare.py" --kinds rust-half,libc,program "$OUTPUTS" "$ROOT" "$WORK/tree" > "$WORK/compare-place.txt" || true
    echo "  no top Cargo workspace (repro-1): the Rust half's crates are hashed by this place, so not held to make's here - $(tail -1 "$WORK/compare-place.txt" | sed 's/^selfbuild-compare: //')"
fi
python3 -I "$HERE/selfbuild-compare.py" --kinds "$KINDS" "$OUTPUTS" "$ROOT" "$WORK/tree" \
    > "$WORK/compare.txt" || fail "the script's build is not make's: $(head -3 "$WORK/compare.txt" | tr '\n' ' ') (all: $WORK/compare.txt)"
cat "$WORK/compare.txt"

# thin-archive.awk's choice is thin-archive.py's: the archive before
# thinning, thinned by thin-archive.py, is the script's libc.a.
WHOLE=$(sed -n 's/^whole //p' "$OUTPUTS")
LIBC=$(sed -n 's/^libc //p' "$OUTPUTS")
cp "$WORK/tree/$WHOLE" "$WORK/whole-by-py.a"
python3 -I "$HERE/thin-archive.py" "$LLVM_NM" "$LLVM_AR" "$WORK/whole-by-py.a" > "$WORK/thin-py.txt" \
    || fail "thin-archive.py failed: $(cat "$WORK/thin-py.txt")"
cmp -s "$WORK/whole-by-py.a" "$WORK/tree/$LIBC" \
    || fail "thin-archive.awk did not keep what thin-archive.py keeps: $(python3 -I "$HERE/selfbuild-compare.py" --kinds libc "$OUTPUTS" "$WORK/tree" "$WORK" 2>&1 | head -1)"
kept=$("$LLVM_AR" t "$WORK/tree/$LIBC" | wc -l)
whole=$("$LLVM_AR" t "$WORK/tree/$WHOLE" | wc -l)
if [ "$KINDS" = c-object,program-object ]; then
    echo "libc-build-host-test: the script ($ARCH) built libc.a ($kept of $whole members, as thin-archive.py keeps) and the C programs in another directory, by TheTaaJ's sh language: every C object make's, byte for byte (the rest needs the top workspace)"
else
    echo "libc-build-host-test: the script ($ARCH) built libc.a ($kept of $whole members, as thin-archive.py keeps) and the C programs in another directory, by TheTaaJ's sh language: every file make's, byte for byte"
fi
