#!/bin/sh
# build-libc-so.sh - libc.so, the C library as a shared library (K216,
# J90, shlib-2), and the C programs linked with it.
#
#   usage: build-libc-so.sh ARCH OUT "CFLAGS" "PARTS" "PROGRAMS" [OBJCOPY-ARGUMENT...]
#
#   ARCH      x86_64 or aarch64
#   OUT       the C build directory (build/c, build/c-aarch64): writes
#             OUT/libc.so, OUT/libc_nonshared.a, OUT/pic/ (the C half's
#             objects) and OUT/dynamic/PROGRAM for each PROGRAM
#   CFLAGS    the static build's (TAAJ_CFLAGS, TAAJ_A64_CFLAGS): its
#             -fPIE (since aslr-c-1; -fno-pic before) becomes -fPIC for
#             the library, and -fPIE -fno-plt for the programs
#   PARTS     libc's C half (LIBC_C_X86, LIBC_C_A64)
#   PROGRAMS  libc/programs/NAME.c to build linked with libc.so, by name
#             (and with LIBC_SO_LIBRARIES' libraries, those it uses)
#   the rest  what objcopy hides of the Rust half (LIBC_RUST_PRIVATE),
#             as separate arguments: its regular expressions are quoted
#             by make's shell, and arrive here whole
#
# The same sources as libc.a, the same target and float ABI, built a
# second time position-independent:
#   - the Rust half by cargo, with relocation-model=pic, in its own
#     target directory (libc/target/pic): the static one is untouched;
#   - the C half by clang with -fPIC -fno-plt, and atexit.c with
#     TAAJ_SHARED (it then runs the program's constructors, not its own);
#   - linked -shared, -z now (every reference bound before the program
#     starts: imaged links ahead of time, there is no later), -Bsymbolic
#     (libc's references to itself are its own, and need no relocation
#     at all), -z undefs (main and __taaj_program_array are the
#     program's).
# libc_nonshared.a is dynamic_start.c: the float-ABI note, read from
# libc.so's own so the two always agree, __dso_handle, and where the
# program's constructors are - and the compiler's own helpers
# (compiler_builtins: memcpy, memset, __divdc3, ...). Rust makes those
# hidden, so libc.so cannot give them to a program: each program has
# its own copy, as a static one has, and libc.so its own (as GCC's
# libgcc.a is linked into every program, not shared).
# Except six, which a library loaded later needs from libc.so, having no
# libc_nonshared.a (shlib-11, mailbox 145): memcpy, memmove, memset,
# memcmp, bcmp and strlen are libc.so's own C (libc/c/mem.c), exported;
# in libc.so's copy of the Rust half the support library's are made
# local, since a hidden definition would hide the C one too (the most
# constraining visibility wins). On x86-64 libc_nonshared.a has mem.c's
# too (mem-fast-2), as libc.a has (mem-fast-1): each program its own
# copy still, but the fast one; elsewhere both keep the support
# library's.
#
# A program is linked -pie -z now with user.ld, as a static PIE is, but
# with libc_nonshared.a and libc.so in place of libc.a: imaged links it
# with /system/lib/libc.so ahead of time (user/src/bin/imaged/link.rs).
set -eu
ARCH=$1
OUT=$2
CFLAGS=$3
PARTS=$4
PROGRAMS=$5
shift 5
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
cd "$ROOT"
LLVM_OBJCOPY=${LLVM_OBJCOPY:-llvm-objcopy}
LLVM_AR=${LLVM_AR:-llvm-ar}
case $ARCH in
    x86_64)
        # libc.a's own target (libc/.cargo/config.toml): hard float since
        # hardfloat-1. The soft x86_64-unknown-none made a libc.so - and
        # the note in every program linked with it - say soft float, and
        # imaged, hard float, refused them all (night-b19-fix-12).
        RUST_TARGET=x86_64-unknown-none-hardfloat
        TARGET_SPEC=../targets/x86_64-unknown-none-hardfloat.json
        # One page between segments is enough here.
        SO_PAGES=""
        PROGRAM_PAGES=""
        ;;
    aarch64)
        # The programs' and libc.a's target (the Makefile's
        # USER_A64_TARGET, hard float), not the kernel's soft one.
        RUST_TARGET=${USER_A64_TARGET:-aarch64-unknown-none}
        TARGET_SPEC=$RUST_TARGET
        # Segments 64 KiB apart, as every AArch64 program's (K205): a
        # kernel with 64 KiB pages can still give each its permissions.
        SO_PAGES="-z max-page-size=65536"
        PROGRAM_PAGES="-z max-page-size=4096 --defsym=TAAJ_SEGMENT_SPACING=0x10000"
        ;;
    *)
        echo "build-libc-so: no such CPU: $ARCH" >&2
        exit 1
        ;;
esac
PIC_FLAGS=$(echo "$CFLAGS" | sed 's/-fno-pic\|-fPIE/-fPIC -fno-plt/')
PIE_FLAGS=$(echo "$CFLAGS" | sed 's/-fno-pic\|-fPIE/-fPIE -fno-plt/')
case $PIC_FLAGS in *-fPIC*) ;; *) echo "build-libc-so: no -fPIE or -fno-pic in CFLAGS to replace" >&2; exit 1 ;; esac

echo "Building libc.so ($ARCH)..."
# The Rust half: RUSTFLAGS wins over libc/.cargo/config.toml's
# relocation-model=pie (static before aslr-c-1). LTO compiles core and alloc again with it.
# Built from source as libc.a is (build-std: RUSTC_BOOTSTRAP=1, the
# Makefile's USER_CARGO).
# RUSTFLAGS replaces the config's flags, so the rustc wrapper's version
# (privacy-paths-1, libc/.cargo/config.toml) is named here too: without
# it a pic build made before the wrapper was never built again, and kept
# the machine's paths. And so is where crypto's audited C is
# (build/crypto-c/ARCH, made by the Makefile's libc64 and cprogs-aarch64
# before this; buildrs-1), relative to the tree's top, where cargo runs rustc.
(cd libc && RUSTC_BOOTSTRAP=1 RUSTFLAGS="-C relocation-model=pic --cfg=taaj_remap_v1 --check-cfg=cfg(taaj_remap_v1) -L native=build/crypto-c/$ARCH" CARGO_TARGET_DIR=target/pic cargo build --release --target "$TARGET_SPEC" -q)
RUST_A=libc/target/pic/$RUST_TARGET/release/libc.a

# Only when something it is made of changed, as libc.a (libc-stale).
if [ -f "$OUT/libc.so" ] && [ -f "$OUT/libc_nonshared.a" ] && [ -f "$OUT/pic/library_note.o" ] &&
    [ -z "$(find libc/c libc/include "$RUST_A" "$0" -newer "$OUT/libc.so" -print -quit)" ]; then
    echo "  libc.so ($ARCH) is up to date"
else
    mkdir -p "$OUT/pic/libm/ld128" "$OUT/pic/musl"
    for part in $PARTS; do
        extra=""
        case $part in
            musl/*) extra="-Wno-sign-compare -Wno-unused-parameter -Wno-missing-braces -Wno-bitwise-op-parentheses -Wno-logical-op-parentheses -Wno-string-plus-int" ;;
            libm/ld128/*) extra="-Wno-missing-braces -Wno-unused-variable" ;;
            atexit) extra="-DTAAJ_SHARED" ;;
        esac
        # shellcheck disable=SC2086 # flags are lists
        clang $PIC_FLAGS -ffp-contract=off -ffp-exception-behavior=strict -Wno-shift-op-parentheses $extra \
            -c "libc/c/$part.c" -o "$OUT/pic/$part.o"
    done
    cp "$RUST_A" "$OUT/pic/rust.a"
    # shellcheck disable=SC2086
    "$LLVM_OBJCOPY" --strip-debug "$@" "$OUT/pic/rust.a"
    objects=""
    for part in $PARTS; do objects="$objects $OUT/pic/$part.o"; done
    # The memory and string helpers libc.so exports (above): -fno-builtin,
    # so the compiler does not make the loops calls to themselves.
    # shellcheck disable=SC2086
    clang $PIC_FLAGS -fno-builtin -c libc/c/mem.c -o "$OUT/pic/mem.o"
    MEM_NAMES="memcpy memmove memset memcmp bcmp strlen"
    cp "$OUT/pic/rust.a" "$OUT/pic/rust-so.a"
    # shellcheck disable=SC2046
    "$LLVM_OBJCOPY" $(for name in $MEM_NAMES; do printf -- '--localize-symbol=%s ' "$name"; done) "$OUT/pic/rust-so.a"
    # shellcheck disable=SC2086
    ld.lld -shared -z now -Bsymbolic -z undefs --gc-sections -s $SO_PAGES -soname libc.so \
        -o "$OUT/libc.so.new" --whole-archive "$OUT/pic/rust-so.a" --no-whole-archive $objects "$OUT/pic/mem.o"
    # Each of them exported, or libc.so is not made.
    exported=$("${LLVM_NM:-llvm-nm}" -D --defined-only "$OUT/libc.so.new" | awk '{print $NF}')
    for name in $MEM_NAMES; do
        echo "$exported" | grep -qx "$name" || { echo "build-libc-so: libc.so does not export $name" >&2; exit 1; }
    done
    mv -f "$OUT/libc.so.new" "$OUT/libc.so"

    # The note libc.so carries (libc/src/imaged.rs), for the programs'.
    hard=$(python3 -I - "$OUT/libc.so" <<'PY'
import struct, sys
data = open(sys.argv[1], "rb").read()
phoff, = struct.unpack_from("<Q", data, 32)
size, count = struct.unpack_from("<HH", data, 54)
for n in range(count):
    kind, = struct.unpack_from("<I", data, phoff + n * size)
    if kind == 4:
        offset, = struct.unpack_from("<Q", data, phoff + n * size + 8)
        names, descs, note = struct.unpack_from("<III", data, offset)
        if note == 1 and data[offset + 12:offset + 20] == b"TheTaaJ\0":
            print(struct.unpack_from("<I", data, offset + 20)[0] & 1)
            break
PY
)
    [ -n "$hard" ] || { echo "build-libc-so: libc.so has no float-ABI note" >&2; exit 1; }
    # shellcheck disable=SC2086
    clang $PIE_FLAGS -DTAAJ_HARD_FLOAT="$hard" -c libc/c/dynamic_start.c -o "$OUT/pic/dynamic_start.o"
    # The same note for the test libraries below: imaged refuses a
    # library without one (night-b19-fix-12).
    # shellcheck disable=SC2086
    clang $PIC_FLAGS -DTAAJ_HARD_FLOAT="$hard" -DTAAJ_LIBRARY -c libc/c/dynamic_start.c -o "$OUT/pic/library_note.o"
    rm -rf "${OUT:?}/pic/builtins" "$OUT/libc_nonshared.a"
    mkdir -p "$OUT/pic/builtins"
    # The helpers' members: compiler_builtins' own, and the compiler-rt
    # C files its build compiled (named <hash>-<file>.o).
    builtins=$("$LLVM_AR" t "$OUT/pic/rust.a" | grep -E '^compiler_builtins-|^[0-9a-f]{16}-[a-z0-9_]+\.o$')
    [ -n "$builtins" ] || { echo "build-libc-so: no compiler_builtins in libc's Rust half" >&2; exit 1; }
    # shellcheck disable=SC2086 # one name per word
    (cd "$OUT/pic/builtins" && "$LLVM_AR" x ../rust.a $builtins)
    # x86-64's dynamic programs get mem.c's memcpy family of their own,
    # as its static ones do from libc.a (mem-fast-2; mem-fast-1 for
    # libc.a): the support library's, weak, made local here - kept for
    # its own calls - and mem.c in their place. Each program still has
    # its own copy, as before: nothing it calls moves into libc.so. And
    # hidden, as the support library's were: never exported - not by a
    # program, nor by a shared library that takes these helpers
    # (build-cxx.sh's libc++.so and libunwind.so), which would then give
    # its memcpy to every library loaded after it. -fPIC for those. And
    # weak, as the support library's were too: a program - or a library -
    # with a memcpy of its own, that calls strlen, still links, its own
    # memcpy winning, as before (the review of mem-fast-2).
    mem_object=""
    if [ "$ARCH" = x86_64 ]; then
        # shellcheck disable=SC2086
        clang $PIC_FLAGS -fno-builtin -fvisibility=hidden -c libc/c/mem.c -o "$OUT/pic/mem_nonshared.o"
        # shellcheck disable=SC2046
        "$LLVM_OBJCOPY" $(for name in $MEM_NAMES; do printf -- '--weaken-symbol=%s ' "$name"; done) "$OUT/pic/mem_nonshared.o"
        for name in $MEM_NAMES; do
            "${LLVM_READELF:-llvm-readelf}" -s "$OUT/pic/mem_nonshared.o" | awk -v n="$name" '$NF == n && $4 == "FUNC" && $5 == "WEAK" && $6 == "HIDDEN" { ok = 1 } END { exit !ok }' ||
                { echo "build-libc-so: mem_nonshared.o's $name is not a weak hidden function" >&2; exit 1; }
        done
        mem_object=../mem_nonshared.o
        # shellcheck disable=SC2046,SC2086
        (cd "$OUT/pic/builtins" && for member in $builtins; do
            "$LLVM_OBJCOPY" $(for name in $MEM_NAMES; do printf -- '--localize-symbol=%s ' "$name"; done) "$member"
        done)
    fi
    # shellcheck disable=SC2086
    (cd "$OUT/pic/builtins" && "$LLVM_AR" rcs ../../libc_nonshared.a ../dynamic_start.o $mem_object $builtins)
    if [ "$ARCH" = x86_64 ]; then
        # Each defined once, by mem.c, or no libc_nonshared.a.
        for name in $MEM_NAMES; do
            whose=$("${LLVM_NM:-llvm-nm}" -A --defined-only --extern-only "$OUT/libc_nonshared.a" 2>/dev/null | awk -v n="$name" '$NF == n')
            [ "$(echo "$whose" | wc -l)" = 1 ] && echo "$whose" | grep -q 'mem_nonshared.o' ||
                { rm -f "$OUT/libc_nonshared.a"; echo "build-libc-so: libc_nonshared.a's $name is not mem.c's alone" >&2; exit 1; }
        done
    fi
fi

mkdir -p "$OUT/dynamic"
# Test libraries (LIBC_SO_LIBRARIES, by name: libc/programs/libNAME.c to
# OUT/dynamic/libNAME.so), for programs that use them (shlib-3's libtls,
# for dyntls). Each program is linked with them --as-needed: only one
# that uses a library names it. A library that needs others says so in
# its source, on a line " * needs: NAME ..." (shlib-8's liblate needs
# liblatedep): linked with them, built before it in LIBC_SO_LIBRARIES.
# Those only loaded later (dlopen: names in LIBC_SO_LATE) are never
# linked with a program.
libraries=""
for library in ${LIBC_SO_LIBRARIES:-}; do
    echo "  CC      lib$library.c (a shared library, $ARCH)"
    # shellcheck disable=SC2086
    clang $PIC_FLAGS -c "libc/programs/lib$library.c" -o "$OUT/dynamic/lib$library.o"
    needs=""
    for need in $(sed -n 's/^ \* needs: //p' "libc/programs/lib$library.c"); do
        needs="$needs $OUT/dynamic/lib$need.so"
    done
    # shellcheck disable=SC2086
    ld.lld -shared -z now -z undefs --gc-sections -s $SO_PAGES -soname "lib$library.so" \
        "$OUT/dynamic/lib$library.o" "$OUT/pic/library_note.o" $needs -o "$OUT/dynamic/lib$library.so"
    case " ${LIBC_SO_LATE:-} " in
        *" $library "*) ;;
        *) libraries="$libraries $OUT/dynamic/lib$library.so" ;;
    esac
done
for program in $PROGRAMS; do
    echo "  CC      $program.c (linked with libc.so, $ARCH)"
    # shellcheck disable=SC2086
    clang $PIE_FLAGS -c "libc/programs/$program.c" -o "$OUT/dynamic/$program.o"
    # shellcheck disable=SC2086
    # A program's symbols named dlopentest_* are exported, for the
    # libraries dlopentest loads later to find (shlib-8); no other
    # program has such names.
    ld.lld -pie -z now -nostdlib --gc-sections -s -T user/user.ld $PROGRAM_PAGES --export-dynamic-symbol='dlopentest_*' \
        "$OUT/dynamic/$program.o" "$OUT/libc_nonshared.a" --as-needed $libraries --no-as-needed "$OUT/libc.so" -o "$OUT/dynamic/$program"
done
