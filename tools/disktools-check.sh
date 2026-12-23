#!/bin/sh
# disktools-check.sh - tfstool and pkgtool built for TheTaaJ (selfbuild-5)
# are TheTaaJ's programs, not the host's, and say nothing of where they
# were built.
#
#   usage: disktools-check.sh ARCH FILE...
#
# For each FILE: an ELF executable for ARCH (x86_64 or aarch64), static -
# no interpreter, no dynamic section, as every std program for TheTaaJ
# (ports/rust's targets: crt-static, linked by user/cxx.ld) - with no
# glibc in it (no GLIBC_ symbol versions: a host build copied by mistake
# has them) and with TheTaaJ's C library (its __taaj_ names); and none of
# this machine's paths in it, as tools/paths-check.sh checks the
# programs - but one place, named: the C++ port's libunwind
# (ports/llvm/libunwind), which every C++ program and std program links
# with, keeps its own sources' paths for its abort messages (build-cxx.sh
# has no -ffile-prefix-map; cxxhello has its 2 and libc++abi's 6). That
# one is left to its own item; any other path fails.
set -u
[ $# -ge 2 ] || { echo "usage: disktools-check.sh ARCH FILE..." >&2; exit 2; }
ARCH=$1
shift
case $ARCH in
x86_64) MACHINE='Advanced Micro Devices X86-64' ;;
aarch64) MACHINE='AArch64' ;;
*) echo "disktools-check: no such CPU: $ARCH" >&2; exit 2 ;;
esac
ROOT=$(cd "$(dirname "$0")/.." && pwd)
READELF=${READELF:-$(command -v llvm-readelf || command -v readelf)}
[ -n "$READELF" ] || { echo "disktools-check: no readelf" >&2; exit 2; }
case $ROOT in
"${HOME:-/nowhere}"/*) BELOW=${ROOT#"$HOME"}/ ;;
*) BELOW=$ROOT/ ;;
esac
failed=0
fail() {
    echo "FAIL: disktools-check: $1"
    failed=$((failed + 1))
}
for file; do
    [ -f "$file" ] || { fail "no $file"; continue; }
    header=$("$READELF" -h "$file" 2>/dev/null) || { fail "$file is not an ELF file"; continue; }
    echo "$header" | grep -q 'Class: *ELF64' || fail "$file is not a 64-bit ELF"
    echo "$header" | grep -qF "$MACHINE" || fail "$file is not for $ARCH: $(echo "$header" | grep Machine)"
    echo "$header" | grep -q 'Type: *EXEC' || fail "$file is not a static executable: $(echo "$header" | grep Type)"
    segments=$("$READELF" -l "$file" 2>/dev/null)
    echo "$segments" | grep -q 'INTERP' && fail "$file asks for an interpreter (a host program?)"
    echo "$segments" | grep -q 'DYNAMIC' && fail "$file has a dynamic section"
    strings -a "$file" | grep -q 'GLIBC_' && fail "$file has glibc's symbol versions (a host build?)"
    # The C library's own names (__taaj_signal_back and the rest); the
    # crypto crate's audited C has __taaj_audited_ names on the host too.
    "$READELF" -s "$file" 2>/dev/null | awk '{ print $8 }' | grep '^__taaj_' | grep -qv '^__taaj_audited' \
        || fail "$file has nothing of TheTaaJ's C library (no __taaj_ symbol)"
    paths=$(strings -a "$file" | grep -F -e "${HOME:-/nowhere}/" -e "$ROOT/" -e "$BELOW" | grep -vF "ports/llvm/libunwind/")
    [ -z "$paths" ] || fail "$file has $(echo "$paths" | wc -l) of this machine's paths, first: $(echo "$paths" | head -1)"
    unwind=$(strings -a "$file" | grep -cF "ports/llvm/libunwind/")
    echo "disktools-check: $file: $ARCH, static, TheTaaJ's libc, $(wc -c < "$file") bytes; libunwind's own paths: $unwind"
done
[ "$failed" -eq 0 ] || exit 1
echo "disktools-check: $# programs for TheTaaJ ($ARCH), none says where it was built"
