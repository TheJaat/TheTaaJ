#!/bin/sh
# build-cxx.sh - C++ for TheTaaJ, for one CPU: LLVM's C++ runtimes
# (ports/llvm), cross-compiled by clang.
#
#   usage: build-cxx.sh ARCH OUT CXXFLAGS [shared C_DIR]
#
#   ARCH      x86_64 or aarch64
#   OUT       the directory to build in (made if need be)
#   CXXFLAGS  clang's flags for a TheTaaJ C++ program (TAAJ_CXXFLAGS),
#             without -Wall, -Wextra and -Werror - they are added for
#             TheTaaJ's own programs, not for upstream's code - and
#             without the include paths, which this script adds
#
# What it leaves in OUT:
#
#   include/c++/v1/  libc++'s headers, its __config_site
#                    (ports/llvm/taaj), and libc++abi's cxxabi.h
#   include/         libunwind's unwind.h and libunwind.h
#   libc++.a         the three libraries in one archive, so a program
#                    is linked with libc++.a and libc.a and nothing else:
#
#     libunwind   walks the stack when an exception is thrown, reading
#                 the tables (.eh_frame) the compiler writes for each
#                 function; on TheTaaJ it finds them between symbols
#                 that user/cxx.ld defines (_LIBUNWIND_IS_BAREMETAL)
#     libc++abi   the language's runtime: throw and catch, typeinfo
#                 and dynamic_cast, new and delete, the guards of
#                 function-local statics, the demangler
#     libc++      the standard library: strings, containers,
#                 algorithms, iostreams, ...
#
# With "shared C_DIR" (K216 step 7, k216-shared-7) the same sources are
# compiled a second time, position-independent, in OUT/obj-pic, and
# linked as two shared libraries in OUT/shared, against C_DIR's libc.so
# (tools/build-libc-so.sh) - libc++.a and OUT/obj are not touched:
#
#   libunwind.so  libunwind alone, finding each object's tables through
#                 libc's dl_iterate_phdr (PT_GNU_EH_FRAME of the program
#                 and of every library imaged linked in, shlib-6), not
#                 between cxx.ld's symbols: a throw crosses objects. Its
#                 own library, as LLVM's build makes it, so that a
#                 process has one unwinder - C++ programs' through
#                 libc++.so, Rust's std's (libstd-*.so) too.
#   libc++.so     libc++abi and libc++, needing libunwind.so and libc.so.
#                 Not -Bsymbolic: a program's own operator new, and its
#                 copies of inline functions and typeinfo, are what
#                 libc++.so's references find (imaged resolves the
#                 program first, as any ELF dynamic linker does).
#
# Both are linked -z now (imaged binds everything before the start),
# -z defs (every symbol found in what they name: a missing one fails
# here, not on TheTaaJ), with --eh-frame-hdr and the float-ABI note
# (C_DIR/pic/library_note.o: imaged refuses a library without one); the
# compiler's helpers come from C_DIR/libc_nonshared.a's, each library its
# own hidden copy (libc.so does not export them, build-libc-so.sh).
#
# The part of libc++ that needs what TheTaaJ does not have yet - time
# zones - is left out (see ports/llvm/taaj/__config_site). <filesystem>,
# std::random_device and wide characters came in with J40. Upstream's own build is CMake; the
# lists of sources here follow its CMakeLists.txt for that configuration.
# Threads are in, on the C library's pthreads (libc/include/pthread.h,
# libc/src/threads.rs); thread_local variables are ELF thread-local
# storage, as in C and Rust (entry 104: no more -femulated-tls).
#
# KEEP_GOING=1 in the environment goes on past a file that does not
# compile, to see every error at once - for porting; the archive made
# then is missing those files.

set -eu
ARCH=$1
OUT=$2
CXXFLAGS=$3
SHARED=""
case ${4:-} in
    "") ;;
    shared)
        SHARED=yes
        C_DIR=$(cd "${5:?build-cxx: shared needs the C build directory (libc.so)}" && pwd)
        [ -f "$C_DIR/libc.so" ] && [ -f "$C_DIR/libc_nonshared.a" ] && [ -f "$C_DIR/pic/library_note.o" ] || {
            echo "build-cxx: no libc.so build in $C_DIR (make libc-shared64 or libc-shared-aarch64)" >&2
            exit 2
        }
        # The static build's -fno-pic becomes -fPIC; -fno-plt: every call
        # out of the library through its GOT, filled by imaged ahead of
        # time (as libc.so's own, build-libc-so.sh).
        CXXFLAGS=$(echo " $CXXFLAGS " | sed 's/ -fno-pic / -fPIC -fno-plt /')
        case $CXXFLAGS in *-fPIC*) ;; *) echo "build-cxx: no -fno-pic in CXXFLAGS to replace" >&2; exit 2 ;; esac
        ;;
    *) echo "build-cxx: the fourth argument is \"shared\" or nothing" >&2; exit 2 ;;
esac
# The objects' directory: obj for libc++.a (and Rust's libunwind.a,
# the Makefile's rust-std-libs), obj-pic for the shared libraries.
OBJ=obj
[ -z "$SHARED" ] || OBJ=obj-pic
ROOT=$(cd "$(dirname "$0")/.." && pwd)
LLVM=$ROOT/ports/llvm

case $ARCH in
    x86_64|aarch64) ;;
    *) echo "build-cxx: no such CPU: $ARCH" >&2; exit 2 ;;
esac

mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
# One build of this directory at a time (build-lock-1): make test64
# builds it for a part while another part's own `$(MAKE) run-disk`
# (stick64-test, llvm64-test) builds it in a second make, in the same
# directory - one run's rm took what the other was copying (full-1217:
# git64 and git-aarch64 failed, and the four git tests never ran).
exec 8> "$OUT/.build.lock"
flock 8
rm -rf "${OUT:?}/$OBJ" "$OUT/include.new"
mkdir -p "$OUT/include.new/c++/v1" "$OUT/$OBJ/unwind" "$OUT/$OBJ/cxxabi" "$OUT/$OBJ/cxx"

# The headers, as a program sees them: made in include.new, then put in
# include file by file, only where one is new or its words changed. The
# LLVM port includes them in every file it compiles (tools/build-llvm.py
# compiles a file again when a header it read is newer): copied afresh
# each time libc++ was built - for any change to libc/include - they made
# all of LLVM compile again, about 13 minutes of each night test's 24.
cp -r "$LLVM/libcxx/include/." "$OUT/include.new/c++/v1/"
rm -f "$OUT/include.new/c++/v1/CMakeLists.txt" "$OUT/include.new/c++/v1/__config_site.in"
cp "$LLVM/taaj/__config_site" "$OUT/include.new/c++/v1/"
# What a failed check inside libc++ does (none are on: hardening is
# off in __config_site): upstream's default, as CMake would put it.
cp "$LLVM/libcxx/vendor/llvm/default_assertion_handler.in" "$OUT/include.new/c++/v1/__assertion_handler"
cp "$LLVM/libcxxabi/include/cxxabi.h" "$LLVM/libcxxabi/include/__cxxabi_config.h" "$OUT/include.new/c++/v1/"
for f in unwind.h unwind_arm_ehabi.h unwind_itanium.h libunwind.h __libunwind_config.h; do
    cp "$LLVM/libunwind/include/$f" "$OUT/include.new/"
done
(cd "$OUT/include.new" && find . -type f) | while IFS= read -r f; do
    if ! cmp -s "$OUT/include.new/$f" "$OUT/include/$f"; then
        mkdir -p "$(dirname "$OUT/include/$f")"
        cp "$OUT/include.new/$f" "$OUT/include/$f"
    fi
done
# And none left that libc++ no longer has.
if [ -d "$OUT/include" ]; then
    (cd "$OUT/include" && find . -type f) | while IFS= read -r f; do
        [ -e "$OUT/include.new/$f" ] || rm -f "$OUT/include/$f"
    done
fi
rm -rf "$OUT/include.new"

INCLUDES="-nostdinc++ -isystem $OUT/include/c++/v1 -isystem $OUT/include -isystem $ROOT/libc/include"
# No program says where it was built (privacy-paths-1, cxx-paths-1): the
# sources are compiled by their full paths, and libunwind's and
# libc++abi's checks write __FILE__ into the library - 8 of this
# machine's paths in libc++.a, and so in every C++ program, in clang and
# ld.lld, and in every Rust program with std (its unwinder is libunwind's
# objects). Mapped as tools/rustc-remap.sh maps Rust's: this tree to
# ".", the home directory to "~" (the longest prefix wins, in either
# order: a path in the tree becomes "ports/llvm/...", whatever is under
# HOME). Only the strings change: no flag LLVM's own compiles see, so
# LLVM is linked again with the new libc++.a, not compiled again.
case ${HOME:-/} in
    /) PREFIX_MAPS="-ffile-prefix-map=$ROOT=." ;;
    *) PREFIX_MAPS="-ffile-prefix-map=$HOME=~ -ffile-prefix-map=$ROOT=." ;;
esac
# shellcheck disable=SC2086 # the flags are words
compile() { # compile OUTDIR SOURCE EXTRA-FLAGS...
    dir=$1; src=$2; shift 2
    obj=$dir/$(basename "$src" | sed 's/\.[^.]*$//').o
    echo "  CXX     ports/llvm/${src#"$LLVM"/} ($ARCH)"
    case $src in
        *.c) clang $(echo " $CXXFLAGS " | sed -e 's/ -std=[^ ]* / -std=c11 /') $PREFIX_MAPS $INCLUDES "$@" -c "$src" -o "$obj" ;;
        *)   clang $(echo " $CXXFLAGS " | sed -e "s/ -std=[^ ]* / -std=$STD /") $PREFIX_MAPS $INCLUDES "$@" -c "$src" -o "$obj" ;;
    esac || [ -n "${KEEP_GOING:-}" ]
}

# Each library in the C++ its upstream build uses: libunwind 17,
# libc++abi 23, libc++ 26 (programs get CXXFLAGS' own).
#
# libunwind: C, C++ without exceptions of its own, and the assembly
# that saves and restores every register. With threads (J16): its cache
# of the tables it has found is shared by every thread that unwinds, and
# taken under a pthread_rwlock - built _LIBUNWIND_HAS_NO_THREADS, from
# before programs had threads, two threads throwing at once could each
# change it under the other.
#
# Shared, it is not _LIBUNWIND_IS_BAREMETAL: then libunwind takes the
# ordinary ELF way (config.h: dl_iterate_phdr, and dladdr for a frame's
# name) - the tables of whichever object holds an address.
STD=c++17
UNWIND_WHERE=-D_LIBUNWIND_IS_BAREMETAL
[ -z "$SHARED" ] || UNWIND_WHERE=""
# shellcheck disable=SC2086 # UNWIND_WHERE: one flag or none
for src in libunwind.cpp UnwindLevel1.c UnwindLevel1-gcc-ext.c UnwindRegistersRestore.S UnwindRegistersSave.S; do
    compile "$OUT/$OBJ/unwind" "$LLVM/libunwind/src/$src" \
        -I"$LLVM/libunwind/include" $UNWIND_WHERE \
        -fno-exceptions -fno-rtti -funwind-tables
done

# libc++abi.
STD=c++23
for src in cxa_aux_runtime.cpp cxa_default_handlers.cpp cxa_demangle.cpp cxa_exception_storage.cpp \
           cxa_guard.cpp cxa_handlers.cpp cxa_vector.cpp cxa_virtual.cpp stdlib_exception.cpp \
           stdlib_stdexcept.cpp stdlib_typeinfo.cpp abort_message.cpp fallback_malloc.cpp \
           private_typeinfo.cpp stdlib_new_delete.cpp cxa_exception.cpp cxa_personality.cpp \
           cxa_thread_atexit.cpp; do
    compile "$OUT/$OBJ/cxxabi" "$LLVM/libcxxabi/src/$src" \
        -I"$LLVM/libcxxabi/include" -I"$LLVM/libcxx/src" \
        -D_LIBCXXABI_BUILDING_LIBRARY -D_LIBCPP_BUILDING_LIBRARY \
        -DLIBCXXABI_USE_LLVM_UNWINDER
done

# libc++. Its from_chars for floating-point numbers is LLVM libc's
# (ports/llvm/libc/shared), in a namespace of its own, as upstream's
# llvm-libc-common-utilities has it.
STD=c++26
# (Its sources wrap themselves in `#pragma clang attribute push` regions
# of ABI attributes - visibility, abi_tag - and clang 23 says, for each
# such region, which attributes found nothing there to apply to:
# hundreds of lines about upstream's code, not TheTaaJ's, hence the two
# -Wno- below.)
# (filesystem/path.cpp and its two companions are in every build, as in
# upstream's list: without _LIBCPP_HAS_FILESYSTEM they come out empty,
# like fstream.cpp.)
for src in algorithm.cpp any.cpp bind.cpp call_once.cpp charconv.cpp chrono.cpp error_category.cpp \
           exception.cpp expected.cpp filesystem/filesystem_clock.cpp filesystem/filesystem_error.cpp \
           filesystem/path.cpp functional.cpp hash.cpp memory.cpp memory_resource.cpp \
           new_handler.cpp new_helpers.cpp optional.cpp print.cpp random_shuffle.cpp ryu/d2fixed.cpp \
           ryu/d2s.cpp ryu/f2s.cpp stdexcept.cpp string.cpp system_error.cpp typeinfo.cpp valarray.cpp \
           variant.cpp vector.cpp verbose_abort.cpp \
           fstream.cpp ios.cpp ios.instantiations.cpp iostream.cpp locale.cpp ostream.cpp regex.cpp \
           strstream.cpp text_encoding.cpp \
           atomic.cpp barrier.cpp condition_variable_destructor.cpp condition_variable.cpp future.cpp \
           mutex_destructor.cpp mutex.cpp shared_mutex.cpp thread.cpp \
           random.cpp \
           filesystem/directory_entry.cpp filesystem/directory_iterator.cpp filesystem/filesystem_clock.cpp \
           filesystem/filesystem_error.cpp filesystem/operations.cpp filesystem/path.cpp; do
    compile "$OUT/$OBJ/cxx" "$LLVM/libcxx/src/$src" \
        -I"$LLVM/libcxx/src" -I"$LLVM/libcxxabi/include" -isystem "$LLVM/libc" \
        -DLIBC_NAMESPACE=__llvm_libc_common_utils \
        -D_LIBCPP_BUILDING_LIBRARY -DLIBCXX_BUILDING_LIBCXXABI \
        -Wno-user-defined-literals -Wno-pragma-clang-attribute -Wno-ignored-attributes
done

if [ -n "$SHARED" ]; then
    case $ARCH in
        # Segments 64 KiB apart on AArch64, as libc.so's (K205).
        aarch64) SO_PAGES="-z max-page-size=65536" ;;
        *) SO_PAGES="" ;;
    esac
    mkdir -p "$OUT/shared" "$OUT/obj-pic/builtins"
    # The compiler's helpers: libc_nonshared.a without dynamic_start.o,
    # which is a program's start. ld.lld takes an archive's member for a
    # symbol a shared library on the line needs, and libc.so needs the
    # program's __taaj_program_array - so with the whole archive each
    # library took a program's start, and its own __dso_handle beside
    # library_note.o's ("duplicate symbol: __dso_handle", the first link).
    members=$("${LLVM_AR:-llvm-ar}" t "$C_DIR/libc_nonshared.a" | grep -vx dynamic_start.o)
    rm -f "$OUT/obj-pic/builtins.a"
    # shellcheck disable=SC2086 # one name per word
    (cd "$OUT/obj-pic/builtins" && "${LLVM_AR:-llvm-ar}" x "$C_DIR/libc_nonshared.a" $members &&
        "${LLVM_AR:-llvm-ar}" rcs ../builtins.a $members)
    # shellcheck disable=SC2086 # SO_PAGES is words
    so() { # so NAME OBJECTS...: OUT/shared/NAME, linked as said above
        name=$1; shift
        echo "  LD      $name ($ARCH)"
        ld.lld -shared -z now -z defs --gc-sections -s --eh-frame-hdr $SO_PAGES -soname "$name" \
            "$@" "$C_DIR/pic/library_note.o" "$OUT/obj-pic/builtins.a" "$C_DIR/libc.so" -o "$OUT/shared/$name.new" &&
            mv -f "$OUT/shared/$name.new" "$OUT/shared/$name"
    }
    so libunwind.so "$OUT"/obj-pic/unwind/*.o
    so libc++.so "$OUT"/obj-pic/cxxabi/*.o "$OUT"/obj-pic/cxx/*.o "$OUT/shared/libunwind.so"
    # libc++.so's own calls of operator new must go through its GOT -
    # a relocation imaged binds, the program's definition first - not be
    # bound inside it (-Bsymbolic, or a hidden operator new), or a
    # program's replacement would never see the library's allocations
    # (cxxnew, cxx-test.sh's == new ==).
    if ! "${LLVM_READELF:-llvm-readelf}" -r "$OUT/shared/libc++.so" | grep -q ' _Znwm'; then
        echo "build-cxx: libc++.so binds operator new to its own: a program could not replace it" >&2
        exit 1
    fi
    # Neither may hold a program's start: its __taaj_program_array would
    # be found before the program's.
    for name in libunwind.so libc++.so; do
        if "${LLVM_NM:-llvm-nm}" -D --defined-only "$OUT/shared/$name" | grep -q ' __taaj_program_array$'; then
            echo "build-cxx: $name took a program's start from libc_nonshared.a" >&2
            exit 1
        fi
    done
    exit 0
fi

echo "  AR      libc++.a ($ARCH)"
rm -f "$OUT/libc++.a"
"${LLVM_AR:-llvm-ar}" rcs "$OUT/libc++.a" "$OUT"/obj/unwind/*.o "$OUT"/obj/cxxabi/*.o "$OUT"/obj/cxx/*.o
