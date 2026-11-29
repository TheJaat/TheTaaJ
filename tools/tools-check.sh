#!/bin/sh
# tools-check.sh - the everyday tools (TheTaaJ J47), built for the host
# from the same files as for TheTaaJ, held to GNU's: the same command on
# the same input, the same bytes out and the same exit status. In the C
# locale, which is TheTaaJ's.
#
#   sh tools/tools-check.sh BUILD_DIR
#
# BUILD_DIR holds the tools built for the host (`make tools-check` does
# it). Each case says what it checks; the first that differs stops it.

set -u
BUILT=$(cd "$1" && pwd)
export LC_ALL=C
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
cases=0

fail() {
    echo "FAIL: $*"
    exit 1
}

# same TOOL ARGS... [< INPUT]: ours and GNU's, compared - sorted first
# with SORTED=1 (find walks a directory in the order it is read, which
# need not be the same for two programs).
same() {
    tool=$1
    shift
    "$BUILT/$tool" "$@" > "$WORK/ours" 2> "$WORK/ours.err" < "${INPUT:-/dev/null}"
    ours=$?
    "$tool" "$@" > "$WORK/theirs" 2> "$WORK/theirs.err" < "${INPUT:-/dev/null}"
    theirs=$?
    if [ "${SORTED:-}" = 1 ]; then
        sort -o "$WORK/ours" "$WORK/ours"
        sort -o "$WORK/theirs" "$WORK/theirs"
    fi
    cmp -s "$WORK/ours" "$WORK/theirs" || {
        diff "$WORK/theirs" "$WORK/ours" | head -10
        fail "$tool $* (input ${INPUT:-none}): ours differs from GNU's (above: < GNU's, > ours)"
    }
    [ "$ours" = "$theirs" ] || fail "$tool $*: exit status $ours, GNU's $theirs"
    cases=$((cases + 1))
}

cd "$WORK" || exit 1
# Inputs.
seq 1 25 > lines
printf 'no new line at the end' > partial
: > empty
printf 'pear 3\napple 10\nfig -2\napple 2\nbanana 0\n  date 7\nApple 1\n\napple 2\n' > fruit
printf '10\n9\n-1\n-10\n0\n-0\n3.5\n3.25\n  7\n007\nabc\n1e3\n.5\n-.5\n' > numbers
printf 'b:2:x\na:10:y\nc:1:z\na:2:w\n' > fields

for input in lines partial empty fruit; do
    INPUT=$input same head
    INPUT=$input same head -n 3
    INPUT=$input same head -n 0
    INPUT=$input same head -c 7
    INPUT=$input same tail
    INPUT=$input same tail -n 3
    INPUT=$input same tail -n +3
    INPUT=$input same tail -n 0
    INPUT=$input same tail -n +0
    INPUT=$input same tail -c 9
    INPUT=$input same tail -c +5
done
same head lines partial
same head -n 2 lines missing
same tail -n 40 lines
INPUT=lines same head -n 100

for input in fruit numbers fields lines empty; do
    INPUT=$input same sort
    INPUT=$input same sort -r
    INPUT=$input same sort -u
    INPUT=$input same sort -f
    INPUT=$input same sort -n
    INPUT=$input same sort -n -r
    INPUT=$input same sort -n -u
done
INPUT=fruit same sort -k 2
INPUT=fruit same sort -k 2 -n
INPUT=fruit same sort -k 2,2 -n -r
INPUT=fruit same sort -f -u
INPUT=fields same sort -t : -k 2 -n
INPUT=fields same sort -t : -k 1,1 -u
INPUT=fields same sort -t : -k 3
same sort fruit numbers
same sort missing

printf 'an apple a day\nApple pie\napplesauce\nbanana\n\nfig and apple\napp\na.p.p\nlast line, no new line' > words
for flags in "" -i -v -c -n -x -iv -ic -vn -l -q -s -cv; do
    INPUT=words same grep $flags apple
    INPUT=words same grep $flags -F a.p
    INPUT=words same grep $flags -E 'ap+le|^fig'
done
INPUT=words same grep 'a\(pp\)\{1\}le'
INPUT=words same grep -E '(an|pie)$'
INPUT=words same grep -E '^$'
INPUT=words same grep -x app
INPUT=words same grep -xF 'Apple pie'
INPUT=words same grep -ixF 'APPLE PIE'
INPUT=words same grep ''
INPUT=words same grep -e banana -e fig
INPUT=words same grep -e banana -e 'pie
day'
INPUT=words same grep -c nothing
INPUT=words same grep nothing
INPUT=words same grep -E 'a{2,}'
same grep apple words fruit
same grep -c apple words fruit
same grep -l apple words fruit empty
same grep -n -i apple words fruit
same grep apple words missing
same grep -s apple words missing
same grep -q apple missing words
INPUT=words same grep -E '('

mkdir -p tree/sub/deep tree/empty
printf 'int main;\n' > tree/a.c
printf 'x\n' > tree/b.h
printf '%0600d' 0 > tree/sub/c.c
printf 'deep\n' > tree/sub/deep/d.txt
: > tree/zero
touch -d '2001-01-01' tree/a.c tree/b.h
touch -d '2002-01-01' tree/stamp
set -f # the patterns are find's, not this shell's
for expression in "" "-name *.c" "-type d" "-type f -name *.h" "! -name *.c" "-name *.c -o -name *.h" \
    "( -name *.c -o -type d ) -a ! -name sub" "-maxdepth 1" "-mindepth 2" "-maxdepth 1 -type f" "-empty" "-size 0" \
    "-size -2" "-size +1" "-size 600c" "-name sub -prune -o -print" "-path tree/sub/*" "-newer tree/stamp" \
    "-type f -name *.c -print" "-name nothing"; do
    # shellcheck disable=SC2086 # the expression is words
    SORTED=1 same find tree $expression
done
set +f
SORTED=1 same find tree -name '*.c' -exec echo found {} ';'
SORTED=1 same find tree/sub tree/b.h
SORTED=1 same find tree missing -name '*.h'
same find tree -bogus
same find tree '('

# diff: two shortest edits can differ, and GNU's chooses by heuristics
# of its own. So: the same exit status, as many lines removed and added
# as GNU's, and `patch` makes the second file of the first with ours.
edit() { # edit FILE1 FILE2 [-u]
    flag=${3:-}
    "$BUILT/diff" $flag "$1" "$2" > ours 2> /dev/null
    ours=$?
    diff $flag "$1" "$2" > theirs 2> /dev/null
    theirs=$?
    [ "$ours" = "$theirs" ] || fail "diff $flag $1 $2: exit status $ours, GNU's $theirs"
    # The lines each removes and adds (a unified diff's two header lines
    # not counted).
    skip=1
    [ -n "$flag" ] && skip=3
    for mark in '<' '>' '-' '+'; do
        mine=$(tail -n +$skip ours | grep -c "^[$mark]")
        gnus=$(tail -n +$skip theirs | grep -c "^[$mark]")
        [ "$mine" = "$gnus" ] || { cat ours; fail "diff $flag $1 $2: $mine '$mark' lines, GNU's $gnus"; }
    done
    if [ "$ours" = 1 ]; then
        cp "$1" patched
        patch -s patched < ours > /dev/null 2>&1 || { cat ours; fail "diff $flag $1 $2: patch could not use it"; }
        cmp -s patched "$2" || { cat ours; fail "diff $flag $1 $2: patched, the first is not the second"; }
    fi
    cases=$((cases + 1))
}
seq 1 30 > d1
sed -e 5d -e 's/^12$/twelve/' -e '20a\
inserted' d1 > d2
seq 1 30 | sed 's/^1$/first/' > d3
printf 'a\nb\nc' > d4
printf 'a\nb\nc\n' > d5
printf 'x\ny\n' > d6
seq 1 200 > d7
sed -e '3d' -e '100s/.*/hundred/' -e '198d' d7 > d8
for pair in "d1 d2" "d2 d1" "d1 d3" "d4 d5" "d5 d4" "d4 d6" "empty d6" "d6 empty" "d1 d1" "d7 d8" "lines d7"; do
    # shellcheck disable=SC2086 # two names
    edit $pair
    # shellcheck disable=SC2086
    edit $pair -u
done
same diff d1 missing

# xargs (J91): words, quotes, counts, lines, -I, -0, -E, -r, statuses.
printf 'one two  three\n\tfour\n\nfive "six seven" '"'"'eight nine'"'"' ten\\ eleven\n' > xwords
printf 'a b \nc\nd e\n\nf\n' > xlines
printf 'one\0two words\0\0three\0' > xnul
printf 'it'"'"'s\n' > xquote
for input in xwords xlines empty partial lines; do
    INPUT=$input same xargs
    INPUT=$input same xargs -n 2
    INPUT=$input same xargs -n 1 echo got
    INPUT=$input same xargs -L 1
    INPUT=$input same xargs -L 2 echo
    INPUT=$input same xargs -r echo was
    INPUT=$input same xargs -I X echo '[X]' and X
    INPUT=$input same xargs -E four
    INPUT=$input same xargs -s 20
    INPUT=$input same xargs -t -n 3 echo
done
INPUT=xnul same xargs -0
INPUT=xnul same xargs -0 -n 1
INPUT=xquote same xargs
INPUT=lines same xargs -n 5 sh -c 'exit 3'
INPUT=lines same xargs -n 5 sh -c 'test $1 = 11 && exit 255; echo $1' sh
INPUT=lines same xargs no-such-command-here
INPUT=lines same xargs -n 0
INPUT=lines same xargs -x -s 5 echo
INPUT=lines same xargs -I {} sh -c 'echo {}; test {} != 7'

echo "tools-check: $cases cases, all the same as GNU's"
