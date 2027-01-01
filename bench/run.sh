#!/bin/sh
# run.sh - every measurement of the benchmark (bench-1, bench/README.md):
# TheTaaJ's boots with the default image and with a boot for use
# (selftest=quick), its benchmark runs, Alpine Linux's boots and runs on
# the same machine, then the table in bench/results/DATE.md and .json.
#
#   usage: run.sh WORK TAAJ_ISO TAAJ_QUICK_ISO LINUX_ISO TAAJ_DISK LINUX_DISK
#   environment:
#     PERF_LOCK   a lock file the host's timed work shares: held (flock)
#                 for the whole run, so no other lane measures at once
#     BOOTS, RUNS how many of each are counted (default 5 and 5)
#     RUN_ARGS    more of run.py's options (--smp 4, --accel tcg, --no-wait)
set -eu
if [ -n "${PERF_LOCK:-}" ] && [ -z "${BENCH_LOCKED:-}" ]; then
    BENCH_LOCKED=1 exec flock "$PERF_LOCK" "$0" "$@"
fi
WORK=$1
TAAJ_ISO=$2
TAAJ_QUICK_ISO=$3
LINUX_ISO=$4
TAAJ_DISK=$5
LINUX_DISK=$6
HERE=$(cd "$(dirname "$0")" && pwd)
BOOTS=${BOOTS:-5}
RUNS=${RUNS:-5}
mkdir -p "$WORK"
run() { # run SYSTEM ISO DISK NAME [ARGS]
    system=$1 iso=$2 disk=$3 name=$4
    shift 4
    rm -rf "$WORK/$name"
    # shellcheck disable=SC2086 # RUN_ARGS is options, split on purpose
    python3 -I "$HERE/run.py" "$system" --iso "$iso" --disk "$disk" --out "$WORK/$name.json" \
        --work "$WORK/$name" --boots "$BOOTS" --runs "$RUNS" ${RUN_ARGS:-} "$@"
}
run linux "$LINUX_ISO" "$LINUX_DISK" linux
run taaj "$TAAJ_QUICK_ISO" "$TAAJ_DISK" taaj
run taaj "$TAAJ_ISO" "$TAAJ_DISK" taaj-full --boots-only
DATE=$(date -u +%Y-%m-%d)
python3 -I "$HERE/report.py" "$HERE/results/$DATE.md" "$HERE/results/$DATE.json" \
    "$WORK/taaj.json" "$WORK/linux.json" "$WORK/taaj-full.json"
echo "run: the table in bench/results/$DATE.md"
