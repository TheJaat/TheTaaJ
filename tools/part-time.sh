#!/bin/sh
# part-time.sh TARGET -c COMMAND - the shell make runs a test64 part's
# recipe lines with (tools/test64.sh sets it, journal entry 149): runs
# the line as /bin/sh would, and writes down when it started and ended,
#
#   TARGET START END
#
# in seconds, to $TAAJ_PART_TIMES. A part's time is from its first line's
# start to its last line's end; test64.sh adds them up and orders the next
# run's parts by them, the longest first. Its prerequisites' lines come
# here too, under their own names. Without TAAJ_PART_TIMES, only /bin/sh.
#
# And a line waits while the host is short of memory (test64-memory-1).
# In full-1220's night run, bigendian-fileserver's Miri reached 12 GB,
# next to the aarch64 big-memory guest's 4 GB and ten more parts. With
# 1 GB left and its swap nearly full, the host stalled the guests:
# pipe64's kernel waited 15.7 s for QEMU to take a serial byte, and its
# watchdog reset it. Three parts failed that were not wrong.
# So no new line starts while less than TAAJ_PART_MEM_MB (3072) is
# available: what runs ends and gives its memory back first. It's said
# once a line, with how long it waited. It waits TAAJ_PART_MEM_WAIT
# seconds (3600) at most, then runs anyway: a part bigger than the host
# fails as it would have, and that is said too. The wait is not counted
# in the line's time.
target=$1
shift
[ -n "${TAAJ_PART_TIMES:-}" ] || exec /bin/sh "$@"
# MB available; a host that doesn't say is taken as having plenty.
available_mb() {
    awk '/^MemAvailable:/ { mb = int($2 / 1024) } END { print (mb == "" ? 999999 : mb) }' /proc/meminfo 2>/dev/null || echo 999999
}
want=${TAAJ_PART_MEM_MB:-3072}
most=${TAAJ_PART_MEM_WAIT:-3600}
first=$(available_mb)
waited=0
while [ "$(available_mb)" -lt "$want" ] && [ "$waited" -lt "$most" ]; do
    sleep 5
    waited=$((waited + 5))
done
if [ "$waited" -ge "$most" ]; then
    echo "test64: $target waited $waited s for memory ($first MB available, $want wanted) - running it anyway, with $(available_mb) MB" >&2
elif [ "$waited" -gt 0 ]; then
    echo "test64: $target waited $waited s for memory ($first MB available, $want wanted)" >&2
fi
start=$(date +%s.%N)
/bin/sh "$@"
status=$?
echo "$target $start $(date +%s.%N)" >> "$TAAJ_PART_TIMES"
exit $status
