# port-common.sh - what the library ports' build scripts share (webkit-1,
# K235's library ports: tools/build-sqlite.sh and the ones after it).
# Sourced, not run: the script sets PORT_NAME first (its name in
# messages), then calls port_args with its own arguments.
#
#   port_args ARCH OUT CFLAGS LDFLAGS LIBC_A
#       checks ARCH (x86_64 or aarch64) and sets ARCH, OUT (made, and
#       absolute), CFLAGS (the Makefile's TAAJ_CFLAGS or TAAJ_A64_CFLAGS
#       with its relative paths made absolute and without -Werror,
#       -Wall, -Wextra, -ffreestanding and -std=: a library is built with
#       its own standard and its warnings are logged, not fatal),
#       TEST_CFLAGS (the same flags with every warning, as errors: the
#       port's own test program is TheTaaJ's code), LDFLAGS (absolute)
#       and LIBC_A (absolute); PORT_CC, the compiler's version, for the
#       script's stamp.
#   port_fetch FILE URL SHA256 WHAT
#       FILE (under host-tools/, which git ignores) downloaded once, one
#       download at a time, and checked against SHA256 every time: a file
#       that differs is never used.
#   port_compile SOURCE OBJECT FLAGS...
#       SOURCE compiled with CFLAGS and FLAGS when OBJECT is older; the
#       compiler's warnings go to OUT/warnings.log.
#   port_archive LIBRARY OBJECTS...
#       the static library, made again when an object is newer.
#   port_link PROGRAM OBJECTS-AND-LIBRARIES...
#       a TheTaaJ program, linked with LDFLAGS and LIBC_A last.
#   port_cmake_toolchain FILE
#       a CMake toolchain file for this machine (C only): TheTaaJ's
#       clang and flags, llvm-ar, nothing of the host's found. CMake's
#       checks link real programs with TheTaaJ's C library, so a
#       function it lacks is found missing. Its Platform/TheTaaJ.cmake
#       is the Qt port's (ports/qt/cmake), shared. Run CMake under
#       port_cmake (below) so the host's CFLAGS and LDFLAGS stay out.
#   port_cmake ARGUMENTS...
#       the host's CMake without CFLAGS, CXXFLAGS, CPPFLAGS or LDFLAGS in
#       its environment (CMake would add them to every compile).
#   port_sibling NAME
#       prints another port's build directory for this machine, beside
#       OUT (build/NAME/ARCH), and fails unless that port is built there
#       (its .taaj-stamp): the Makefile builds it first.
#   port_cxx_args
#       for a C++ port (the Makefile's webkit-port with `c++`, which
#       gives the environment PORT_CXXFLAGS, PORT_CXX_LDFLAGS and
#       PORT_LIBCXX_A: TAAJ_CXXFLAGS, TAAJ_CXX_LDFLAGS and the C++
#       port's libc++.a, or AArch64's): sets CXXFLAGS (absolute, and
#       plain as CFLAGS is), TEST_CXXFLAGS (every warning, as errors),
#       CXX_LDFLAGS (absolute) and LIBCXX_A (absolute). A C++ program is
#       linked as TheTaaJ's C++ programs are (user/cxx.ld), not as PIE.
#   port_cxx_link PROGRAM OBJECTS-AND-LIBRARIES...
#       a TheTaaJ C++ program (or a C program on a C++ library),
#       linked with CXX_LDFLAGS, then LIBCXX_A and LIBC_A last.
#
# Every port keeps its release, hash, licence and patch in
# ports/NAME/UPSTREAM.

PORT_ROOT=$(cd "$(dirname "$0")/.." && pwd)

port_fail() {
    echo "build-$PORT_NAME: $*" >&2
    exit 1
}

# The Makefile's relative -isystem, -I and -T paths, from PORT_ROOT: as
# TAAJ_CFLAGS and TAAJ_LDFLAGS write them, the option and the path as
# two words (a joined -Ipath is passed as it is).
port_absolute() {
    after=
    for word in $1; do
        case $after$word in
            option/*) printf '%s ' "$word" ;;
            option*) printf '%s ' "$PORT_ROOT/$word" ;;
            *) printf '%s ' "$word" ;;
        esac
        case $word in -T | -I | -isystem) after=option ;; *) after= ;; esac
    done
}

port_plain() {
    for word in $1; do
        case $word in -Werror | -Wall | -Wextra | -ffreestanding | -std=*) ;; *) printf '%s ' "$word" ;; esac
    done
}

port_args() {
    [ $# -eq 5 ] || port_fail "usage: build-$PORT_NAME.sh ARCH OUT CFLAGS LDFLAGS LIBC_A"
    ARCH=$1
    case $ARCH in
        x86_64 | aarch64) ;;
        *) port_fail "no such machine: $ARCH (x86_64 or aarch64)" ;;
    esac
    for tool in clang ld.lld llvm-ar llvm-ranlib sha256sum curl flock; do
        command -v "$tool" > /dev/null || port_fail "no $tool on this host"
    done
    mkdir -p "$PORT_ROOT/host-tools" "$2"
    OUT=$(cd "$2" && pwd)
    TEST_CFLAGS=$(port_absolute "$3")
    CFLAGS=$(port_plain "$TEST_CFLAGS")
    LDFLAGS=$(port_absolute "$4")
    [ -f "$5" ] || port_fail "no C library at $5"
    LIBC_A=$(cd "$(dirname "$5")" && pwd)/$(basename "$5")
    MAP="-ffile-prefix-map=$OUT=. -ffile-prefix-map=$PORT_ROOT=."
    # The compiler, for the scripts' stamps: another builds everything again.
    PORT_CC=$(clang --version | head -n 1)
    # One build of this tree at a time; let go at the exit.
    exec 8> "$OUT/.build.lock"
    flock 8
}

port_fetch() {
    exec 9> "$1.lock"
    flock 9
    if [ ! -f "$1" ]; then
        echo "build-$PORT_NAME: downloading $(basename "$1")..."
        curl -sSfL --proto '=https' --tlsv1.2 -o "$1.part" "$2" \
            || { rm -f "$1.part"
                 port_fail "the download failed (no network?): put $(basename "$1") (SHA-256 $3) at $1 to build without one"; }
        mv "$1.part" "$1"
    fi
    exec 9>&-
    echo "$3  $1" | sha256sum -c --quiet - \
        || port_fail "$1 is not $4 (its SHA-256 differs); remove it to download again"
}

port_compile() {
    source=$1 object=$2
    shift 2
    if [ ! -f "$object" ] || [ "$source" -nt "$object" ]; then
        echo "  CC      $(basename "$source") ($PORT_NAME, $ARCH)"
        clang $CFLAGS $MAP "$@" -c "$source" -o "$object" 2>> "$OUT/warnings.log" \
            || { tail -n 20 "$OUT/warnings.log" >&2; port_fail "$source did not compile"; }
    fi
}

port_archive() {
    library=$1
    shift
    if [ ! -f "$library" ] || [ -n "$(find "$@" -newer "$library")" ]; then
        rm -f "$library.new"
        llvm-ar rcsD "$library.new" "$@"
        mv "$library.new" "$library"
    fi
}

port_link() {
    program=$1
    shift
    if [ ! -f "$program" ] || [ -n "$(find "$@" "$LIBC_A" -newer "$program")" ]; then
        echo "  LD      $(basename "$program") ($ARCH)"
        ld.lld $LDFLAGS --gc-sections "$@" "$LIBC_A" -o "$program.new" || port_fail "$(basename "$program") did not link"
        mv "$program.new" "$program"
    fi
}

port_cmake() {
    env -u CFLAGS -u CXXFLAGS -u CPPFLAGS -u LDFLAGS "$(command -v cmake)" "$@"
}

port_cmake_toolchain() {
    {
        echo "# TheTaaJ ($ARCH), for $PORT_NAME's build: tools/build-$PORT_NAME.sh writes this."
        echo "list(APPEND CMAKE_MODULE_PATH $PORT_ROOT/ports/qt/cmake)"
        echo "set(CMAKE_SYSTEM_NAME TheTaaJ)"
        echo "set(CMAKE_SYSTEM_PROCESSOR $ARCH)"
        echo "set(CMAKE_C_COMPILER clang)"
        echo "set(CMAKE_C_FLAGS_INIT \"${CFLAGS}${MAP}\")"
        echo "set(CMAKE_AR $(command -v llvm-ar))"
        echo "set(CMAKE_RANLIB $(command -v llvm-ranlib))"
        echo "set(CMAKE_C_LINK_EXECUTABLE \"ld.lld ${LDFLAGS}<LINK_FLAGS> <OBJECTS> -o <TARGET> --start-group <LINK_LIBRARIES> $LIBC_A --end-group\")"
        echo "set(CMAKE_FIND_ROOT_PATH $OUT/no-root)"
        echo "set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)"
        echo "set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)"
        echo "set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)"
        echo "set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE ONLY)"
    } > "$1.new"
    if cmp -s "$1.new" "$1"; then rm -f "$1.new"; else mv "$1.new" "$1"; fi
}

port_sibling() {
    sibling=$(dirname "$(dirname "$OUT")")/$1/$ARCH
    [ -f "$sibling/.taaj-stamp" ] || port_fail "$1 is not built at $sibling (make $1 for $ARCH first)"
    echo "$sibling"
}

port_cxx_args() {
    [ -n "${PORT_CXXFLAGS:-}" ] && [ -n "${PORT_CXX_LDFLAGS:-}" ] && [ -n "${PORT_LIBCXX_A:-}" ] \
        || port_fail "a C++ port: PORT_CXXFLAGS, PORT_CXX_LDFLAGS and PORT_LIBCXX_A come from the Makefile (webkit-port with c++)"
    TEST_CXXFLAGS=$(port_absolute "$PORT_CXXFLAGS")
    CXXFLAGS=$(port_plain "$TEST_CXXFLAGS")
    CXX_LDFLAGS=$(port_absolute "$PORT_CXX_LDFLAGS")
    [ -f "$PORT_LIBCXX_A" ] || port_fail "no C++ library at $PORT_LIBCXX_A"
    LIBCXX_A=$(cd "$(dirname "$PORT_LIBCXX_A")" && pwd)/$(basename "$PORT_LIBCXX_A")
}

port_cxx_link() {
    program=$1
    shift
    if [ ! -f "$program" ] || [ -n "$(find "$@" "$LIBCXX_A" "$LIBC_A" -newer "$program")" ]; then
        echo "  LD      $(basename "$program") ($ARCH)"
        ld.lld $CXX_LDFLAGS "$@" "$LIBCXX_A" "$LIBC_A" -o "$program.new" || port_fail "$(basename "$program") did not link"
        mv "$program.new" "$program"
    fi
}
