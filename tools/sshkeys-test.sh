#!/bin/sh
# sshkeys-test.sh IMAGE DISK LOG - a user's sealed files over SSH (K185
# steps 6 and 7, logind-2 and sshd-k7; docs/design/k185-terminal-and-
# login.md, table row 6): OpenSSH's ssh on this host, through QEMU's
# user network (a free port here to the machine's port 22), to the
# machine's sshd, on a disk with per-user keys (K184) - ann's home sealed
# with her own key, which only her key ring gives.
#
# The disk is a test disk made on the host with `mkfs --encrypt=users
# --user-keys` as ann's (TFSTOOL_USER, TFSTOOL_PASSWORD_FILE: her slot
# the first), as user-keys64-test's. TFSTOOL is the host's tfstool.
# CSTAY (login-followups-1): libc/programs/cstay, put on as bin/cstay
# (signed by the Makefile).
#
#   first   a fresh machine: the disk has no /etc/init/enabled, so no
#           sshd (sshd-boot-1). ann's password unlocks the disk; useradd
#           ada (the first: an administrator), useradd ann (her home
#           given her own key); sshkey add ann; the system key ring made
#           (keyring unlock < FILE: sshd's host key is kept there);
#           `service status sshd` says it is stopped and off at boot;
#           `service enable sshd` keeps it on (and starts it); poweroff.
#   second  nobody types `service start`: once ada's log-in has opened
#           the disk, init reads /etc/init/enabled and starts sshd while
#           the system ring is locked: sshd says it waits; she unlocks
#           the ring and sshd listens on port 22 with the host key keyd
#           kept. ada logs out;
#           ann logs in at the PC and writes WORDS in her home. From
#           here:
#             ssh ann@ cat x       her ring unlocked at the PC: joined by
#                                  logind, her sealed file read  session 1
#           ann logs out at the PC (her ring locked again), then:
#             ssh ann@ cat x       refused: "ann's files are locked: log
#                                  in with ssh -t once, or at the PC",
#                                  status 1                      session 2
#             ssh -tt ann@         "Password for ann's files:" - a wrong
#                                  one, then hers; her shell; cat x reads
#                                  WORDS (tools/sshusers-drive.py) session 3
#           ann logs in at the PC again (login-followups-1: each session
#           over SSH a sealed group of its own), and from here:
#             ssh ann@ cstay       a program that ignores SIGTERM and a
#                                  child of it in a process group of its
#                                  own, left running            session 4
#           ann logs out at the PC: her ring stays unlocked - session 4
#           holds it (keyd's Leave, not a lock) -
#             ssh ann@ cat x       her sealed file read          session 5
#             ssh ann@ 'cstay & sleep 3; echo started'
#                                  sh exits with cstay still running:
#                                  ended with it                 session 6
#           then this host's ssh of session 4 is killed (a disconnect):
#           logind ends everything session 4 started - cstay and its
#           child too - and her ring locks, its last session gone.
#           ada logs in: `ps` shows no cstay; `service disable sshd`
#           (stopped now, off at boot), and powers off.
#   third   ada's log-in opens the disk; init reads /etc/init/enabled:
#           no sshd is started, nothing listens; `service status sshd`
#           says it is stopped and off at boot; poweroff.
#   host    the disk's own key (ann's slot) does not open ann's file.
#
# PC only, as every log-in test. Passed over, and said so, without ssh
# or ssh-keygen here.
set -u
IMAGE=$1
DISK=$2
LOG=$3
CSTAY=${4:-}
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
WORK=$LOG.d
: "${TFSTOOL:?TFSTOOL names tfstool on the host}"

fail() {
    echo "FAIL: $1 (log: $LOG.first, $LOG.second, $LOG.third)"
    exit 1
}

for tool in ssh ssh-keygen; do
    command -v "$tool" > /dev/null 2>&1 || { echo "sshkeys-test: no $tool on this host: skipped"; exit 0; }
done
[ -f "$DISK" ] || fail "no test disk at $DISK"
[ -f "$CSTAY" ] || fail "no cstay to put on the disk (the fourth argument)"
"$TFSTOOL" put "$DISK" bin/cstay "$CSTAY" > /dev/null || fail "cannot put cstay on the disk"

keys() {
    python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"
}
line() { echo "$(keys "$1") ret ~"; }
# A password asked for: typed when the log says it is asked.
pw() { echo "next~~:$1 $(keys "$2") ret"; }
useradd() {
    echo "$(keys "useradd $1") ret $(pw [login],asking,for,a,new,password "$2") $(pw [login],asking,for,it,again "$2") ~~"
}
# The disk locked until someone logs in: NAME and their password.
unlock() { echo "next~~:[login],the,disk,is,locked $(keys "$1") ret $(pw [login],asking,for,the,password "$2")"; }
# A log-in at the PC once the disk is open.
logs_in() { echo "next~~:[login],ready $(keys "$1") ret $(pw [login],asking,for,the,password "$2")"; }
SESSION='next~~:ready,in,another,terminal'

free_port() {
    python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'
}

ADA=sesame-ada-3
ANN=sesame-ann-7
WRONG=sesame-not-hers-1
# The system ring's passphrase, typed into a file (keyring unlock takes
# none at the keyboard): it shows in the log, so not "sesame" - which
# no log may have.
RING=ring-words-5
WORDS=anns-sealed-words-29

rm -f "$LOG.first" "$LOG.second" "$LOG.third"
rm -rf "$WORK" && mkdir -p "$WORK" || fail "cannot make $WORK"
ssh-keygen -q -t ed25519 -N '' -C "ann@host" -f "$WORK/ann" || fail "ssh-keygen could not make ann's key"
pub() { cut -d' ' -f1,2,3 "$WORK/$1.pub"; }

echo "Booting twice on a disk with per-user keys: ann's sealed home over SSH (logs: $LOG.first, .second)..."
DISK="$DISK" SMP=2 KEYS="$(unlock ann $ANN) next~~:ready,-,type,a,command $(useradd ada $ADA) $(useradd ann $ANN) \
$(line "sshkey add ann $(pub ann)") \
$(line "echo $RING > ring") $(line 'keyring unlock < ring') see~~:keyring:,unlocked $(line 'rm ring') \
see~~:kept,on,at,boot $(line 'service status sshd') $(line 'service enable sshd') see~~:on,at,every,boot \
$(keys 'poweroff') ret" "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG.first" 240 > /dev/null 2> "$LOG.first.err"

text() { tr -d '\r' < "$1"; }
has() { # has LOG PATTERN WHY
    text "$1" | grep -aEq -- "$2" || fail "$3"
}
has "$LOG.first" '^useradd: ada is user 1000, an administrator' "ada was not made the first user"
has "$LOG.first" '^useradd: ann is user 1001,' "ann was not made"
has "$LOG.first" "^\[login\] user 1001's home is sealed with their own key$" "ann's home was not given her own key"
has "$LOG.first" '^keyring: unlocked \(a new ring, made with this passphrase\)' "the system key ring was not made"
# A fresh machine (sshd-boot-1): nothing kept on, no sshd until enabled.
has "$LOG.first" '^\[init\] kept on at boot \(/etc/init/enabled\): none$' "init did not find nothing kept on at boot on a fresh disk"
has "$LOG.first" '^sshd stopped, off at boot$' "service status sshd did not say it is stopped and off at boot on a fresh disk"
ENABLED=$(text "$LOG.first" | grep -an '^\[init\] sshd on at boot, when asked' | head -1 | cut -d: -f1)
[ -n "$ENABLED" ] || fail "service enable sshd did not keep sshd on at boot"
has "$LOG.first" '^sshd on at every boot; started now' "service enable sshd did not say it keeps sshd on and started it"
# Before the enable: no sshd started, nothing listened.
text "$LOG.first" | head -n "$ENABLED" | grep -aEq '^\[init\] started sshd|^sshd: listening on port 22' \
    && fail "sshd ran on a fresh disk before an administrator enabled it"

port=$(free_port)
OPTIONS="-F /dev/null -p $port -o IdentitiesOnly=yes -o BatchMode=yes -o ConnectTimeout=30 -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$WORK/known_hosts -o LogLevel=ERROR"
login() {
    name=$1
    shift
    # shellcheck disable=SC2086
    ssh $OPTIONS -i "$WORK/ann" ann@127.0.0.1 "$@" < /dev/null > "$WORK/$name.out" 2> "$WORK/$name.err"
    echo $? > "$WORK/$name.code"
}
# until_said PATTERN TENTHS: waits for PATTERN in the second boot's log.
until_said() {
    waited=0
    until tr -d '\r' 2>/dev/null < "$LOG.second" | grep -aEq -- "$1"; do
        [ "$waited" -ge "$2" ] && return 1
        sleep 0.5
        waited=$((waited + 1))
    done
}
(
    until_said 'sshd: listening on port 22 for the machine' 900 || exit 1
    hostkey=$(tr -d '\r' < "$LOG.second" | grep -a "^sshd: the machine's host key: " | head -1 | sed "s/^sshd: the machine's host key: //" | cut -d' ' -f1,2)
    [ -n "$hostkey" ] || exit 1
    printf '[127.0.0.1]:%s %s\n' "$port" "$hostkey" > "$WORK/known_hosts"
    # 1: ann at the PC, her ring unlocked: her sealed file read.
    until_said '^ann-at-the-pc$' 600 || exit 1
    login sealed 'cat x'
    # 2: ann logged out at the PC, her ring locked: a command refused.
    until_said "^\[login\] user 1001's files locked again" 600 || exit 1
    login locked 'cat x'
    # 3: a shell on a terminal: her password asked, a wrong one first.
    # shellcheck disable=SC2086
    python3 -I "$HERE/sshusers-drive.py" "$WORK/pty.out" ann --password "$WRONG" "$ANN" --read x "$WORDS" \
        ssh -tt $OPTIONS -i "$WORK/ann" ann@127.0.0.1
    echo $? > "$WORK/pty.code"
    # 4 (login-followups-1): cstay left running over SSH, its ssh in the
    # background, while ann is at the PC again.
    until_said '^ann-again$' 600 || exit 1
    # shellcheck disable=SC2086
    ssh $OPTIONS -i "$WORK/ann" ann@127.0.0.1 /bin/cstay < /dev/null > "$WORK/stay.out" 2> "$WORK/stay.err" &
    stay=$!
    waited=0
    until grep -aq '^cstay: child [0-9]* stays' "$WORK/stay.out" 2>/dev/null; do
        [ $waited -ge 240 ] && exit 1
        sleep 0.5
        waited=$((waited + 1))
    done
    touch "$WORK/staying"
    # 5: ann logged out at the PC (her second session there ended): her
    # ring still unlocked for session 4, so a command reads her file.
    waited=0
    until [ "$(tr -d '\r' < "$LOG.second" | grep -ac "^\[login\] user 1001's session: every process of it ended$")" -ge 2 ]; do
        [ $waited -ge 600 ] && exit 1
        sleep 0.5
        waited=$((waited + 1))
    done
    login held 'cat x'
    # 6: sh exits, cstay still running in the background: ended with it
    # (while session 4 still holds her ring: her files are keyed).
    login exited 'cstay & sleep 3; echo started'
    # Session 4's connection dropped: everything of it ended.
    kill "$stay"
    wait "$stay" 2> /dev/null
    until_said "^\[logind\] user 1001's session 4: every process of it ended$" 600 || exit 1
    touch "$WORK/done"
) &
peer=$!

NETDEV="user,id=n0,hostfwd=tcp:127.0.0.1:$port-:22"
DISK="$DISK" SMP=2 QEMU_ARGS="-netdev $NETDEV -device ${NIC:-virtio-net-pci},netdev=n0" KEYS="$(unlock ada $ADA) $SESSION \
see~~:ring,is,locked:,waiting \
$(line "echo $RING > ring") $(line 'keyring unlock < ring') see~~:keyring:,unlocked $(line 'rm ring') \
see~~:listening,on,port,22,for $(keys 'exit') ret \
$(logs_in ann $ANN) $SESSION $(line "echo $WORDS > /home/ann/x") $(line 'echo ann-at-the-pc') \
see~~:session,1:,every,process,of,it,ended $(keys 'exit') ret \
see~~:session,3,ended $(logs_in ann $ANN) $SESSION $(line 'echo ann-again') \
see~~:session,4:,in,a,sealed,group pause pause pause $(keys 'exit') ret \
see~~:session,4:,every,process,of,it,ended \
$(logs_in ada $ADA) $SESSION $(line 'echo ada-looks') $(line 'ps') $(line 'service disable sshd') see~~:off,at,every,boot \
$(keys 'poweroff') ret" \
    "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG.second" 400 > /dev/null 2> "$LOG.second.err"
waited=0
until [ -f "$WORK/done" ] || [ $waited -ge 60 ]; do
    sleep 0.5
    waited=$((waited + 1))
done
kill $peer 2>/dev/null
wait $peer 2>/dev/null

code() {
    [ "$(cat "$WORK/$1.code" 2>/dev/null)" = "$2" ] || fail "$3 (status $(cat "$WORK/$1.code" 2>/dev/null), $(head -c 300 "$WORK/$1.err" 2>/dev/null))"
}
[ -f "$WORK/done" ] || fail "this host's ssh did not finish its connections"
# Kept on (sshd-boot-1): started by init at boot, not when asked.
has "$LOG.second" '^\[init\] kept on at boot \(/etc/init/enabled\): sshd$' "init did not read sshd kept on at boot"
has "$LOG.second" '^\[init\] started sshd, kept on at boot' "init did not start sshd kept on at boot"
text "$LOG.second" | grep -aq '^\[init\] started sshd, when asked' && fail "sshd was started when asked in the second boot, not kept on"
has "$LOG.second" '^\[init\] sshd off at boot, when asked' "service disable sshd did not keep sshd off at boot"
has "$LOG.second" '^sshd off at every boot; stopped now' "service disable sshd did not say it stopped sshd"
# sshd waited for the locked system ring, then listened with keyd's key.
has "$LOG.second" '^sshd: the system key ring is locked: waiting for it, to have the host key' "sshd did not wait for the locked system ring"
WAITED=$(text "$LOG.second" | grep -an '^sshd: the system key ring is locked' | head -1 | cut -d: -f1)
LISTENED=$(text "$LOG.second" | grep -an '^sshd: listening on port 22 for the machine' | head -1 | cut -d: -f1)
[ -n "$LISTENED" ] && [ "$LISTENED" -gt "$WAITED" ] || fail "sshd listened before the system ring was unlocked"
# 1: her ring joined, her sealed file read.
code sealed 0 "ann's command with her ring unlocked at the PC did not run"
grep -aEq "^$WORDS\$" "$WORK/sealed.out" || fail "ann's sealed file was not read over SSH: $(head -c 300 "$WORK/sealed.out")"
has "$LOG.second" "^\[logind\] user 1001's key ring: joined \(it was unlocked\)" "logind did not join ann's unlocked ring"
# 2: LOCKED, said to the client.
code locked 1 "ann's command with her files locked did not end with status 1"
grep -aq "ann's files are locked: log in with ssh -t once, or at the PC" "$WORK/locked.err" || fail "the client was not told ann's files are locked: $(head -c 300 "$WORK/locked.err")"
grep -aEq "^$WORDS\$" "$WORK/locked.out" && fail "ann's sealed file was read while her ring was locked"
has "$LOG.second" "^\[logind\] user 1001's files are locked, and a command has no terminal to ask on: refused \(U4\)" "logind did not refuse the command LOCKED"
# 3: the password on the terminal - a wrong one, then hers.
pty=$(cat "$WORK/pty.code" 2>/dev/null)
if [ "$pty" != 0 ]; then
    why=$(grep -a '^\[sshusers-drive\] step' "$WORK/pty.out" | head -1)
    fail "ssh -tt ann@ with her password: status $pty: ${why:-see $WORK/pty.out}"
fi
has "$LOG.second" "^\[logind\] user 1001's password: wrong" "logind did not log the wrong password"
has "$LOG.second" "^\[logind\] user 1001's key ring unlocked by the password typed" "ann's ring was not unlocked by her password over SSH"
has "$LOG.second" "^\[logind\] user 1001's session 3 ended" "logind did not end ann's shell"
# 4-6 (login-followups-1): each session over SSH a sealed group.
[ -f "$WORK/staying" ] || fail "cstay did not start over SSH (session 4): $(head -c 300 "$WORK/stay.err")"
has "$LOG.second" "^\[logind\] user 1001's session 4: in a sealed group of its own$" "logind did not start session 4 in a sealed group"
# ann's second log-out at the PC let go of her ring, which stayed
# unlocked: session 4 held it.
SECOND=$(text "$LOG.second" | sed -n '/^ann-again$/,$p')
echo "$SECOND" | grep -aEq "^\[login\] user 1001's key ring let go of: logging off" || fail "ann's log-out at the PC did not let go of her ring"
echo "$SECOND" | sed -n "/^\[login\] user 1001's key ring let go of/,/^\[logind\] user 1001 from .*session 5/p" | grep -aq "^\[keyd\] user 1001's ring locked" \
    && fail "ann's ring was locked when she logged out at the PC, while session 4 over SSH held it"
code held 0 "ann's command after her log-out at the PC, with session 4 open, did not run"
grep -aEq "^$WORDS\$" "$WORK/held.out" || fail "ann's sealed file was not read while session 4 held her ring: $(head -c 300 "$WORK/held.err")"
# Session 4 dropped: sealed, SIGTERM, then everything killed - cstay,
# which ignores it, and its child in a process group of its own.
echo "$SECOND" | grep -aEq "^\[logind\] user 1001's session 4: ending every process of it \(its connection went\)$" || fail "logind did not end session 4 when its connection went"
echo "$SECOND" | grep -aEq "^\[logind\] user 1001's key ring let go of by session 4" || fail "session 4 did not let go of ann's ring"
echo "$SECOND" | grep -aEq "^\[keyd\] user 1001's ring locked: their last session let go of it" || fail "ann's ring was not locked when her last session (4, over SSH) ended"
echo "$SECOND" | grep -aEq 'still counted after they were killed' && fail "a process of a session over SSH outlived its kill"
# 6: sh exited with cstay in the background: both ended.
code exited 0 "the session whose sh left cstay running did not end with status 0"
grep -aq '^started$' "$WORK/exited.out" || fail "session 6's command did not run: $(head -c 300 "$WORK/exited.err")"
echo "$SECOND" | grep -aEq "^\[logind\] user 1001's session 6: ending every process of it \(its program ended\)$" || fail "logind did not end what session 6 left running"
# ada's ps: nothing of ann's sessions runs on.
ADAS=$(echo "$SECOND" | sed -n '/^ada-looks$/,$p')
[ -n "$ADAS" ] || fail "ada did not look (ps)"
echo "$ADAS" | grep -aEq '^ *PID +NAME +STATE' || fail "ada's ps listed no processes (it could not look)"
echo "$ADAS" | grep -aEq ' logind ' || fail "ada's ps did not list every process (no logind in it)"
echo "$ADAS" | grep -aEq '\bcstay\b' && fail "cstay ran on after its session over SSH ended"

# The third boot (sshd-boot-1): kept off - no sshd started, nothing on
# port 22. ada's log-in opens the disk; init's read comes after it.
DISK="$DISK" SMP=2 KEYS="$(unlock ada $ADA) $SESSION see~~:kept,on,at,boot $(line 'service status sshd') \
$(keys 'poweroff') ret" "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG.third" 240 > /dev/null 2> "$LOG.third.err"
has "$LOG.third" '^\[init\] kept on at boot \(/etc/init/enabled\): none$' "init did not find sshd kept off after service disable"
has "$LOG.third" '^sshd stopped, off at boot$' "service status sshd did not say it is stopped and off at boot after service disable"
text "$LOG.third" | grep -aEq '^\[init\] started sshd|^sshd: listening on port 22' && fail "sshd ran after an administrator disabled it"

for log in "$LOG.first" "$LOG.second" "$LOG.third" "$WORK/pty.out"; do
    text "$log" | grep -aq 'sesame' && fail "a password is in $log"
done
text "$LOG.second" | grep -aE 'sshd: .*(panicked|page fault)|\[logind\] .*panicked|KERNEL PANIC|CPU EXCEPTION' | head -1 | grep -q . && fail "something failed: $(text "$LOG.second" | grep -aE 'panicked|page fault|KERNEL PANIC|CPU EXCEPTION' | head -1)"
text "$LOG.second" | grep -aq 'did not sign its session id' && fail "logind refused a session id as not signed by the host key just now"
# On the host, with the disk's own key (ann's slot): her file is sealed
# with her own key, which the slots do not hold.
if "$TFSTOOL" get "$DISK" home/ann/x > "$WORK/host" 2>&1; then
    fail "the disk's own key opened ann's file"
fi
grep -aqF "$WORDS" "$WORK/host" && fail "ann's words came out with the disk's own key"
echo "sshkeys: sshd off on a fresh disk, kept on by service enable (started at the next boot with no service start), kept off by service disable; ann's sealed home over SSH - read with her ring unlocked at the PC, LOCKED for a command once she logged out, her password asked over ssh -tt (a wrong one refused), then read; sshd waited for the system ring, then listened on port 22 with keyd's host key; each session over SSH a sealed group - cstay and its child ended with their session's connection, cstay left by an exiting sh ended with it, ann's ring kept unlocked by her open session over SSH after her log-out at the PC and locked when it ended"
exit 0
