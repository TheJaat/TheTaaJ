#!/bin/sh
# marker-check-test.sh SCRATCH - tests tools/marker-check.py on scratch
# repositories made in SCRATCH (nothing outside it is written).
#
#   sh tools/marker-check-test.sh ~/scratch-taaj/marker-check
#
# The markers are made from pieces here, so that this file has none of
# its own for the check to find.
set -u
# SCRATCH checked first, before anything is run (quick-tests-1), as
# merge-item-test.sh does since stack-batch-1. Without it, `set -u`
# stopped only the command substitution below: S was left empty, and
# `g() { git -C "$S/repo" ...; }` with S empty is `git -C /repo`, and
# `git -C ""` is the directory it was run from - a real tree's git config
# was changed that way (user.name t, merge.rows.driver). A SCRATCH that
# cannot be made or entered leaves S empty the same way; a SCRATCH inside
# this tree is refused too (its repo/ would be a repository inside ours).
if [ $# -lt 1 ] || [ -z "$1" ]; then
    echo "usage: sh tools/marker-check-test.sh SCRATCH - SCRATCH is a directory to work in, outside this tree; nothing outside it is written" >&2
    exit 2
fi
# Where SCRATCH is, before anything is made there (realpath -m: it need
# not exist yet).
S=$(realpath -m -- "$1") && [ -n "$S" ] || {
    echo "marker-check-test.sh: cannot tell where the SCRATCH directory '$1' is" >&2
    exit 2
}
CI=$(cd "$(dirname "$0")/.." && pwd -P)
case "$S/" in
"$CI"/*)
    echo "marker-check-test.sh: SCRATCH '$S' is inside this tree ($CI): give a directory outside it" >&2
    exit 2
    ;;
esac
case "$CI/" in
"$S"/*)
    echo "marker-check-test.sh: SCRATCH '$S' holds this tree ($CI): give a directory outside it" >&2
    exit 2
    ;;
esac
mkdir -p "$S" && [ -d "$S" ] || {
    echo "marker-check-test.sh: cannot make the SCRATCH directory '$S'" >&2
    exit 2
}
CHECK="python3 $CI/tools/marker-check.py"
LT=$(printf '%s' '<<<<' '<<<'); EQ=$(printf '%s' '====' '==='); GT=$(printf '%s' '>>>>' '>>>'); BAR=$(printf '%s' '||||' '|||')
failed=0

# expect STATUS WHAT [WORDS...]: the check's exit status, and words its
# output must hold.
expect() {
    want=$1; what=$2; shift 2
    out=$($CHECK "$S/repo" 2>&1); got=$?
    ok=1
    [ "$got" = "$want" ] || ok=0
    for word in "$@"; do
        printf '%s\n' "$out" | grep -qF -- "$word" || ok=0
    done
    if [ $ok = 1 ]; then echo "ok: $what"; else
        echo "FAILED: $what - status $got (want $want); said:"; printf '%s\n' "$out" | sed 's/^/    /'; failed=1
    fi
}

g() { git -C "$S/repo" "$@"; }

rm -rf "$S/repo" "$S/sub"
git init -q -b main "$S/sub"
git -C "$S/sub" -c user.name=t -c user.email=t@example.invalid commit -q --allow-empty -m sub
printf 'a\n' > "$S/sub/s.txt"; git -C "$S/sub" add s.txt
git -C "$S/sub" -c user.name=t -c user.email=t@example.invalid commit -q -m s
git init -q -b main "$S/repo"
g config user.name t; g config user.email t@example.invalid
mkdir -p "$S/repo/tools" "$S/repo/docs"
cp "$CI/tools/merge-rows.py" "$S/repo/tools/"
printf 'docs/table.md merge=rows\n' > "$S/repo/.gitattributes"
g config merge.rows.driver "python3 tools/merge-rows.py %O %A %B %P"
printf '| Step | Branch |\n|---|---|\n| A/desk: first | `a` |\n| A/boot: one | `b` |\n' > "$S/repo/docs/table.md"
# What may look like markers but is not one: a longer rule, indented
# markers, a marker word inside a line.
printf 'Title\n%s=\n\n    %s ours\n    %s\nsee %s here\n' "$EQ" "$LT" "$EQ" "$GT" > "$S/repo/docs/notes.md"
g add -A; g commit -q -m base
g -c protocol.file.allow=always submodule add -q "$S/sub" sub > /dev/null 2>&1; g commit -q -m sub
expect 0 "a clean tree, with near-markers that are not ones"

# A merge left in conflict, its files not resolved.
g checkout -q -b other
printf 'x = 2\n' > "$S/repo/code.txt"; g add code.txt; g commit -q -m other
g checkout -q main
printf 'x = 1\n' > "$S/repo/code.txt"; g add code.txt; g commit -q -m main
g merge -q other > /dev/null 2>&1
expect 1 "a merge in conflict (unmerged file, as git wrote it)" "code.txt:1: $LT HEAD" "code.txt:3: $EQ" "code.txt:5: $GT other"
g merge --abort

# diff3's form: its base line too.
g -c merge.conflictStyle=diff3 merge -q other > /dev/null 2>&1
expect 1 "diff3's base line" "code.txt:3: $BAR"
g merge --abort

# The night of 2026-12-11: the rows driver's conflict, nested in git's
# diff3 form, kept both by taking away only the outer markers - stray
# lines stay, committed.
g checkout -q -b rows
sed -i 's/| A\/desk: first |/| A\/desk: first, then more |/' "$S/repo/docs/table.md"; g commit -q -am rows
g checkout -q main
sed -i 's/| A\/desk: first |/| A\/desk: first, then other |/' "$S/repo/docs/table.md"; g commit -q -am main2
g merge -q rows > /dev/null 2>&1
g checkout --conflict=diff3 docs/table.md
grep -q "^$LT" "$S/repo/docs/table.md" || { echo "FAILED: the rows conflict was not made"; failed=1; }
# The naive keep-both: the first and the last marker line taken away.
first=$(grep -n "^$LT" "$S/repo/docs/table.md" | head -1 | cut -d: -f1)
last=$(grep -n "^$GT" "$S/repo/docs/table.md" | tail -1 | cut -d: -f1)
sed -i "${last}d;${first}d" "$S/repo/docs/table.md"
g add docs/table.md code.txt; g commit -q --no-edit -m "rows merged"
expect 1 "stray markers committed after a keep-both" "docs/table.md:"
# Resolved properly: the file as main had it.
g checkout -q HEAD~1 -- docs/table.md; g commit -q -m fixed
expect 0 "the same file resolved"

# A marker staged but not committed, and one only in the working tree.
printf '%s theirs\n' "$GT" >> "$S/repo/code.txt"
expect 1 "a marker not staged" "code.txt:2: $GT theirs"
g add code.txt
expect 1 "a marker staged" "code.txt:2: $GT theirs"
g reset -q --hard

# In a submodule: found, with its path.
printf '%s\n' "$EQ" >> "$S/repo/sub/s.txt"
expect 1 "a marker in a submodule" "sub/s.txt:2: $EQ"
git -C "$S/repo/sub" checkout -q s.txt

# Allowed by tools/marker-check.allow.
printf 'Before\n%s ours\n' "$LT" > "$S/repo/docs/conflicts.md"; g add docs/conflicts.md; g commit -q -m quote
expect 1 "a document quoting a marker, not allowed yet" "docs/conflicts.md:2"
printf '# quoted on purpose\ndocs/conflicts.md\n' > "$S/repo/tools/marker-check.allow"
expect 0 "the same, allowed"
printf 'docs/*.md\n' > "$S/repo/tools/marker-check.allow"
printf '%s\n' "$EQ" >> "$S/repo/code.txt"; g add code.txt
expect 1 "a glob allows only what it matches" "code.txt:2"
g reset -q --hard

# Not counted: untracked files and binary files.
printf '%s\n' "$EQ" > "$S/repo/untracked.txt"
printf '\000\n%s x\n' "$GT" > "$S/repo/blob.bin"; g add blob.bin; g commit -q -m bin
expect 0 "untracked and binary files are not read"

# Not a repository: status 2.
out=$($CHECK / 2>&1); got=$?
if [ $got = 2 ]; then echo "ok: not a repository"; else echo "FAILED: not a repository - status $got: $out"; failed=1; fi

[ $failed = 0 ] && echo "marker-check-test: passed" || echo "marker-check-test: FAILED"
exit $failed
