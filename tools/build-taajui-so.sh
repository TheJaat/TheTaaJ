#!/bin/sh
# build-taajui-so.sh - libtaajui.so.1, the window toolkit for C programs
# as a shared library (K275, k275-chooser-1), and notes linked with it.
#
#   usage: build-taajui-so.sh ARCH OUT "CFLAGS"
#
#   ARCH      x86_64 or aarch64
#   OUT       the C build directory (build/c, build/c-aarch64), where
#             libc.so and pic/library_note.o already are (make
#             libc-shared64 or libc-shared-aarch64): writes
#             OUT/libtaajui.so.1, OUT/taajui-pic/ and OUT/dynamic/notes
#   CFLAGS    the static build's (TAAJ_CFLAGS, TAAJ_A64_CFLAGS): its
#             -fPIE becomes -fPIE -fno-plt for notes
#
# On k216-shared-7's pattern (libc++.so, libstd-HASH.so) and libc.so's
# (build-libc-so.sh):
#   - the same crate as libtaajui.a (taajui/: gui::ui's C names), built a
#     second time with relocation-model=pic, in its own target directory
#     (taajui/target/pic): the static build is untouched;
#   - linked into one object and every name in it made local but
#     taaj_ui_* (the Makefile's TAAJUI_PRIVATE, as for libtaajui.a): its
#     own copy of Rust's runtime (core, alloc, compiler_builtins) stays
#     inside it, and a program sees only the toolkit;
#   - linked -shared against libc.so, -z defs (every name it uses is
#     libc.so's - malloc, taaj/window.h, the clock - or the link fails),
#     -z now (imaged links ahead of time), -Bsymbolic (the toolkit's
#     calls to itself are its own), with the float-ABI note imaged
#     requires of a library (library_note.o);
#   - its SONAME is libtaajui.so.1: the interface's major version
#     (TAAJ_UI_VERSION_MAJOR). Minor versions only add (taaj/ui.h's
#     rules), so a program built against 1.1 runs with 1.2's library; a
#     major change - something taken away or changed - is a new name,
#     libtaajui.so.2, beside the old: imaged finds a library in
#     /system/lib by that name only, so an old program is never linked
#     with an interface it was not built for. Checked here: the
#     library's major is the header's.
# Checked too: it exports taaj_ui_* and nothing else, needs libc.so
# alone, and defines no program start (__taaj_program_array).
#
# Every tool's output is taken whole into a variable before it is
# looked at (k275-chooser-1's review): with `set -e` a failing
# llvm-readelf or llvm-nm then stops the script, where in a pipe only
# the last command's status counts (sh has no pipefail everywhere) and a
# `grep -q BAD` on nothing would have passed.
#
# notes is then linked as build-libc-so.sh links a program: -pie -z now
# with user.ld, libc_nonshared.a, libtaajui.so.1 and libc.so.
set -eu
ARCH=$1
OUT=$2
CFLAGS=$3
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
cd "$ROOT"
LLVM_OBJCOPY=${LLVM_OBJCOPY:-llvm-objcopy}
LLVM_NM=${LLVM_NM:-llvm-nm}
LLVM_READELF=${LLVM_READELF:-llvm-readelf}
case $ARCH in
    x86_64)
        RUST_TARGET=x86_64-unknown-none-hardfloat
        TARGET_SPEC=../targets/x86_64-unknown-none-hardfloat.json
        SO_PAGES=""
        PROGRAM_PAGES=""
        ;;
    aarch64)
        RUST_TARGET=${USER_A64_TARGET:-aarch64-unknown-none}
        TARGET_SPEC=$RUST_TARGET
        SO_PAGES="-z max-page-size=65536"
        PROGRAM_PAGES="-z max-page-size=4096 --defsym=TAAJ_SEGMENT_SPACING=0x10000"
        ;;
    *)
        echo "build-taajui-so: no such CPU: $ARCH" >&2
        exit 1
        ;;
esac
for need in libc.so libc_nonshared.a pic/library_note.o; do
    [ -f "$OUT/$need" ] || { echo "build-taajui-so: no $OUT/$need (make libc-shared64 or libc-shared-aarch64 first)" >&2; exit 1; }
done
PIE_FLAGS=$(echo "$CFLAGS" | sed 's/-fno-pic\|-fPIE/-fPIE -fno-plt/')
MAJOR=$(sed -n 's/^#define TAAJ_UI_VERSION_MAJOR \([0-9][0-9]*\).*/\1/p' libc/include/taaj/ui.h)
[ -n "$MAJOR" ] || { echo "build-taajui-so: no TAAJ_UI_VERSION_MAJOR in taaj/ui.h" >&2; exit 1; }
SONAME=libtaajui.so.$MAJOR

echo "Building $SONAME ($ARCH)..."
# RUSTFLAGS replaces taajui/.cargo/config.toml's target flags (its
# relocation-model=pie), so the wrapper's version and the audited C's
# place are said again, as build-libc-so.sh says them.
(cd taajui && RUSTC_BOOTSTRAP=1 RUSTFLAGS="-C relocation-model=pic --cfg=taaj_remap_v1 --check-cfg=cfg(taaj_remap_v1) -L native=build/crypto-c/$ARCH" CARGO_TARGET_DIR=target/pic cargo build --release --target "$TARGET_SPEC" -q)
RUST_A=taajui/target/pic/$RUST_TARGET/release/libtaajui.a

mkdir -p "$OUT/taajui-pic" "$OUT/dynamic"
ld.lld -r --whole-archive "$RUST_A" -o "$OUT/taajui-pic/taajui.o"
"$LLVM_OBJCOPY" --strip-debug --remove-section=.llvmbc --remove-section=.llvmcmd --wildcard --keep-global-symbol='taaj_ui_*' "$OUT/taajui-pic/taajui.o"
# shellcheck disable=SC2086 # flags are lists
ld.lld -shared -z now -z defs -Bsymbolic --gc-sections -s $SO_PAGES -soname "$SONAME" \
    "$OUT/taajui-pic/taajui.o" "$OUT/pic/library_note.o" "$OUT/libc.so" -o "$OUT/$SONAME.new"

# What it gives: taaj_ui_* alone, and taaj_ui_version among them.
symbols=$("$LLVM_NM" -D --defined-only "$OUT/$SONAME.new")
dynamic=$("$LLVM_READELF" -d "$OUT/$SONAME.new")
relocations=$("$LLVM_READELF" -r "$OUT/$SONAME.new")
[ -n "$symbols" ] && [ -n "$dynamic" ] || { echo "build-taajui-so: llvm-nm or llvm-readelf said nothing of $SONAME" >&2; exit 1; }
exported=$(echo "$symbols" | awk '{print $NF}')
others=$(echo "$exported" | grep -v '^taaj_ui_' || true)
[ -z "$others" ] || { echo "build-taajui-so: $SONAME exports more than taaj_ui_*: $(echo $others | head -c 200)" >&2; exit 1; }
echo "$exported" | grep -qx taaj_ui_version || { echo "build-taajui-so: $SONAME does not export taaj_ui_version" >&2; exit 1; }
# What it needs: libc.so alone. No program start in it.
needed=$(echo "$dynamic" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p')
[ "$needed" = "libc.so" ] || { echo "build-taajui-so: $SONAME needs \"$needed\", not libc.so alone" >&2; exit 1; }
echo "$dynamic" | grep -q "(SONAME).*\[$SONAME\]" || { echo "build-taajui-so: $SONAME has no SONAME $SONAME" >&2; exit 1; }
if echo "$symbols" | grep -q __taaj_program_array; then
    echo "build-taajui-so: $SONAME defines __taaj_program_array (a program's start)" >&2
    exit 1
fi
# Only the relocations imaged takes: no text relocations, no copies.
if echo "$relocations" | grep -E 'R_(X86_64|AARCH64)_(COPY|IRELATIVE|IRELATIV)'; then
    echo "build-taajui-so: $SONAME has relocations imaged refuses" >&2
    exit 1
fi
if echo "$dynamic" | grep -q TEXTREL; then
    echo "build-taajui-so: $SONAME has text relocations" >&2
    exit 1
fi
mv -f "$OUT/$SONAME.new" "$OUT/$SONAME"
echo "  $SONAME: $(echo "$exported" | wc -l) names, $(wc -c < "$OUT/$SONAME") bytes"

echo "  CC      notes.c (linked with $SONAME and libc.so, $ARCH)"
# shellcheck disable=SC2086
clang $PIE_FLAGS -c taajui/c/notes.c -o "$OUT/dynamic/notes.o"
# shellcheck disable=SC2086
ld.lld -pie -z now -nostdlib --gc-sections -s -T user/user.ld $PROGRAM_PAGES \
    "$OUT/dynamic/notes.o" "$OUT/libc_nonshared.a" "$OUT/$SONAME" "$OUT/libc.so" -o "$OUT/dynamic/notes"
dynamic=$("$LLVM_READELF" -d "$OUT/dynamic/notes")
relocations=$("$LLVM_READELF" -r "$OUT/dynamic/notes")
needed=$(echo "$dynamic" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p' | tr '\n' ' ')
[ "$needed" = "$SONAME libc.so " ] || { echo "build-taajui-so: notes needs \"$needed\"" >&2; exit 1; }
# A program's copy relocations (a library's data copied into the
# program) imaged refuses too; nor text relocations.
if echo "$relocations" | grep -E 'R_(X86_64|AARCH64)_(COPY|IRELATIVE|IRELATIV)'; then
    echo "build-taajui-so: notes has relocations imaged refuses" >&2
    exit 1
fi
if echo "$dynamic" | grep -q TEXTREL; then
    echo "build-taajui-so: notes has text relocations" >&2
    exit 1
fi
echo "  notes: $(wc -c < "$OUT/dynamic/notes") bytes (static: $(wc -c < "$OUT/notes" 2>/dev/null || echo '?'))"
