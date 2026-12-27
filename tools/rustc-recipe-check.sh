#!/bin/sh
# rustc-recipe-check.sh [OUT]: R5's check (J22) on the host - the crates
# of tools/rustc-recipe.mk built twice, by that makefile driving rustc
# and by cargo, with the same rustc; each program compared.
#
# The two differ only where cargo's own hashes go (-C metadata, which
# rustc puts in every symbol's name): the symbol table, and the build id
# ld computes over the whole file. So each program is compared:
#   - after `objcopy --strip-all --remove-section=.note.gnu.build-id`,
#     byte for byte: the code, the data, every other section and header;
#   - as linked, its section table: the same names, sizes and places.
# OUT (default build/rustc-recipe) holds both builds; it is deleted when
# the check passes.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:-$ROOT/build/rustc-recipe}
case $OUT in /*) ;; *) OUT=$(pwd)/$OUT ;; esac
RUSTC=${RUSTC:-$(command -v rustc)}
fail() { echo "FAIL: rustc-recipe: $*" >&2; exit 1; }
[ -n "$RUSTC" ] || fail "no rustc"
command -v objcopy > /dev/null || fail "no objcopy (binutils)"

# OUT is deleted first: refuse anything but a fresh directory or one this
# check made (its marker), so a mistyped argument cannot delete a tree.
if [ -e "$OUT" ] && [ ! -e "$OUT/.rustc-recipe" ]; then
    fail "$OUT exists and is not a rustc-recipe directory (no .rustc-recipe in it)"
fi
rm -rf "$OUT" && mkdir -p "$OUT/make" "$OUT/cargo" || fail "cannot make $OUT"
touch "$OUT/.rustc-recipe"
make -s -f "$ROOT/tools/rustc-recipe.mk" ROOT="$ROOT" OUT="$OUT/make" RUSTC="$RUSTC" > "$OUT/make.log" 2>&1 \
    || { cat "$OUT/make.log" >&2; fail "the makefile's build failed"; }
make -s -f "$ROOT/tools/rustc-recipe.mk" ROOT="$ROOT" programs > "$OUT/programs" || fail "the makefile's programs"
crates=$(sed -n 's/^crates //p' "$OUT/programs")
grep -v '^crates ' "$OUT/programs" > "$OUT/programs.list"
[ -s "$OUT/programs.list" ] || fail "the makefile names no program"
while read -r p dir; do
    (cd "$dir" && RUSTC="$RUSTC" cargo build --release -q --offline --target-dir "$OUT/cargo" < /dev/null) > "$OUT/cargo-$p.log" 2>&1 \
        || { cat "$OUT/cargo-$p.log" >&2; fail "cargo could not build $p"; }
    made=$OUT/make/$p
    carg=$OUT/cargo/release/$p
    [ -f "$made" ] || fail "the makefile made no $p"
    [ -f "$carg" ] || fail "cargo made no $p"
    readelf -SW "$made" | grep '^ *\[' | sed 's/^ *\[ *[0-9]*\] *//' > "$OUT/$p.make.sections"
    readelf -SW "$carg" | grep '^ *\[' | sed 's/^ *\[ *[0-9]*\] *//' > "$OUT/$p.cargo.sections"
    # The symbol tables' sizes differ with the hashes' lengths; every
    # section before them is in the same place with the same size.
    grep -v -E '^(\.symtab|\.strtab|\.shstrtab) ' "$OUT/$p.make.sections" > "$OUT/$p.make.alloc"
    grep -v -E '^(\.symtab|\.strtab|\.shstrtab) ' "$OUT/$p.cargo.sections" > "$OUT/$p.cargo.alloc"
    cmp -s "$OUT/$p.make.alloc" "$OUT/$p.cargo.alloc" \
        || { diff "$OUT/$p.make.alloc" "$OUT/$p.cargo.alloc" >&2; fail "$p: the sections are not cargo's"; }
    objcopy --strip-all --remove-section=.note.gnu.build-id "$made" "$OUT/$p.make.bare" || fail "objcopy $made"
    objcopy --strip-all --remove-section=.note.gnu.build-id "$carg" "$OUT/$p.cargo.bare" || fail "objcopy $carg"
    cmp -s "$OUT/$p.make.bare" "$OUT/$p.cargo.bare" || fail "$p: the makefile's program is not cargo's ($(cmp "$OUT/$p.make.bare" "$OUT/$p.cargo.bare"))"
    echo "rustc-recipe: $p, built by make driving rustc (crates: $crates), is cargo's program byte for byte but its symbols' hashes ($(wc -c < "$OUT/$p.make.bare") bytes stripped)"
done < "$OUT/programs.list"
rm -rf "$OUT"
echo "rustc-recipe-check passed"
