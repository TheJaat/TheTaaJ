# jobs-gap.sh - run by tools/jobs-script.sh as
# `TAAJ_SH_WAIT_GAP_SIGNAL=2 sh gap.sh` (sh-jobs-2): this sh's first wait
# step sends it an INT between looking for a trapped signal and waiting -
# where a wake-up could be lost. The wait must end at once (the handler's
# message), not a step (1 s) later. Each line it says starts "jobs: gap: ".
trap 'echo "jobs: gap: INT trapped"' INT

# /proc/uptime's seconds in hundredths, in $at.
now() {
    read -r up rest < /proc/uptime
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
now
start=$at
wait $g
s=$?
now
echo "jobs: gap: wait gave $s, $((at - start)) hundredths after it began"
if [ "$s" -eq 130 ] && [ $((at - start)) -lt 10 ]; then
    echo "jobs: gap: wait ended within 0.1 s"
fi
kill %1
wait $g
echo "jobs: gap: done"
