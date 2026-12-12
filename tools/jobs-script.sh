# jobs-script.sh - what jobs-test.sh has sh run on TheTaaJ (shell-4b's
# J84 and sh-jobs-2's additions): a script's & and its jobs. Each line it says starts "jobs: "; the test
# checks them.
trap 'echo "jobs: the exit trap ran"' EXIT
ints=0
trap 'ints=$((ints + 1)); echo "jobs: INT trapped ($ints)"' INT

# How many processes /proc lists named sh, cat or forever whose State
# starts with $1 (running, ended), in $found. libc numbers its children
# itself, so $! is not /proc's number: they are counted by name.
count() {
    found=0
    for status in /proc/*/status; do
        name=
        state=
        while read -r key value rest; do
            case $key in
                Name:) name=$value ;;
                State:) state=$value ;;
            esac
        done < "$status"
        case $name in
            sh | cat | forever) [ "$state" = "$1" ] && found=$((found + 1)) ;;
        esac
    done
}
count ended
ended_before=$found

# 20 background jobs, each ending with its own status; each waited for
# by its process's number, newest first.
all=
i=1
while [ $i -le 20 ]; do
    ( exit $i ) &
    eval "p$i=\$!"
    all="$all $!"
    i=$((i + 1))
done
case $p20 in
    '' | *[!0-9]*) echo "jobs: \$! is not a process's number: [$p20]" ;;
    *) echo "jobs: \$! is a process's number" ;;
esac
ok=0
i=20
while [ $i -ge 1 ]; do
    eval "p=\$p$i"
    wait "$p"
    s=$?
    if [ "$s" -eq "$i" ]; then ok=$((ok + 1)); else echo "jobs: job $i ended with $s"; fi
    i=$((i - 1))
done
echo "jobs: $ok of 20 waited for by number, each with its own status"
wait "$p1"
echo "jobs: waited for again: $?"

# wait with no operands: all of them, then 0; nothing listed after.
( exit 3 ) &
( exit 4 ) &
( exit 5 ) &
wait
echo "jobs: wait for all: $?"
jobs > jobs.txt
n=0
while read -r line; do n=$((n + 1)); done < jobs.txt
echo "jobs: $n listed after"

# A pipeline in the background; and a job's input, empty (POSIX's
# /dev/null) - from the terminal, cat would wait for keys.
echo one two | cat > piped.txt &
wait $!
s=$?
read -r line < piped.txt
echo "jobs: a background pipeline: $s [$line]"
cat > input.txt &
wait $!
s=$?
line=
read -r line < input.txt
echo "jobs: a background job's input: $s [$line]"

# kill %N, kill -s KILL, and jobs. A job's number is jobs' to say: they
# are not counted from 1 again (shell-4b), so N is read from its line.
forever sleep &
f=$!
count running
[ "$found" -ge 2 ] && echo "jobs: /proc lists this sh and its running job"
jobs > jobs.txt
read -r line < jobs.txt
echo "jobs: listed: $line"
n=${line%%]*}
n=${n#[}
kill %$n
wait %$n
echo "jobs: kill %N: $?"
forever sleep &
g=$!
kill -s KILL $g
wait $g
echo "jobs: kill -s KILL: $?"

# A trap runs with a job there; the job is not touched.
forever sleep &
h=$!
kill -INT $$
# (Not `$(jobs)`: a command substitution is another copy of sh, which
# has no jobs.)
jobs > jobs.txt
read -r a b c < jobs.txt
echo "jobs: after INT, the job is $b"

# An INT from outside - the test types Ctrl+C at the keyboard, whose
# shell sends it to this sh - while wait waits for a job that does not
# end: the wait ends at once, 130, the trap runs, the job is kept.
echo "jobs: waiting for an INT"
wait
echo "jobs: a trapped INT ended wait: $?"
jobs > jobs.txt
read -r a b c < jobs.txt
echo "jobs: after that wait, the job is $b"
kill %%
wait

# Jobs that end while wait waits for them: each wait ends when its job
# does, not at the end of a step (1 s) - no wake-up lost. Timed by
# /proc/uptime, in hundredths of a second.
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
late=0
i=1
while [ $i -le 10 ]; do
    forever for 20 &
    now
    start=$at
    wait $!
    s=$?
    now
    [ "$s" -eq 0 ] || echo "jobs: forever for 20 ended with $s"
    [ $((at - start)) -lt 90 ] || late=$((late + 1))
    i=$((i + 1))
done
echo "jobs: 10 jobs ended during their wait, $late woken late"

# A signal between wait's look for one and its wait (gap.sh, its own sh
# sending itself an INT in that gap): no wake-up lost there either.
TAAJ_SH_WAIT_GAP_SIGNAL=2 sh gap.sh

# Nothing left: no more of them listed in /proc as ended (not reaped)
# than before the first job.
count ended
echo "jobs: $((found - ended_before)) ended processes left behind ($found, $ended_before before)"
echo "jobs: done"
