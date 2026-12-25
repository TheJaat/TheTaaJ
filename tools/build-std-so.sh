#!/bin/sh
# build-std-so.sh - Rust's std as a shared library for TheTaaJ (K216
# step 7, k216-shared-7), and a sysroot that programs built
# -C prefer-dynamic link against.
#
#   usage: build-std-so.sh ARCH OUT LINKDIR
#
#   ARCH     x86_64 or aarch64
#   OUT      where to build (build/rust-taaj/std-so/ARCH): leaves
#              OUT/libstd-HASH.so   the library, as /system/lib has it
#              OUT/sysroot/         lib/rustlib/ARCH-unknown-taaj/lib: the
#                                   library, its metadata and the rlibs of
#                                   what it is made of (core, alloc, ...)
#              OUT/name             its file name, libstd-HASH.so
#   LINKDIR  libc.so, libunwind.so, libc_nonshared.a and library_note.o
#            (and empty libm.a, librt.a, ... - all of them are libc.so):
#            what the library and the programs link with
#
# Rust has no stable ABI: a program built -C prefer-dynamic works only
# with the very std build it was compiled against - the same compiler,
# the same std sources and patches, the same target and flags. A program
# run with another std would call functions whose layouts and meanings
# differ, and nothing would say so. So that never happens on TheTaaJ:
#
#   - HASH is the SHA-256 (16 hex digits) of everything the build
#     depends on: the patched toolchain's stamp (tools/build-std.sh: std's
#     and libc's patches, the targets, libc's headers), `rustc -vV`, the
#     dynamic target (ports/rust/dynamic/ARCH-unknown-taaj.json), this
#     script and std-shims.c. It is the library's SONAME, and so every program's
#     DT_NEEDED: imaged finds a library in /system/lib by that name and
#     nowhere else, so a program built against another std is refused
#     ("its library libstd-....so is not in /system/lib"), never linked
#     with the wrong one. Two std builds can be installed side by side.
#   - -C metadata=taaj-HASH: every Rust symbol's mangled name carries a
#     hash of its crate's metadata, so even a library renamed by hand
#     would leave a mismatched program's symbols unresolved - imaged
#     refuses a missing symbol too.
#
# std is built from the patched sources build-std.sh makes (host-tools/
# rust-taaj), but by cargo in the library's own workspace, not by
# -Zbuild-std: build-std makes std an rlib only, whatever its Cargo.toml
# says (crate-type = ["dylib", "rlib"]). The workspace is used from a
# copy in OUT (hard links, and a Cargo.lock of its own): cargo writes the
# lock file (the libc crate is the patched one), and host-tools/rust-taaj
# is shared by every tree on the machine.
set -eu
ARCH=$1
OUT=$2
LINKDIR=$(cd "$3" && pwd)
ROOT=$(cd "$(dirname "$0")/.." && pwd)
RUST_TAAJ=$ROOT/host-tools/rust-taaj
TARGET=$ROOT/ports/rust/dynamic/$ARCH-unknown-taaj.json
case $ARCH in
    x86_64|aarch64) ;;
    *) echo "build-std-so: no such CPU: $ARCH" >&2; exit 2 ;;
esac
[ -f "$RUST_TAAJ/.taaj-stamp" ] || { echo "build-std-so: no $RUST_TAAJ (make rust-std)" >&2; exit 1; }
for file in libc.so libunwind.so libc_nonshared.a library_note.o; do
    [ -e "$LINKDIR/$file" ] || { echo "build-std-so: no $LINKDIR/$file" >&2; exit 1; }
done
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)

HASH=$({ cat "$RUST_TAAJ/.taaj-stamp"; "$RUST_TAAJ/bin/rustc" -vV; cat "$TARGET" "$0" "$ROOT/ports/rust/dynamic/std-shims.c"; } | sha256sum | cut -c1-16)
NAME=libstd-$HASH.so
SYSLIB=$OUT/sysroot/lib/rustlib/$ARCH-unknown-taaj/lib
if [ -f "$OUT/$NAME" ] && [ -f "$OUT/name" ] && [ "$(cat "$OUT/name")" = "$NAME" ] && [ -f "$SYSLIB/$NAME" ] &&
    [ -z "$(find -H "$LINKDIR/libc.so" "$LINKDIR/libunwind.so" -newer "$OUT/$NAME" -print -quit)" ]; then
    echo "  $NAME ($ARCH) is up to date"
    exit 0
fi
echo "Building Rust's std as $NAME ($ARCH)..."

# The workspace, copied: hard links, but the lock file a file of its own.
WORK=$OUT/work
rm -rf "$WORK"
mkdir -p "$WORK"
cp -al "$RUST_TAAJ/lib/rustlib/src/rust/library" "$WORK/library"
rm "$WORK/library/Cargo.lock"
cp "$RUST_TAAJ/lib/rustlib/src/rust/library/Cargo.lock" "$WORK/library/Cargo.lock"

# What std calls and libc.so lacks (ports/rust/dynamic/std-shims.c says
# why): in the library, hidden.
case $ARCH in
    x86_64) SHIM_FLAGS="--target=x86_64-unknown-none-elf -mno-red-zone" ;;
    aarch64) SHIM_FLAGS="--target=aarch64-unknown-none-elf" ;;
esac
# shellcheck disable=SC2086 # flags are words
clang $SHIM_FLAGS -O2 -fPIC -ffreestanding -Wall -Wextra -Werror -c "$ROOT/ports/rust/dynamic/std-shims.c" -o "$WORK/std-shims.o"

# std, with the features a program's -Zbuild-std gives it (panic-unwind,
# backtrace). The link: libc.so and libunwind.so from LINKDIR (-lunwind:
# the unwind crate names no library on TheTaaJ, as for rusthello), the
# library's float-ABI note (the target's post-link-objects), and HASH as
# its SONAME - after rustc's own -soname, so it wins. --cap-lints allow:
# std's own warnings (one in its TheTaaJ patch) are not this build's -
# -Zbuild-std compiles std as a dependency, which caps them the same way.
RUSTC_BOOTSTRAP=1 RUSTC="$RUST_TAAJ/bin/rustc" \
    RUSTFLAGS="-L $LINKDIR -C link-arg=-lunwind -C link-arg=$WORK/std-shims.o -C link-arg=-soname=$NAME -C metadata=taaj-$HASH -Zforce-unstable-if-unmarked --cap-lints allow" \
    "$RUST_TAAJ/bin/cargo" build -q --offline --release -Zjson-target-spec \
    --manifest-path "$WORK/library/Cargo.toml" -p std --features panic-unwind,backtrace \
    --config "source.crates-io.replace-with='vendored'" --config "source.vendored.directory='$WORK/library/vendor'" \
    --target "$TARGET" --target-dir "$WORK/target"
RELEASE=$WORK/target/$ARCH-unknown-taaj/release

# The sysroot: the library and its metadata under HASH's name, and the
# rlibs of the crates in it - rustc reads their metadata when it
# compiles a program, and links nothing of them again (they are in the
# library). Not libstd.rlib: with it, a program could be linked with a
# static std by mistake; without it, only with this library.
rm -rf "$OUT/sysroot"
mkdir -p "$SYSLIB"
find "$RELEASE/build" -path '*/out/*' \( -name '*.rlib' -o -name '*.rmeta' \) ! -name 'libstd.rlib' ! -name 'libstd.rmeta' \
    -exec cp {} "$SYSLIB/" \;
cp "$RELEASE/libstd.so" "$SYSLIB/$NAME"
std_rmeta=$(find "$RELEASE/build" -path '*/out/libstd.rmeta' | head -1)
[ -n "$std_rmeta" ] || { echo "build-std-so: no libstd.rmeta in $RELEASE/build" >&2; exit 1; }
cp "$std_rmeta" "$SYSLIB/libstd-$HASH.rmeta"

# Its name, its libraries, nothing of a program's start.
NM=${LLVM_NM:-llvm-nm}
READELF=${LLVM_READELF:-llvm-readelf}
"$READELF" -d "$SYSLIB/$NAME" | grep -q "Library soname: \[$NAME\]" ||
    { echo "build-std-so: $NAME's SONAME is not $NAME" >&2; exit 1; }
for need in libc.so libunwind.so; do
    "$READELF" -d "$SYSLIB/$NAME" | grep -q "Shared library: \[$need\]" ||
        { echo "build-std-so: $NAME does not need $need" >&2; exit 1; }
done
if "$NM" -D --defined-only "$SYSLIB/$NAME" | grep -q ' __taaj_program_array$'; then
    echo "build-std-so: $NAME took a program's start" >&2
    exit 1
fi
# What /system/lib gets: stripped. The metadata (.rustc) is for
# compiling against it, on the host.
"${LLVM_OBJCOPY:-llvm-objcopy}" --strip-all --remove-section=.rustc "$SYSLIB/$NAME" "$OUT/$NAME.new"
mv -f "$OUT/$NAME.new" "$OUT/$NAME"
for old in "$OUT"/libstd-*.so; do
    [ "$old" = "$OUT/$NAME" ] || rm -f "$old"
done
echo "$NAME" > "$OUT/name"
rm -rf "$WORK"
echo "  $NAME ($ARCH): $(wc -c < "$OUT/$NAME") bytes"
