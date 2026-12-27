#!/bin/sh
# build-rustc.sh - rustc 1.100.0 for TheTaaJ (J21, Era 9's R4): Rust's
# own compiler, from its source release, with TheTaaJ a target built
# into it (x86_64-unknown-taaj, aarch64-unknown-taaj), built by Rust's
# own bootstrap (x.py) to run on TheTaaJ.
#
#   usage: build-rustc.sh              the tree only: unpacked, patched
#          build-rustc.sh x86_64       and rustc for x86_64 TheTaaJ:
#                                      host-tools/rustc-1.100.0/build/
#                                      x86_64-unknown-taaj/stage2/bin/rustc
#          build-rustc.sh aarch64      rustc for AArch64 TheTaaJ
#                                      (rustc-aarch64-1): .../build/
#                                      aarch64-unknown-taaj/stage2/bin/rustc
#          build-rustc.sh check-libs [ARCH]  0 if that rustc is linked with
#                                      this build's libraries (below)
#          build-rustc.sh std ARCH     std for ARCH-unknown-taaj alone,
#                                      kept as below (both do that too)
#
# std for each target is kept in build/taaj-sysroot/ARCH-unknown-taaj
# (lib/rustlib/ARCH-unknown-taaj/lib: the files x.py's std stamp names,
# and the stamp as libstd-stamp), where cargo's build and the tests take
# it. Not from x.py's stage 1 sysroot: x.py builds the stage 1 compiler
# one way for a library and another for a stage 2 compiler (step d
# below compiles it again, and the next step a compiles it back), and
# each time it clears every target's std there, building again only the
# one asked for - with two targets, each build took the other's std away
# (rustc-aarch64-1). The host's own std goes too, which cargo's build
# scripts need (tools/build-cargo.sh): step a builds it with the target's,
# so whichever of these ran last, it is there.
#          build-rustc.sh x.py ARGS... x.py run in the tree with ARGS
#
# It needs this checkout's LLVM 23 for the host (make host-llvm) and its
# C library and C++ library for TheTaaJ (make cxx64, or cxx-aarch64 and
# cprogs-aarch64 for AArch64): the C and C++ a few of rustc's crates and
# LLVM are compiled with, and what rustc is linked with. Both CPUs share
# the tree, the host's LLVM and stage 1 compiler; each has its own std,
# LLVM for TheTaaJ, libraries and stage 2.
#
# The tree is host-tools/rustc-1.100.0 (git ignores host-tools):
#   1. the source release, rustc-1.100.0-src.tar.xz, downloaded once
#      into host-tools and checked against its SHA-256 (the one
#      static.rust-lang.org publishes beside it), unpacked;
#   2. patched (ports/rustc/rustc-taaj.patch): TheTaaJ's targets in
#      rustc_target (Os::Taaj, base/taaj.rs - the same settings as
#      ports/rust/*.json), std's TheTaaJ (as ports/rust/std-taaj.patch
#      for the nightly, and std's unwind crate linking libunwind),
#      rustc's own few places (rustc_session's dll_path: the program's
#      own file; rustc_driver an rlib too, rustc one static program),
#      bootstrap's (the targets new to stage 0; lld, libc++, no rpath),
#      and the vendored crates rustc needs that did not know TheTaaJ
#      (getrandom, tempfile, libloading, ctrlc) - their
#      .cargo-checksum.json then made to agree
#      (tools/rustc-vendor-checksums.py);
#   3. Rust's LLVM fork given TheTaaJ's changes (ports/rustc/
#      llvm-taaj.patch: the same as ports/llvm's to LLVM 23.1.5);
#   4. the libc crate the compiler and std use (0.2.189, the release's
#      vendored copy) patched (ports/rust/libc-taaj.patch) and given its
#      TheTaaJ module, written from libc/include by
#      tools/rust-libc-taaj.py, as std-1 does it (J15); and, for
#      rustc's build alone (ports/rustc/libc-rustc.patch), "taaj" among
#      the crate's own check-cfg names - the stage 0 compiler does not
#      know it - and upstream's lints cargo caps for the registry's copy
#      but not for one from a path;
#   5. ports/rustc/bootstrap.toml as its configuration, and taaj-bin/: C
#      and C++ for TheTaaJ over this checkout's LLVM 23 and C++ library
#      (ports/rustc/*.in), and an llvm-config for LLVM for TheTaaJ - each
#      for x86_64 and for AArch64.
#
# The tree is made again only when one of its inputs changed (a stamp in
# host-tools/rustc-1.100.0/.taaj-stamp); x.py's own build/ goes with it,
# so a changed patch never meets objects built without it.
#
# rustc for x86_64 TheTaaJ (build-rustc.sh x86_64; for AArch64 the same,
# its own flags and libraries, and the host's LLVM of a. built once):
#   a. x.py builds Rust's LLVM for the host (the fork rustc 1.100.0 is
#      built with: what TheTaaJ's rustc writes must be what the host's
#      rustup 1.100.0 writes, byte for byte - R4), a stage 1 compiler
#      and std for x86_64-unknown-taaj;
#   b. tools/build-llvm.py builds the LLVM libraries rustc needs (the
#      host's llvm-config names them) for TheTaaJ, from the same fork,
#      as J14 builds LLVM - not CMake, which knows no TheTaaJ - and they
#      are laid out in build/x86_64-unknown-taaj/llvm, where rustc's
#      build looks for a cross-built LLVM (the host's paths, its triple
#      replaced);
#   c. taaj-lib/x86_64: TheTaaJ's libc.a, libc++.a and libunwind.a, and
#      the C++ linker script (user/cxx.ld), what rustc is linked with;
#      libc.so, libunwind.so, libc_nonshared.a and library_note.o, what
#      the compiler's proc-macros for the target are linked with;
#   d. x.py builds the stage 2 compiler for x86_64-unknown-taaj.
# Libraries for TheTaaJ are built with --warnings warn: std and
# rustc_driver are dylibs too, and a target without dynamic libraries
# says it drops that ("dropping unsupported crate type"), which the
# build's denied warnings would otherwise stop at. Any other warning is
# a fault, and stops this script.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VERSION=1.100.0
SHA256=90dab90b8084eb57c35ae2b1d0b70c8e5138ace6023b22c60a5a400f586f63b2
# The commit of rust-lang/llvm-project that is the release's src/llvm-project
# (rust-lang/rust 1.100.0's submodule; the release's tarball does not say
# it). LLVM writes it, after its version, into what it makes (a bitcode
# module's symbol table): rustup's rustc 1.100.0 says this one, and rustc
# for TheTaaJ must say the same to give the same bytes.
LLVM_REVISION=0a5579eb649d3634a9c30ac873300cc2944fa070
LLVM_REPOSITORY=https://github.com/rust-lang/llvm-project.git
LLVM_VERSION_SUFFIX=-rust-$VERSION-stable
TARBALL=$ROOT/host-tools/rustc-$VERSION-src.tar.xz
DEST=$ROOT/host-tools/rustc-$VERSION
PORT=$ROOT/ports/rustc
HOST_LLVM=$ROOT/host-tools/llvm-23.1.5

# The libraries rustc for TheTaaJ is linked with (step c), as one hash.
# x.py's cargo is given them only by -L, and cargo does not see such a
# library change: a new libc.a (hardfloat-1 built its Rust half hard
# float) would have left rustc linked with the old one, silently. So the
# hash rustc was linked with is kept beside it (linked_with), a different
# one makes step d link rustc again, and `check-libs` (rustc64-test, the
# Makefile) refuses a rustc linked with other libraries than the build's.
# One record for each CPU: they share the tree.
linked_with() { echo "$DEST/build/taaj-rustc-linked-with-$1"; }
libs_hash() { # ARCH
    case $1 in x86_64) libc=$ROOT/build/c/libc.a ;; *) libc=$ROOT/build/c-$1/libc.a ;; esac
    cat "$libc" "$ROOT/build/cxx/$1/libc++.a" "$ROOT/build/cxx/$1"/obj/unwind/*.o | sha256sum | cut -d' ' -f1
}
if [ "${1:-}" = check-libs ]; then
    arch=${2:-x86_64}
    record=$(linked_with "$arch")
    [ -f "$record" ] && [ "$(cat "$record")" = "$(libs_hash "$arch")" ] && exit 0
    case $arch in x86_64) again=rustc64 ;; *) again=rustc-$arch ;; esac
    echo "build-rustc: $DEST/build/$arch-unknown-taaj/stage2/bin/rustc was not linked with this build's libc.a, libc++.a and libunwind (no record, or another hash in $record): make $again links it again" >&2
    exit 1
fi

mkdir -p "$ROOT/host-tools"
if [ ! -f "$TARBALL" ]; then
    echo "build-rustc: downloading rustc-$VERSION-src.tar.xz (260 MB)..."
    curl -sSfL -o "$TARBALL.part" "https://static.rust-lang.org/dist/rustc-$VERSION-src.tar.xz" \
        || { echo "build-rustc: the download failed" >&2; exit 1; }
    mv "$TARBALL.part" "$TARBALL"
fi
echo "$SHA256  $TARBALL" | sha256sum -c --quiet - \
    || { echo "build-rustc: $TARBALL is not rustc $VERSION's source (its SHA-256 differs); remove it to download again" >&2; exit 1; }

stamp=$(cat "$PORT/rustc-taaj.patch" "$PORT/llvm-taaj.patch" "$PORT/bootstrap.toml" "$PORT/libc-rustc.patch" "$PORT"/*.in \
            "$ROOT/ports/rust/libc-taaj.patch" "$ROOT/tools/rustc-vendor-checksums.py" \
            "$ROOT/ports/rust/libc-taaj.manifest" "$ROOT/tools/rust-libc-taaj.py" "$0" \
            $(find "$ROOT/libc/include" -name '*.h' | sort) | sha256sum | cut -d' ' -f1)
if [ ! -f "$DEST/.taaj-stamp" ] || [ "$(cat "$DEST/.taaj-stamp")" != "$stamp" ]; then
    echo "build-rustc: making the tree in $DEST..."
    rm -rf "$DEST"
    mkdir -p "$DEST"
    tar -xJf "$TARBALL" -C "$DEST" --strip-components=1
    patch -p1 -s -d "$DEST" < "$PORT/rustc-taaj.patch"
    # The vendored crates the patch changed (vendor/<crate>/...): their
    # .cargo-checksum.json says the new files' SHA-256, or cargo refuses
    # them (the patch leaves those files out).
    python3 "$ROOT/tools/rustc-vendor-checksums.py" \
        $(sed -n 's|^+++ b/vendor/\([^/]*\)/.*|\1|p' "$PORT/rustc-taaj.patch" | sort -u | sed "s|^|$DEST/vendor/|") > /dev/null
    patch -p1 -s -d "$DEST/src/llvm-project/llvm" < "$PORT/llvm-taaj.patch"
    cp -a "$DEST/vendor/libc-0.2.189" "$DEST/taaj-libc"
    rm -f "$DEST/taaj-libc/.cargo-checksum.json"
    patch -p1 -s -d "$DEST/taaj-libc" < "$ROOT/ports/rust/libc-taaj.patch"
    patch -p1 -s -d "$DEST/taaj-libc" < "$PORT/libc-rustc.patch"
    mkdir -p "$DEST/taaj-libc/src/unix/taaj"
    python3 "$ROOT/tools/rust-libc-taaj.py" "$ROOT/ports/rust/libc-taaj.manifest" "$DEST/taaj-libc/src/unix/taaj/mod.rs"
    # C and C++ for TheTaaJ, and the llvm-config for its LLVM.
    mkdir -p "$DEST/taaj-bin"
    # The targets' linker (bootstrap.toml): lld, a library's link without
    # the static program's script (ports/rustc/taaj-ld.in). Named lld, in
    # a directory of its own: rustc takes the linker's flavor from its
    # name, and gives lld its -flavor gnu, as for lld itself.
    mkdir -p "$DEST/taaj-ld"
    sed "s|@ROOT@|$ROOT|g" "$PORT/taaj-ld.in" > "$DEST/taaj-ld/lld"
    chmod +x "$DEST/taaj-ld/lld"
    for arch in x86_64 aarch64; do
        for tool in $arch-taaj-cc $arch-taaj-c++; do
            sed "s|@ROOT@|$ROOT|g" "$PORT/$tool.in" > "$DEST/taaj-bin/$tool"
            chmod +x "$DEST/taaj-bin/$tool"
        done
        sed -e "s|@HOST_CONFIG@|$DEST/build/x86_64-unknown-linux-gnu/llvm/bin/llvm-config|" \
            -e "s|@LLVM_OUT@|$DEST/build/taaj-llvm/$arch|" -e "s|@PROJECT@|$DEST/src/llvm-project|" \
            -e "s|@CXX_LIB@|$DEST/taaj-lib/$arch|" "$PORT/llvm-config-taaj.in" > "$DEST/taaj-bin/llvm-config-$arch"
        chmod +x "$DEST/taaj-bin/llvm-config-$arch"
    done
    sed -e "s|@ROOT@|$ROOT|g" -e "s|@DEST@|$DEST|g" -e "s|@LLVM_REVISION@|$LLVM_REVISION|g" \
        -e "s|@LLVM_REPOSITORY@|$LLVM_REPOSITORY|g" "$PORT/bootstrap.toml" > "$DEST/bootstrap.toml"
    echo "$stamp" > "$DEST/.taaj-stamp"
fi

[ $# -eq 0 ] && exit 0
# The host's compilers are the system's (cc, c++), as they were when this
# was made to work: the cc crate would take others from the caller's
# environment (HOST_CXX from ~/opt/llvm-18.1.3/env.sh gave LLVM's CMake a
# clang for C++ and gcc for C, and clang's warning flags then broke gcc).
unset CC CXX CFLAGS CXXFLAGS CPPFLAGS LDFLAGS HOST_CC HOST_CXX HOST_CFLAGS HOST_CXXFLAGS \
      CC_x86_64_unknown_linux_gnu CXX_x86_64_unknown_linux_gnu
# Nor make's jobserver, when this runs under make -j (make test64):
# x.py gives cargo its own -j, and cargo, seeing a jobserver in
# MAKEFLAGS too, warns that it ignores one of them - a warning, which
# stops the build. x.py decides its own jobs (nice 19, as make runs it).
unset MAKEFLAGS MFLAGS MAKELEVEL CARGO_MAKEFLAGS
# x.py's jobs - its cargo, and the make that builds Rust's LLVM - and
# build-llvm.py's: RUSTC_JOBS, 4 unless said. One a CPU (24 on
# TheJat-WSL) ran 23 compiles of LLVM at once, 13 GB of the 15 the WSL
# machine has, beside the rest of make test64, and the machine ran out of
# memory (2026-12-05, the night test's second try).
JOBS=${RUSTC_JOBS:-4}

cd "$DEST"
if [ "$1" = x.py ]; then
    shift
    exec env -u CC_x86_64-unknown-linux-gnu -u CXX_x86_64-unknown-linux-gnu ./x.py "$@"
fi
STD_ONLY=
if [ "$1" = std ]; then
    STD_ONLY=1
    shift
fi
ARCH=${1:-}
case $ARCH in
x86_64)
    LIBC=$ROOT/build/c/libc.a
    MAKES="host-llvm cxx64 cxx-shared64"
    # As the Makefile's TAAJ_LLVM_CXXFLAGS and TAAJ_LLVM_CFLAGS.
    CPU_FLAGS="--target=x86_64-unknown-none-elf -mno-red-zone"
    ;;
aarch64)
    LIBC=$ROOT/build/c-aarch64/libc.a
    MAKES="host-llvm cprogs-aarch64 cxx-aarch64 cxx-shared-aarch64"
    # As TAAJ_A64_LLVM_CXXFLAGS and TAAJ_A64_LLVM_CFLAGS.
    CPU_FLAGS="--target=aarch64-unknown-none-elf"
    ;;
*)
    echo "usage: build-rustc.sh [x86_64 | aarch64 | std ARCH | check-libs [ARCH] | x.py ARGS...]" >&2
    exit 2
    ;;
esac
TARGET=$ARCH-unknown-taaj
CXX_DIR=$ROOT/build/cxx/$ARCH
for need in "$HOST_LLVM/bin/clang" "$LIBC" "$CXX_DIR/libc++.a" "$(dirname "$LIBC")/libc.so" "$(dirname "$LIBC")/libc_nonshared.a" \
            "$(dirname "$LIBC")/pic/library_note.o" "$CXX_DIR/shared/libunwind.so"; do
    [ -e "$need" ] || { echo "build-rustc: no $need (make $MAKES first)" >&2; exit 1; }
done

# xpy LOG ARGS...: x.py, its output in LOG; any warning but the
# dropped dylib one is a fault. Each target has its own logs
# (taaj-step-X-TARGET.log): test64 builds both targets at once in one
# tree, x.py's lock takes them in turn, and with one shared log the
# x86_64 build read aarch64's dylib warning as its own fault (m4-all-1's
# first test64, journal NNN-m4-all-1).
xpy() {
    log=$1
    shift
    mkdir -p "$(dirname "$log")"   # x.py makes build/ only once it runs
    env -u CC_x86_64-unknown-linux-gnu -u CXX_x86_64-unknown-linux-gnu ./x.py -j "$JOBS" "$@" > "$log" 2>&1 || { tail -30 "$log" >&2; echo "build-rustc: x.py $* failed (all of it: $log)" >&2; exit 1; }
    if grep -E '^warning' "$log" | grep -v "dropping unsupported crate type .dylib. for target .$TARGET." \
        | grep -v 'generated [0-9]* warning' | grep -q .; then
        grep -n -A6 '^warning' "$log" | grep -v "dropping unsupported" >&2
        echo "build-rustc: x.py $* warned (all of it: $log)" >&2
        exit 1
    fi
}

# keep_std: std for TARGET, as x.py's stage 1 sysroot has it now, into
# build/taaj-sysroot/TARGET (above): the files its stamp names.
keep_std() {
    stamp=build/x86_64-unknown-linux-gnu/stage1-std/$TARGET/dist/.libstd-stamp
    from=build/x86_64-unknown-linux-gnu/stage1/lib/rustlib/$TARGET/lib
    kept=build/taaj-sysroot/$TARGET
    [ -f "$stamp" ] || { echo "build-rustc: no $stamp" >&2; exit 1; }
    rm -rf "$kept"
    mkdir -p "$kept/lib/rustlib/$TARGET/lib"
    for name in $(tr '\0' '\n' < "$stamp" | sed -n 's|^t.*/\(lib[^/]*\.r[a-z]*\)$|\1|p' | sort -u); do
        cp "$from/$name" "$kept/lib/rustlib/$TARGET/lib/" || { echo "build-rustc: no $from/$name" >&2; exit 1; }
    done
    cp "$stamp" "$kept/libstd-stamp"
    echo "build-rustc: std for $TARGET kept in $DEST/$kept ($(ls "$kept/lib/rustlib/$TARGET/lib" | wc -l) files)"
}

# a. The host's LLVM (the fork), stage 1, std for TheTaaJ.
echo "build-rustc: stage 1 and std for $TARGET (and Rust's LLVM for the host, the first time: an hour or so)..."
xpy build/taaj-step-a-$TARGET.log build --stage 1 library --target "$TARGET,x86_64-unknown-linux-gnu" --warnings warn
if [ -n "$STD_ONLY" ]; then
    keep_std
    exit 0
fi

# b. LLVM's libraries for TheTaaJ, where rustc's build looks for them.
CONFIG=build/x86_64-unknown-linux-gnu/llvm/bin/llvm-config
LIBRARIES=$("$CONFIG" --link-static --libs ipo bitreader bitwriter linker asmparser lto coverage instrumentation x86 aarch64 \
            | tr ' ' '\n' | sed -n 's/^-lLLVM/lib:/p')
echo "build-rustc: rustc's LLVM for $TARGET ($(echo "$LIBRARIES" | wc -l) libraries)..."
PATH=$HOST_LLVM/bin:$PATH LLVM_PROJECT=$DEST/src/llvm-project LLVM_VERSION_SUFFIX=$LLVM_VERSION_SUFFIX \
    LLVM_REVISION=$LLVM_REVISION LLVM_REPOSITORY=$LLVM_REPOSITORY LLVM_ENABLE_THREADS=1 LLVM_JOBS=$JOBS LLVM_TBLGEN=$DEST/build/x86_64-unknown-linux-gnu/llvm/bin/llvm-tblgen \
    LLVM_AR=$HOST_LLVM/bin/llvm-ar python3 "$ROOT/tools/build-llvm.py" "$ARCH" "$DEST/build/taaj-llvm/$ARCH" \
    "$CPU_FLAGS -std=c++17 -O2 -fno-stack-protector -fno-pic -nostdlibinc -D__TAAJ__ -ffunction-sections -fdata-sections -fno-rtti -fno-exceptions -w -nostdinc++ -isystem $CXX_DIR/include/c++/v1 -isystem $CXX_DIR/include -isystem $ROOT/libc/include" \
    "$CPU_FLAGS -std=c11 -O2 -fno-stack-protector -fno-pic -nostdlibinc -isystem $ROOT/libc/include -w" \
    $LIBRARIES > build/taaj-step-b-$TARGET.log 2>&1 || { tail -30 build/taaj-step-b-$TARGET.log >&2; echo "build-rustc: LLVM for $TARGET did not build" >&2; exit 1; }
LAID=build/$TARGET/llvm
rm -rf "$LAID"
mkdir -p "$LAID/include"
cp -a src/llvm-project/llvm/include/llvm src/llvm-project/llvm/include/llvm-c "$LAID/include/"
(cd "build/taaj-llvm/$ARCH/gen/include" && tar -cf - --exclude='*.d' .) | (cd "$LAID/include" && tar -xf -)
ln -s "$DEST/build/taaj-llvm/$ARCH/lib" "$LAID/lib"

# c. What rustc for TheTaaJ is linked with. The libc crate asks for
# libm, librt and libpthread too: all of it is in libc.a (empty ones).
# And what a proc-macro for TheTaaJ is linked with (k261-macros-2: the
# target allows dynamic libraries, and step d builds the compiler's
# proc-macros for the target too): libc.so, libunwind.so (a library
# takes those, -Bdynamic; rustc itself, -static, the .a's beside them),
# libc_nonshared.a and library_note.o, the target's post-link objects -
# which rustc looks for in its own -L directories (bootstrap.toml's
# -Lnative), and otherwise names bare: "cannot open library_note.o"
# (stack-night-2's rustc64).
LIB=taaj-lib/$ARCH
rm -rf "$LIB"
mkdir -p "$LIB"
cp "$LIBC" "$CXX_DIR/libc++.a" "$ROOT/user/cxx.ld" "$LIB/"
LIBC_DIR=$(dirname "$LIBC")
cp "$LIBC_DIR/libc.so" "$LIBC_DIR/libc_nonshared.a" "$LIBC_DIR/pic/library_note.o" "$CXX_DIR/shared/libunwind.so" "$LIB/"
# libunwind.a from the position-independent objects (obj-pic): std's
# unwind crate links it statically (-Bstatic -lunwind) into the target's
# proc-macros too, shared libraries since round2-fixes-1, where the
# non-PIC objects failed ("relocation R_X86_64_32 ... recompile with
# -fPIC", stack-night-3's rustc64); a static program takes them as well.
"$HOST_LLVM/bin/llvm-ar" rcs "$LIB/libunwind.a" "$CXX_DIR"/obj-pic/unwind/*.o
for l in m rt pthread; do "$HOST_LLVM/bin/llvm-ar" rc "$LIB/lib$l.a"; done

# d. rustc for TheTaaJ. Linked with other libraries than last time (or
# with no record of it): cargo's own linked program and its stage 2 copy
# go first, so cargo must link rustc again - it would think them fresh.
# Each is removed by its whole path under this tree.
hash=$(libs_hash "$ARCH")
LINKED_WITH=$(linked_with "$ARCH")
if [ ! -f "$LINKED_WITH" ] || [ "$(cat "$LINKED_WITH")" != "$hash" ]; then
    rm -f "$LINKED_WITH" \
          "$DEST/build/x86_64-unknown-linux-gnu/stage2-rustc/$TARGET/release/rustc-main" \
          "$DEST/build/$TARGET/stage2/bin/rustc"
fi
echo "build-rustc: rustc for $TARGET..."
xpy build/taaj-step-d-$TARGET.log build --stage 2 compiler/rustc --host "$TARGET" --target "$TARGET" --warnings warn
# Linked again, or x.py failed above: never an old rustc kept.
[ -x "$DEST/build/$TARGET/stage2/bin/rustc" ] \
    || { echo "build-rustc: x.py made no $DEST/build/$TARGET/stage2/bin/rustc" >&2; exit 1; }
echo "$hash" > "$LINKED_WITH"
keep_std
echo "build-rustc: $DEST/build/$TARGET/stage2/bin/rustc"
