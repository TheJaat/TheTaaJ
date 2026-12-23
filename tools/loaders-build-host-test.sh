#!/bin/sh
# loaders-build-host-test.sh - the loaders' build for TheTaaJ, run on the
# host before any boot (selfbuild-3, J97 step 3): the tree's sources
# copied to another directory, build/selfbuild/loaders-build-x86_64.sh
# run there by TheTaaJ's own shell language (tools/taaj-sh-host.rs) with
# the tools TheTaaJ has, built for the host from the same sources - LLVM
# 23.1.5 (clang, ld.lld, lld-link: host-tools, the release of TheTaaJ's
# port) and NASM 3.01 (ports/nasm, make nasm-host) - and every file it
# makes compared, byte for byte, with what make built in this tree.
#
#   usage: loaders-build-host-test.sh SCRIPT TAAJ_SH NASM REVISION WORK
#
# SCRIPT     build/selfbuild/loaders-build-x86_64.sh (its .outputs beside it),
#            or another of selfbuild-loaders.py's: loaders-build-bootaa64.sh
#            builds AArch64's image's loader alone (selfbuild-a64-1: no
#            revision tool, no NASM - NASM and REVISION are then unused)
# TAAJ_SH    tools/taaj-sh-host.rs, built
# NASM       ports/nasm built for the host (make nasm-host)
# REVISION   the revision tool built for the host (make build-bootloader's):
#            the script builds TheTaaJ's own, which only TheTaaJ runs
# WORK       a directory of its own (removed and made again; kept with
#            KEEP=1, for tools/loaders-build-test.sh)
#
# The copy is the tree as a self-build gets it: TheBootloader's sources
# with revision.h as committed (not as this tree's builds rewrote it),
# Monocypher, the C library's headers, user.ld, libc.a, the kernel key's
# header - and no build output of the loaders (the stamps are in the
# script).
set -eu
SCRIPT=$1
TAAJ_SH=$2
NASM=$3
REVISION=$4
WORK=$5
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
HOST_LLVM=${HOST_LLVM:-$ROOT/host-tools/llvm-23.1.5/bin}
OUTPUTS=${SCRIPT%.sh}.outputs

fail() {
    echo "FAIL: loaders-build-host-test: $1"
    exit 1
}
# The revision tool (and NASM) only where the script builds the BIOS
# loader: AArch64's image needs BOOTAA64.EFI alone (selfbuild-a64-1).
BIOS=
grep -q '^tool build/selfbuild/tools/revision$' "$OUTPUTS" 2>/dev/null && BIOS=yes
for file in "$SCRIPT" "$OUTPUTS" "$TAAJ_SH" "$ROOT/build/keys/kernel-key.h" ${BIOS:+"$NASM" "$REVISION"}; do
    [ -f "$file" ] || fail "no $file"
done
for tool in clang ld.lld lld-link; do
    [ -x "$HOST_LLVM/$tool" ] || fail "no $HOST_LLVM/$tool (make host-llvm)"
done
"$HOST_LLVM/clang" --version | grep -q 'clang version 23\.1\.5' || fail "the host's clang is not 23.1.5, TheTaaJ's release"
[ -z "$BIOS" ] || "$NASM" -v | grep -q 'NASM version 3\.01' || fail "$NASM is not NASM 3.01, TheTaaJ's port"
case $WORK in
/var/tmp/taaj-loaders-host-test*) ;;
*) fail "WORK is not a directory this test removes: $WORK" ;;
esac
SCRIPT=$(cd "$(dirname "$SCRIPT")" && pwd)/$(basename "$SCRIPT")
OUTPUTS=${SCRIPT%.sh}.outputs
TAAJ_SH=$(cd "$(dirname "$TAAJ_SH")" && pwd)/$(basename "$TAAJ_SH")
if [ -n "$BIOS" ]; then
    NASM=$(cd "$(dirname "$NASM")" && pwd)/$(basename "$NASM")
    REVISION=$(cd "$(dirname "$REVISION")" && pwd)/$(basename "$REVISION")
fi
rm -rf "$WORK"
mkdir -p "$WORK/tree"

# The tree: TheBootloader's sources (git's own files: no build/), with
# its revision.h as committed; what the script reads besides.
(cd "$ROOT/bootloader" && git ls-files -z | xargs -0 tar -cf - --no-recursion) | (mkdir -p "$WORK/tree/bootloader" && cd "$WORK/tree/bootloader" && tar -xf -) \
    || fail "cannot copy TheBootloader's sources"
git -C "$ROOT/bootloader" show HEAD:headers/revision.h > "$WORK/tree/bootloader/headers/revision.h" || fail "no committed revision.h"
# The C library of the CPU whose revision tool the script builds: the
# PC's, AArch64's (loaders-build-aarch64.sh), each where make has built
# it; the PC's must be there for loaders-build-x86_64.sh.
LIBCS=
for libc in build/c/libc.a build/c-aarch64/libc.a; do
    [ ! -f "$ROOT/$libc" ] || LIBCS="$LIBCS $libc"
done
case $SCRIPT in
*-x86_64.sh) [ -f "$ROOT/build/c/libc.a" ] || fail "no build/c/libc.a (make cprogs64)" ;;
*-aarch64.sh) [ -f "$ROOT/build/c-aarch64/libc.a" ] || fail "no build/c-aarch64/libc.a (make cprogs-aarch64)" ;;
esac
(cd "$ROOT" && tar -cf - ports/monocypher/src libc/include user/user.ld build/keys/kernel-key.h $LIBCS) \
    | (cd "$WORK/tree" && tar -xf -) || fail "cannot copy the rest of the tree"
cp "$SCRIPT" "$WORK/tree/loaders-build.sh"
# The tree as it is before the build, for the boot test (KEEP=1), which
# gives TheTaaJ this same tree.
cp -r "$WORK/tree" "$WORK/clean"

echo "  the script in $WORK/tree, by TheTaaJ's sh language, LLVM 23.1.5 and NASM 3.01"
(cd "$WORK/tree" && env -i PATH=/usr/bin:/bin CLANG="$HOST_LLVM/clang" LLD="$HOST_LLVM/ld.lld" LLD_LINK="$HOST_LLVM/lld-link" \
    NASM="$NASM" REVISION="$REVISION" "$TAAJ_SH" loaders-build.sh) > "$WORK/build.txt" 2>&1 \
    || fail "the script stopped: $(grep -av '^ *\(CC\|NASM\|LD\|LINK\) ' "$WORK/build.txt" | tail -3 | tr '\n' ' ')"
grep -aq '^== loaders-build: done' "$WORK/build.txt" || fail "the script did not finish: $(tail -2 "$WORK/build.txt" | tr '\n' ' ')"
# Each file it makes is made: no output left over from a build before.
while read -r kind path; do
    [ -f "$WORK/tree/$path" ] || fail "the script made no $path"
done < "$OUTPUTS"
python3 -I "$HERE/selfbuild-compare.py" --kinds header,nasm-bin,nasm-object,loader-object,loader "$OUTPUTS" "$ROOT" "$WORK/tree" \
    > "$WORK/compare.txt" || fail "not make's: $(head -3 "$WORK/compare.txt" | tr '\n' ' ') (all: $WORK/compare.txt)"
# The revision tool for TheTaaJ: an executable for TheTaaJ, static, with
# no path of this machine's in it.
if [ -n "$BIOS" ]; then
    case $SCRIPT in
    *-aarch64.sh) machine='ARM aarch64' ;;
    *) machine='x86-64' ;;
    esac
    file -b "$WORK/tree/build/selfbuild/tools/revision" | grep -q "ELF 64-bit LSB pie executable, $machine.*static" \
        || fail "the revision tool is not a static $machine executable: $(file -b "$WORK/tree/build/selfbuild/tools/revision")"
    grep -aq "$ROOT\|$WORK\|$HOME" "$WORK/tree/build/selfbuild/tools/revision" && fail "the revision tool names a path of this machine's"
fi
echo "loaders-build-host-test: the script ($(basename "$SCRIPT")) made the loaders as make does - $(tail -1 "$WORK/compare.txt" | sed 's/^selfbuild-compare: //')${BIOS:+; the revision tool built for TheTaaJ}"
# KEEP=1 (the boot test): the host's build in WORK/tree, the tree before
# it in WORK/clean, kept.
[ "${KEEP:-}" = 1 ] || rm -rf "$WORK"
