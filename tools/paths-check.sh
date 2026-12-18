#!/bin/sh
# paths-check.sh - no TheTaaJ program says where it was built
# (privacy-paths-1): the builder's home directory and this source tree's
# place are in none of the files given.
#
#   usage: paths-check.sh FILE-OR-DIRECTORY...
#
# A directory's files are each looked at (not below it) - those that
# are programs or libraries, ELF files and archives: cargo's .d files
# beside them name sources by path, and stay on the machine. Rust kept such
# paths in every program (tools/rustc-remap.sh says why and how they are
# taken out); this is the check that they stay out. Each file that has
# one is named, with how many and the first; exit 1 if any.
set -u
# An unset HOME stops set -u without a word, and "/" would match every
# path (MaK-WSL, mailbox 369).
if [ -z "${HOME:-}" ] || [ "$HOME" = / ]; then
    echo "paths-check: HOME must be a directory, not \"${HOME:-}\""
    exit 1
fi
ROOT=$(cd "$(dirname "$0")/.." && pwd)
# The tree's place below HOME too ("/Projects/TheTaaJ/"): a path whose
# HOME was mapped to "~" but whose tree was not still says where the
# tree is (the kernel's superproject crates did, mailbox 369).
case $ROOT in
    "$HOME"/*) BELOW=${ROOT#"$HOME"}/ ;;
    *) BELOW=$ROOT/ ;;
esac
found=0
looked=0
check() {
    looked=$((looked + 1))
    # $ROOT is under $HOME on most machines, but not on all: both.
    count=$(strings -a "$1" | grep -cF -e "$HOME/" -e "$ROOT/" -e "$BELOW")
    if [ "$count" -gt 0 ]; then
        first=$(strings -a "$1" | grep -F -m1 -e "$HOME/" -e "$ROOT/" -e "$BELOW")
        echo "paths-check: $1 has $count of this machine's paths, first: $first"
        found=$((found + 1))
    fi
}
for target; do
    if [ -d "$target" ]; then
        for file in "$target"/*; do
            [ -f "$file" ] || continue
            case $(head -c 7 "$file" | od -An -c | tr -d ' ') in
                177ELF* | '!<arch>') check "$file" ;;
            esac
        done
    elif [ -f "$target" ]; then
        check "$target"
    else
        echo "paths-check: no such file: $target"
        exit 1
    fi
done
if [ "$found" -gt 0 ]; then
    echo "paths-check: $found of $looked files say where they were built"
    exit 1
fi
echo "paths-check: none of $looked files says where it was built"
