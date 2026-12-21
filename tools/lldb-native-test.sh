#!/bin/sh
# lldb-native-test.sh - LLDB running on TheTaaJ (K262 step 2, k262-2):
# lldb on the machine debugging a program through the machine's own
# debugserver, on 127.0.0.1 - kernel64/scripts/lldb-test.sh's session,
# with lldb on the machine rather than on the host.
#
#   usage: lldb-native-test.sh ARCH IMAGE DISK LOG DEBUGEE
#
# ARCH: x86_64 or aarch64. DISK has bin/lldb and bin/debugee
# (debugee.c built -O0 -g, not stripped: lldb reads its lines and
# variables from it), both signed (the Makefile's sign-disk-for); this
# script puts lldb's commands on it, as /lldb-native.cmds.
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

steps="$(keys 'debugserver 1234 debugee &') ret see~~:waiting,for,gdb,on,port,1234"
steps="$steps $(keys 'echo == lldb ==') ret ~"
steps="$steps $(keys 'lldb -b --no-lldbinit -s /lldb-native.cmds') ret $WAIT"
steps="$steps $(keys 'echo == end ==') ret ~"

rm -f "$LOG"
echo "Booting $ARCH: lldb on the machine, through its debugserver (log: $LOG)..."
if [ "$ARCH" = aarch64 ]; then
    # A network card, as lldb-test.sh's (qemu-boot.sh gives x86-64 one):
    # without one the machine has no network, not even 127.0.0.1.
    KEYS="$steps" MEMORY=2G QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -netdev user,id=n0 -device virtio-net-device,netdev=n0" \
        "$SCRIPTS/aarch64-boot.sh" "$IMAGE" "$LOG" 900 > /dev/null 2> "$LOG.err" || true
else
    DISK=$DISK KEYS="$steps" SMP=2 MEMORY=2G "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 900 > /dev/null 2> "$LOG.err" || true
fi
tr -d '\r' < "$LOG" > "$LOG.text"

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
BT_END=_start
[ "$ARCH" = aarch64 ] && BT_END="libc's start"
echo "lldb-native: lldb on TheTaaJ ($ARCH) debugged debugee through the machine's debugserver: a breakpoint, bt to $BT_END, variables, next, finish, exit 7"
exit 0
