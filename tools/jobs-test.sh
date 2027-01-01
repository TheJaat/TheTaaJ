#!/bin/sh
# jobs-test.sh - a script's & on TheTaaJ (J84: shell-4b, sh-jobs-2): sh runs
# tools/jobs-script.sh, typed at the keyboard's shell - 20 background
# jobs each waited for by number with its own status, $!, wait with no
# operands, a background pipeline, a job's empty input, jobs, kill %N,
# kill -s KILL, an INT trap with a job there, a Ctrl+C ending a wait
# (its trap run), jobs ending during their wait (no wake-up lost), a
# signal between wait's look and its wait (jobs-gap.sh), the
# EXIT trap, and no process left behind (/proc). And the keyboard's
# shell's TERM: taaj (term-taaj-1). Then, at the keyboard's
# shell, `stty tostop` (K45's SIGTTOU, k45-k253-1): a background `cat` (a
# program of TheTaaJ's own library) and a background `sh -c 'echo ...'`
# (C, libc) each stopped by SIGTTOU at their first write, listed
# `stopped (wants output)`, and their output shown only after `fg`; and
# (k45-2) `forever for 100 | cat pipef &`, stopped whole, and sh's own
# child `cat`, stopped with sh, both shown only after their `fg`.
#
#   usage: jobs-test.sh ARCH IMAGE DISK LOG
#
# SH, CAT and FOREVER: the programs, built for ARCH. Uses TheKernel's
# boot scripts as they are (kernel/kernel64/scripts).

set -u
ARCH=$1
IMAGE=$2
DISK=$3
LOG=$4
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
SH=${SH:?the sh program, built for $ARCH}
CAT=${CAT:?the cat program, built for $ARCH}
FOREVER=${FOREVER:?the forever program, built for $ARCH}

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

keys() {
    python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"
}

put() {
    "$TFSTOOL" put "$DISK" "$1" "$2" > /dev/null || fail "cannot put $1 on the disk"
}

rm -f "$DISK"
"$TFSTOOL" mkfs "$DISK" 2048 > /dev/null && truncate -s 8M "$DISK" || fail "cannot make the disk"
put sh "$SH"
put cat "$CAT"
put forever "$FOREVER"
"$TFSTOOL" mkdir "$DISK" t > /dev/null || fail "cannot make t on the disk"
put t/jobs.sh "$HERE/jobs-script.sh"
put t/gap.sh "$HERE/jobs-gap.sh"
printf 'ttouword\n' > "$DISK.ttouf"
put t/ttouf "$DISK.ttouf"
# k45-2: a pipeline's and a grandchild's output - words not in the lines
# typed, so that the typing's echo is never taken for them.
printf 'ttoupiped\n' > "$DISK.pipef"
put t/pipef "$DISK.pipef"
printf 'ttougrand\n' > "$DISK.gcf"
put t/gcf "$DISK.gcf"

steps="$(keys 'cd t') ret ~ $(keys 'with programs sh jobs.sh') ret see~~:jobs:,waiting,for,an,INT ~ ctrl-c"
steps="$steps see~~:jobs:,done"
# The shell's own TERM (term-taaj-1): TheTaaJ's terminal's entry, taaj.
steps="$steps ~ $(keys 'echo the shell TERM is $TERM') ret ~"
# K45's SIGTTOU (k45-k253-1). The sh job's word is worked out by sh
# (ttou42), so that what is typed is never what is looked for.
steps="$steps ~ $(keys 'stty tostop') ret ~"
steps="$steps $(keys 'cat ttouf &') ret see:\"cat\":,stopped,by,SIGTTOU ~"
steps="$steps $(keys "with programs sh -c 'echo ttou\$((40+2))' &") ret see:\"sh\":,stopped,by,SIGTTOU ~"
steps="$steps $(keys 'jobs') ret ~"
steps="$steps $(keys 'fg %1') ret see:fg:,job,1,over ~"
steps="$steps $(keys 'fg %2') ret see:fg:,job,2,over ~"
# k45-2 (TheJat-WSL's review, mail 449): SIGTTOU goes to the whole job -
# `forever` writes nothing, and is stopped with the `cat` after it; and
# to a program a job's program started - sh's `cat`, whom the shell holds
# no handle to, stopped, and continued by `fg` through the job's group.
steps="$steps $(keys 'forever for 100 | cat pipef &') ret see:\"forever\":,stopped,by,SIGTTOU ~"
steps="$steps $(keys "with programs sh -c 'cat gcf' &") ret ~ ~ ~"
steps="$steps $(keys 'jobs') ret ~"
# Numbered 1 and 2: `fg %1` and `fg %2` above ended those jobs, and a
# new job takes the lowest number free (k45-2's first jobs64-test typed
# `fg %3` and was told `fg: no job 3`).
steps="$steps $(keys 'fg %1') ret see:fg:,job,1,over ~"
steps="$steps $(keys 'fg %2') ret see:fg:,job,2,over ~"
steps="$steps $(keys 'stty -tostop') ret ~"
steps="$steps ~ $(keys 'echo == end ==') ret ~"

echo "Booting $ARCH to run a script's background jobs (log: $LOG)..."
if [ "$ARCH" = aarch64 ]; then
    KEYS="$steps" QEMU_ARGS="-smp 2 -drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0" \
        "$SCRIPTS/aarch64-boot.sh" "$IMAGE" "$LOG" 120
else
    DISK="$DISK" SMP=2 KEYS="$steps" "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 120
fi

tr -d '\r' < "$LOG" > "$LOG.text"
grep -a '^jobs: ' "$LOG.text" > "$LOG.said"
has() {
    grep -aqx "$1" "$LOG.said" || fail "$2 - sh said: $(tr '\n' '|' < "$LOG.said")"
}
has 'jobs: \$! is a process.s number' '$! is not a number'
has 'jobs: 20 of 20 waited for by number, each with its own status' 'not every job waited for with its status'
has 'jobs: waited for again: 127' 'a job waited for twice did not give 127'
has 'jobs: wait for all: 0' 'wait with no operands did not give 0'
has 'jobs: 0 listed after' 'jobs still listed after wait'
has 'jobs: a background pipeline: 0 \[one two\]' 'the background pipeline'
has 'jobs: a background job.s input: 0 \[\]' 'a background job read something other than nothing'
has 'jobs: /proc lists this sh and its running job' '/proc did not list the running job (the check of what is left would mean nothing)'
has 'jobs: listed: \[[0-9]*\] Running forever sleep' 'jobs did not list the running job'
has 'jobs: kill %N: 143' 'kill %N did not end the job with SIGTERM'
has 'jobs: kill -s KILL: 137' 'kill -s KILL did not end the job with SIGKILL'
has 'jobs: INT trapped (1)' 'the INT trap did not run'
has 'jobs: after INT, the job is Running' 'the job did not run on after the INT trap'
has 'jobs: a trapped INT ended wait: 130' 'Ctrl+C (an INT with a trap) did not end wait with 130'
has 'jobs: INT trapped (2)' 'the INT trap did not run after the wait it ended'
has 'jobs: after that wait, the job is Running' 'the job was not kept after its wait was ended'
has 'jobs: 10 jobs ended during their wait, 0 woken late' 'a wait woke late for a job that ended during it'
has 'jobs: gap: wait ended within 0.1 s' 'an INT between wait'"'"'s look and its wait (TAAJ_SH_WAIT_GAP_SIGNAL) was not seen until the step'
has 'jobs: gap: INT trapped' 'the INT trap did not run after the gap'
has 'jobs: gap: done' 'gap.sh did not finish'
has 'jobs: 0 ended processes left behind .*' 'processes were left behind, ended and not reaped'
has 'jobs: the exit trap ran' 'the EXIT trap did not run'
grep -aq '"sh" exited with code 0' "$LOG.text" || fail "sh did not exit with code 0"
# K45's SIGTTOU (k45-k253-1): both stopped at their first write, said so,
# and their output only after `fg` brought each in front.
T="$LOG.text"
grep -aq '\[shell\] stty: tostop on (K45)' "$T" || fail "stty tostop was not taken"
grep -aqE '"cat": stopped by SIGTTOU \(K45\)' "$T" || fail "a background cat's write under tostop did not stop it (SIGTTOU)"
grep -aqE '"sh": stopped by SIGTTOU \(K45\)' "$T" || fail "a background C program's write under tostop did not stop it (SIGTTOU, libc)"
grep -aqE 'stopped \(wants output\) +cat ttouf' "$T" || fail "jobs did not list the cat as stopped (wants output)"
grep -aqE 'stopped \(wants output\) +with programs sh' "$T" || fail "jobs did not list the sh as stopped (wants output)"
after() { # after FIRST SECOND: SECOND's first line comes after FIRST's
    a=$(grep -anF -- "$1" "$T" | head -1 | cut -d: -f1)
    b=$(grep -anF -- "$2" "$T" | head -1 | cut -d: -f1)
    [ -n "$a" ] && [ -n "$b" ] && [ "$b" -gt "$a" ]
}
second_after() { # as `after`, from FIRST's second line (a job number used again)
    a=$(grep -anF -- "$1" "$T" | sed -n 2p | cut -d: -f1)
    b=$(grep -anF -- "$2" "$T" | head -1 | cut -d: -f1)
    [ -n "$a" ] && [ -n "$b" ] && [ "$b" -gt "$a" ]
}
after '[shell] fg: job 1 in the foreground' 'ttouword' || fail "the cat's output was not shown after fg (or came before it)"
after '[shell] fg: job 2 in the foreground' 'ttou42' || fail "the sh's output was not shown after fg (or came before it)"
# k45-2: the pipeline stopped whole, the grandchild stopped and continued.
grep -aqE '"forever": stopped by SIGTTOU \(K45\)' "$T" || fail "a pipeline's program that never writes was not stopped with the one that did (SIGTTOU to the whole job)"
[ "$(grep -acE '"cat": stopped by SIGTTOU \(K45\)' "$T")" -ge 3 ] || fail "not three cats stopped by SIGTTOU (the job's, the pipeline's, sh's child's)"
[ "$(grep -acE '"sh": stopped by SIGTTOU \(K45\)' "$T")" -ge 2 ] || fail "sh was not stopped by its child's SIGTTOU (the whole job)"
second_after '[shell] fg: job 1 in the foreground' 'ttoupiped' || fail "the pipeline's output was not shown after fg (or came before it)"
second_after '[shell] fg: job 2 in the foreground' 'ttougrand' || fail "the grandchild's output was not shown after fg (or came before it): not stopped, or not continued"
grep -aq '\[shell\] stty: tostop off (K45)' "$T" || fail "stty -tostop was not taken"
grep -aq 'the shell TERM is taaj' "$LOG.text" || fail "the shell's TERM was not taaj (echo \$TERM)"
echo "jobs-test: a script's jobs started, waited for, listed and killed; none left; the shell's TERM taaj; SIGTTOU under stty tostop until fg - to a whole pipeline, and to a grandchild"
