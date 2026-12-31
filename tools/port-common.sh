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
#   port_meson_cross FILE [PKG-CONFIG-DIR...]
#       a Meson cross file for this machine: TheTaaJ's clang for C (and
#       C++ after port_cxx_args) with CFLAGS (CXXFLAGS) and the prefix
#       maps, through ports/mesa/taaj-cc (Mesa's, shared), which links
#       with ld.lld and the C library (and libc++) by name, so Meson's
#       checks link real programs and find missing what libc.a lacks.
#       pkg-config looks only in the PKG-CONFIG-DIRs (other ports'
#       lib/pkgconfig), never the host's; with none, Meson has no
#       pkg-config. Every path and flag it writes is checked first: one
#       with a quote, a backslash or a newline stops the build. Run
#       Meson under port_meson (below).
#   port_meson ARGUMENTS...
#       the host's Meson without CFLAGS, CXXFLAGS, CPPFLAGS, LDFLAGS,
#       PKG_CONFIG_PATH, PKG_CONFIG_LIBDIR, PKG_CONFIG_SYSROOT_DIR or
#       DESTDIR in its environment.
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

port_meson() {
    env -u CC -u CXX -u AR -u CFLAGS -u CXXFLAGS -u CPPFLAGS -u LDFLAGS -u PKG_CONFIG_PATH -u PKG_CONFIG_LIBDIR -u PKG_CONFIG_SYSROOT_DIR \
        -u DESTDIR -u CPATH -u C_INCLUDE_PATH -u CPLUS_INCLUDE_PATH -u OBJC_INCLUDE_PATH -u LIBRARY_PATH \
        "$(command -v meson)" "$@"
}

# (Their variables are pm_ ones: the scripts that call them share the
# shell.)
# Fails unless each argument can stand in single quotes, as a Meson
# string and as a word of the compiler wrappers' shell: no quote,
# backslash or newline (none of TheTaaJ's flags or paths has one), and
# not empty. Run in the script's own shell, never in $(...), so that the
# failure stops the script.
port_meson_check() {
    for pm_word in "$@"; do
        case $pm_word in
            '' | *"'"* | *'\'* | *'
'*) port_fail "a word Meson's cross file cannot hold: '$pm_word'" ;;
        esac
    done
}

# As port_meson_check, and no white space either: for paths, which the
# compiler wrappers' shell takes as one word each (ports/mesa/taaj-cc
# runs them unquoted).
port_meson_path() {
    port_meson_check "$@"
    for pm_word in "$@"; do
        case $pm_word in
            *[[:space:]]*) port_fail "a path with white space, which the compiler wrappers cannot run: '$pm_word'" ;;
        esac
    done
}

# STRING's words (split at white space, never globbed) as a Meson list's
# strings: 'a', 'b'; checked by port_meson_check first.
port_meson_strings() {
    case $- in *f*) pm_noglob=yes ;; *) pm_noglob= ;; esac
    set -f
    pm_first=yes
    for pm_word in $1; do
        [ -n "$pm_first" ] || printf ', '
        printf "'%s'" "$pm_word"
        pm_first=
    done
    [ -n "$pm_noglob" ] || set +f
}

# STRING's words, checked by port_meson_check (never globbed).
port_meson_check_words() {
    case $- in *f*) pm_noglob=yes ;; *) pm_noglob= ;; esac
    set -f
    # shellcheck disable=SC2086
    port_meson_check $1
    [ -n "$pm_noglob" ] || set +f
}

port_meson_cross() {
    pm_file=$1
    shift
    command -v meson > /dev/null || port_fail "no meson on the host (sudo apt install meson)"
    for pm_tool in clang clang++ llvm-ar llvm-strip; do
        command -v $pm_tool > /dev/null || port_fail "no $pm_tool on the host"
    done
    port_meson_path "$OUT" "$PORT_ROOT" "$LIBC_A" "$(command -v clang)" "$(command -v clang++)" "$(command -v llvm-ar)" \
        "$(command -v llvm-strip)"
    [ -z "${LIBCXX_A:-}" ] || port_meson_path "$LIBCXX_A"
    port_meson_check_words "$LDFLAGS ${CXX_LDFLAGS:-} $CFLAGS ${CXXFLAGS:-} $MAP"
    [ $# -eq 0 ] || port_meson_path "$@"
    for pm_mode in c c++; do
        {
            echo "#!/bin/sh"
            echo "# Made by tools/build-$PORT_NAME.sh: ports/mesa/taaj-cc for $ARCH."
            echo "TAAJ_CLANG='$(command -v clang)' TAAJ_CLANGXX='$(command -v clang++)'"
            echo "TAAJ_LDFLAGS='$LDFLAGS' TAAJ_CXX_LDFLAGS='${CXX_LDFLAGS:-}'"
            echo "TAAJ_LIBCXX_A='${LIBCXX_A:-}' TAAJ_LIBC_A='$LIBC_A'"
            echo "export TAAJ_CLANG TAAJ_CLANGXX TAAJ_LDFLAGS TAAJ_CXX_LDFLAGS TAAJ_LIBCXX_A TAAJ_LIBC_A"
            echo "exec '$PORT_ROOT/ports/mesa/taaj-cc' $pm_mode \"\$@\""
        } > "$OUT/taaj-cc-$pm_mode.new"
        chmod +x "$OUT/taaj-cc-$pm_mode.new"
        if cmp -s "$OUT/taaj-cc-$pm_mode.new" "$OUT/taaj-cc-$pm_mode"; then rm -f "$OUT/taaj-cc-$pm_mode.new"; else mv "$OUT/taaj-cc-$pm_mode.new" "$OUT/taaj-cc-$pm_mode"; fi
    done
    if [ $# -gt 0 ]; then
        command -v pkg-config > /dev/null || port_fail "no pkg-config on the host (sudo apt install pkg-config)"
        port_meson_path "$(command -v pkg-config)"
        pm_pkg_config="'$(command -v pkg-config)'"
        pm_pkg_dirs=
        for pm_dir in "$@"; do
            pm_pkg_dirs="$pm_pkg_dirs${pm_pkg_dirs:+, }'$pm_dir'"
        done
    else
        pm_pkg_config="'false'"
        pm_pkg_dirs=
    fi
    {
        echo "# TheTaaJ ($ARCH), for $PORT_NAME's Meson build: tools/build-$PORT_NAME.sh writes this."
        echo "[binaries]"
        echo "c = ['$OUT/taaj-cc-c']"
        [ -z "${CXXFLAGS:-}" ] || echo "cpp = ['$OUT/taaj-cc-c++']"
        echo "ar = '$(command -v llvm-ar)'"
        echo "strip = '$(command -v llvm-strip)'"
        echo "pkg-config = $pm_pkg_config"
        echo
        echo "[built-in options]"
        echo "c_args = [$(port_meson_strings "$CFLAGS $MAP")]"
        [ -z "${CXXFLAGS:-}" ] || echo "cpp_args = [$(port_meson_strings "$CXXFLAGS $MAP")]"
        echo
        echo "[properties]"
        echo "needs_exe_wrapper = true"
        echo "pkg_config_libdir = [$pm_pkg_dirs]"
        echo
        echo "[host_machine]"
        echo "system = 'taaj'"
        echo "cpu_family = '$ARCH'"
        echo "cpu = '$ARCH'"
        echo "endian = 'little'"
    } > "$pm_file.new"
    if cmp -s "$pm_file.new" "$pm_file"; then rm -f "$pm_file.new"; else mv "$pm_file.new" "$pm_file"; fi
}
