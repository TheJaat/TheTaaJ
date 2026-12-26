#!/bin/sh
# test64.sh [again] - make test64's steps, and make test64-again (journal
# entry 137). Run by the Makefile, which gives it MAKE, TEST_JOBS,
# TEST64_SHARED and TEST64_PARTS.
#
#   make test64         1. the shared builds (test64-shared);
#                       2. smp64-test alone (its 20-CPU boot needs every
#                          boot slot, entry 117);
#                       3. every other part, in parallel - the longest
#                          first, by the last run's times (below);
#                       4. the parts in LAST, alone, after them all.
#                       A failing part does not stop the others - nor does
#                       smp64-test the parts after it: one run reports
#                       every failure. Only a failed build stops it: the
#                       parts need it.
#   make test64-again   only what failed in the last run, written to
#                       build/test64-failed: after a fix that only that
#                       part's test can see (its script, its expected
#                       text, its own program). A fix to the kernel, libc
#                       or kernel/abi changes what every part boots - then
#                       make test64 (rule 15's question: what did the
#                       change touch?).
#
# build/test64-failed has the parts that failed, and those that never ran
# because a build they needed failed; `test64-parts` if make's output
# could not be read (then every part again); `test64-shared` when the
# shared builds failed (then all of make test64).
#
# build/test64-times has each part's seconds in the last run that ran it
# (tools/part-time.sh measures them). make starts the parts in the order
# given, TEST_JOBS at a time: a long part given late is still running
# when the rest are done - aarch64-keys-test, times64-test and
# schedbench64-test ended the first nights' runs a minute after the
# others (journal entry 149). So the parts are given longest first by
# those times, and a part with none yet (a new one) before them all. The
# Makefile's order is the first run's.
set -u
# Not under a dry run. The Makefile's line that runs this names $(MAKE),
# and make runs such a line even under -n, -q or -t: `make -n test64`
# (here with -p too, at 08:48 of stack-night-1's test64, from outside
# it) ran a second test64.sh, whose `tee` emptied build/test64-parts.log
# and whose `: >` emptied build/test64-failed while the real run went on
# - its FAILED list then named 7 of 26 failures. MAKEFLAGS' first word
# holds the one-letter flags (none: it starts with a space or a "-").
case "${MAKEFLAGS%% *}" in
-*) ;;
*[nqt]*)
    echo "test64: a dry run (make -n, -q or -t): nothing run, nothing written"
    exit 0
    ;;
esac
# Parts run alone, after the others. audio64-test: what it checks is the
# sound QEMU writes on the host, and QEMU takes the samples from the
# guest's ring by host time - on a host busy with the other parts the
# recording came out broken up and off pitch (413 Hz for 440), while the
# guest had played every byte right (the night test of 2026-12-04).
# audioextra64-test (audio-k239-k242-1) too: it measures when clicks
# were heard against when they were sent, to a few milliseconds.
LAST="audio64-test audioextra64-test"
mkdir -p build
FAILED=build/test64-failed
LOG=build/test64-parts.log
TIMES=build/test64-times

smp=yes
parts=$TEST64_PARTS
if [ "${1:-}" = again ]; then
    last=$(cat "$FAILED" 2>/dev/null)
    if [ -z "$last" ]; then
        echo "test64-again: nothing failed in the last make test64 ($FAILED is empty)"
        exit 0
    fi
    case " $(echo $last) " in
    *" test64-shared "*) ;;  # all of it
    *" test64-parts "*) case " $(echo $last) " in *" smp64-test "*) ;; *) smp=no ;; esac ;;
    *)
        smp=no
        parts=
        for part in $last; do
            if [ "$part" = smp64-test ]; then smp=yes; else parts="$parts $part"; fi
        done
        ;;
    esac
    echo "test64-again: $(echo $last)"
fi

# 0. LLVM 23 for the host (tools/build-host-llvm.sh; a moment when it is
# built, an hour or two in a new tree): before anything else, in a make
# of its own - the Makefile puts it first on PATH only if it is there
# when the Makefile is read, and every C and C++ build after it needs it
# (libc++ 23's headers need clang 21 or later). A new night tree built
# libc++ with clang 18 without it (llvm-23b's first night run).
if ! $MAKE --no-print-directory host-llvm; then
    echo test64-shared > "$FAILED"
    echo "test64: FAILED: LLVM 23 for the host (make host-llvm) - nothing was tested"
    exit 1
fi
if ! $MAKE --no-print-directory test64-shared; then
    echo test64-shared > "$FAILED"
    echo "test64: FAILED: the shared builds - nothing was tested"
    exit 1
fi
: > "$FAILED"

if [ $smp = yes ]; then
    $MAKE --no-print-directory smp64-test || echo smp64-test >> "$FAILED"
fi

# The LAST parts asked for are kept out of the parallel ones.
last_parts=
rest=
for part in $parts; do
    case " $LAST " in
    *" $part "*) last_parts="$last_parts $part" ;;
    *) rest="$rest $part" ;;
    esac
done
all_parts=$parts
parts=$rest

if [ -n "$(echo $parts)" ]; then
    skip=
    for target in $TEST64_SHARED smp64-test; do skip="$skip -o $target"; done
    if [ -s "$TIMES" ]; then
        parts=$(for part in $parts; do echo "$part"; done | awk -v times="$TIMES" '
            BEGIN { while ((getline line < times) > 0) { split(line, f, " "); took[f[1]] = f[2] } }
            { n++; if ($1 in took) print took[$1], n, $1; else print -1, n, $1 }' |
            sort -k1,1nr -k2,2n | awk '$1 < 0 { new = new " " $3; next } { old = old " " $3 } END { print new old }')
    fi
    raw=build/test64-times.raw
    : > "$raw"
    { TAAJ_PART_TIMES=$(pwd)/$raw $MAKE --no-print-directory -k -j"$TEST_JOBS" --output-sync=target $skip \
          --eval "$(echo $parts): SHELL = $(pwd)/tools/part-time.sh \$@" $parts 2>&1
      echo $? > "$LOG.status"; } | tee "$LOG"
    # Each part's time: its first line's start to its last line's end.
    awk -v parts=" $(echo $parts) " '
        index(parts, " " $1 " ") { if (!($1 in a) || $2 < a[$1]) a[$1] = $2; if ($3 > b[$1]) b[$1] = $3 }
        END { for (p in a) printf "%s %d\n", p, b[p] - a[p] + 0.5 }' "$raw" > "$raw.new"
    if [ -s "$raw.new" ]; then
        { [ -f "$TIMES" ] && awk 'FNR == NR { got[$1] = 1; next } !($1 in got)' "$raw.new" "$TIMES"
          cat "$raw.new"; } | sort -k2,2nr > "$TIMES.new" && mv "$TIMES.new" "$TIMES"
        echo "test64: the longest parts (s): $(sort -k2,2nr "$raw.new" | head -5 | tr '\n' ' ')- all in $TIMES"
    fi
    rm -f "$raw" "$raw.new"
    if [ "$(cat "$LOG.status")" != 0 ]; then
        # The parts that failed, and those a failed build stopped (make
        # -k: "Target 'X' not remade because of errors") - at the parts'
        # own level: deeper ones are a part's own sub-makes.
        found=no
        for target in $(sed -n -e "s/^make\[$MAKELEVEL\]: \*\*\* \[[^]]*: \([^]]*\)\] Error.*/\1/p" \
                                -e "s/^make\[$MAKELEVEL\]: Target '\([^']*\)' not remade because of errors.*/\1/p" "$LOG"); do
            case " $(echo $parts) " in
            *" $target "*) echo "$target" >> "$FAILED"; found=yes ;;
            esac
        done
        if [ $found = no ]; then  # not understood: all of them again
            if [ "$all_parts" = "$TEST64_PARTS" ]; then echo test64-parts >> "$FAILED"
            else for part in $parts; do echo "$part" >> "$FAILED"; done
            fi
        fi
    fi
    rm -f "$LOG.status"
fi

for part in $last_parts; do
    skip=
    for target in $TEST64_SHARED; do skip="$skip -o $target"; done
    { $MAKE --no-print-directory $skip "$part" 2>&1 || echo "$part" >> "$FAILED"; } | tee -a "$LOG"
done

# The failed parts' logs, kept where a rerun does not write: test64-again
# runs a part again under the same log names, so a pass overwrote the
# failure's evidence - full-test-fixes-1's logspace64 and audio64 could
# only be called "the host was slow", never shown (stall-tests-1). Each
# FAIL line names its log ("(log: build/X.log)", or "(logs: X.first, ...)");
# that log and its siblings (X.log.*) are copied, but not disk images or
# anything over 32 MiB.
keep_failed_logs() {
    kept=build/test64-failed-logs
    rm -rf "$kept"
    mkdir -p "$kept"
    for log in $(grep -a '^FAIL' "$LOG" | grep -aoE '\(logs?: build/[^ ,)]+' | sed -E 's/^\(logs?: //' | sort -u); do
        base=${log%%.log*}.log
        for f in "$base" "$base".*; do
            [ -f "$f" ] || continue
            case "$f" in *.disk*|*.img|*.iso|*.qcow2|*.fd|*.vars) continue ;; esac
            [ "$(wc -c < "$f")" -le 33554432 ] && cp -p "$f" "$kept/"
        done
    done
    echo "test64: the failed parts' logs are kept in $kept ($(ls "$kept" | wc -l) files)"
}

if [ -s "$FAILED" ]; then
    sort -u "$FAILED" -o "$FAILED"
    keep_failed_logs
    echo "test64: FAILED: $(echo $(cat "$FAILED")) - after fixing, make test64-again runs only these (if the fix touched only them)"
    exit 1
fi
echo "test64: all passed"
