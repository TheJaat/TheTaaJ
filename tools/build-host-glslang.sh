#!/bin/sh
# build-host-glslang.sh - glslang 16.7.0's glslangValidator for the host
# (K230, k230-llvmpipe-1): Khronos's GLSL-to-SPIR-V compiler, which
# Mesa's Vulkan build runs on its own shaders (lavapipe's acceleration
# structures, radix sort, ASTC decoding: meson.build's
# `find_program('glslangValidator')`).
#
#   usage: build-host-glslang.sh [JOBS]
#
# Neither build machine has it (no password-less sudo for Ubuntu's
# glslang-tools), and the version matters to the SPIR-V Mesa embeds, so
# it is pinned as the host's LLVM is: glslang's release source from
# GitHub (the tag's archive; glslang's releases carry no source asset),
# checked against the SHA-256 below (measured from two downloads,
# 2026-12-25), and only then extracted. Since GitHub makes tag archives
# afresh and their compression may change while the files do not, an
# archive whose bytes differ is read without extracting by
# tools/source-archive.py (only files and directories, no absolute or
# ".." names, one top directory, no duplicates; a sorted record of each
# member's type, mode, name, size and SHA-256) and extracted, with
# tarfile's safe "data" filter, only if that record's SHA-256 is CONTENT.
# Neither matching, it stops: it fails closed. Built with the host's
# cmake into host-tools/ (git ignores it): the tarball, the source, the
# build (removed once installed), and
# host-tools/glslang-16.7.0/bin/glslangValidator.
#
# Only the compiler: no SPIRV-Tools optimiser (ENABLE_OPT=OFF - Mesa
# passes no -O to it), no HLSL front end, no tests, no shared libraries.
# A minute or two; run again, it does nothing once installed.

set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VERSION=16.7.0
SHA256=68b6beb0d4575fdac61b0530a46a427993543124f751fd08954048b4bf6ec04e
CONTENT=382dec12dc1f025cfd18f6eb14ee66b6558f4b6931026dfed61b18c45886e96d
URL=https://github.com/KhronosGroup/glslang/archive/refs/tags/$VERSION.tar.gz
HOST=$ROOT/host-tools
TARBALL=$HOST/glslang-$VERSION.tar.gz
SOURCE=$HOST/glslang-$VERSION.src
BUILD=$HOST/build-glslang-$VERSION
PREFIX=$HOST/glslang-$VERSION
JOBS=${1:-4}

if [ -x "$PREFIX/bin/glslangValidator" ] && "$PREFIX/bin/glslangValidator" --version | grep -q "Glslang Version: 11:$VERSION\$"; then
    exit 0
fi
command -v cmake > /dev/null || { echo "build-host-glslang: cmake not found (sudo apt install cmake)" >&2; exit 1; }
command -v python3 > /dev/null || { echo "build-host-glslang: python3 not found" >&2; exit 1; }
if command -v ninja > /dev/null; then GENERATOR=Ninja; else GENERATOR="Unix Makefiles"; fi
mkdir -p "$HOST"
exec 9> "$TARBALL.lock"
flock 9
if [ ! -f "$TARBALL" ]; then
    echo "build-host-glslang: downloading glslang $VERSION..."
    curl -sSfL -o "$TARBALL.part" "$URL" \
        || { rm -f "$TARBALL.part"
             echo "build-host-glslang: the download failed (no network?): put glslang-$VERSION.tar.gz (SHA-256 $SHA256) at $TARBALL" >&2
             exit 1; }
    mv "$TARBALL.part" "$TARBALL"
fi
if [ ! -f "$SOURCE/CMakeLists.txt" ]; then
    rm -rf "$SOURCE" "$SOURCE.new"
    mkdir -p "$SOURCE.new"
    if echo "$SHA256  $TARBALL" | sha256sum -c --quiet - > /dev/null 2>&1; then
        tar -xzf "$TARBALL" -C "$SOURCE.new" --strip-components=1 \
            || { rm -rf "$SOURCE.new"; echo "build-host-glslang: $TARBALL did not extract" >&2; exit 1; }
    else
        echo "build-host-glslang: $TARBALL's bytes are not the pinned ones: checking its files"
        python3 -I "$ROOT/tools/source-archive.py" extract "$TARBALL" "$SOURCE.new" "$CONTENT" > /dev/null \
            || { rm -rf "$SOURCE.new"
                 echo "build-host-glslang: $TARBALL is not glslang $VERSION's source (neither its SHA-256 nor its files' are the pinned ones); remove it to download again" >&2
                 exit 1; }
    fi
    mv "$SOURCE.new" "$SOURCE"
fi
echo "build-host-glslang: building glslangValidator $VERSION ($JOBS jobs)..."
cmake -S "$SOURCE" -B "$BUILD" -G "$GENERATOR" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$PREFIX" \
    -DENABLE_OPT=OFF -DENABLE_HLSL=OFF -DGLSLANG_TESTS=OFF -DBUILD_SHARED_LIBS=OFF -DGLSLANG_ENABLE_INSTALL=ON \
    -DENABLE_SPVREMAPPER=OFF > "$BUILD.log" 2>&1 \
    || { tail -20 "$BUILD.log" >&2; echo "build-host-glslang: cmake failed ($BUILD.log)" >&2; exit 1; }
cmake --build "$BUILD" -j "$JOBS" --target install >> "$BUILD.log" 2>&1 \
    || { tail -20 "$BUILD.log" >&2; echo "build-host-glslang: the build failed ($BUILD.log)" >&2; exit 1; }
"$PREFIX/bin/glslangValidator" --version | grep -q "Glslang Version: 11:$VERSION\$" \
    || { "$PREFIX/bin/glslangValidator" --version >&2; echo "build-host-glslang: the installed glslangValidator is not $VERSION" >&2; exit 1; }
# The build tree (some 140 MB) is not needed once installed.
rm -rf "$BUILD"
echo "build-host-glslang: $PREFIX/bin/glslangValidator"
