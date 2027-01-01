#!/bin/sh
# wg-suite.sh - WordGrinder's own test suite (ports/wordgrinder,
# office-wg-1): every test build.lua lists, run as its build runs them
# (`wordgrinder --lua tests/NAME.lua` in its tree, which reads
# testdocs/), each with a minute's limit and a home of its own.
#
#   usage: wg-suite.sh WORDGRINDER TREE WORK
#
#   WORDGRINDER  the program (absolute), built by build-wordgrinder.sh
#   TREE         its unpacked tree (OUT/wg-src)
#   WORK         a directory for HOME and the output of the last test
set -u
EXE=$1
TREE=$2
WORK=$3
[ -x "$EXE" ] || { echo "FAIL: no $EXE"; exit 1; }
rm -rf "$WORK"
mkdir -p "$WORK/home"
WORK=$(cd "$WORK" && pwd)
cd "$TREE" || { echo "FAIL: no $TREE"; exit 1; }
tests=$(sed -n '/"tests\//s/.*"\(tests\/[^"]*\.lua\)".*/\1/p' build.lua)
[ -n "$tests" ] || { echo "FAIL: no tests listed in $TREE/build.lua"; exit 1; }
pass=0
fail=0
for test in $tests; do
    if HOME=$WORK/home timeout 60 "$EXE" --lua "$test" < /dev/null > "$WORK/out" 2>&1; then
        pass=$((pass + 1))
    else
        fail=$((fail + 1))
        echo "FAIL: $test: $(tail -n 3 "$WORK/out" | tr '\n' ' ' | cut -c1-400)"
    fi
done
echo "WordGrinder's own tests: $pass passed, $fail failed"
[ "$fail" = 0 ]
