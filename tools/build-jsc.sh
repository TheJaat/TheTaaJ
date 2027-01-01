#!/bin/sh
# build-jsc.sh - JavaScriptCore's shell, jsc, for TheTaaJ (webkit-1,
# phase 3: docs/design/jsc.md), from WPE WebKit's release, and the same
# shell for the host, built the same way, for the speed comparison.
#
#   usage: build-jsc.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#          build-jsc.sh host OUT
#
#   ARCH     x86_64 or aarch64 (the Makefile's webkit-port, with c++:
#            PORT_CXXFLAGS, PORT_CXX_LDFLAGS and PORT_LIBCXX_A in the
#            environment); host: Linux's jsc, with the host's clang and
#            ICU
#   OUT      where it is built: OUT/src (the release's JavaScriptCore,
#            WTF and bmalloc, with ports/webkit/webkit.patch), OUT/obj
#            (CMake's tree, kept: Ninja builds again only what changed),
#            OUT/toolchain.cmake, and the results: OUT/jsc and, for
#            TheTaaJ, OUT/jsc-test (ports/jsc/jsc-test.c) and the test
#            disk's files in OUT/testdata
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# CMake's JSCOnly port (docs/design/jsc.md section 1: the same WTF,
# bmalloc and JavaScriptCore sources as WPE, with none of WPE's other
# dependencies), release build, static, LLInt only: the JIT, DFG, FTL,
# WebAssembly and the sampling profiler off, libpas with Gigacage. On
# TheTaaJ those options are the patch's defaults for CMAKE_SYSTEM_NAME
# TheTaaJ (WebKit's private options cannot be given on the command
# line); the host build gives the same ones as -D options. Ruby's
# offline assembler runs on the host and reads (never runs) the
# extractor programs it builds for the target.
#
# Jobs (docs/design/webkit.md section 9, decision 3): 4 under a 12 GiB
# memory cap when no QEMU runs as the build starts, else 2; JOBS given
# overrides it.
set -eu
PORT_NAME=jsc
VERSION=2.54.6
SHA256=4f13364740c9fb2d406fb838f5d0369cfc7e9e8037fee5f42b3c7283ac36ffcb
# The release's parts the shell is built from (546 MB unpacked in all).
MEMBERS="CMakeLists.txt Source/CMakeLists.txt Source/cmake Source/JavaScriptCore Source/WTF Source/bmalloc
Source/ThirdParty/unifdef Source/ThirdParty/gtest Tools/CMakeLists.txt Tools/Scripts/rewrite-compile-commands
Tools/Scripts/swift"

if [ "${1:-}" = host ]; then
    [ $# -eq 2 ] || { echo "usage: build-jsc.sh host OUT" >&2; exit 2; }
    PORT_ROOT=$(cd "$(dirname "$0")/.." && pwd)
    port_fail() {
        echo "build-jsc: $*" >&2
        exit 1
    }
    ARCH=host
    mkdir -p "$2"
    OUT=$(cd "$2" && pwd)
    exec 8> "$OUT/.build.lock"
    flock 8
else
    . "$(dirname "$0")/port-common.sh"
    port_args "$@"
    port_cxx_args
fi
for tool in xz cmake ninja ruby perl python3 gperf unifdef rsync patch; do
    command -v $tool > /dev/null || port_fail "no $tool on the host"
done
TARBALL=$PORT_ROOT/host-tools/wpewebkit-$VERSION.tar.xz
PATCH=$PORT_ROOT/ports/webkit/webkit.patch
PLATFORM_DIR=$PORT_ROOT/ports/qt/cmake
if [ "$ARCH" = host ]; then
    echo "$SHA256  $TARBALL" | sha256sum -c --quiet - || port_fail "$TARBALL is not WPE WebKit $VERSION (its SHA-256 differs)"
else
    port_fetch "$TARBALL" "https://wpewebkit.org/releases/wpewebkit-$VERSION.tar.xz" "$SHA256" "WPE WebKit $VERSION's source"
    ICU_DIR=$(port_sibling icu)
fi
SRC=$OUT/src
OBJ=$OUT/obj

# 1. The source, patched. A new extract goes into SRC file by file, and
# only the files whose bytes changed are written: Ninja then builds
# again only what a changed patch touched.
src_stamp=$(cat "$0" "$PATCH" | sha256sum | cut -d' ' -f1)
if [ ! -f "$SRC/.taaj-stamp" ] || [ "$(cat "$SRC/.taaj-stamp")" != "$src_stamp" ]; then
    echo "build-jsc: the source ($ARCH)..."
    rm -rf "$OUT/src.new"
    mkdir -p "$OUT/src.new" "$SRC"
    members=
    for member in $MEMBERS; do members="$members wpewebkit-$VERSION/$member"; done
    # shellcheck disable=SC2086
    tar -xJf "$TARBALL" -C "$OUT/src.new" --strip-components=1 $members || port_fail "cannot unpack the release"
    patch -d "$OUT/src.new" -p1 --fuzz=0 --no-backup-if-mismatch < "$PATCH" > "$OUT/patch.log" 2>&1 \
        || { cat "$OUT/patch.log" >&2; port_fail "webkit.patch does not apply"; }
    rm -f "$SRC/.taaj-stamp"
    rsync -rlc --delete "$OUT/src.new/" "$SRC/" || port_fail "cannot update the source"
    rm -rf "$OUT/src.new"
    echo "$src_stamp" > "$SRC/.taaj-stamp"
fi

# 2. The toolchain file (TheTaaJ) or the host's compilers, and CMake's
# configuration, again when the toolchain changed.
if [ "$ARCH" = host ]; then
    {
        echo "set(CMAKE_C_COMPILER $(command -v clang))"
        echo "set(CMAKE_CXX_COMPILER $(command -v clang++))"
    } > "$OUT/toolchain.cmake.new"
    options="-DENABLE_JIT=OFF -DENABLE_DFG_JIT=OFF -DENABLE_FTL_JIT=OFF -DENABLE_C_LOOP=OFF -DENABLE_WEBASSEMBLY=OFF
        -DENABLE_SAMPLING_PROFILER=OFF -DENABLE_STATIC_JSC=ON -DUSE_SYSTEM_MALLOC=OFF -DUSE_SYSTEM_UNIFDEF=ON
        -DENABLE_API_TESTS=OFF"
else
    # libpas's 16-byte atomics (a pointer pair) inline on x86_64 only
    # with CMPXCHG16B (every x86_64 CPU TheTaaJ runs on, QEMU's qemu64
    # too): without it they are calls into a libatomic, which TheTaaJ
    # has not (ARM64's LDAXP/STLXP need nothing).
    atomics=
    [ "$ARCH" = x86_64 ] && atomics="-mcx16 "
    {
        echo "# TheTaaJ ($ARCH), for jsc's build: tools/build-jsc.sh writes this."
        echo "list(APPEND CMAKE_MODULE_PATH $PLATFORM_DIR)"
        echo "set(CMAKE_SYSTEM_NAME TheTaaJ)"
        echo "set(CMAKE_SYSTEM_PROCESSOR $ARCH)"
        echo "set(CMAKE_C_COMPILER clang)"
        echo "set(CMAKE_CXX_COMPILER clang++)"
        echo "set(CMAKE_C_FLAGS_INIT \"${CFLAGS}-D__TAAJ__ ${atomics}${MAP}\")"
        echo "set(CMAKE_CXX_FLAGS_INIT \"${CXXFLAGS}${atomics}${MAP}\")"
        echo "set(CMAKE_AR $(command -v llvm-ar))"
        echo "set(CMAKE_RANLIB $(command -v llvm-ranlib))"
        # Linked through clang, as WebKit's link flags are -Wl, ones: each
        # of TheTaaJ's C++ link flags passed on to lld with -Wl, too. The
        # empty sysroot keeps the host's library directories (its GCC's
        # libatomic, for one) out of the search.
        link=
        for word in $CXX_LDFLAGS; do link="$link-Wl,$word "; done
        echo "set(CMAKE_C_LINK_EXECUTABLE \"clang --target=$ARCH-unknown-none-elf --sysroot=$OUT/no-root -fuse-ld=lld -nostdlib -static ${link}<LINK_FLAGS> <OBJECTS> -o <TARGET> -Wl,--start-group <LINK_LIBRARIES> $LIBCXX_A $LIBC_A -Wl,--end-group\")"
        echo "set(CMAKE_CXX_LINK_EXECUTABLE \"\${CMAKE_C_LINK_EXECUTABLE}\")"
        echo "set(CMAKE_FIND_ROOT_PATH $ICU_DIR)"
        echo "set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)"
        echo "set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)"
        echo "set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)"
        echo "set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE ONLY)"
    } > "$OUT/toolchain.cmake.new"
    options="-DICU_ROOT=$ICU_DIR"
fi
if ! cmp -s "$OUT/toolchain.cmake.new" "$OUT/toolchain.cmake" || [ ! -f "$OBJ/build.ninja" ]; then
    echo "build-jsc: configuring ($ARCH)..."
    mv "$OUT/toolchain.cmake.new" "$OUT/toolchain.cmake"
    rm -rf "$OBJ"
    mkdir -p "$OBJ"
    # shellcheck disable=SC2086
    (cd "$OBJ" && env -u CFLAGS -u CXXFLAGS -u CPPFLAGS -u LDFLAGS cmake -G Ninja "$SRC" \
        -DCMAKE_TOOLCHAIN_FILE="$OUT/toolchain.cmake" -DPORT=JSCOnly -DCMAKE_BUILD_TYPE=Release \
        -DEVENT_LOOP_TYPE=Generic -DENABLE_TOOLS=OFF -DUSE_HEADER_MAPS=OFF -DDEVELOPER_MODE=OFF $options) \
        > "$OUT/configure.log" 2>&1 \
        || { tail -30 "$OUT/configure.log" >&2; port_fail "CMake's configuration failed ($OUT/configure.log)"; }
else
    rm -f "$OUT/toolchain.cmake.new"
fi
# What the configuration must have chosen (cmakeconfig.h, which every
# file of WebKit's includes first).
for wanted in "ENABLE_JIT 0" "ENABLE_DFG_JIT 0" "ENABLE_FTL_JIT 0" "ENABLE_C_LOOP 0" "ENABLE_WEBASSEMBLY 0" \
    "ENABLE_SAMPLING_PROFILER 0" "USE_SYSTEM_MALLOC 0"; do
    grep -q "^#define $wanted\$" "$OBJ/cmakeconfig.h" || port_fail "cmakeconfig.h lacks #define $wanted ($OUT/configure.log)"
done
if [ "$ARCH" != host ] && grep -q '^ATOMICS_REQUIRE_LIBATOMIC:INTERNAL=1$' "$OBJ/CMakeCache.txt"; then
    port_fail "the configuration wants a libatomic, which TheTaaJ has not ($OUT/configure.log)"
fi

# 3. jsc, with the jobs decision 3 allows. Linked again when TheTaaJ's
# C or C++ library changed: Ninja does not know them as inputs.
if [ "$ARCH" != host ] && [ -f "$OBJ/bin/jsc" ] && [ -n "$(find "$LIBC_A" "$LIBCXX_A" -newer "$OBJ/bin/jsc")" ]; then
    rm -f "$OBJ/bin/jsc"
fi
if [ -n "${JOBS:-}" ]; then
    jobs=$JOBS cap=
elif [ "$(pgrep -c qemu-system || true)" = 0 ]; then
    jobs=4 cap="systemd-run --user --scope -q -p MemoryMax=12G --"
else
    jobs=2 cap=
fi
echo "build-jsc: building jsc ($ARCH, -j$jobs)..."
# shellcheck disable=SC2086
$cap nice ninja -C "$OBJ" -j"$jobs" jsc > "$OUT/build.log" 2>&1 \
    || { grep -E 'error|FAILED' "$OUT/build.log" | head -30 >&2; port_fail "jsc did not build ($OUT/build.log)"; }
grep -E 'warning:' "$OUT/build.log" > "$OUT/warnings.log" || true
[ -f "$OBJ/bin/jsc" ] || port_fail "no jsc in $OBJ/bin"
cp "$OBJ/bin/jsc" "$OUT/jsc.new"
if [ "$ARCH" != host ]; then
    # The stack the main thread asks for: 8 MiB, what Linux gives jsc.
    python3 -I "$PORT_ROOT/tools/set-stack.py" "$OUT/jsc.new" 8388608 || port_fail "cannot set jsc's stack"
fi
mv "$OUT/jsc.new" "$OUT/jsc"
echo "build-jsc: $OUT/jsc"

# 3b. suspend-test (ports/jsc/suspend-test.cpp), on WTF and bmalloc from
# the same build: the collector's way of stopping a thread, tested
# alone (docs/design/jsc.md sections 3 and 7).
# WebKit's headers as system ones: their warnings are not this test's.
WTF_INCLUDES="-isystem $OBJ -isystem $OBJ/WTF/Headers -isystem $OBJ/bmalloc/Headers -I$PORT_ROOT/tools"
WTF_DEFINES="-DHAVE_CONFIG_H=1 -DBUILDING_WITH_CMAKE=1 -DNDEBUG -DSTATICALLY_LINKED_WITH_WTF -DSTATICALLY_LINKED_WITH_bmalloc"
mkdir -p "$OUT/test-obj"
if [ "$ARCH" = host ]; then
    # shellcheck disable=SC2086
    clang++ -std=c++23 -O2 -fno-exceptions -fno-rtti $WTF_DEFINES $WTF_INCLUDES \
        "$PORT_ROOT/ports/jsc/suspend-test.cpp" "$OBJ/lib/libWTF.a" "$OBJ/lib/libbmalloc.a" -licuuc -licui18n -licudata \
        -lpthread -latomic -o "$OUT/suspend-test" || port_fail "suspend-test did not build"
    echo "build-jsc: $OUT/jsc and $OUT/suspend-test"
    exit 0
fi
# shellcheck disable=SC2086
clang++ $TEST_CXXFLAGS -std=c++23 -fno-exceptions -fno-rtti -Wno-unused-parameter $MAP $WTF_DEFINES $WTF_INCLUDES -isystem "$ICU_DIR/include" \
    -c "$PORT_ROOT/ports/jsc/suspend-test.cpp" -o "$OUT/test-obj/suspend-test.o" || port_fail "suspend-test did not compile"
port_cxx_link "$OUT/suspend-test" "$OUT/test-obj/suspend-test.o" "$OBJ/lib/libWTF.a" "$OBJ/lib/libbmalloc.a" \
    "$ICU_DIR/lib/libicui18n.a" "$ICU_DIR/lib/libicuuc.a" "$ICU_DIR/lib/libicudata.a"

# 4. The tests' sources: WebKit's JSTests and PerformanceTests at the
# release's tag, from WebKit's git (the release's tarball has neither),
# fetched once into host-tools/ (sparse, blobless) and checked against
# the tag's commit every time.
WEBKIT_GIT=$PORT_ROOT/host-tools/jstests-src/webkit
WEBKIT_COMMIT=3f1dfdf6ae597b63ac06e648857e7bb259fd6767
if [ ! -d "$WEBKIT_GIT/.git" ]; then
    echo "build-jsc: fetching WebKit's tests (tag wpewebkit-$VERSION)..."
    mkdir -p "$(dirname "$WEBKIT_GIT")"
    git clone -q --filter=blob:none --sparse --depth 1 --branch "wpewebkit-$VERSION" \
        https://github.com/WebKit/WebKit.git "$WEBKIT_GIT.part" || port_fail "cannot fetch WebKit's tests"
    git -C "$WEBKIT_GIT.part" sparse-checkout set --no-cone /JSTests/stress/ /JSTests/test262/harness/ '/JSTests/test262/*.yaml' \
        /JSTests/test262/test/built-ins/Array/ /JSTests/test262/test/built-ins/Promise/ /JSTests/test262/test/built-ins/RegExp/ \
        /JSTests/test262/test/built-ins/TypedArray/ /JSTests/test262/test/built-ins/Date/ /JSTests/test262/test/language/expressions/ \
        /JSTests/test262/test/intl402/DateTimeFormat/ /PerformanceTests/SunSpider/ /PerformanceTests/LongSpider/ \
        || port_fail "cannot check out WebKit's tests"
    mv "$WEBKIT_GIT.part" "$WEBKIT_GIT"
fi
[ "$(git -C "$WEBKIT_GIT" rev-parse HEAD)" = "$WEBKIT_COMMIT" ] || port_fail "$WEBKIT_GIT is not at wpewebkit-$VERSION's commit"
[ -z "$(git -C "$WEBKIT_GIT" status --porcelain)" ] || port_fail "$WEBKIT_GIT has changes"

# 5. The slices, with each test's expected result from the host's jsc
# (make jsc-host first), chosen again when the script, the tests or
# that jsc change.
HOST_JSC=$(dirname "$OUT")/host/jsc
[ -x "$HOST_JSC" ] || port_fail "no host jsc at $HOST_JSC (make jsc-host)"
TESTS=$(dirname "$OUT")/tests
select_stamp=$(cat "$PORT_ROOT/ports/jsc/select-tests.py" "$HOST_JSC" | sha256sum | cut -d' ' -f1)-$WEBKIT_COMMIT
if [ ! -f "$TESTS/.taaj-stamp" ] || [ "$(cat "$TESTS/.taaj-stamp")" != "$select_stamp" ]; then
    echo "build-jsc: choosing the test slices on the host..."
    rm -rf "$TESTS"
    mkdir -p "$TESTS"
    nice python3 -I "$PORT_ROOT/ports/jsc/select-tests.py" "$WEBKIT_GIT" "$HOST_JSC" "$TESTS" || port_fail "the slices could not be chosen"
    echo "$select_stamp" > "$TESTS/.taaj-stamp"
fi

# 6. The test program and its disk's files.
mkdir -p "$OUT/test-obj"
port_compile "$PORT_ROOT/ports/jsc/jsc-test.c" "$OUT/test-obj/jsc-test.o" $TEST_CFLAGS
port_link "$OUT/jsc-test" "$OUT/test-obj/jsc-test.o"
rm -rf "$OUT/testdata"
mkdir -p "$OUT/testdata/tests" "$OUT/testdata/bench"
cp "$OUT/jsc" "$OUT/suspend-test" "$ICU_DIR/icudt79l.dat" "$OUT/testdata/"
# The manifest, with the known differences (ports/jsc/differences.txt)
# expected to fail.
DIFFERENCES=$PORT_ROOT/ports/jsc/differences.txt
awk -F'\t' -v OFS='\t' 'NR == FNR { if ($0 != "" && $0 !~ /^#/) { want[$0] = 1; wanted++ } next }
    ($5 in want) { if ($2 != "pass") bad = bad " " $5; $2 = "fail"; found++ } { print }
    END { if (found != wanted || bad != "") exit 1 }' "$DIFFERENCES" "$TESTS/manifest.txt" > "$OUT/testdata/manifest.txt" \
    || port_fail "$DIFFERENCES names a test not in the manifest, or not passing on the host"
cp -r "$TESTS/stress" "$TESTS/test262" "$OUT/testdata/"
cp "$PORT_ROOT"/ports/jsc/tests/*.js "$OUT/testdata/tests/"
cp "$PORT_ROOT/ports/jsc/bench.js" "$OUT/testdata/bench/"
SUNSPIDER=$WEBKIT_GIT/PerformanceTests/SunSpider/tests
for suite in sunspider-1.0.2 v8-v6; do
    mkdir -p "$OUT/testdata/bench/$suite"
    cp "$SUNSPIDER/$suite/LIST" "$SUNSPIDER/$suite/"*.js "$OUT/testdata/bench/$suite/"
done
mkdir -p "$OUT/testdata/bench/LongSpider"
cp "$WEBKIT_GIT"/PerformanceTests/LongSpider/*.js "$OUT/testdata/bench/LongSpider/"
(cd "$OUT/testdata/bench/LongSpider" && ls ./*.js | sed 's|^\./||' > LIST)
echo "build-jsc: $OUT/jsc-test and $OUT/testdata"
