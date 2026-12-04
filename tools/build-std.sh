#!/bin/sh
# build-std.sh - Rust's std for TheTaaJ (J15): a copy of the pinned
# nightly toolchain whose std knows `target_os = "taaj"`, in
# host-tools/rust-taaj (git ignores it). Programs are then built with it
# and -Zbuild-std for ports/rust/{x86_64,aarch64}-unknown-taaj.json.
#
#   usage: build-std.sh
#
# What it does, from the toolchain as rustup installed it (nothing is
# downloaded):
#   1. the toolchain hard-linked into host-tools/rust-taaj - rustup's
#      files are never written - and its library/ sources copied, to
#      be changed;
#   2. std patched (ports/rust/std-taaj.patch): std::os::taaj, and
#      TheTaaJ added where std chooses a system's way - posix_spawn, the
#      monotonic condition clock, getrandom, st_mtim, __errno_location;
#   3. the `libc` crate std depends on (0.2.191, the nightly's vendored
#      copy) patched (ports/rust/libc-taaj.patch) and its TheTaaJ module
#      written from libc/include by tools/rust-libc-taaj.py
#      (ports/rust/libc-taaj.manifest) - every structure's layout
#      checked against clang's when the crate is built;
#   4. std's workspace told to use that crate ([patch.crates-io]).
#
# It does all of it again only when one of its inputs changed (a stamp
# of them in host-tools/rust-taaj/.taaj-stamp), and then says so: a
# program's build directory must then be emptied, as -Zbuild-std does
# not see std's sources change.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
NIGHTLY=nightly-2026-11-25
SOURCE=$(rustup run "$NIGHTLY" rustc --print sysroot 2>/dev/null) || {
    echo "build-std: the toolchain $NIGHTLY is not installed (rustup toolchain install $NIGHTLY --component rust-src)" >&2
    exit 1
}
[ -d "$SOURCE/lib/rustlib/src/rust/library" ] || {
    echo "build-std: $NIGHTLY has no rust-src (rustup component add rust-src --toolchain $NIGHTLY)" >&2
    exit 1
}
DEST=$ROOT/host-tools/rust-taaj
LIB=$DEST/lib/rustlib/src/rust/library
PORT=$ROOT/ports/rust

# The targets too: std is built for them, and a changed one (J16's panic
# strategy) must not find a std built for the old.
stamp=$(cat "$PORT/std-taaj.patch" "$PORT/libc-taaj.patch" "$PORT/libc-taaj.manifest" \
            "$PORT/x86_64-unknown-taaj.json" "$PORT/aarch64-unknown-taaj.json" \
            "$ROOT/tools/rust-libc-taaj.py" "$0" $(find "$ROOT/libc/include" -name '*.h' | sort) |
        sha256sum | cut -d' ' -f1)
if [ -f "$DEST/.taaj-stamp" ] && [ "$(cat "$DEST/.taaj-stamp")" = "$stamp" ]; then
    exit 0
fi

echo "build-std: making the TheTaaJ toolchain in $DEST..."
rm -rf "$DEST"
mkdir -p "$ROOT/host-tools"
cp -al "$SOURCE" "$DEST"
rm -rf "$LIB"
cp -a "$SOURCE/lib/rustlib/src/rust/library" "$LIB"

patch -p1 -s -d "$LIB" < "$PORT/std-taaj.patch"

vendored=$(ls -d "$LIB"/vendor/libc-0.2.191 2>/dev/null) || {
    echo "build-std: no libc-0.2.191 in $NIGHTLY's vendored crates" >&2
    exit 1
}
cp -a "$vendored" "$LIB/taaj-libc"
rm -f "$LIB/taaj-libc/.cargo-checksum.json"
patch -p1 -s -d "$LIB/taaj-libc" < "$PORT/libc-taaj.patch"
mkdir -p "$LIB/taaj-libc/src/unix/taaj"
python3 "$ROOT/tools/rust-libc-taaj.py" "$PORT/libc-taaj.manifest" "$LIB/taaj-libc/src/unix/taaj/mod.rs"

# The line goes at the end, under the file's last section - which must be
# [patch.crates-io], or it would land under another.
[ "$(grep '^\[' "$LIB/Cargo.toml" | tail -n 1)" = "[patch.crates-io]" ] || {
    echo "build-std: library/Cargo.toml's last section is not [patch.crates-io]" >&2
    exit 1
}
printf "# TheTaaJ (J15): the libc crate with TheTaaJ's own module.\nlibc = { path = 'taaj-libc' }\n" >> "$LIB/Cargo.toml"

echo "$stamp" > "$DEST/.taaj-stamp"
echo "build-std: the TheTaaJ toolchain is $DEST (std and libc patched; empty the programs' build directories)"
