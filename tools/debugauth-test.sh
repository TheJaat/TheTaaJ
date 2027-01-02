#!/bin/sh
# debugauth-test.sh - no debugging session without the right to it
# (debug-auth-1), on the machine alone: no debugger on the host.
#
#   usage: debugauth-test.sh ARCH IMAGE DISK LOG
#
# ARCH: x86_64 or aarch64. DISK has, signed (the Makefile's
# sign-disk-for): bin/debugee and bin/debugloop (as the lldb tests build
# them), bin/debugescape, bin/lldbrun, and tools/lldb-stand-in.c built as
# bin/lldb - so that lldbrun starts it, checked, as it would lldb.
#
# Typed at the machine's shell:
#
#   debugserver 1240 debugee | debugescape 1240
#       the escape probe (user/src/bin/debugescape.rs): connections from
#       127.0.0.1 with no secret, a wrong one, silent ones filling the
#       four places and a fifth pushing the oldest out; the real client
#       past silent ones, more coming after it - the secret and gdb's
#       first packet in one write - T05, g, c to W07; none after. Its verdict: "debugescape: no way in".
#   debugserver 1241 debugee
#       its output the screen: refused, nothing started
#   debugserver 1242 debugee | debugescape --signal, then Ctrl+C
#       debugserver kills the program and ends; ps: no debugee
#   debugserver 1244 debugee > ds.out &, then kill -s TERM %1
#       the same by SIGTERM; its lines read back (the secret masked)
#   debugserver 1243 debugee | debugescape --first-line &
#       the pipe closed under debugserver, then one connection: it goes
#       on (ps: debugserver and debugee there) until kill -s TERM %1
#       kills the program (ps: neither)
#   lldbrun --word -- debugee
#       the stand-in's argv (the program's file, the connect, --word); the
#       link; ?, g; a second connect refused; no network; c to W07; a
#       typed line read through the keyboard lldbrun handed on
#   lldbrun --loop -- debugloop, then Ctrl+C
#       the stand-in's handler sends ^C on the link: one stop (T02);
#       debugloop still there (g answered) and lldbrun too; k
#   lldbrun --no-read -- debugloop &, then kill -s TERM %1 (the stand-in
#       ignores SIGTERM then: lldbrun's handler ends both); again with
#       kill %1 (SIGKILL): ps shows no debugloop and no lldb either way
#   lldbrun --quit-first -- debugee
#       lldb ending first: the program killed, lldb's code (3) kept
#   with files lldbrun -- debugee
#       no init: refused before anything is checked or started
#
# All of it is read from the machine's screen (LOG).

set -u
ARCH=$1
IMAGE=$2
DISK=$3
LOG=$4
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}
keys() {
    python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"
}
case $ARCH in x86_64 | aarch64) ;; *) fail "no such CPU: $ARCH" ;; esac

# A wait for what the last key makes happen: qemu-boot.sh's "next~~:"
# (after the last key); the serial typer's "see~~:" counts from the last
# Enter, the same for each wait here.
AFTER=next~~
[ "$ARCH" = aarch64 ] && AFTER=see~~
# settle WORDS: a wait for what a job started with & (or a kill) makes
# happen - eight seconds (three after a kill) on x86-64, where the tests
# were first run so; the serial typer has no "pause", so there until
# WORDS (commas for spaces) are in the log since the last Enter.
settle() {
    if [ "$ARCH" = aarch64 ]; then
        echo "see~~:$1"
    elif [ "${2:-}" = little ]; then
        echo 'pause pause pause'
    else
        echo 'pause pause pause pause pause pause pause pause'
    fi
}
STOPPED=$(settle stopped,at,its,entry)
KILLED=$(settle killed,by,request little)

mark() {
    echo "$(keys "echo == $1 ==") ret ~"
}
steps="$(mark attack)"
steps="$steps $(keys 'debugserver 1240 debugee | debugescape 1240') ret $AFTER:debugescape:,no,way,in ~"
steps="$steps $(mark screen)"
steps="$steps $(keys 'debugserver 1241 debugee') ret ~ $(keys 'ps') ret ~"
steps="$steps $(mark ctrl-c)"
steps="$steps $(keys 'debugserver 1242 debugee | debugescape --signal') ret $AFTER:waiting,for,gdb,on,port,1242"
steps="$steps ctrl-c $AFTER:output,ended ~ $(keys 'ps') ret ~"
steps="$steps $(mark term)"
steps="$steps $(keys 'debugserver 1244 debugee > ds.out &') ret ~ $STOPPED"
steps="$steps $(keys 'kill -s TERM %1') ret ~ $KILLED"
steps="$steps $(keys 'debugescape --signal < ds.out') ret ~ $(keys 'ps') ret ~"
steps="$steps $(mark pipe-gone)"
steps="$steps $(keys 'debugserver 1243 debugee | debugescape --first-line &') ret ~ $STOPPED"
steps="$steps $(keys 'debugescape --connect 1243') ret $AFTER:one,silent,connection ~"
steps="$steps $(keys 'ps') ret ~ $(mark pipe-gone-term)"
steps="$steps $(keys 'kill -s TERM %1') ret ~ $KILLED $(keys 'ps') ret ~"
steps="$steps $(mark lldbrun)"
steps="$steps $(keys 'lldbrun --word -- debugee') ret $AFTER:stand-in:,type,a,line"
steps="$steps $(keys 'typed at the keyboard') ret $AFTER:lldbrun:,debugee,exited ~"
steps="$steps $(mark lldbrun-ctrl-c)"
steps="$steps $(keys 'lldbrun --loop -- debugloop') ret $AFTER:debugloop:,spinning"
steps="$steps ctrl-c $AFTER:debugloop,killed,by,lldb ~"
steps="$steps $(mark lldbrun-term)"
steps="$steps $(keys 'lldbrun --no-read -- debugloop &') ret ~ $(settle debugloop:,spinning)"
steps="$steps $(keys 'kill -s TERM %1') ret ~ $KILLED $(keys 'ps') ret ~"
steps="$steps $(mark lldbrun-kill)"
steps="$steps $(keys 'lldbrun --no-read -- debugloop &') ret ~ $(settle debugloop:,spinning)"
steps="$steps $(keys 'kill %1') ret ~ $(settle ended,by,signal,9 little) $(keys 'ps') ret ~"
steps="$steps $(mark lldbrun-quit)"
steps="$steps $(keys 'lldbrun --quit-first -- debugee') ret ~"
steps="$steps $(mark lldbrun-names)"
steps="$steps $(keys 'with files lldbrun -- debugee') ret ~"
steps="$steps $(mark end)"

rm -f "$LOG"
echo "Booting $ARCH: debugserver's secret and lldbrun's link (log: $LOG)..."
if [ "$ARCH" = aarch64 ]; then
    # A network card (qemu-boot.sh gives x86-64 one): without one the
    # machine has no network, not even 127.0.0.1.
    KEYS="$steps" QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -netdev user,id=n0 -device virtio-net-device,netdev=n0" \
        "$SCRIPTS/aarch64-boot.sh" "$IMAGE" "$LOG" 600 > /dev/null 2> "$LOG.err" || true
else
    DISK=$DISK KEYS="$steps" SMP=2 "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 600 > /dev/null 2> "$LOG.err" || true
fi
# Less a prompt first on a line: a background program's line comes
# after it (AArch64's serial terminal).
tr -d '\r' < "$LOG" | sed 's/^taaj:[^>]*> //' > "$LOG.text"

# The part of the log from "== NAME ==" to the next mark.
part() {
    awk -v start="== $1 ==" 'index($0, start) == 1 { on = 1; next } on && /^== [a-z-]+ ==$/ { exit } on { print }' "$LOG.text"
}
# has PART PATTERN WHAT: PATTERN (grep -E) in PART, or fail.
has() {
    part "$1" | grep -aEq -- "$2" || { echo "--- the machine said, in \"$1\":"; part "$1" | tail -40; fail "$3"; }
}
hasnt() {
    part "$1" | grep -aEq -- "$2" && { echo "--- the machine said, in \"$1\":"; part "$1" | tail -40; fail "$3"; }
    true
}
# running PART NAME: whether ps in PART listed NAME as running.
running() {
    part "$1" | grep -aEq "^ *[0-9]+  $2 +running"
}

grep -aq '^== end ==$' "$LOG.text" || { tail -40 "$LOG.text"; fail "the steps did not all run (the machine stopped, or a step took too long)"; }
# No secret on the screen, ever: debugescape shows its line masked, and
# nothing else here writes one where the log sees it.
grep -aE 'the secret for this session: [0-9a-f]' "$LOG.text" | head -1 | grep -q . && fail "a secret reached the log: $(grep -aE 'the secret for this session: [0-9a-f]' "$LOG.text" | head -1 | cut -c1-60)..."
grep -aE 'secret|debugserver|debugescape|lldbrun|stand-in' "$LOG.text" | grep -aEq '(^|[^0-9a-f])[0-9a-f]{32}([^0-9a-f]|$)' && fail "32 hexadecimal digits reached the log: $(grep -aE 'secret|debugserver|debugescape|lldbrun|stand-in' "$LOG.text" | grep -aE '(^|[^0-9a-f])[0-9a-f]{32}([^0-9a-f]|$)' | head -1 | cut -c1-50)..."

# The attack.
has attack '^debugescape: no way in$' "debugescape found a way in, or did not finish: $(part attack | grep -a 'FAILED' | head -3 | tr '\n' ' ')"
hasnt attack 'debugescape: FAILED' "a step of the attack failed"
has attack 'the secret for this session: \(32 digits\)' "debugserver did not write the secret to its pipe"
for why in 'no secret' 'wrong secret' 'no secret, and a newer one came'; do
    has attack "debugserver: a connection from 127\.0\.0\.1 refused: $why" "debugserver did not say a connection was refused ($why)"
done
# Closed without a byte, a closed 32 digits, and four silent ones at ten
# seconds: "no secret" six times at least (the oldest pushed out by a
# newer one too: twice at least, once in step 2, once by the real
# client, and the flood after it); a gdb packet, a wrong secret, a changed digit, an upper-cased
# one: "wrong secret" four times.
[ "$(part attack | grep -ac 'refused: no secret$')" -ge 6 ] || fail "debugserver said \"no secret\" $(part attack | grep -ac 'refused: no secret$') times, not 6 (a connection closed at once, 32 digits then closed, four silent ones)"
[ "$(part attack | grep -ac 'refused: no secret, and a newer one came')" -ge 2 ] || fail "debugserver did not push the oldest waiting connection out for a newer one, twice at least"
[ "$(part attack | grep -ac 'refused: wrong secret')" -eq 4 ] || fail "debugserver said \"wrong secret\" $(part attack | grep -ac 'refused: wrong secret') times, not 4"
has attack 'debugserver: [0-9]+ waiting connections? closed: the session began' "debugserver did not close the waiting connections when the session began"
has attack 'debugescape: the real client debugged the program: T05 at its entry, g, c to W07' "the real client, past silent ones, was not served"
has attack 'debugserver: debugee exited with code 7' "debugserver did not see the program end under the real client"
has attack 'a connection after the session: ' "a connection after the session was not refused"

# The screen: refused, nothing started.
has screen '^debugserver: the secret would be shown on the screen, which may be the system log' "debugserver did not refuse to show the secret on the screen"
hasnt screen 'waiting for gdb on port 1241' "debugserver waited with its output on the screen"
hasnt screen '^debugee: ' "debugserver started the program with its output on the screen"
running screen debugee && fail "a debugee was running after the screen's refusal"

# Ctrl+C: the program killed, debugserver ended.
has ctrl-c 'debugescape: showing debugserver.s lines, Ctrl\+C ignored \(set\)' "debugescape could not ignore Ctrl+C"
has ctrl-c 'debugserver: stopped by a signal \(Ctrl\+C \(SIGINT\)\); debugee killed' "Ctrl+C did not make debugserver kill the program"
running ctrl-c debugee && fail "a debugee was running after debugserver's Ctrl+C"
running ctrl-c debugserver && fail "debugserver was running after Ctrl+C"

# SIGTERM to a background debugserver.
has term 'debugserver: stopped by a signal \(SIGTERM\); debugee killed' "SIGTERM did not make debugserver kill the program"
running term debugee && fail "a debugee was running after debugserver's SIGTERM"
running term debugserver && fail "debugserver was running after SIGTERM"

# The pipe gone: debugserver goes on, with its program; then SIGTERM.
has pipe-gone 'debugescape: one line read; the pipe closed' "debugescape --first-line did not close the pipe"
has pipe-gone 'debugescape: one silent connection: Closed' "debugserver did not close a silent connection after the pipe went"
running pipe-gone debugserver || fail "debugserver ended when its output's reader went (it must go on, or kill the program first)"
running pipe-gone debugee || fail "the program was not there while debugserver went on"
running pipe-gone-term debugee && fail "a debugee was running after SIGTERM to the debugserver whose pipe went"
running pipe-gone-term debugserver && fail "debugserver was running after SIGTERM"

# lldbrun: the link, no network, the keyboard.
has lldbrun "stand-in: argv: \[(/bin/)?lldb\] \[/bin/debugee\] \[-o\] \[process connect -p gdb-remote unix-connect:///debugserver/link\] \[--word\]" "lldbrun did not start lldb with the program's file, the connect and --word, in that order"
has lldbrun '^\[registry\] lldbrun gave lldb: files tmp dev( swap)?$' "lldbrun did not give lldb exactly lldb's manifest's names (files tmp dev, and swap)"
hasnt lldbrun 'gave lldb:.* net' "lldb was given the network"
has lldbrun 'lldbrun: debugee \(pid [0-9]+\) stopped at its entry 0x[0-9a-f]+; lldb started' "lldbrun did not start the program stopped"
has lldbrun 'stand-in: connected to /debugserver/link' "lldb's connect() did not reach lldbrun's link"
has lldbrun 'lldbrun: lldb connected' "lldbrun did not take lldb's connect"
has lldbrun 'stand-in: \? answered T05thread:' "the program was not at its entry over the link"
has lldbrun 'stand-in: g answered [0-9]+ hex digits' "g was not answered over the link"
has lldbrun 'stand-in: a second connect: .*\(ECONNREFUSED\)' "a second connect was not refused (ECONNREFUSED)"
has lldbrun 'stand-in: no network: a TCP (socket|connect): ' "lldb could make a TCP connection"
has lldbrun 'stand-in: c answered W07' "the program did not run to its end (W07) over the link"
has lldbrun 'stand-in: read: typed at the keyboard' "the line typed did not reach lldb: the keyboard was not handed on"
has lldbrun 'lldbrun: debugee exited with code 7' "lldbrun did not see the program end"
hasnt lldbrun 'waiting for gdb on port' "lldbrun listened on a port"

# Ctrl+C under lldbrun: one stop, debugloop and lldbrun still there.
has lldbrun-ctrl-c 'stand-in: Ctrl\+C: \^C sent on the link' "the stand-in did not get Ctrl+C"
[ "$(part lldbrun-ctrl-c | grep -ac 'stand-in: stopped: T02')" -eq 1 ] || fail "Ctrl+C under lldbrun did not stop debugloop exactly once (T02): $(part lldbrun-ctrl-c | grep -ac 'stand-in: stopped: T02')"
has lldbrun-ctrl-c 'stand-in: g answered [0-9]+ hex digits: the program is there' "debugloop was not there after Ctrl+C (set apart, it must not get the signal)"
has lldbrun-ctrl-c 'lldbrun: debugloop killed by lldb' "lldbrun did not last through Ctrl+C to see lldb's k"
hasnt lldbrun-ctrl-c 'debugloop exited' "debugloop ended by itself: it got the terminal's Ctrl+C"

# lldbrun ended from outside: SIGTERM (the stand-in ignores it with
# --no-read, so lldbrun's own handler must end both), then SIGKILL.
has lldbrun-term 'lldbrun: stopped by a signal \(SIGTERM\); debugloop and lldb killed' "SIGTERM did not make lldbrun kill debugloop and lldb"
for step in lldbrun-term lldbrun-kill; do
    running $step debugloop && fail "debugloop was running after $step"
    running $step lldb && fail "lldb was running after $step"
    running $step lldbrun && fail "lldbrun was running after $step"
done

# lldb ending first, and lldb's names refused.
has lldbrun-quit 'stand-in: quitting first' "the stand-in did not quit first"
has lldbrun-quit 'lldbrun: lldb ended \(code 3\) before it connected; debugee killed' "lldbrun did not kill the program when lldb ended first"
# (`with files` gives init none, and every name lldb's manifest asks for:
# lldb's names missing are refused by the same code before anything is
# started, a path no grant of the shell's reaches; the servicefile test
# checks lldbrun's manifest gives them all.)
has lldbrun-names "lldbrun: not given init: not started" "lldbrun did not refuse at once without init"
hasnt lldbrun-names 'stand-in: argv' "lldb was started by an lldbrun without init"
hasnt lldbrun-names 'stopped at its entry' "the program was started by an lldbrun without init"

echo "debugauth ($ARCH): debugserver refused every connection without the session's secret - none, wrong, late, the oldest pushed out by a fifth - served the real client past silent ones and took none after; never showed the secret on the screen; killed its program on Ctrl+C, SIGTERM, and went on when its pipe went. lldbrun gave the signed lldb a link nobody else holds, no network, exactly lldb's names, the keyboard; one connect; Ctrl+C to lldb only; the program killed when lldbrun or lldb ends"
exit 0
