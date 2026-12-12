# jobs-gap.sh - run by tools/jobs-script.sh as
# `TAAJ_SH_WAIT_GAP_MS=300 sh gap.sh` (sh-jobs-2): this sh's wait sleeps
# 300 ms between looking for a trapped signal and waiting, and an INT is
# sent in those 300 ms - where a wake-up could be lost. The wait must end
# at once when the 300 ms are over (the handler's message), not a step
# (1 s) later. Each line it says starts "jobs: gap: ".
trap 'echo "jobs: gap: INT trapped"' INT

# /proc/uptime's (or a copy's) seconds in hundredths, in $at.
hundredths() {
    read -r up rest < "$1"
    at=${up%.*}${up#*.}
    while :; do
        case $at in
            0?*) at=${at#0} ;;
            *) break ;;
        esac
    done
}

forever sleep &
g=$!
me=$$
# 100 ms after it starts, it notes the time and sends the INT: into
# the gap of the wait below.
( forever for 10; cat /proc/uptime > sent.txt; kill -INT $me ) &
k=$!
hundredths /proc/uptime
start=$at
wait $g
s=$?
hundredths /proc/uptime
end=$at
hundredths sent.txt
sent=$at
echo "jobs: gap: the INT $((sent - start)), wait's end $((end - start)) hundredths after it began; wait gave $s"
if [ $((sent - start)) -ge 0 ] && [ $((sent - start)) -lt 30 ]; then
    echo "jobs: gap: the INT came in the gap"
fi
if [ "$s" -eq 130 ] && [ $((end - start)) -lt 40 ]; then
    echo "jobs: gap: wait ended within 0.1 s of the gap"
fi
wait $k
kill %1
wait $g
echo "jobs: gap: done"
