#!/bin/sh
# build-rustc-dynamic.sh - rustc for TheTaaJ as a dynamic program, and
# std for it as a shared library (k261-macros-2, K261's proc-macros; for
# AArch64 since k261-rest-1).
#
#   usage: build-rustc-dynamic.sh [x86_64 | aarch64]    (x86_64 if none)
#
# A proc-macro is a library rustc loads into itself (dlopen), and a
# static program cannot load anything: rustc must be linked with
# /system/lib's libc.so, libunwind.so and libc++.so (one C library, one
# unwinder, one C++ library in the process), its own std and LLVM inside
# it as upstream's are. A proc-macro has std inside it (rustc links a
# macro's std statically unless -C prefer-dynamic; then it would need
# the sysroot's libstd-HASH.so, built here too) - a second std in
# rustc's process, as upstream (the k261-macros-1 journal says why that
# is sound) - and needs libc.so and libunwind.so; the macro is unsigned,
# loaded through build-code (imaged's LoadFile, the user's option A).
#
# The tree is build-rustc.sh's (host-tools/rustc-1.100.0, made by
# `build-rustc.sh` with no arguments: the patch's taaj targets allow
# dynamic linking since k261-macros-2). This build has a directory of its
# own, build-dyn/, and a configuration of its own, bootstrap-dynamic.toml
# - build-rustc.sh's static rustc and its build/ are not touched:
#
#   a. the host's stage 1 compiler (the targets changed: all of it), std
#      for ARCH-unknown-taaj as rlibs and as libstd-HASH.so (the
#      target says crt-static = false here, so the dylib is not dropped)
#      - against the host's LLVM of build-rustc.sh's step a, read-only:
#      RUSTC_HOST_LLVM, build/x86_64-unknown-linux-gnu/llvm of this tree
#      unless said (another tree's may be named; nothing is written in it);
#   b. LLVM's libraries for TheTaaJ position-independent (build-rustc.sh's
#      are -fno-pic, for a static program), in build-dyn/taaj-llvm;
#   c. taaj-lib-dyn/ARCH: libc.so, libunwind.so, libc++.so,
#      libc_nonshared.a and library_note.o (the target's post-link
#      objects), empty libm.a, librt.a, ... (the libc crate names them:
#      all of it is libc.so);
#   d. the stage 2 compiler for ARCH-unknown-taaj, linked as a dynamic
#      program (-crt-static: rustc's DynamicPicExe, -pie).
#
# Out: build-dyn/ARCH-unknown-taaj/stage2/bin/rustc, and std in
# build-dyn/x86_64-unknown-linux-gnu/stage1/lib/rustlib/ARCH-unknown-
# taaj/lib (libstd-HASH.so beside the rlibs; std's own files are listed
# in stage1-std/ARCH-unknown-taaj/dist/.libstd-stamp). 5.4 GB of
# build-dyn with the host's LLVM reused, and about an hour on 5 jobs
# (RUSTC_JOBS). Both CPUs share build-dyn, and so the host's stage 1:
# the second costs its own std, LLVM and stage 2 only.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
DEST=$ROOT/host-tools/rustc-1.100.0
ARCH=${1:-x86_64}
case $ARCH in
# As the Makefile's TAAJ_LLVM_CXXFLAGS and TAAJ_A64_LLVM_CXXFLAGS.
x86_64) C_DIR=$ROOT/build/c CPU_FLAGS="--target=x86_64-unknown-none-elf -mno-red-zone" ;;
aarch64) C_DIR=$ROOT/build/c-aarch64 CPU_FLAGS="--target=aarch64-unknown-none-elf" ;;
*) echo "usage: build-rustc-dynamic.sh [x86_64 | aarch64]" >&2; exit 2 ;;
esac
TARGET=$ARCH-unknown-taaj
BUILD=$DEST/build-dyn
HOST_LLVM=$ROOT/host-tools/llvm-23.1.5
HOST_LLVM_BUILD=${RUSTC_HOST_LLVM:-$DEST/build/x86_64-unknown-linux-gnu/llvm}
CXX_DIR=$ROOT/build/cxx/$ARCH
JOBS=${RUSTC_JOBS:-4}
LLVM_REVISION=0a5579eb649d3634a9c30ac873300cc2944fa070
LLVM_REPOSITORY=https://github.com/rust-lang/llvm-project.git
LLVM_VERSION_SUFFIX=-rust-1.100.0-stable

[ -f "$DEST/.taaj-stamp" ] || { echo "build-rustc-dynamic: no tree (sh tools/build-rustc.sh first)" >&2; exit 1; }
grep -q 'dynamic_linking: true' "$DEST/compiler/rustc_target/src/spec/base/taaj.rs" ||
    { echo "build-rustc-dynamic: the tree's taaj target does not allow dynamic linking (an old tree: sh tools/build-rustc.sh)" >&2; exit 1; }
for need in "$HOST_LLVM_BUILD/bin/llvm-config" "$HOST_LLVM_BUILD/bin/llvm-tblgen" "$C_DIR/libc.so" "$C_DIR/libc_nonshared.a" \
            "$C_DIR/pic/library_note.o" "$CXX_DIR/shared/libc++.so" "$CXX_DIR/shared/libunwind.so"; do
    [ -e "$need" ] || { echo "build-rustc-dynamic: no $need (build-rustc.sh x86_64 for the host's LLVM; make libc-shared64 cxx-shared64, or libc-shared-aarch64 cxx-shared-aarch64)" >&2; exit 1; }
done

unset CC CXX CFLAGS CXXFLAGS CPPFLAGS LDFLAGS HOST_CC HOST_CXX HOST_CFLAGS HOST_CXXFLAGS \
      CC_x86_64_unknown_linux_gnu CXX_x86_64_unknown_linux_gnu MAKEFLAGS MFLAGS MAKELEVEL CARGO_MAKEFLAGS
cd "$DEST"
mkdir -p "$BUILD"

# The host's LLVM as if it were this build's own: rustc_llvm's build
# script, cross-compiling, takes the host llvm-config's -L and puts the
# target in place of the host's name in it ("pray that those -L
# directories are the same"). Named from another tree, that would be the
# other tree's TheTaaJ LLVM - static, not position-independent. Its
# llvm-config here (it answers from where it is) makes it this build's
# $TARGET/llvm, laid out below.
HOST_CONFIG=$BUILD/x86_64-unknown-linux-gnu/llvm/bin/llvm-config
if [ "$(cd "$HOST_LLVM_BUILD" && pwd -P)" != "$(cd "$BUILD/x86_64-unknown-linux-gnu/llvm" 2> /dev/null && pwd -P)" ]; then
    mkdir -p "$BUILD/x86_64-unknown-linux-gnu/llvm/bin"
    cp -f "$HOST_LLVM_BUILD/bin/llvm-config" "$HOST_CONFIG"
    for d in lib include; do ln -sfn "$HOST_LLVM_BUILD/$d" "$BUILD/x86_64-unknown-linux-gnu/llvm/$d"; done
fi
case "$("$HOST_CONFIG" --link-static --ldflags)" in
*"-L$BUILD/x86_64-unknown-linux-gnu/llvm/lib"*) ;;
*) echo "build-rustc-dynamic: $HOST_CONFIG does not answer from $BUILD" >&2; exit 1 ;;
esac

# C and C++ for TheTaaJ, position-independent: build-rustc.sh's
# wrappers say -fno-pic, for a static rustc. Both CPUs' (the
# configuration names both), and an llvm-config for each.
mkdir -p taaj-bin-dyn
for tool in x86_64-taaj-cc x86_64-taaj-c++ aarch64-taaj-cc aarch64-taaj-c++; do
    sed 's/ -fno-pic / -fPIC /' "taaj-bin/$tool" > "taaj-bin-dyn/$tool"
    chmod +x "taaj-bin-dyn/$tool"
    grep -q ' -fPIC ' "taaj-bin-dyn/$tool" || { echo "build-rustc-dynamic: taaj-bin/$tool has no -fno-pic to replace" >&2; exit 1; }
done
LIB=$DEST/taaj-lib-dyn/$ARCH
for arch in x86_64 aarch64; do
    sed -e "s|@HOST_CONFIG@|$HOST_LLVM_BUILD/bin/llvm-config|" -e "s|@LLVM_OUT@|$BUILD/taaj-llvm/$arch|" \
        -e "s|@PROJECT@|$DEST/src/llvm-project|" -e "s|@CXX_LIB@|$DEST/taaj-lib-dyn/$arch|" "$ROOT/ports/rustc/llvm-config-taaj.in" > "taaj-bin-dyn/llvm-config-$arch"
    chmod +x "taaj-bin-dyn/llvm-config-$arch"
done

# The configuration: build-rustc.sh's, for ARCH TheTaaJ only, in
# build-dyn, the host's LLVM named, and TheTaaJ's targets dynamic. Both
# TheTaaJ sections are made dynamic (each its own taaj-lib-dyn/ARCH),
# whichever is built: the host's stage 1 does not depend on them.
python3 -I - "$DEST/bootstrap.toml" "$BUILD/bootstrap-dynamic.toml" "$BUILD" "$HOST_CONFIG" "$DEST" "$TARGET" "$HOST_LLVM" <<'PY'
import re, sys
source, out, build, host_config, dest, target, hostllvm = sys.argv[1:]
text = open(source).read()
# Only this TheTaaJ target, and this build's own directory.
text = text.replace('target = ["x86_64-unknown-linux-gnu", "x86_64-unknown-taaj", "aarch64-unknown-taaj"]',
                    'target = ["x86_64-unknown-linux-gnu", "%s"]\nbuild-dir = "%s"' % (target, build))
assert 'build-dir' in text, "bootstrap.toml's target line changed"
# No rust-lld for the host: TheTaaJ's target links with the host's lld
# (its `linker`), and rust-lld would be built from the host's LLVM tree.
text = text.replace('[rust]\n', '[rust]\nlld = false\n', 1)
# Each TheTaaJ target: dynamic, position-independent C and C++, LLVM
# position-independent, and what a dynamic program links with.
for arch in ("x86_64", "aarch64"):
    head = '[target.%s-unknown-taaj]' % arch
    start = text.index(head)
    end = text.find('\n[', start + 1)
    end = len(text) if end < 0 else end + 1
    section = text[start:end]
    # The linker (round2-fixes-1): lld itself (build-rustc.sh's
    # taaj-ld/lld only drops its static rustflags' linker script from a
    # library's link; there is none here), then the position-independent
    # C and C++ - in each TheTaaJ section (k261-rest-1's loop).
    host_lld = '"%s/bin/lld"' % hostllvm
    assert ('linker = "%s/taaj-ld/lld"' % dest) in section, "bootstrap.toml's linker line changed: " + head
    section = section.replace('linker = "%s/taaj-ld/lld"' % dest, 'linker = ' + host_lld)
    section = section.replace(dest + '/taaj-bin/', dest + '/taaj-bin-dyn/')
    lib = '%s/taaj-lib-dyn/%s' % (dest, arch)
    section, n = re.subn(r'rustflags = \[.*\]', 'rustflags = ["-Lnative=%s", "-Clink-arg=-lunwind"]\n# std a shared library too, and rustc a dynamic program\n# (k261-macros-2): -crt-static for everything of this target.\ncrt-static = false' % lib, section)
    assert n == 1 and 'taaj-bin-dyn/' in section, head
    text = text[:start] + section.rstrip('\n') + '\n\n' + text[end:]
text = text.rstrip('\n') + '\n\n[target.x86_64-unknown-linux-gnu]\n# The host LLVM of build-rustc.sh step a, read only.\nllvm-config = "%s"\n' % host_config
open(out, 'w').write(text)
PY

xpy() { # LOG ARGS...: x.py with this configuration, its output in LOG
    log=$1
    shift
    ./x.py --config "$BUILD/bootstrap-dynamic.toml" -j "$JOBS" "$@" > "$log" 2>&1 ||
        { tail -30 "$log" >&2; echo "build-rustc-dynamic: x.py $* failed (all of it: $log)" >&2; exit 1; }
    if grep -E '^warning' "$log" | grep -v 'generated [0-9]* warning' | grep -q .; then
        grep -n -A6 '^warning' "$log" >&2
        echo "build-rustc-dynamic: x.py $* warned (all of it: $log)" >&2
        exit 1
    fi
}

# c first: step a's std links libstd-HASH.so against it.
rm -rf "$LIB"
mkdir -p "$LIB"
cp "$C_DIR/libc.so" "$C_DIR/libc_nonshared.a" "$C_DIR/pic/library_note.o" "$CXX_DIR/shared/libc++.so" "$CXX_DIR/shared/libunwind.so" "$LIB/"
for l in m rt pthread util dl; do "$HOST_LLVM/bin/llvm-ar" rc "$LIB/lib$l.a"; done

# a. Stage 1 and std for TheTaaJ (rlibs and libstd-HASH.so).
echo "build-rustc-dynamic: stage 1, and std for $TARGET as rlibs and a shared library..."
xpy "$BUILD/step-a-$TARGET.log" build --stage 1 library --target "$TARGET,x86_64-unknown-linux-gnu" --warnings warn
STD=$BUILD/x86_64-unknown-linux-gnu/stage1/lib/rustlib/$TARGET/lib
ls "$STD"/libstd-*.so > /dev/null 2>&1 || { echo "build-rustc-dynamic: no libstd-*.so in $STD (was the dylib dropped?)" >&2; exit 1; }

# The target, checked with stage 1 on the host (k261-macros-2): a
# program is static by default (ET_EXEC, nothing needed), as before; a
# proc-macro is built, not dropped - a library with TheTaaJ's note, which
# imaged requires; -crt-static makes a program linked with libc.so.
CHECK=$BUILD/target-check
rm -rf "$CHECK"
mkdir -p "$CHECK/static"
cp "$C_DIR/libc.a" "$ROOT/user/cxx.ld" "$CHECK/static/"
"$HOST_LLVM/bin/llvm-ar" rcs "$CHECK/static/libunwind.a" "$CXX_DIR"/obj/unwind/*.o
for l in m rt pthread util dl; do "$HOST_LLVM/bin/llvm-ar" rc "$CHECK/static/lib$l.a"; done
printf 'extern crate proc_macro;\nuse proc_macro::TokenStream;\n#[proc_macro_derive(Hello)]\npub fn hello(_: TokenStream) -> TokenStream { TokenStream::new() }\n' > "$CHECK/derive.rs"
printf 'fn main() { println!("hello"); }\n' > "$CHECK/main.rs"
STAGE1=$BUILD/x86_64-unknown-linux-gnu/stage1/bin/rustc
LINKER="-C linker=$HOST_LLVM/bin/lld"
# shellcheck disable=SC2086
"$STAGE1" --edition 2021 --target "$TARGET" $LINKER -L "native=$CHECK/static" -C "link-arg=-T$CHECK/static/cxx.ld" "$CHECK/main.rs" -o "$CHECK/static-hello" &&
    "$STAGE1" --edition 2021 --target "$TARGET" $LINKER -L "native=$LIB" --crate-type proc-macro "$CHECK/derive.rs" -o "$CHECK/libderive.so" &&
    "$STAGE1" --edition 2021 --target "$TARGET" $LINKER -L "native=$LIB" -C target-feature=-crt-static -C link-arg=-lunwind "$CHECK/main.rs" -o "$CHECK/dynamic-hello" ||
    { echo "build-rustc-dynamic: stage 1 could not build for $TARGET (see above)" >&2; exit 1; }
READELF=$HOST_LLVM/bin/llvm-readelf
"$READELF" -h "$CHECK/static-hello" | grep -q 'Type: *EXEC' && ! "$READELF" -d "$CHECK/static-hello" | grep -q NEEDED ||
    { echo "build-rustc-dynamic: a program is no longer static by default" >&2; exit 1; }
"$READELF" -h "$CHECK/libderive.so" | grep -q 'Type: *DYN' && "$READELF" -n "$CHECK/libderive.so" | grep -q TheTaaJ ||
    { echo "build-rustc-dynamic: the proc-macro is not a library with TheTaaJ's note" >&2; exit 1; }
"$READELF" -h "$CHECK/dynamic-hello" | grep -q 'Type: *DYN' && "$READELF" -d "$CHECK/dynamic-hello" | grep -q 'Shared library: \[libc.so\]' ||
    { echo "build-rustc-dynamic: -crt-static did not make a program linked with libc.so" >&2; exit 1; }
echo "build-rustc-dynamic: the target: static by default, a proc-macro and a dynamic program built"
rm -rf "$CHECK"

# b. LLVM for TheTaaJ, position-independent.
CONFIG=$HOST_LLVM_BUILD/bin/llvm-config
LIBRARIES=$("$CONFIG" --link-static --libs ipo bitreader bitwriter linker asmparser lto coverage instrumentation x86 aarch64 \
            | tr ' ' '\n' | sed -n 's/^-lLLVM/lib:/p')
if [ ! -f "$BUILD/taaj-llvm/$ARCH/.done" ]; then
    echo "build-rustc-dynamic: rustc's LLVM for $TARGET, position-independent ($(echo "$LIBRARIES" | wc -l) libraries)..."
    PATH=$HOST_LLVM/bin:$PATH LLVM_PROJECT=$DEST/src/llvm-project LLVM_VERSION_SUFFIX=$LLVM_VERSION_SUFFIX \
        LLVM_REVISION=$LLVM_REVISION LLVM_REPOSITORY=$LLVM_REPOSITORY LLVM_ENABLE_THREADS=1 LLVM_JOBS=$JOBS LLVM_TBLGEN=$HOST_LLVM_BUILD/bin/llvm-tblgen \
        LLVM_AR=$HOST_LLVM/bin/llvm-ar python3 "$ROOT/tools/build-llvm.py" "$ARCH" "$BUILD/taaj-llvm/$ARCH" \
        "$CPU_FLAGS -std=c++17 -O2 -fno-stack-protector -fPIC -nostdlibinc -D__TAAJ__ -ffunction-sections -fdata-sections -fno-rtti -fno-exceptions -w -nostdinc++ -isystem $CXX_DIR/include/c++/v1 -isystem $CXX_DIR/include -isystem $ROOT/libc/include" \
        "$CPU_FLAGS -std=c11 -O2 -fno-stack-protector -fPIC -nostdlibinc -isystem $ROOT/libc/include -w" \
        $LIBRARIES > "$BUILD/step-b-$TARGET.log" 2>&1 || { tail -30 "$BUILD/step-b-$TARGET.log" >&2; echo "build-rustc-dynamic: LLVM for $TARGET did not build" >&2; exit 1; }
    touch "$BUILD/taaj-llvm/$ARCH/.done"
fi
LAID=$BUILD/$TARGET/llvm
rm -rf "$LAID"
mkdir -p "$LAID/include"
cp -a src/llvm-project/llvm/include/llvm src/llvm-project/llvm/include/llvm-c "$LAID/include/"
(cd "$BUILD/taaj-llvm/$ARCH/gen/include" && tar -cf - --exclude='*.d' .) | (cd "$LAID/include" && tar -xf -)
ln -s "$BUILD/taaj-llvm/$ARCH/lib" "$LAID/lib"

# d. rustc for TheTaaJ, dynamic.
echo "build-rustc-dynamic: rustc for $TARGET, a dynamic program..."
xpy "$BUILD/step-d-$TARGET.log" build --stage 2 compiler/rustc --host "$TARGET" --target "$TARGET" --warnings warn
RUSTC=$BUILD/$TARGET/stage2/bin/rustc
[ -x "$RUSTC" ] || { echo "build-rustc-dynamic: x.py made no $RUSTC" >&2; exit 1; }
for need in libc.so libunwind.so libc++.so; do
    "$HOST_LLVM/bin/llvm-readelf" -d "$RUSTC" | grep -q "Shared library: \[$need\]" ||
        { echo "build-rustc-dynamic: $RUSTC does not need $need" >&2; exit 1; }
done
echo "build-rustc-dynamic: $RUSTC ($(wc -c < "$RUSTC") bytes), std $(ls "$STD" | grep '^libstd-.*\.so$')"
