#!/bin/sh
# build-mesa.sh - Mesa 25.0.7 (ports/mesa, K230) for TheTaaJ: its
# software renderer (gallium's softpipe) behind OSMesa, built static.
#
#   usage: build-mesa.sh ARCH OUT CFLAGS CXXFLAGS LDFLAGS CXX_LDFLAGS LIBCXX_A LIBC_A [LLVM_JIT]
#          build-mesa.sh host OUT
#
#   ARCH         x86_64 or aarch64 (mesa-2); or
#                host: the same Mesa, options and patches built for the
#                machine this runs on (Linux), and its osmesa-test run
#                there - the picture TheTaaJ's must equal (the hash in
#                ports/mesa/osmesa-test.c came from it)
#   OUT          where it is built: OUT/mesa-25.0.7 (Mesa's tree, as
#                ports/mesa/patches leave it), OUT/build (Meson's build
#                directory: libOSMesa.a, in src/gallium/targets/osmesa,
#                and the static libraries of Mesa's under it),
#                OUT/osmesa-test, the first program (ports/mesa/osmesa-test.c),
#                and (mesa-3) OUT/glspin, GL in a window, with
#                OUT/libglwindow.a (ports/mesa/glwindow.c: OSMesa on a
#                TheTaaJ window) - for the host, glspin with no window
#   CFLAGS       the Makefile's TAAJ_CFLAGS
#   CXXFLAGS     its TAAJ_CXXFLAGS
#   LDFLAGS      its TAAJ_LDFLAGS (ld.lld's, for a C program)
#   CXX_LDFLAGS  its TAAJ_CXX_LDFLAGS (for a program with C++ in it:
#                Mesa's GLSL compiler is C++, so every program using it)
#   LIBCXX_A     the C++ port's libc++.a; LIBC_A TheTaaJ's C library
#   LLVM_JIT     (k230-llvmpipe-1) the tree of LLVM's JIT libraries for
#                TheTaaJ (make llvm-jit64: tools/build-llvm.py's lib:
#                mode): Mesa is then built with llvmpipe beside softpipe,
#                llvmpipe first - its shaders compiled to machine code by
#                LLVM as the program runs, in a program given the jit
#                handle (its manifest's `uses jit`); without the handle
#                Mesa says so and takes softpipe (05-llvmpipe-jit.patch).
#                Mesa finds LLVM through OUT/llvm-config, written here.
#
# Mesa's build is Meson's, and Mesa makes many of its sources with Python
# scripts that use Mako templates. Neither Meson nor Mako is a package of
# every host, and the versions matter, so both are downloaded once into
# host-tools/ beside Mesa's release (git ignores host-tools), each
# checked against its SHA-256, and used from there: Meson and Mako are
# pure Python, run from their unpacked wheels with the host's python3.
# The host's python3 must have PyYAML and packaging (Mesa's meson.build
# asks), as Ubuntu's has. Ninja is the host's, or one built from
# ports/ninja as cmake64 builds it.
#
# Meson is given a cross file (OUT/machine.ini) for TheTaaJ: the compilers
# are OUT/taaj-cc-c and OUT/taaj-cc-c++, ports/mesa/taaj-cc with this
# build's clang, flags and libraries filled in - clang to compile, ld.lld
# to link, so that the links Meson tries while it configures find what
# TheTaaJ's libc.a has and nothing of the host's.
#
# A new patch, or a change to taaj-cc, unpacks the release again (and
# so builds all of Mesa again); a change to the cross file or the
# options configures it afresh; a newer C library configures it again,
# keeping what is compiled (what its checks find may have changed). A
# change to this script alone does neither (mesa-2): the 878 steps are
# long, and what the script makes is compared by itself.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
absolute() { # the Makefile's relative -isystem and -T paths, from ROOT
    after=
    for word in $1; do
        case $after$word in
            option/*) printf '%s ' "$word" ;;
            option*) printf '%s ' "$ROOT/$word" ;;
            *) printf '%s ' "$word" ;;
        esac
        case $word in -T | -I | -isystem) after=option ;; *) after= ;; esac
    done
}
# TheTaaJ's flags without what Mesa decides for itself or cannot take:
# -std= (Mesa says c11 and c++17), -Wall -Wextra -Werror (TheTaaJ's own
# code's; Mesa has its own warnings and its code warns under ours), and
# -ffreestanding: it also means -fno-builtin, so every memcpy and
# memset of a span or a pixel would be a call - a renderer's inner
# loops. Mesa is hosted code; libc's headers are the same either way
# (-nostdlibinc and -isystem stay).
plain() {
    for word in $1; do
        case $word in -std=* | -Werror | -Wall | -Wextra | -ffreestanding) ;; *) printf '%s ' "$word" ;; esac
    done
}
ARCH=$1
OUT=$2
if [ "$ARCH" != host ]; then
    CFLAGS=$(plain "$(absolute "$3")")
    CXXFLAGS=$(plain "$(absolute "$4")")
    LDFLAGS=$(absolute "$5")
    CXX_LDFLAGS=$(absolute "$6")
    LIBCXX_A=$(cd "$(dirname "$7")" && pwd)/$(basename "$7")
    LIBC_A=$(cd "$(dirname "$8")" && pwd)/$(basename "$8")
    LLVM_JIT=
    if [ -n "${9:-}" ]; then
        [ -d "$9/lib" ] || { echo "build-mesa: no LLVM JIT libraries in $9 (make llvm-jit64)" >&2; exit 1; }
        LLVM_JIT=$(cd "$9" && pwd)
    fi
else
    LLVM_JIT=
fi
PORT=$ROOT/ports/mesa
VERSION=25.0.7
# Mesa publishes each release's SHA-256 in its release notes
# (https://docs.mesa3d.org/relnotes/25.0.7.html), beside the signature.
SHA256=592272df3cf01e85e7db300c449df5061092574d099da275d19e97ef0510f8a6
TARBALL=$ROOT/host-tools/mesa-$VERSION.tar.xz
MESON_VERSION=1.13.1
MESON_SHA256=a00d772ab99f1388b360f9641563927261b27856f61d0f34e3efee791967acf7
MESON_WHL=$ROOT/host-tools/meson-$MESON_VERSION-py3-none-any.whl
MAKO_VERSION=1.4.3
MAKO_SHA256=723296007c870bfd6b3f0c3230dba7198096e5269297ebf5e4eff9e7ffa39d4f
MAKO_WHL=$ROOT/host-tools/mako-$MAKO_VERSION-py3-none-any.whl

case $ARCH in
    x86_64 | aarch64 | host) ;;
    *) echo "build-mesa: no such machine: $ARCH (x86_64, aarch64, or host)" >&2; exit 2 ;;
esac
for tool in python3 ld.lld clang clang++ llvm-ar llvm-strip bison flex; do
    command -v "$tool" > /dev/null || { echo "build-mesa: no $tool on this host" >&2; exit 1; }
done
python3 -c 'import yaml, packaging' 2> /dev/null \
    || { echo "build-mesa: the host's python3 has no PyYAML or packaging, which Mesa's build needs (sudo apt install python3-yaml python3-packaging)" >&2; exit 1; }

mkdir -p "$ROOT/host-tools" "$OUT"
OUT=$(cd "$OUT" && pwd)
# One build of this directory at a time, as the other ports'.
exec 8> "$OUT/.build.lock"
flock 8

# fetch FILE URL SHA256 WHAT: downloaded once, one download at a time,
# and checked every time.
fetch() {
    exec 9> "$1.lock"
    flock 9
    if [ ! -f "$1" ]; then
        echo "build-mesa: downloading $(basename "$1")..."
        curl -sSfL -o "$1.part" "$2" \
            || { rm -f "$1.part"
                 echo "build-mesa: the download failed (no network?): put $(basename "$1") (SHA-256 $3) at $1 to build without one" >&2
                 exit 1; }
        mv "$1.part" "$1"
    fi
    exec 9>&-
    echo "$3  $1" | sha256sum -c --quiet - \
        || { echo "build-mesa: $1 is not $4 (its SHA-256 differs); remove it to download again" >&2; exit 1; }
}
fetch "$TARBALL" "https://archive.mesa3d.org/mesa-$VERSION.tar.xz" "$SHA256" "Mesa $VERSION's source"
fetch "$MESON_WHL" "https://files.pythonhosted.org/packages/03/61/c3c6dffe016ccdbb39811912124207cbc184720c37db79fc16536c738038/meson-$MESON_VERSION-py3-none-any.whl" "$MESON_SHA256" "Meson $MESON_VERSION"
fetch "$MAKO_WHL" "https://files.pythonhosted.org/packages/6d/a0/053d6af3e8f871e0073b4a36732d9e65be77a72e5434c31b94f6af78a6bb/mako-$MAKO_VERSION-py3-none-any.whl" "$MAKO_SHA256" "Mako $MAKO_VERSION"

# Meson and Mako, unpacked (a wheel is a zip of the package as installed).
PYTOOLS=$OUT/pytools
if [ ! -f "$PYTOOLS/.stamp" ] || [ "$(cat "$PYTOOLS/.stamp")" != "$MESON_SHA256 $MAKO_SHA256" ]; then
    rm -rf "$PYTOOLS"
    mkdir -p "$PYTOOLS"
    python3 -I -c 'import sys, zipfile
for wheel in sys.argv[2:]:
    zipfile.ZipFile(wheel).extractall(sys.argv[1])' "$PYTOOLS" "$MESON_WHL" "$MAKO_WHL"
    echo "$MESON_SHA256 $MAKO_SHA256" > "$PYTOOLS/.stamp"
fi
# Mesa's generators run with Meson's python3, and find Mako by this.
PYTHONPATH=$PYTOOLS
export PYTHONPATH
# Meson from a script beside its package (so it finds it first on
# sys.path): Meson writes the command it was run with into build.ninja
# for the steps it runs itself, and "python3 -c ..." would not do.
printf 'import sys\nfrom mesonbuild.mesonmain import main\nsys.exit(main())\n' > "$PYTOOLS/meson.py.new"
cmp -s "$PYTOOLS/meson.py.new" "$PYTOOLS/meson.py" 2>/dev/null || mv "$PYTOOLS/meson.py.new" "$PYTOOLS/meson.py"
rm -f "$PYTOOLS/meson.py.new"
meson() { python3 "$PYTOOLS/meson.py" "$@"; }

# Ninja: the host's, or ports/ninja's built for the host.
if command -v ninja > /dev/null; then
    NINJA=$(command -v ninja)
else
    NINJA=$OUT/host-ninja/ninja
    if [ ! -x "$NINJA" ]; then
        echo "  NINJA   ninja for the host (ports/ninja)"
        mkdir -p "$OUT/host-ninja"
        for source in "$ROOT"/ports/ninja/*.cc; do
            clang++ -std=c++17 -O1 -DUSE_PPOLL -DNINJA_PYTHON=\"python3\" -w -c "$source" \
                -o "$OUT/host-ninja/$(basename "$source" .cc).o"
        done
        clang++ "$OUT"/host-ninja/*.o -o "$NINJA"
        rm -f "$OUT"/host-ninja/*.o
    fi
fi
export NINJA

# The source, changed for TheTaaJ by ports/mesa/patches, in order.
SRC=$OUT/mesa-$VERSION
BUILD=$OUT/build
# Not the script itself (mesa-2): a script change made the whole tree,
# and so the whole build, again. The release's version is in it.
stamp=$( (echo "$VERSION"; cat "$PORT"/patches/*.patch "$PORT/taaj-cc") | sha256sum | cut -d' ' -f1)
if [ ! -f "$SRC/.taaj-stamp" ] || [ "$(cat "$SRC/.taaj-stamp")" != "$stamp" ]; then
    echo "build-mesa: making the tree in $SRC..."
    rm -rf "$SRC" "$BUILD"
    mkdir -p "$SRC"
    tar -xJf "$TARBALL" -C "$SRC" --strip-components=1
    for patch in "$PORT"/patches/*.patch; do
        patch -p1 -s -d "$SRC" < "$patch" || { echo "build-mesa: $patch does not apply" >&2; exit 1; }
    done
    echo "$stamp" > "$SRC/.taaj-stamp"
fi
# The first program, built beside libOSMesa (03-osmesa-test.patch): put
# in whenever it changed, and ninja compiles it again - not the tree
# made afresh, which would build all of Mesa again.
cmp -s "$PORT/osmesa-test.c" "$SRC/src/gallium/targets/osmesa/taaj-osmesa-test.c" \
    || cp "$PORT/osmesa-test.c" "$SRC/src/gallium/targets/osmesa/taaj-osmesa-test.c"
# And vkspin, beside lavapipe (06-lavapipe-static.patch), with LLVM's JIT.
if [ -n "$LLVM_JIT" ]; then
    cmp -s "$PORT/vkspin.c" "$SRC/src/gallium/targets/lavapipe/taaj-vkspin.c" \
        || cp "$PORT/vkspin.c" "$SRC/src/gallium/targets/lavapipe/taaj-vkspin.c"
fi

# Meson's list of strings, from a shell word list.
strings() {
    first=yes
    for word in $1; do
        [ -n "$first" ] || printf ', '
        printf "'%s'" "$word"
        first=
    done
}
# The prefix map takes this machine's directories out of __FILE__
# (asserts keep it) so the bytes are the same wherever it is built.
MAP="-ffile-prefix-map=$OUT=. -ffile-prefix-map=$ROOT=."

if [ "$ARCH" = host ]; then
    # For the host: the same clang (LLVM 23, first on the Makefile's
    # PATH) as for TheTaaJ, so that the two pictures come from the same
    # compiler; nothing of the host's libraries (no pkg-config), as for
    # TheTaaJ. glibc 2.43's string.h and stdlib.h give memchr, strchr
    # and bsearch C23's const-keeping types, and three of Mesa 25.0's
    # lines assign their answer to a pointer without const - an error
    # under Mesa's -Werror=incompatible-pointer-types, though the code is
    # right: a warning on the host (TheTaaJ's libc has C11's types).
    NOT_CONST=-Wno-error=incompatible-pointer-types-discards-qualifiers
    cat > "$OUT/machine.ini.new" <<EOF
# The host, for Mesa's Meson build: tools/build-mesa.sh writes this.
[binaries]
c = ['$(command -v clang)']
cpp = ['$(command -v clang++)']
ar = '$(command -v llvm-ar)'
strip = '$(command -v llvm-strip)'
pkg-config = 'false'

[built-in options]
c_args = [$(strings "$MAP $NOT_CONST")]
cpp_args = [$(strings "$MAP")]
EOF
    MACHINE="--native-file=$OUT/machine.ini"
else
# The compilers, ports/mesa/taaj-cc with this build's tools filled in.
for mode in c c++; do
    {
        echo "#!/bin/sh"
        echo "# Made by tools/build-mesa.sh: ports/mesa/taaj-cc for $ARCH."
        echo "TAAJ_CLANG='$(command -v clang)' TAAJ_CLANGXX='$(command -v clang++)'"
        echo "TAAJ_LDFLAGS='$LDFLAGS' TAAJ_CXX_LDFLAGS='$CXX_LDFLAGS'"
        echo "TAAJ_LIBCXX_A='$LIBCXX_A' TAAJ_LIBC_A='$LIBC_A'"
        echo "export TAAJ_CLANG TAAJ_CLANGXX TAAJ_LDFLAGS TAAJ_CXX_LDFLAGS TAAJ_LIBCXX_A TAAJ_LIBC_A"
        echo "exec '$PORT/taaj-cc' $mode \"\$@\""
    } > "$OUT/taaj-cc-$mode.new"
    chmod +x "$OUT/taaj-cc-$mode.new"
    cmp -s "$OUT/taaj-cc-$mode.new" "$OUT/taaj-cc-$mode" 2>/dev/null || mv "$OUT/taaj-cc-$mode.new" "$OUT/taaj-cc-$mode"
    rm -f "$OUT/taaj-cc-$mode.new"
done

# LLVM for Mesa's Meson (its config-tool way): what Meson asks
# llvm-config, answered for the JIT libraries build-llvm.py made for
# TheTaaJ. The version and the components are the host's LLVM's (the
# same release, ports/llvm); the libraries are every one built there -
# lib: mode built each library a component needs with all it needs in
# turn, and ld.lld takes archives in any order. Static, no RTTI (LLVM
# is built without, so Mesa's C++ is too: -Dcpp_rtti=false), and no
# system libraries: all LLVM needs of the system is in libc.a.
if [ -n "$LLVM_JIT" ]; then
    HOST_CONFIG=$ROOT/host-tools/llvm-23.1.5/bin/llvm-config
    [ -x "$HOST_CONFIG" ] || { echo "build-mesa: no $HOST_CONFIG (make host-llvm)" >&2; exit 1; }
    LLVM_VERSION=$("$HOST_CONFIG" --version)
    LLVM_COMPONENTS=$("$HOST_CONFIG" --components)
    LLVM_ARCHIVES=$(ls "$LLVM_JIT"/lib/LLVM*.a | tr '\n' ' ')
    {
        echo "#!/bin/sh"
        echo "# Made by tools/build-mesa.sh: llvm-config for LLVM's JIT for TheTaaJ"
        echo "# ($LLVM_JIT), for Mesa's Meson build."
        echo 'for word; do'
        echo '    case $word in'
        echo "        --version) echo '$LLVM_VERSION' ;;"
        echo "        --components) echo '$LLVM_COMPONENTS' ;;"
        echo "        --cppflags | --cflags | --cxxflags) echo '-I$LLVM_JIT/gen/include -I$ROOT/ports/llvm/llvm/include -D__STDC_CONSTANT_MACROS -D__STDC_FORMAT_MACROS -D__STDC_LIMIT_MACROS' ;;"
        echo "        --libs | --libfiles) echo '$LLVM_ARCHIVES' ;;"
        echo "        --ldflags) echo '-L$LLVM_JIT/lib' ;;"
        echo "        --libdir) echo '$LLVM_JIT/lib' ;;"
        echo "        --includedir) echo '$ROOT/ports/llvm/llvm/include' ;;"
        echo '        --shared-mode) echo static ;;'
        echo '        --has-rtti) echo NO ;;'
        echo '        --system-libs | --link-static) ;;'
        echo '        --*) echo "llvm-config (TheTaaJ'"'"'s, for Mesa): $word is not answered" >&2; exit 1 ;;'
        echo '    esac'
        echo 'done'
    } > "$OUT/llvm-config.new"
    chmod +x "$OUT/llvm-config.new"
    cmp -s "$OUT/llvm-config.new" "$OUT/llvm-config" 2>/dev/null || mv "$OUT/llvm-config.new" "$OUT/llvm-config"
    rm -f "$OUT/llvm-config.new"
    LLVM_BINARY="llvm-config = '$OUT/llvm-config'"
else
    LLVM_BINARY=
fi

# __TAAJ__ says which system it is, as in the C++ and CMake ports.
cat > "$OUT/machine.ini.new" <<EOF
# TheTaaJ ($ARCH), for Mesa's Meson build: tools/build-mesa.sh writes this.
[binaries]
c = ['$OUT/taaj-cc-c']
cpp = ['$OUT/taaj-cc-c++']
ar = '$(command -v llvm-ar)'
strip = '$(command -v llvm-strip)'
# No pkg-config: nothing of the host's is to be found (Mesa's optional
# dependencies - zlib, expat, libdrm, ... - are said off on the command
# line, or not found).
pkg-config = 'false'
$LLVM_BINARY

[built-in options]
c_args = [$(strings "$CFLAGS -D__TAAJ__ $MAP")]
cpp_args = [$(strings "$CXXFLAGS -D__TAAJ__ $MAP")]

[properties]
needs_exe_wrapper = true

[host_machine]
system = 'taaj'
cpu_family = '$ARCH'
cpu = '$ARCH'
endian = 'little'
EOF
    MACHINE="--cross-file=$OUT/machine.ini"
fi
# What Mesa is built with: softpipe and desktop GL behind
# OSMesa (src/gallium/targets/osmesa), and nothing else - no window
# system (X11, Wayland), no EGL, GLX or GBM (EGL with a TheTaaJ platform
# is the next step), no Vulkan, no LLVM (llvmpipe needs it at run time;
# it waits for the LLVM port's JIT), no shader cache on disk, no zlib
# or zstd (the cache's compression), no expat (drirc files).
# virgl too on TheTaaJ (K229, k229-virgl-1): Mesa's driver for the
# host's GPU through virtio-gpu, over the GPU driver's gpu3d channel
# (ports/mesa/patches/05-virgl-taaj.patch, its winsys). osmesa_target.c
# chooses it at run time when the machine's GPU offers 3D, softpipe
# otherwise. Not on the host: its build is the reference picture's,
# softpipe's alone.
if [ "$ARCH" = host ]; then
    DRIVERS=softpipe
else
    DRIVERS=softpipe,virgl
fi
OPTIONS="$MACHINE --buildtype=release --default-library=static
    -Db_staticpic=false -Db_ndebug=true
    -Dplatforms= -Dgallium-drivers=$DRIVERS -Dvulkan-drivers= -Dosmesa=true
    -Dglx=disabled -Degl=disabled -Dgbm=disabled -Dglvnd=disabled
    -Dopengl=true -Dgles1=disabled -Dgles2=disabled -Dshared-glapi=disabled
    -Dllvm=disabled -Dshader-cache=disabled -Dzlib=disabled -Dzstd=disabled
    -Dexpat=disabled -Dxmlconfig=disabled -Dlibunwind=disabled -Dvalgrind=disabled
    -Dlmsensors=disabled -Dbuild-tests=false -Dtools=
    -Dvideo-codecs= -Dgallium-va=disabled -Dgallium-vdpau=disabled
    -Dgallium-xa=disabled -Dgallium-nine=false
    -Dgallium-rusticl=false -Dmicrosoft-clc=disabled
    -Dperfetto=false -Dteflon=false -Dhtml-docs=disabled
    -Dlegacy-x11=none"
# With LLVM's JIT (k230-llvmpipe-1): llvmpipe beside softpipe, the draw
# module's vertex shaders through LLVM too, MCJIT (Mesa's default on
# x86_64; ORC is built beside it), LLVM static and without RTTI; and
# lavapipe, Vulkan on llvmpipe, static (06-lavapipe-static.patch), with
# vkspin linked to it. Mesa's Vulkan runtime compiles its own GLSL
# shaders with glslangValidator as it builds: the pinned host tool
# (make host-glslang), found first on PATH.
if [ -n "$LLVM_JIT" ]; then
    OPTIONS=$(echo "$OPTIONS" | sed -e 's/-Dgallium-drivers=softpipe/-Dgallium-drivers=softpipe,llvmpipe/' \
                                    -e 's/-Dvulkan-drivers=/-Dvulkan-drivers=swrast/' \
                                    -e 's/-Dllvm=disabled/-Dllvm=enabled -Dshared-llvm=disabled -Ddraw-use-llvm=true -Dllvm-orcjit=false -Dcpp_rtti=false/')
    GLSLANG=$ROOT/host-tools/glslang-16.7.0/bin
    [ -x "$GLSLANG/glslangValidator" ] || { echo "build-mesa: no $GLSLANG/glslangValidator (make host-glslang)" >&2; exit 1; }
    PATH=$GLSLANG:$PATH
    export PATH
fi
echo "$OPTIONS" > "$OUT/options.new"
# Configured afresh when the cross file or the options change; again,
# keeping what is compiled (ninja then builds what the new headers
# touch), when the C library is newer than the configuration - what
# Meson's checks find may have changed.
if ! cmp -s "$OUT/machine.ini.new" "$OUT/machine.ini" || ! cmp -s "$OUT/options.new" "$OUT/options" \
    || [ ! -f "$BUILD/build.ninja" ]; then
    mv "$OUT/machine.ini.new" "$OUT/machine.ini"
    mv "$OUT/options.new" "$OUT/options"
    echo "  MESA    configuring Mesa $VERSION for TheTaaJ ($ARCH)"
    rm -rf "$BUILD"
    # shellcheck disable=SC2086 # the options are words
    meson setup $OPTIONS "$BUILD" "$SRC" > "$OUT/configure.log" 2>&1 \
        || { tail -30 "$OUT/configure.log" >&2; echo "build-mesa: Mesa's configuration failed ($OUT/configure.log)" >&2; exit 1; }
else
    rm -f "$OUT/machine.ini.new" "$OUT/options.new"
    if [ "$ARCH" != host ] && [ "$LIBC_A" -nt "$BUILD/build.ninja" ]; then
        echo "  MESA    configuring Mesa $VERSION again (a newer C library)"
        # shellcheck disable=SC2086 # the options are words
        meson setup --reconfigure $OPTIONS "$BUILD" "$SRC" > "$OUT/configure.log" 2>&1 \
            || { tail -30 "$OUT/configure.log" >&2; echo "build-mesa: Mesa's configuration failed ($OUT/configure.log)" >&2; exit 1; }
        touch "$BUILD/build.ninja"
    fi
fi
# Meson does not know LLVM's archives (they come from llvm-config as
# words): a newer one (make llvm-jit64 again) and the programs Meson
# links are linked again.
if [ -n "$LLVM_JIT" ]; then
    for program in "$BUILD/src/gallium/targets/osmesa/osmesa-test" "$BUILD/src/gallium/targets/lavapipe/vkspin"; do
        if [ -f "$program" ] && [ -n "$(find "$LLVM_JIT/lib" -name 'LLVM*.a' -newer "$program")" ]; then
            rm -f "$program"
        fi
    done
fi
echo "  MESA    ${LLVM_JIT:+llvmpipe, lavapipe, }softpipe and OSMesa $VERSION ($ARCH)"
"$NINJA" -C "$BUILD" -j"${JOBS:-4}" > "$OUT/build.log" 2>&1 \
    || { grep -E -B2 -A6 'error|FAILED' "$OUT/build.log" | head -60 >&2; echo "build-mesa: Mesa did not build (all of it: $OUT/build.log)" >&2; exit 1; }
cp "$BUILD/src/gallium/targets/osmesa/osmesa-test" "$OUT/osmesa-test.new"
# With llvmpipe, LLVM's code generator may run on the calling thread's
# stack (llvmpipe's own compiles run on its threads; lavapipe's and the
# draw module's on the caller's): 8 MiB, what LLVM's tools ask
# (tools/set-stack.py), not the 64 KiB the kernel gives a program that
# does not ask.
LLVM_STACK=$((8 << 20))
[ -z "$LLVM_JIT" ] || python3 "$ROOT/tools/set-stack.py" "$OUT/osmesa-test.new" $LLVM_STACK
mv "$OUT/osmesa-test.new" "$OUT/osmesa-test"
echo "  MESA    $OUT/osmesa-test ($(wc -c < "$OUT/osmesa-test") bytes)"
if [ -n "$LLVM_JIT" ]; then
    cp "$BUILD/src/gallium/targets/lavapipe/vkspin" "$OUT/vkspin.new"
    python3 "$ROOT/tools/set-stack.py" "$OUT/vkspin.new" $LLVM_STACK
    mv "$OUT/vkspin.new" "$OUT/vkspin"
    echo "  MESA    $OUT/vkspin ($(wc -c < "$OUT/vkspin") bytes)"
fi

# glspin (mesa-3): GL in a window, through ports/mesa/glwindow.c, and
# glwindow.c itself as OUT/libglwindow.a for other programs. Built here,
# outside Meson, against libOSMesa.a (which holds all of Mesa's static
# libraries): in Meson's build it would need 03-osmesa-test.patch
# changed, and a patch change makes the whole tree again (878 steps).
# Our own code, so TheTaaJ's own warnings, as errors. Again only when
# a source, Mesa's library or the compiler wrapper is newer.
LIBOSMESA=$BUILD/src/gallium/targets/osmesa/libOSMesa.a
stale() { # OUTPUT INPUTS...: OUTPUT missing or older than any input
    target=$1
    shift
    [ -f "$target" ] || return 0
    for input; do [ "$input" -nt "$target" ] && return 0; done
    return 1
}
GL_WARNINGS="-std=c11 -Wall -Wextra -Werror"
if [ "$ARCH" = host ]; then
    # The host has no TheTaaJ windows: glspin --headless only, for the
    # first frame's hash TheTaaJ's must equal.
    if stale "$OUT/glspin" "$PORT/glspin.c" "$LIBOSMESA"; then
        clang -O2 $GL_WARNINGS $MAP -I"$SRC/include" -c "$PORT/glspin.c" -o "$OUT/glspin.o"
        clang++ "$OUT/glspin.o" "$LIBOSMESA" -pthread -lm -o "$OUT/glspin"
    fi
else
    # LLVM's libraries after Mesa's, with llvmpipe (libOSMesa.a does not
    # hold them: they are Meson's dependency, not Mesa's own).
    LLVM_LINK=
    [ -z "$LLVM_JIT" ] || LLVM_LINK=$(ls "$LLVM_JIT"/lib/LLVM*.a | tr '\n' ' ')
    # shellcheck disable=SC2086 # the archives are words
    if stale "$OUT/glspin" "$PORT/glspin.c" "$PORT/glwindow.c" "$PORT/glwindow.h" "$LIBOSMESA" "$LIBC_A" "$OUT/taaj-cc-c" $LLVM_LINK; then
        # shellcheck disable=SC2086 # the flags are words
        "$OUT/taaj-cc-c" $CFLAGS -D__TAAJ__ $MAP $GL_WARNINGS -I"$SRC/include" -c "$PORT/glwindow.c" -o "$OUT/glwindow.o"
        # shellcheck disable=SC2086
        "$OUT/taaj-cc-c" $CFLAGS -D__TAAJ__ $MAP $GL_WARNINGS -I"$SRC/include" -c "$PORT/glspin.c" -o "$OUT/glspin.o"
        rm -f "$OUT/libglwindow.a"
        llvm-ar rcs "$OUT/libglwindow.a" "$OUT/glwindow.o"
        # C++'s link (taaj-cc c++): Mesa's GLSL compiler is C++.
        # shellcheck disable=SC2086 # the archives are words
        "$OUT/taaj-cc-c++" "$OUT/glspin.o" "$OUT/libglwindow.a" "$LIBOSMESA" $LLVM_LINK -o "$OUT/glspin.new"
        [ -z "$LLVM_JIT" ] || python3 "$ROOT/tools/set-stack.py" "$OUT/glspin.new" $LLVM_STACK
        mv "$OUT/glspin.new" "$OUT/glspin"
    fi
fi
echo "  MESA    $OUT/glspin ($(wc -c < "$OUT/glspin") bytes)"
if [ "$ARCH" = host ]; then
    # Its picture on the host: the hash osmesa-test.c expects.
    "$OUT/osmesa-test" "$OUT/osmesa-test.ppm" || true
    # And glspin's first frame: the hash ports/mesa/mesa-test.sh expects.
    "$OUT/glspin" --headless --frames 50 "$OUT/glspin.ppm" || true
fi
