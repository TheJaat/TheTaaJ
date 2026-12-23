#!/bin/sh
# lldb-native-test.sh - LLDB running on TheTaaJ (K262 step 2, k262-2):
# lldb on the machine debugging a program through the machine's own
# debugserver, on 127.0.0.1 - kernel64/scripts/lldb-test.sh's session,
# with lldb on the machine rather than on the host.
#
#   usage: lldb-native-test.sh ARCH IMAGE DISK LOG DEBUGEE
#
# ARCH: x86_64 or aarch64. DISK has bin/lldb, bin/debugee and
# bin/debugloop (debugee.c and tools/debugloop.c built -O0 -g, not
# stripped: lldb reads their lines and variables from them), all signed
# (the Makefile's sign-disk-for); this script puts lldb's commands on
# it, as /lldb-native.cmds and /lldb-break.cmds.
#
# Typed at the machine's shell:
#
#   debugserver 1234 debugee &          the program stopped at its entry,
#                                       debugserver waiting on 127.0.0.1
#   lldb -b --no-lldbinit -s /lldb-native.cmds
#
# lldb by its name alone: the shell then gives it its manifest's names
# (user/manifests/lldb.manifest: files, tmp, dev, net) - "with files"
# would give it the files and no network, and so no debugserver.
#
# and lldb, in batch mode (-b), runs lldb-test.sh's commands:
#
#   target create, gdb-remote             stopped at the program's entry
#   register read pc                      that entry
#   breakpoint set -n square, continue    stopped in square, line and n = 6
#   bt                                    square, called from main, from
#                                         libc's start, ending at _start
#   frame variable n                      (int) n = 6
#   next, frame variable result           (int) result = 36
#   finish, continue                      debugee exits with status 7
#
# Then (k262-3) lldb breaks into a running program, as M4's manual test
# does over SSH ("break into a running program with the debugger"):
# attaching is refused by design (K142: only a program's starter may
# debug it), so the program is started under lldb, let run, and
# interrupted while it runs. DISK has bin/debugloop too
# (tools/debugloop.c, built as debugee is), which loops in `spinning`:
#
#   debugserver 1235 debugloop &
#   lldb --no-lldbinit -s /lldb-break.cmds   target create, gdb-remote -
#                                       and then lldb at its prompt, not
#                                       batch mode: a command file runs
#                                       synchronously (lldb's Driver.cpp),
#                                       and its `continue` would wait for
#                                       a stop only an interrupt brings
#
# and typed at lldb's prompt:
#
#   continue                              "debugloop: spinning"
#   process interrupt                     ^C to debugserver: stopped,
#                                         signal SIGINT, in spinning
#   bt                                    spinning, called from main
#   continue                              running again
#   Ctrl+C at the terminal                the shell's SIGINT to lldb (its
#                                         foreground job - not to
#                                         debugloop, which init started
#                                         for debugserver): lldb's handler
#                                         halts the program - stopped again
#   bt                                    spinning, from main
#   process kill                          exited with status = 9
#   quit
#
# All of it is read from the machine's screen (LOG).

set -u
ARCH=$1
IMAGE=$2
DISK=$3
LOG=$4
DEBUGEE=$5
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
# Ten waits of ninety seconds at most, for lldb's session (each ends
# when the line has run).
WAIT='~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~'

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}
keys() {
    python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"
}
case $ARCH in x86_64 | aarch64) ;; *) fail "no such CPU: $ARCH" ;; esac
[ -f "$DEBUGEE" ] || fail "no $DEBUGEE"

line() { # the line of debugee.c whose comment says TEXT
    grep -n "$1" "$SCRIPTS/debugee.c" | head -1 | cut -d: -f1
}
# The same for debugloop.c.
loop_line() {
    grep -n "$1" "$ROOT/tools/debugloop.c" | head -1 | cut -d: -f1
}
LOOP_LINE=$(loop_line "spinning's loop")
CALL_LINE=$(loop_line "main's call")
[ -n "$LOOP_LINE" ] && [ -n "$CALL_LINE" ] || fail "no marked lines in tools/debugloop.c"
MAIN_LINE=$(line "main's first")
SQUARE_LINE=$(line "square's first")
NEXT_LINE=$(line "square's second")
ENTRY=$(readelf -h "$DEBUGEE" | awk '/Entry point address/ {print $4}')
# The program counter, as lldb names it (qRegisterInfo).
PC=rip
[ "$ARCH" = aarch64 ] && PC=pc

cat > "$LOG.cmds" <<LLDB
settings set auto-confirm true
settings set use-color false
target create /bin/debugee
gdb-remote 127.0.0.1:1234
register read pc
breakpoint set -n square
continue
bt
frame variable n
next
frame variable result
finish
continue
LLDB
"$TFSTOOL" rm "$DISK" lldb-native.cmds > /dev/null 2>&1
"$TFSTOOL" put "$DISK" lldb-native.cmds "$LOG.cmds" > /dev/null || fail "cannot put lldb's commands on the disk"
# The second session's: only the start, then lldb goes to its prompt.
cat > "$LOG.break-cmds" <<LLDB
settings set auto-confirm true
settings set use-color false
target create /bin/debugloop
gdb-remote 127.0.0.1:1235
LLDB
"$TFSTOOL" rm "$DISK" lldb-break.cmds > /dev/null 2>&1
"$TFSTOOL" put "$DISK" lldb-break.cmds "$LOG.break-cmds" > /dev/null || fail "cannot put lldb's second commands on the disk"

# A wait for what the key just typed makes happen, though the same words
# were said before: qemu-boot.sh's "next~~:" (after the last key); the
# serial typer (serial-type.py) has no "next~~:", and its "see~~:" counts
# from the last Enter - which, for each wait below, is the same thing.
AFTER=next~~
[ "$ARCH" = aarch64 ] && AFTER=see~~

steps="$(keys 'debugserver 1234 debugee &') ret see~~:waiting,for,gdb,on,port,1234"
steps="$steps $(keys 'echo == lldb ==') ret ~"
steps="$steps $(keys 'lldb -b --no-lldbinit -s /lldb-native.cmds') ret $WAIT"
steps="$steps $(keys 'echo == end ==') ret ~"
# Breaking into a running program (k262-3). Lines typed to lldb are not
# the shell's: each waits for what lldb or the program says, not "~".
# Ctrl+C waits ten seconds first (the typers wait for a program started
# since the last Enter, and none is): debugloop runs meanwhile.
steps="$steps $(keys 'debugserver 1235 debugloop &') ret see~~:waiting,for,gdb,on,port,1235"
steps="$steps $(keys 'echo == break into ==') ret ~"
steps="$steps $(keys 'lldb --no-lldbinit -s /lldb-break.cmds') ret $AFTER:gdb,connected"
steps="$steps $(keys 'continue') ret $AFTER:debugloop:,spinning"
steps="$steps $(keys 'process interrupt') ret $AFTER:signal,SIGINT"
steps="$steps $(keys 'bt') ret $AFTER:frame,#1:"
steps="$steps $(keys 'continue') ret $AFTER:resuming"
steps="$steps ctrl-c $AFTER:signal,SIGINT"
steps="$steps $(keys 'bt') ret $AFTER:frame,#1:"
steps="$steps $(keys 'process kill') ret $AFTER:exited,with,status"
steps="$steps $(keys 'quit') ret see~~:ran,\"lldb,--no-lldbinit,-s,/lldb-break.cmds\""
steps="$steps $(keys 'echo == end break ==') ret ~"

rm -f "$LOG"
echo "Booting $ARCH: lldb on the machine, through its debugserver (log: $LOG)..."
if [ "$ARCH" = aarch64 ]; then
    # A network card, as lldb-test.sh's (qemu-boot.sh gives x86-64 one):
    # without one the machine has no network, not even 127.0.0.1.
    KEYS="$steps" MEMORY=2G QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -netdev user,id=n0 -device virtio-net-device,netdev=n0" \
        "$SCRIPTS/aarch64-boot.sh" "$IMAGE" "$LOG" 1500 > /dev/null 2> "$LOG.err" || true
else
    DISK=$DISK KEYS="$steps" SMP=2 MEMORY=2G "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 1500 > /dev/null 2> "$LOG.err" || true
fi
# Less a prompt first on a line: a background program's line (the
# debugservers') comes after it (aarch64, m4-all-1's night test).
tr -d '\r' < "$LOG" | sed 's/^taaj:[^>]*> //' > "$LOG.text"

said() {
    grep -aEq "$1" "$LOG.text" || { echo "--- the machine said, from lldb on:"; sed -n '/== lldb ==$/,$p' "$LOG.text" | tail -60; fail "$2"; }
}
said '^== end ==$' "the steps did not all run (lldb took too long, or the machine stopped)"
# Where the program was put (aslr-c-1): its entry, moved by whole pages.
AT=$(sed -n 's/^debugserver: debugee (pid [0-9]*) stopped at its entry \(0x[0-9a-f]*\);.*/\1/p' "$LOG.text" | head -1)
[ -n "$AT" ] || fail "debugserver did not start the program stopped at its entry"
[ $(( (AT - ENTRY) % 4096 )) -eq 0 ] || fail "the program's entry $AT is not its ELF's $ENTRY moved by whole pages"
said "^debugserver: debugee \(pid [0-9]+\) stopped at its entry $AT; waiting for gdb on port 1234" "debugserver did not wait for a debugger"
said "^\[registry\] shell gave lldb: files tmp dev net\$" "the shell did not give lldb its manifest's names (files tmp dev net: is it signed?)"
grep -aE '"lldb" killed|lldb.*(page fault|panicked|crashed)' "$LOG.text" | head -1 | grep -q . && fail "lldb was killed: $(grep -aE '"lldb" killed|lldb.*(page fault|panicked|crashed)' "$LOG.text" | head -1)"
said "^debugserver: gdb connected" "lldb did not connect to debugserver on 127.0.0.1"
said "$PC = 0x0*${AT#0x} +debugee\`_start" "lldb did not find the program at its entry ($AT, named _start)"
said "^Breakpoint 1: where = debugee\`square .* at debugee\.c:$SQUARE_LINE[^0-9]" "lldb did not put a breakpoint at square's first line ($SQUARE_LINE)"
said "stop reason = breakpoint 1\.1" "the program did not stop at the breakpoint"
said "frame #0: 0x[0-9a-f]+ debugee\`square\(n=6\) at debugee\.c:$SQUARE_LINE[^0-9]" "bt did not show square (n=6) first"
said "frame #1: 0x[0-9a-f]+ debugee\`main at debugee\.c:$MAIN_LINE[^0-9]" "bt did not show main, which called square"
said "frame #2: 0x[0-9a-f]+ debugee\`(c::begin|__taaj_c_start)" "bt did not show libc's start under main"
# On AArch64 libc is built without frame pointers: lldb ends at libc's
# start, without showing _start (lldb-test.sh says why).
[ "$ARCH" = aarch64 ] || said "frame #[34]: 0x[0-9a-f]+ debugee\`_start" "bt did not end at _start"
said '^\(int\) n = 6$' "frame variable n did not say 6"
said "debugee\`square\(n=6\) at debugee\.c:$NEXT_LINE[^0-9]" "next did not go on to square's second line ($NEXT_LINE)"
said '^\(int\) result = 36$' "frame variable result did not say 36"
said "Return value: \(int\) \\\$0 = 36" "finish did not return to main with 36"
said "^Process [0-9]+ exited with status = 7" "the program did not finish with its exit code (7) under lldb"
said '^debugserver: debugee exited with code 7' "debugserver did not see the program end"

# Breaking into debugloop while it runs (k262-3).
sed -n '/== break into ==$/,$p' "$LOG.text" > "$LOG.break"
# Not at a line's start: what lldb, debugserver and debugloop say comes
# as it comes, after lldb's "(lldb) " prompt on the same line as often as
# not.
heard() {
    grep -aEq "$1" "$LOG.break" || { echo "--- the machine said, from the second lldb on:"; tail -60 "$LOG.break"; fail "$2"; }
}
said '^== end break ==$' "the second session's steps did not all run (lldb took too long, or the machine stopped)"
said "^debugserver: debugloop \(pid [0-9]+\) stopped at its entry 0x[0-9a-f]+; waiting for gdb on port 1235" "debugserver did not start debugloop stopped"
heard "debugserver: gdb connected" "lldb did not connect to debugserver for debugloop"
heard "debugloop: spinning" "debugloop did not run after continue"
# What happened, in order: R a continue, S a stop by an interrupt (the
# stop's and bt's thread line), F frame #0 in spinning's loop, B frame #1
# main at its call (bt), X killed (X09, status 9) - so: run, interrupted
# in spinning, bt; run, interrupted again (by Ctrl+C: nothing else was
# typed), bt; killed. debugloop ending by itself between - SIGINT sent to
# it as well as to lldb - breaks the order.
# Line 0 too: AArch64's loop has an instruction the compiler tied to no
# line, and the interrupt can land on it (lldb: "not associated with a
# specific line"; m4-all-1's night test, both stops at the same one) -
# still spinning's, and frame #1 still says main's call.
ORDER=$(awk -v loop="debugloop\`spinning at debugloop[.]c:($LOOP_LINE|0)[^0-9]" -v call="frame #1: 0x[0-9a-f]+ debugloop\`main at debugloop[.]c:$CALL_LINE[^0-9]" '
    /Process [0-9]+ resuming/ { printf "R" }
    /stop reason = signal SIGINT/ { printf "S" }
    /frame #0: 0x[0-9a-f]+ / && $0 ~ loop { printf "F" }
    $0 ~ call { printf "B" }
    /Process [0-9]+ exited with status = 9 / { printf "X" }
' "$LOG.break")
echo "$ORDER" | grep -Eq '^RS+F[SF]*B+RS+F[SF]*B+X$' || { echo "--- the machine said, from the second lldb on:"; tail -80 "$LOG.break"; fail "lldb did not run, interrupt (in spinning, line $LOOP_LINE; main at line $CALL_LINE), run, interrupt by Ctrl+C and kill debugloop, in that order (saw $ORDER: R run, S stopped by SIGINT, F frame #0 spinning, B frame #1 main, X killed)"; }
grep -aq 'debugserver: debugloop exited' "$LOG.break" && fail "debugloop ended by itself under lldb: $(grep -a 'debugserver: debugloop exited' "$LOG.break")"
heard 'debugserver: debugloop killed by gdb' "debugserver did not see debugloop killed"
grep -aq 'failed to send k packet' "$LOG.break" && fail "lldb's process kill was not answered (k262-3's X09 to k)"
heard '\[shell\] ran "lldb --no-lldbinit -s /lldb-break.cmds"' "lldb did not end at quit"

BT_END=_start
[ "$ARCH" = aarch64 ] && BT_END="libc's start"
echo "lldb-native: lldb on TheTaaJ ($ARCH) debugged debugee through the machine's debugserver: a breakpoint, bt to $BT_END, variables, next, finish, exit 7; and broke into debugloop while it ran - process interrupt, then Ctrl+C - bt in spinning each time, continue, process kill"
exit 0
