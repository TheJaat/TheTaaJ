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
        # And our patch (J50) with our diff.
        cp "$1" patched
        "$BUILT/patch" -s patched < ours > /dev/null 2>&1 || { cat ours; fail "diff $flag $1 $2: our patch could not use it"; }
        cmp -s patched "$2" || { cat ours; fail "diff $flag $1 $2: patched by ours, the first is not the second"; }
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
same xargs -a xwords -n 2
same xargs -a missing echo
INPUT=xwords same xargs -a xlines -L 1 echo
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

# awk (J91): programs, run by ours and by gawk, on the same input.
printf 'alice 30 london 1200.50\nbob 25 paris 800\ncarol 35 london 1500.25\ndave 28 berlin 950\n\neve 22 paris 700.75\n' > people
printf 'a,b,,d\n1,2,3\n,lead\ntrail,\n' > csv
printf 'one two\nthree\n\n\nfour five\nsix\n\nseven\n' > paras
set -f
for program in '{ print }' '{ print $1 }' '{ print $NF, NF }' '{ print $(NF-1) }' 'NR % 2' 'NR==2, NR==4' \
    '/london/' '!/london/' '$2 > 26' '$2 >= 28 && $3 == "london"' '$3 ~ /^p/ || $1 == "dave"' '$4 ~ "\\."' \
    '{ s += $2 } END { print s, s / NR, NR }' '{ $2 = $2 * 2; print }' '{ $6 = "x"; print; print NF }' \
    '{ NF = 2; print }' '{ NF++; $NF = "end"; print }' '{ $0 = $3; print $1, NF }' 'BEGIN { OFS = "-" } { $1 = $1; print }' \
    'BEGIN { OFS = ":"; ORS = "|\n" } { print $1, $2 }' '{ n[$3]++ } END { for (c in n) print c, n[c] | "sort" }' \
    '{ t[$3] += $4 } END { for (c in t) printf "%s %.2f\n", c, t[c] | "sort"; close("sort"); print "done" }' \
    '{ printf "%-6s|%5d|%8.3f|%x|%o|%e|%c|%5.2s|%%\n", $1, $2, $4, $2, $2, $4, $1, $3 }' \
    '{ print length, length($1), length() }' '{ print substr($1, 2), substr($1, 2, 2), substr($1, 0, 2), substr($1, -1, 3), substr($1, 1.5, 2.5) }' \
    '{ print index($1, "a"), index($0, "on"), index($1, "") }' '{ print toupper($1), tolower("MiXeD") }' \
    '{ n = split($0, w, /o/); print n, w[1], w[n] }' '{ n = split($1, c, ""); print n, c[1], c[n] }' \
    '{ s = $0; print gsub(/a/, "[&]", s), s }' '{ print sub(/[0-9]+/, "<&&>"), $0 }' '{ gsub(/l+/, "\\&"); print }' \
    '{ x = $1; gsub(/x*/, "-", x); print x }' '{ x = $1; gsub(/b*/, "-", x); print x }' '{ gsub("o", "0", $1); print $1, NF, $0 }' \
    '{ if (match($0, /[0-9]+\.[0-9]+/)) print RSTART, RLENGTH, substr($0, RSTART, RLENGTH); else print RSTART, RLENGTH }' \
    '{ print ($2 > 25 ? "older" : "younger") }' '{ print $2 + 0 == $2, $1 < $3, $2 < 100, $4 "" < "9" }' \
    'BEGIN { x = 1; x += 2; x -= 1; x *= 10; x /= 4; x %= 3; x ^= 3; print x; print 2^3^2, -2^2, 2**3, 7 % -3, -7 % 3 }' \
    'BEGIN { print 1/3; OFMT = "%.2f"; print 1/3, 10, 1e6, 1e30, 0.1 + 0.2; x = 1/3 ""; print x; CONVFMT = "%.3g"; y = 2/3 ""; print y }' \
    'BEGIN { print 100000 * 100000, 2^53, 2^53 + 1, (1e300 * 10 > 1e300), -0, 0.000001, 123456789012 }' \
    'BEGIN { print length(12345), length(1/4), substr(123456, 2, 3), index(31415, 14) }' \
    'BEGIN { a["x"] = 1; delete a["x"]; print length(a), ("x" in a); a[1,2] = 3; for (k in a) { split(k, p, SUBSEP); print p[1], p[2] }; print ((1,2) in a) }' \
    'BEGIN { while (i < 5) { i++; if (i == 2) continue; if (i == 4) break; print i }; do print "do", i--; while (i > 2) }' \
    'BEGIN { for (i = 0; i < 3; i++) for (j = 0; j < 2; j++) printf "%d%d ", i, j; print "" }' \
    'function f(n) { return n <= 1 ? 1 : n * f(n - 1) } BEGIN { print f(10), f(1) }' \
    'function fill(a, n,   i) { for (i = 1; i <= n; i++) a[i] = i * i } BEGIN { fill(sq, 4); print sq[3], length(sq) }' \
    'function g(x) { x = 5; return } BEGIN { y = 1; g(y); print y, g(2) "" }' \
    'function h(a) { a["k"] = "v" } BEGIN { h(arr); print arr["k"] }' \
    '{ print NR, FNR, FILENAME }' 'END { print NR, $0 }' 'NR == 2 { next } { print NR } END { print "end" }' \
    'NR == 3 { exit 4 } { print } END { print "in end" }' 'BEGIN { exit } END { print "end still" }' 'BEGIN { exit 3 }' \
    '{ while ((getline line) > 0) n++; print "read", n, NR, $1 }' 'NR == 1 { getline; print "now", $0, NR }' \
    'BEGIN { while ((getline l < "csv") > 0) print "csv:", l; close("csv"); getline < "csv"; print $0, NF, NR }' \
    'BEGIN { "echo hello world" | getline; print $2, NR; "echo a b" | getline v; print v, NR }' \
    'BEGIN { print "to sort b" | "sort"; print "to sort a" | "sort"; close("sort"); print "after" }' \
    'BEGIN { print system("exit 3"), system("true") }' 'BEGIN { printf "%s %s %d|%5s|%-5s|%.1f\n", "a" }' \
    'BEGIN { printf "%c%c%c\n", 65, "BCD", 256+67; printf "%d %d %i\n", "12abc", -3.9, 3.9 }' \
    'BEGIN { printf "%*d|%-*d|%.*f\n", 5, 42, 4, 7, 2, 3.14159 }' 'BEGIN { x["a"]; if ("a" in x) print "in"; if (!("b" in x)) print "not" }' \
    'BEGIN { s = "a.b.c"; n = split(s, p, "."); print n, p[2]; n = split("  lead  trail  ", q); print n, q[1] }' \
    'BEGIN { print substr("hello", 2, 100), substr("hello", 10), substr("hello", -5), "|" substr("hello", 3, 0) "|" }' \
    'BEGIN { print 1 " " 2, 1 " " -1, "a" (1 < 2), 1==1.0, "10" == 10, "abc" < "abd", 2 < 10, "2" < "10" }' \
    'BEGIN { x; print x == 0, x == "", length(x) }' 'BEGIN { print -"3", +"4x", !"", !"0", !0, !"a" }' \
    'BEGIN { n = split("3 1 2", a); for (i = 1; i <= n; i++) s = s a[i]; print s; print a[1] < a[2] }' \
    '{ $3 = ""; print; print NF }' 'BEGIN { $0 = "x y z"; print NF, $2; $5 = "w"; print; print NF }' \
    'BEGIN { RS = "" } { print NR ": " $1 " (" NF ")" }' 'BEGIN { RS = ""; FS = "," } { print NF; for (i = 1; i <= NF; i++) print "[" $i "]" }' \
    'BEGIN { RS = "e" } { print NR, $0 }' '{ print $1 > "/dev/stderr" }' 'BEGIN { printf "no newline" }' \
    '/alice/,/carol/ { print NR }' '/bob/,/bob/ { print "one", NR }' '$1 ~ "^" "c" { print }' 'BEGIN { r = "^[a-c]" } $0 ~ r' \
    '{ a[NR] = $0 } END { for (i = NR; i > 0; i--) print a[i] }' 'BEGIN { getline; print "first:", $0; getline x; print "second:", x }' \
    'BEGIN { print length("a\tb\n"), "a\tb", "q\"q", "back\\\\slash", "\101\102", "\/" }' \
    '{ print > "out.awk." NR % 2 } END { close("out.awk.0"); close("out.awk.1"); while ((getline l < "out.awk.1") > 0) print "odd:", l }' \
    'BEGIN { printf "%5.1f%%\n", 12.345; printf "%s\n" }' 'BEGIN { x = "A"; x = x x x; print x; print x ~ /^A+$/, "A" ~ x }' \
    'BEGIN { print index("abc", "c"), match("aaa", /b/), RSTART, RLENGTH; print match("xabcx", "b+c") }' \
    'BEGIN { print int(3.9), int(-3.9), int("4.5x"), sqrt(16), exp(0), log(1), sin(0), cos(0), atan2(0, -1) > 3.14 }' \
    'BEGIN { srand(1); a = srand(2); print a, srand() }' 'BEGIN { x = rand(); print (x >= 0 && x < 1) }' \
    'BEGIN { s = "foo bar foo"; print gsub("foo", "[&]", s), s; t = "aaa"; print sub("a", "\\\\&", t), t }' \
    'BEGIN { ENVIRON["X"]; print ENVIRON["TOOLS_CHECK_VAR"] }' 'BEGIN { print ARGC, ARGV[0], ARGV[1] }' \
    '{ print; fflush() }' 'BEGIN { if (1) ; else print "no"; print "yes" }' 'BEGIN { if (0)
print "a"
else
print "b" }' 'BEGIN {
    for (i = 0;
         i < 2;
         i++)
        print i
}
# a comment
END { print "x" } # another' 'BEGIN { a = 1; b = 2; print a" "b; print a, \
b }' 'BEGIN { print 1,
2 }' 'function add(a, b) { return a + b }
BEGIN { print add(1, 2) add(3, 4) }' 'BEGIN { x[1]; delete x; print length(x) }' \
    'BEGIN { nextfile }' '{ print; nextfile }' 'BEGIN { getline line < "missing.file"; print (getline line < "missing.file") }' \
    'BEGIN { print substr("abc", 2) ; print 1e3, 1E-2, .5, 5. }' 'BEGIN { print 10.0 + 0, "0x1A" + 0, "1e3" + 0, " 12 " + 0, "+5" + 0 }' \
    'BEGIN { $3 = "c"; print NF, "[" $0 "]" }' 'BEGIN { print length() }' '{ print $1, $1 = "X", $1, $0 }' \
    '{ print $ 1 }' 'BEGIN { i = 1; $0 = "a b c"; print $i++, i, $i }' 'BEGIN { print 1 - -1, 1 - - 1, - - 2 }' \
    'BEGIN { a = "x"; a = a++ ; print a }' 'BEGIN { print (1, 2) in arr }' 'BEGIN { printf("%d-%d\n", 1, 2) > "/dev/stdout" }' \
    'BEGIN { print "a" > "/dev/stdout"; print "b" }' 'BEGIN { print 1 > 2 ? "yes" : "no" }' 'BEGIN { x = 5; print x " is " (x > 3 ? "big" : "small") }' \
    'BEGIN {' '{ print $' 'BEGIN { x = 0; print 1/x }' 'BEGIN { f() }' 'function f(a) { a = 1 } BEGIN { b[1]; f(b) }' 'BEGIN { x = 1; x[1] = 2 }'; do
    INPUT=people same awk "$program"
done
set +f
set -f
printf '10 9\n9 10\nabc 10\n 3  3.0\n1e2 100\n' > nums
for program in '{ print ($1 < $2), ($1 == $2), ($1 "" < $2 "") }' '{ a[$1] = $2 } END { n = 0; for (k in a) n++; print n }' \
    'function f(a) { a["x"] = 1 } BEGIN { f(u); print length(u), u["x"] }' \
    'function r(n, a) { if (n == 0) return 0; a[n] = n; return n + r(n - 1, a) } BEGIN { print r(5, t), length(t) }' \
    'BEGIN { a[1]; a[2]; a[3]; for (k in a) delete a[k]; print length(a) }' \
    'BEGIN { while (("printf \"x\\ny\\n\"" | getline line) > 0) print "got", line; print close("printf \"x\\ny\\n\"") }' \
    'BEGIN { print close("exit 3") ; "exit 3" | getline; print close("exit 3") }' 'BEGIN { print "data" | "cat 1>&2"; print close("cat 1>&2") }' \
    'BEGIN { s = "a.b|c*d"; gsub(/[.|*]/, "_", s); print s; t = "a+b"; print (t ~ "a\\+b"), index(t, "+") }' \
    'BEGIN { printf "%5.3d|%-+5d|% d|%05.1f|%#o|%#x|%X|%E|%G|%g\n", 7, 3, 4, 2.25, 8, 255, 255, 12345.678, 0.0000123, 100000000 }' \
    'BEGIN { printf "%s|%10.4s|%-10s|\n", 3.14159, "abcdefgh", 1e6 }' 'BEGIN { x = 0.1; y = x * 3; print y, y == 0.3, CONVFMT; a[y] = 1; for (k in a) print k }' \
    'BEGIN { a[0.5 + 0.5] = "one"; print a[1], a["1"]; b[01] = 2; print b[1] }' \
    '{ $2 = ""; $0 = $0; print NF }' 'END { $0 = "x y"; print NF, $2 }' '{ print NR ": " $0 > "/dev/stderr" } END { print "done" }' \
    'BEGIN { FS = "," } { print $1; FS = " " }' 'BEGIN { n = split("a:b:c", p, ":"); delete p[2]; print n, length(p), (2 in p) }' \
    'BEGIN { print length("héllo") }' 'BEGIN { print substr("héllo", 2, 2) }' 'BEGIN { print toupper("héllo") }' \
    'BEGIN { print 1e-300 * 1e-300, 2^1024 > 0 }' 'BEGIN { print 3 " " 4 == 3 " " 4 }' 'BEGIN { print 1 < 2 < 3 }' \
    '{ sum[$1] += $2 } END { for (k in sum) print k, sum[k] | "sort -k1,1"; }' 'NR==1,0' 'BEGIN { printf "%d %d\n", 2^31, -2^31 - 1; printf "%d\n", 1e20 }' \
    'BEGIN { x = "abc"; print x > "awk.out"; close("awk.out"); print "more" >> "awk.out"; close("awk.out"); while ((getline l < "awk.out") > 0) print "read", l }'; do
    INPUT=nums same awk "$program"
done
set +f
INPUT=nums same awk '{ print $1 }' RS=' '
same awk -v 'n=1\n2' 'BEGIN { print n; print length(n) }'
same awk -F '' '{ print NF }' nums
same awk -F ' ' '{ print NF }' nums
same awk -F '[0-9]' '{ print NF, $1 }' nums
INPUT=people same awk '{ print $1 }' csv - people
INPUT=people same awk '{ print $1 }' csv - people
same awk -F , '{ print NF, $2 }' csv
same awk -F '[,]+' '{ print NF, $1 }' csv
same awk -F t '{ print NF }' people
same awk -F '\t' '{ print NF }' people
same awk -v x=5 -v 'y=a\tb' 'BEGIN { print x + 1, y }'
same awk '{ print v, $1 }' v=1 csv v=2 people
same awk 'END { print v, NR }' csv v=3
INPUT=paras same awk 'BEGIN { RS = "" } { print NR ": " $0; print NF }'
INPUT=paras same awk 'BEGIN { RS = "" } END { print NR }'
printf 'BEGIN { print "from a file" }\n' > prog.awk
printf 'END { print NR }\n' > prog2.awk
INPUT=people same awk -f prog.awk -f prog2.awk
same awk -f missing.awk
INPUT=people same awk -f prog.awk -
TOOLS_CHECK_VAR=env-here; export TOOLS_CHECK_VAR
same awk 'BEGIN { print ENVIRON["TOOLS_CHECK_VAR"] }'
unset TOOLS_CHECK_VAR
same awk '{ print }' missing.file
same awk

# patch (J50): ours and GNU's, each in a directory of its own made the
# same way (SETUP, a function), the same arguments, the patch on
# standard input: the same output, exit status, and every file after -
# the patched ones, the rejects, a new file and its directories, a file
# removed. The dates in the headers are taken out first (each setup
# makes its diff anew). Ours keeps no FILE.orig unless -b says; GNU's
# does when a hunk fails, so those are not compared.
patched() { # patched NAME SETUP ARGS...
    name=$1 setup=$2
    shift 2
    for who in ours gnu; do
        rm -rf "$WORK/p-$who"
        mkdir "$WORK/p-$who"
        (
            cd "$WORK/p-$who" || exit 1
            $setup
            [ -f patch.diff ] && sed -i 's/^\(---\|+++\|\*\*\*\) \([^\t]*\)\t.*/\1 \2/' patch.diff
            if [ $who = ours ]; then tool=$BUILT/patch; else tool=patch; fi
            "$tool" "$@" < patch.diff > out 2> err
            echo $? > status
        )
    done
    diff -r -x err -x '*.orig' "$WORK/p-ours" "$WORK/p-gnu" > "$WORK/p-diff" 2>&1 || {
        head -20 "$WORK/p-diff"
        fail "patch $name ($*): ours differs from GNU's (above)"
    }
    cases=$((cases + 1))
}
seq 1 30 > p-a
sed 's/^5$/five/; s/^20$/twenty/' p-a > p-b
diff -u p-a p-b > p-ab.u
diff -c p-a p-b > p-ab.c
diff p-a p-b > p-ab.n
P=$WORK
p_exact() { cp "$P/p-a" t; cp "$P/p-ab.u" patch.diff; }
p_offset() { (echo x; echo y; echo z; cat "$P/p-a") > t; cp "$P/p-ab.u" patch.diff; }
p_back() { sed 1,2d "$P/p-a" > t; cp "$P/p-ab.u" patch.diff; }
p_fuzz1() { sed 's/^2$/TWO/' "$P/p-a" > t; cp "$P/p-ab.u" patch.diff; }
p_fuzz2() { sed 's/^2$/TWO/; s/^3$/THREE/' "$P/p-a" > t; cp "$P/p-ab.u" patch.diff; }
p_fail() { sed 's/^4$/FOUR/' "$P/p-a" > t; cp "$P/p-ab.u" patch.diff; }
p_fail_offset() { (echo pre; cat "$P/p-a") | sed 's/^19$/X/' > t; cp "$P/p-ab.u" patch.diff; }
p_reverse() { cp "$P/p-b" t; cp "$P/p-ab.u" patch.diff; }
p_context() { (echo x; cat "$P/p-a") > t; cp "$P/p-ab.c" patch.diff; }
p_normal() { (echo x; echo y; cat "$P/p-a") > t; cp "$P/p-ab.n" patch.diff; }
patched exact p_exact t
patched offset p_offset t
patched offset-back p_back t
patched fuzz-1 p_fuzz1 t
patched fuzz-2 p_fuzz2 t
patched fuzz-0 p_fuzz1 -F0 t
patched failed p_fail t
patched failed-after-offset p_fail_offset t
patched reverse p_reverse -R t
patched already-applied p_reverse -N t
patched context p_context t
patched normal p_normal t
patched quiet p_offset -s t
patched output p_exact -o result t
patched reject-file p_fail -r rejects t
p_names() {
    mkdir -p sub/deep
    seq 1 10 > sub/deep/f
    seq 1 10 | sed 's/^5$/V/' > g
    { echo "diff --git a/sub/deep/f b/sub/deep/f"; echo "--- a/sub/deep/f"; echo "+++ b/sub/deep/f"; diff -u sub/deep/f g | tail -n +3; } > patch.diff
    rm g
}
p_base() { seq 1 10 > f; seq 1 10 | sed 's/^5$/V/' > g; { echo "--- x/y/f"; echo "+++ x/y/f"; diff -u f g | tail -n +3; } > patch.diff; rm g; }
p_new() { printf 'one\ntwo\n' > nf; { echo "--- /dev/null"; echo "+++ b/new/dir/nf"; diff -u /dev/null nf | tail -n +3; } > patch.diff; rm nf; }
p_gone() { printf 'one\ntwo\n' > gone; { echo "--- a/gone"; echo "+++ /dev/null"; diff -u gone /dev/null | tail -n +3; } > patch.diff; }
p_two() {
    seq 1 5 > f1; seq 6 12 > f2
    seq 1 5 | sed 's/3/x/' > g1; seq 6 12 | sed 's/^9$/y/' > g2
    { diff -u f1 g1; diff -u f2 g2; } | sed 's/^+++ g/+++ f/' > patch.diff
    rm g1 g2
}
patched strip-1 p_names -p1
patched base-name p_base
patched new-file p_new -p1
patched removed-file p_gone -p1
patched two-files p_two
# A last line without a new line, either way, in every form.
for form in -u -c ""; do
    p_nonl1() { printf 'a\nb\nc' > t; printf 'a\nB\nc' > u; diff $form t u > patch.diff; rm u; }
    p_nonl2() { printf 'a\nb\nc' > t; printf 'a\nb\nc\n' > u; diff $form t u > patch.diff; rm u; }
    p_nonl3() { printf 'a\nb\nc\n' > t; printf 'a\nb\nd' > u; diff $form t u > patch.diff; rm u; }
    p_add() { seq 1 10 > t; (echo first; seq 1 5; echo mid; seq 6 10; echo last) > u; diff $form t u > patch.diff; rm u; }
    p_remove() { seq 1 10 > t; seq 2 9 | grep -v 5 > u; diff $form t u > patch.diff; rm u; }
    p_from_empty() { : > t; seq 1 3 > u; diff $form t u > patch.diff; rm u; }
    p_to_empty() { seq 1 3 > t; : > u; diff $form t u > patch.diff; rm u; }
    for c in nonl1 nonl2 nonl3 add remove from_empty to_empty; do
        patched "$c${form:- normal}" "p_$c" t
    done
done
p_loose() { printf 'a  b\nc\td\ne\n' > t; printf 'a b\nc d\nE\n' > u0; printf 'a b\nc d\ne\n' > t0; diff -u t0 u0 > patch.diff; rm u0 t0; }
patched loose p_loose -l t
patched not-loose p_loose t
p_garbage() { echo hello > t; printf 'not a patch\nat all\n' > patch.diff; }
patched garbage p_garbage t
# Where ours chooses otherwise (its own checks, not GNU's): a patch cut
# off inside a hunk is refused (GNU fills it with blank lines and fails
# the hunk); one already applied, without -N, is rejected as POSIX says
# (GNU asks at the terminal whether to reverse it).
mkdir -p "$WORK/p-own" && cd "$WORK/p-own" || exit 1
cp "$P/p-a" t
head -8 "$P/p-ab.u" > cut.diff
"$BUILT/patch" t < cut.diff > out 2> err
[ $? = 2 ] && grep -q "malformed patch at line 9" err && cmp -s t "$P/p-a" && [ ! -e t.rej ] \
    || fail "patch: a patch cut off inside a hunk: not refused, or the file changed"
cp "$P/p-b" t
"$BUILT/patch" t < "$P/p-ab.u" > out 2> err
[ $? = 1 ] && grep -q "2 out of 2 hunks FAILED" out && cmp -s t "$P/p-b" && [ -s t.rej ] \
    || fail "patch: a patch already applied, without -N: not rejected, or the file changed"
cd "$WORK" || exit 1
cases=$((cases + 2))

echo "tools-check: $cases cases, all the same as GNU's"
