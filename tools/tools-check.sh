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

# sed (J91): addresses, ranges, every command, s's flags and
# replacements, the hold space, branches, a last line without its new
# line, several files, -n, -s, -E, -f, and -i.
printf 'alpha beta\nGamma delta\n\nepsilon  zeta eta\nbeta alpha\nlast\n' > stext
printf 'one\ttwo\\three\001\nfour' > sodd
set -f
for script in p 'n;p' 'N;P;D' '$!N;s/\n/ /' 2d '2,4d' '2,4!d' '$d' '/beta/d' '/beta/,/eta/d' '/^$/,$d' '3,1p' \
    '2~2d' '0~3d' '2,+2d' '2,~4d' '/alpha/,+1s/^/> /' 's/a/A/' 's/a/A/g' 's/a/A/2' 's/a/A/2g' 's/a*/x/g' 's/b*/-/g' \
    's/x*/-/g' 's/\(al\)\(pha\)/\2\1/' 's/[[:upper:]]/(&)/g' 's/a/\&/g' 's/ /\n/g' 's|a|/|g' 's/A/Z/Ig' 's/eta/<\U&>/' \
    's/\(\w\+\) \(\w\+\)/\u\1 \U\2\E!/' 's/.*/\L&/' 's/a/X/;ta;s/$/ no;b;:a;s/$/ yes/' 's/a/X/;Tn;s/$/!/;:n' \
    'h;s/.*/[&]/;x;G' 'H;$!d;x;s/\n/,/g' '1h;1!H;$!d;g' 'x;$G' 'y/abe/ABE/' '=' 'l' 'l 5' '2q' '2q5' '2Q' '3Q7' \
    '1i\
first' '$a\
after\
two lines' '2c\
changed' '2,3c\
range changed' '/eta/a appended' '/eta/i\   kept blanks' '1!G;h;$!d' '$!d' '/beta/{s/beta/B/;s/alpha/A/}' \
    '/^$/!{/a/!d}' '2{p;p}' 'n;d' '$=' 's/a/A/p' 's/[/]/x/' 's,a\,b,x,' '\,alpha,d' '/ALPHA/Id' '#n
/beta/p' 's/a/A/w /dev/stdout' 'N;N;s/\n/+/g' 'D' 'G' 'P' ; do
    INPUT=stext same sed "$script"
    INPUT=stext same sed -n "$script"
done
for script in p 'N;s/\n/-/' l '$!d' 's/$/!/' 'y/\\t/|/' G; do
    INPUT=sodd same sed "$script"
    same sed "$script" stext sodd
    same sed -s "$script" sodd stext
done
INPUT=stext same sed -E 's/(a|e)+/[\1]/g'
INPUT=stext same sed -E 's/^([a-z]+) ([a-z]+)$/\2 \1/'
INPUT=stext same sed -r '/^(beta|last)/d'
INPUT=stext same sed -e 's/a/1/' -e 's/b/2/'
INPUT=stext same sed -e 'a\' -e 'from two -e'
INPUT=stext same sed '1~3r sodd'
INPUT=stext same sed 'r missing'
# w: the files written, ours and GNU's.
"$BUILT/sed" -n -e '/beta/w swritten' -e 's/a/A/gw swritten.s' stext > /dev/null
mv swritten ours.w
mv swritten.s ours.w.s
sed -n -e '/beta/w swritten' -e 's/a/A/gw swritten.s' stext > /dev/null
cmp -s ours.w swritten && cmp -s ours.w.s swritten.s || fail "sed w: the files written differ"
cases=$((cases + 1))
printf 's/alpha/ALPHA/\n# a note\n/^$/d\n$a\\\nthe end\n' > sscript
INPUT=stext same sed -f sscript
same sed p missing stext
same sed 's/a/b'
same sed 'k'
same sed '/x/{p'
same sed 'b nowhere'
INPUT=stext same sed 's/a/b/;}'
set +f
for flag in -i -i.bak; do
    cp stext ours.txt
    cp stext theirs.txt
    "$BUILT/sed" $flag 's/a/A/;1d' ours.txt
    sed $flag 's/a/A/;1d' theirs.txt
    cmp -s ours.txt theirs.txt || fail "sed $flag: the files differ"
    [ "$flag" = -i ] || cmp -s ours.txt.bak theirs.txt.bak || fail "sed $flag: the old files differ"
    cases=$((cases + 1))
done

# tar (J91): each reads what the other writes. Trees taken out are
# compared by name, kind, mode, size, time and bytes.
tree_of() { # tree_of DIR: a line for each thing in it
    (cd "$1" && find . -mindepth 1 -printf '%p %y %m %s %T@\n' | LC_ALL=C sort && find . -type f -exec md5sum {} + | LC_ALL=C sort)
}
mkdir -p tsrc/top/sub/deeper tsrc/top/empty
printf 'hello\n' > tsrc/top/a.txt
: > tsrc/top/zero
head -c 512 /dev/urandom > tsrc/top/sub/exactly-512
head -c 513 /dev/urandom > tsrc/top/sub/past-512
head -c 30000 /dev/urandom > tsrc/top/sub/deeper/big
long=tsrc/top/a-directory-name-of-sixty-bytes-or-so-to-make-the-path-longer
mkdir -p "$long/and-another-of-about-sixty-bytes-to-pass-the-hundred-bytes-mark"
printf 'long\n' > "$long/and-another-of-about-sixty-bytes-to-pass-the-hundred-bytes-mark/a-file-name-that-is-itself-over-one-hundred-bytes-long-so-that-only-pax-or-gnu-can-hold-it.txt"
printf 'mid\n' > "$long/and-another-of-about-sixty-bytes-to-pass-the-hundred-bytes-mark/short.txt"
chmod 755 tsrc/top/a.txt
chmod 600 tsrc/top/sub/past-512
chmod 700 tsrc/top/sub/deeper
find tsrc -exec touch -h -d '2020-02-03 04:05:06' {} +
touch -d '2021-01-01 00:00' tsrc/top/zero
export TZ=UTC
# Ours makes it; GNU's lists it and takes it out.
(cd tsrc && "$BUILT/tar" -cf ../ours.tar top) || fail "tar -c: exit status $?"
[ $(($(stat -c %s ours.tar) % 10240)) = 0 ] || fail "tar -c: not a whole number of 10240-byte records"
tar -tf ours.tar | LC_ALL=C sort > gnu.list
(cd tsrc && find top -mindepth 0 \( -type d -printf '%p/\n' -o -printf '%p\n' \)) | LC_ALL=C sort > want.list
cmp -s gnu.list want.list || { diff want.list gnu.list | head; fail "tar -c: GNU's tar lists another set of names"; }
rm -rf out.gnu && mkdir out.gnu && tar -xf ours.tar -C out.gnu || fail "tar -c: GNU's tar cannot take it out"
[ "$(tree_of out.gnu)" = "$(tree_of tsrc)" ] || fail "tar -c: GNU's tar takes out another tree"
cases=$((cases + 3))
# GNU's makes it, in each of its forms; ours lists it as GNU's does and
# takes the same tree out.
for format in ustar gnu pax posix; do
    if [ $format = ustar ]; then
        # ustar cannot hold the longest name: the rest of the tree.
        (cd tsrc && tar --format=ustar -cf ../gnu.tar top/a.txt top/zero top/sub top/empty) 2> /dev/null
    else
        (cd tsrc && tar --format=$format -cf ../gnu.tar top)
    fi
    for flags in -t -tv; do
        "$BUILT/tar" $flags -f gnu.tar > ours.out 2>&1; ours=$?
        tar $flags -f gnu.tar > gnus.out 2>&1; gnus=$?
        cmp -s ours.out gnus.out || { diff gnus.out ours.out | head; fail "tar $flags ($format): ours lists it otherwise"; }
        [ $ours = $gnus ] || fail "tar $flags ($format): exit status $ours, GNU's $gnus"
        cases=$((cases + 1))
    done
    rm -rf out.ours out.gnu && mkdir out.ours out.gnu
    "$BUILT/tar" -xf gnu.tar -C out.ours || fail "tar -x ($format): exit status $?"
    tar -xf gnu.tar -C out.gnu
    # (ustar's has no top/ of its own: made by each as it was needed)
    [ $format = ustar ] && touch -d '2020-02-03 04:05:06' out.ours/top out.gnu/top
    [ "$(tree_of out.ours)" = "$(tree_of out.gnu)" ] || { tree_of out.gnu > a; tree_of out.ours > b; diff a b | head; fail "tar -x ($format): another tree"; }
    cases=$((cases + 1))
done
# The letters together, names chosen, standard input and output, -O.
(cd tsrc && tar -cf ../gnu.tar top)
same tar tf gnu.tar top/sub
same tar tf gnu.tar top/a.txt top/nothing
INPUT=gnu.tar same tar -t
INPUT=gnu.tar same tar -xO top/a.txt
same tar -xOf gnu.tar top/sub/past-512
rm -rf out.ours && mkdir out.ours && "$BUILT/tar" xf gnu.tar -C out.ours top/sub
[ "$(cd out.ours && find . | LC_ALL=C sort | tr '\n' ' ')" = ". ./top ./top/sub ./top/sub/deeper ./top/sub/deeper/big ./top/sub/exactly-512 ./top/sub/past-512 " ] ||
    fail "tar xf ARCHIVE top/sub: another set of files"
(cd tsrc && "$BUILT/tar" -cf - top) > ours.tar && cmp -s ours.tar ours.tar
tar -tf ours.tar > /dev/null || fail "tar -cf -: GNU's cannot read it"
cases=$((cases + 2))
# Wrong: no archive, not an archive, nothing to make, two modes, "..".
same tar -tf missing.tar
same tar -tf stext
same tar -cf none.tar
same tar -ctf none.tar
(cd tsrc/top && tar -cPf ../../dots.tar ../top/a.txt)
rm -rf out.ours && mkdir out.ours
"$BUILT/tar" -xf dots.tar -C out.ours 2> /dev/null && fail "tar -x: took out a name with .. in it"
[ ! -e top ] && [ -z "$(ls out.ours)" ] || fail "tar -x: wrote something for a name with .."
cases=$((cases + 1))
unset TZ

echo "tools-check: $cases cases, all the same as GNU's"
