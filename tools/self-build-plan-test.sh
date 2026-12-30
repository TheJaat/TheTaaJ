#!/bin/sh
# self-build-plan-test.sh - TheTaaJ's build of itself (selfbuild-7's
# driver, J97/J25), run on the host before any boot: the whole generated
# script, by TheTaaJ's own shell language, in a copy of the tree at
# another place, with the host's builds of the tools TheTaaJ runs - and
# every product compared with make's own build of the same commit, with
# the same stamps and keys, byte for byte.
#
#   usage: self-build-plan-test.sh      (make self-build-plan-test runs it)
#
# ARCH in the environment: the CPU whose image is built - x86_64 (the
# default: the PC's, self-build-x86_64.sh) or aarch64 (make
# aarch64-self-build-plan-test: self-build-aarch64.sh, the Image, its
# EFI partition and AArch64's test disk; selfbuild-a64-1). Either runs
# here, on the host: the driver's tools are the host's, and only the
# rustc stand-in's host name and the kernel's rlibs follow ARCH.
#
# From make, in the environment: MAKE; SH_HOST (tools/taaj-sh-host.rs
# built), AWK (TheTaaJ's awk for the host), NASM (nasm-host), REVISION
# (the bootloader's revision tool, built for the host), KERNEL_SIGN,
# TFSTOOL, PKGTOOL, ESPTOOL, MKISO, RUSTC_REMAP (the host's builds), HOST_LLVM (LLVM
# 23.1.5's bin/, the release TheTaaJ's LLVM is), HOST_CC.
#
# What stands for TheTaaJ here, and why it is fair:
# - TheTaaJ's sh: taaj-sh-host, the same language (libc/src/sh.rs) over
#   the host's programs; it refuses pipelines, $(...) and wildcards, so
#   the script needs none - nor may it, on TheTaaJ. It is `sh` on PATH:
#   the driver runs each step's script with `sh FILE`, as on TheTaaJ.
# - clang, ld.lld, lld-link, llvm-ar, llvm-objcopy, llvm-nm: LLVM 23.1.5,
#   the release of TheTaaJ's (llvm64). nasm: NASM 3.01, nasm64's.
# - cargo and rustc: rustup's 1.100.0, as TheTaaJ's are (cargo64,
#   rustc64). rustc stands in a sysroot of its own (WORK/place/sysroot:
#   Rust's library at lib/rustlib/src/rust, the rlibs the kernel links -
#   x86_64-unknown-none, or AArch64's aarch64-unknown-none-softfloat), as
#   TheTaaJ's sysroot "/" has them, and says TheTaaJ's host in -vV
#   (ARCH-unknown-taaj; as user-build-sim does: nothing of the builder's
#   name may reach a crate's hash, and this shows none does).
#   Linked by ld.lld 23.1.5, as TheTaaJ's rust-lld is.
# - The programs the build makes for TheTaaJ and runs (kernel-sign, the
#   revision tool, fill-symbols, lz4pack): built by the script as on TheTaaJ, and
#   run as the host's builds of the same sources (KERNEL_SIGN, REVISION,
#   FILL_SYMBOLS, LZ4PACK), since a TheTaaJ program does not run here. tfstool,
#   pkgtool, esptool, mkiso and rustc-remap (the rustc wrapper) likewise.
#
# Keys: a kernel key and a package signing key made for this run
# (WORK/keys), given to make's build (KERNEL_KEY, SIGNING_KEY) and to the
# copy. make's build is this tree's iso64 with that kernel key: the
# loaders built here then carry the test key's public half until the
# next ordinary make rebuilds them (kernel-key.h follows KERNEL_KEY).
#
# KEEP=1 keeps WORK after a pass (it is kept after a failure). Host
# only; about as long as make's build from nothing (user/, libc, the
# kernel), and WORK needs about 6 GB while it runs.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
ARCH=${ARCH:-x86_64}
case $ARCH in
x86_64) KERNEL_TARGET=x86_64-unknown-none IMAGE="the PC's image" ;;
aarch64) KERNEL_TARGET=aarch64-unknown-none-softfloat IMAGE="AArch64's image (the Image, signed, and its EFI partition)" ;;
*) echo "FAIL: self-build-plan-test: ARCH is x86_64 or aarch64, not $ARCH"; exit 1 ;;
esac
for name in MAKE SH_HOST AWK NASM REVISION KERNEL_SIGN TFSTOOL PKGTOOL ESPTOOL MKISO RUSTC_REMAP HOST_LLVM HOST_CC; do
    eval "value=\${$name:-}"
    [ -n "$value" ] || { echo "FAIL: self-build-plan-test: $name is not set (make self-build-plan-test sets it)"; exit 1; }
done
fail() {
    echo "FAIL: self-build-plan-test: $1 (kept: $WORK)"
    exit 1
}
absolute() { echo "$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"; }
WORK=$(mktemp -d /var/tmp/taaj-self-build-plan.XXXXXX)
for tool in SH_HOST AWK NASM REVISION KERNEL_SIGN TFSTOOL PKGTOOL ESPTOOL MKISO RUSTC_REMAP; do
    eval "value=\$$tool"
    [ -x "$value" ] || fail "$tool: no program $value"
    eval "$tool=\$(absolute \"\$value\")"
done
for tool in clang ld.lld lld-link llvm-ar llvm-objcopy llvm-nm; do
    [ -x "$HOST_LLVM/$tool" ] || fail "no $HOST_LLVM/$tool"
done
SYSROOT=$(rustup run 1.100.0 rustc --print sysroot) || fail "no host rustc 1.100.0"
[ -d "$SYSROOT/lib/rustlib/$KERNEL_TARGET/lib" ] || fail "rustc 1.100.0 has no $KERNEL_TARGET (rustup target add)"
RUSTUP=$(command -v rustup)
# The copy is HEAD's (self-build-tree.sh): say so now, not after make's build.
[ -z "$(cd "$ROOT" && git status --porcelain --untracked-files=no --ignore-submodules=all)" ] \
    || fail "the tree differs from HEAD: commit first (the copy is HEAD's, make builds the working tree)"
PLACE=$WORK/place
SCRIPTS=$WORK/scripts
started=$(date +%s)

# 1. make's side (tools/self-build-reference.sh): keys made for this run,
# make's build with them, the scripts for this place, make's products
# under the driver's names (WORK/make).
if [ "$ARCH" = x86_64 ]; then
    echo "  make's build (iso64, cprogs64, the AArch64 UEFI loader, a test disk) with this run's keys"
else
    echo "  make's build (kernel-aarch64, aarch64-esp, cprogs-aarch64, AArch64's test disk) with this run's keys"
fi
ARCH=$ARCH MAKE=$MAKE KERNEL_SIGN=$KERNEL_SIGN PKGTOOL=$PKGTOOL "$HERE/self-build-reference.sh" "$WORK" "$PLACE" \
    "$PLACE/sysroot/lib/rustlib/src/rust" "$HOST_LLVM/ld.lld" > "$WORK/reference.txt" 2>&1 \
    || fail "$(tail -2 "$WORK/reference.txt" | tr '\n' ' ')"
OUTPUTS=$SCRIPTS/self-build-$ARCH.outputs

# 2. The copy, as TheTaaJ's disk carries it.
"$HERE/self-build-tree.sh" "$PLACE" "$SCRIPTS" "$WORK/keys/kernel.key" > "$WORK/tree.txt" 2>&1 \
    || fail "self-build-tree.sh: $(tail -2 "$WORK/tree.txt" | tr '\n' ' ')"
mkdir -p "$PLACE/sysroot/lib/rustlib/src/rust"
mv "$PLACE/rust/library" "$PLACE/sysroot/lib/rustlib/src/rust/library"
rmdir "$PLACE/rust"
cp -r "$SYSROOT/lib/rustlib/$KERNEL_TARGET" "$PLACE/sysroot/lib/rustlib/"

# 3. The tools TheTaaJ has, by the names the scripts run.
BIN=$WORK/bin
mkdir -p "$BIN"
for tool in clang ld.lld lld-link llvm-ar llvm-objcopy llvm-nm; do
    ln -s "$HOST_LLVM/$tool" "$BIN/$tool"
done
ln -s "$SH_HOST" "$BIN/sh"
ln -s "$AWK" "$BIN/awk"
ln -s "$NASM" "$BIN/nasm"
ln -s "$TFSTOOL" "$BIN/tfstool"
ln -s "$PKGTOOL" "$BIN/pkgtool"
ln -s "$ESPTOOL" "$BIN/esptool"
ln -s "$MKISO" "$BIN/mkiso"
ln -s "$RUSTC_REMAP" "$BIN/rustc-remap"
"$HOST_CC" -std=c11 -O2 -Wall -Wextra -Werror "$ROOT/tools/fill-symbols.c" -o "$WORK/fill-symbols" || fail "fill-symbols.c did not build for the host"
"$HOST_CC" -std=c11 -O2 -Wall -Wextra -Werror "$ROOT/tools/lz4pack.c" -o "$WORK/lz4pack" || fail "lz4pack.c did not build for the host"
REAL_RUSTC=$SYSROOT/bin/rustc
cat > "$BIN/rustc" <<EOF
#!/bin/sh
# Written by self-build-plan-test.sh: rustc 1.100.0 as TheTaaJ's - its
# sysroot one with Rust's library and the kernel's rlibs in it, its host
# TheTaaJ's.
# (-vV first: cargo asks it through rustc-remap, which adds the mappings.)
if [ "\$1" = "-vV" ]; then
    "$REAL_RUSTC" -vV | sed 's/^host: .*/host: $ARCH-unknown-taaj/'
    exit
fi
case " \$* " in
*" --sysroot"*) exec "$REAL_RUSTC" "\$@" ;;
esac
exec "$REAL_RUSTC" --sysroot "$PLACE/sysroot" "\$@"
EOF
cat > "$BIN/cargo" <<EOF
#!/bin/sh
# Written by self-build-plan-test.sh: cargo 1.100.0.
exec "$RUSTUP" run 1.100.0 cargo "\$@"
EOF
chmod +x "$BIN/rustc" "$BIN/cargo"

# 4. The driver, by TheTaaJ's sh language, with nothing of make's
# environment: what it needs it says itself (the stamps, CARGO_HOME).
echo "  the driver in $PLACE/tree, by TheTaaJ's sh language (taaj-sh-host)"
(cd "$PLACE/tree" && env -i HOME="$HOME" PATH="$BIN:/usr/bin:/bin" RUSTC="$BIN/rustc" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" \
    KERNEL_SIGN="$KERNEL_SIGN" REVISION="$REVISION" FILL_SYMBOLS="$WORK/fill-symbols" LZ4PACK="$WORK/lz4pack" \
    "$SH_HOST" build/selfbuild/self-build/self-build-$ARCH.sh) > "$WORK/build.txt" 2>&1 \
    || fail "the driver stopped: $(grep -av '^ *\(CC\|Compiling\) ' "$WORK/build.txt" | tail -3 | tr '\n' ' ') (all of it: $WORK/build.txt)"
grep -aq '^== self-build: done' "$WORK/build.txt" || fail "the driver did not say it was done ($WORK/build.txt)"
took=$(( $(date +%s) - started ))

# 5. Every product against make's.
python3 -I "$HERE/selfbuild-compare.py" "$OUTPUTS" "$WORK/make" "$PLACE/tree/out" > "$WORK/compare.txt" \
    || fail "TheTaaJ's build of itself is not make's: $(head -3 "$WORK/compare.txt" | tr '\n' ' ') (all: $WORK/compare.txt)"
size=$(du -sk "$PLACE/tree/out" | cut -f1)
echo "self-build-plan ($ARCH): the driver built $IMAGE and a test disk from a copy of the tree at another place, by TheTaaJ's sh language and the tools TheTaaJ runs (in ${took} s, make's build included): $(tail -1 "$WORK/compare.txt" | sed 's/^selfbuild-compare: //') as make's ($size KiB in out/)"
if [ -n "${KEEP:-}" ]; then
    echo "  kept: $WORK"
else
    rm -rf "$WORK"
fi
