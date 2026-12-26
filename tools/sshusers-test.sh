#!/bin/sh
# sshusers-test.sh IMAGE DISK LOG - the machine's users log in over SSH,
# each as themselves (K185 steps 5 and 7, sshd-4 and sshd-k7;
# docs/design/k185-terminal-and-login.md, section 6): OpenSSH's ssh on
# this host, through QEMU's user network (hostfwd: a free port here to
# the machine's port 22), to the machine's sshd - the service init starts
# when asked, with only `net.ssh`, `login.remote` and `keyring.host` -
# and logind, which checks each key and proof (and with keyd that the
# session id was signed by the host key just now) and starts each
# session as its user.
#
# The disk is made with the machine's sshd kept on at boot (sshd-boot-1:
# /etc/init/enabled, put on the host by tools/put-enabled.sh): init
# starts it once it has read the file, after every service in init.conf,
# and nobody types `service start`. It waits for the system key ring,
# which does not exist yet.
#
# On the machine (no users yet: the shell as always, with the whole disk):
#
#   useradd ada, ann, bob       ada is the first: an administrator
#   sshkey add ann|bob|ada ...  a key each, made here by ssh-keygen
#   echo hers > /home/ann/hers
#   keyring unlock < ring       the system key ring made (sshd-k7: the
#                               host key is kept there): sshd, waiting
#                               for it, makes its host key in keyd and
#                               listens on port 22
#
# and from here, once it says it listens (the machine's host key's line,
# from the log, is the only one known_hosts has):
#
#   ann: 'pwd; cat hers; ls /home; cat /etc/users; cat /system/share/probe; echo user $USER'
#                                her home, her file, her view of /home
#                                only, no user list               session 1
#   ann: 'exit 3'                status 3                         session 2
#   ann's key as bob             refused: Permission denied
#   a stranger's key as ann      refused
#   ada (an administrator)       refused: ssh.admins is not yes (U2)
#   bob: 'echo user $USER; cat /home/ann/hers; service enable sshd;
#         service disable sshd; echo sshd > /etc/init/enabled'
#                                bob, and not ann's file; an ordinary
#                                user can neither turn sshd on nor off
#                                at boot (no init.services, no /etc:
#                                sshd-boot-1)                     session 3
#   ann: ssh -tt                 her shell on a terminal: pwd, echo $USER,
#                                exit (tools/sshusers-drive.py)   session 4
#   ann: ssh -T < a script       sh reading it: its output, status 5
#                                                                 session 5
#   ann: 'forever sleep'         then, typed on the machine, `service kill
#                                sshd`: the connection drops, and logind
#                                ends her command at once        session 6
#   ann: 'echo again'            once init started sshd again: the same
#                                known_hosts still takes it - the host
#                                key kept by keyd, said the same at both
#                                starts (sshd-k7)                 session 7
#   service status sshd          typed on the machine: running, on at boot
#   ann's ECDSA key, with only the machine's ECDSA host key known
#                                (ssh-ecdsa-1: HostKeyAlgorithms
#                                ecdsa-sha2-nistp256): keyd's P-256 host
#                                key, host.ecdsa-sha2-nistp256, signs the
#                                exchange; ann's ecdsa-sha2-nistp256 key,
#                                added with sshkey, let in   session 8
#   a stranger's ECDSA key       refused
#   setting set ssh.admins yes   typed on the machine, whose shell has
#                                every name: `setting` is given
#                                settings.admin (settings-guard-1), the
#                                one channel ssh.admins is changed on
#   ada: 'echo admin $USER; setting set ssh.admins no'
#                                now let in, as an administrator; and her
#                                remote session (REMOTE_NAMES: settings
#                                to read only) cannot turn it off
#                                                                 session 9
#   setting get ssh.admins       typed on the machine: still yes
#
# That a program holding settings.change alone - as the terminal and the
# display do - is refused ssh.admins, and may still set an unguarded
# name, is settingsescape64-test's (its parent's guard check).
#
# The keyed half - ann at the PC, her ring locked, her password asked
# over ssh -tt - is tools/sshkeys-test.sh (sshkeys64-test), on a disk
# with per-user keys.
#
# PC only, as every log-in test (users64, user-keys64, crypt-root64):
# AArch64's serial typer has no long wait for a log-in's prompts.
# Passed over, and said so, without ssh or ssh-keygen here.
set -u
IMAGE=$1
DISK=$2
LOG=$3
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
WORK=$LOG.d

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

for tool in ssh ssh-keygen; do
    command -v "$tool" > /dev/null 2>&1 || { echo "sshusers-test: no $tool on this host: skipped"; exit 0; }
done

keys() {
    python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"
}
line() { echo "$(keys "$1") ret ~"; }
# A password asked for: typed when the log says it is asked.
pw() { echo "next~~:$1 $(keys "$2") ret"; }
useradd() {
    echo "$(keys "useradd $1") ret $(pw [login],asking,for,a,new,password "$2") $(pw [login],asking,for,it,again "$2") ~~"
}

free_port() {
    python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'
}

rm -f "$LOG"
rm -rf "$WORK" && mkdir -p "$WORK" || fail "cannot make $WORK"
for key in ada ann bob stranger; do
    ssh-keygen -q -t ed25519 -N '' -C "$key@host" -f "$WORK/$key" || fail "ssh-keygen could not make $key's key"
done
for key in ann_ecdsa stranger_ecdsa; do
    ssh-keygen -q -t ecdsa -b 256 -N '' -C "ecdsa@host" -f "$WORK/$key" || fail "ssh-keygen could not make $key"
done
pub() { cut -d' ' -f1,2,3 "$WORK/$1.pub"; }

port=$(free_port)
printf 'echo one from sh\nexit 5\n' > "$WORK/script"
# The system key ring's passphrase: typed into a file on the machine,
# which `keyring unlock` reads (it takes none typed at the keyboard).
RING=sesame-ring-5

OPTIONS="-F /dev/null -p $port -o IdentitiesOnly=yes -o BatchMode=yes -o ConnectTimeout=30 -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$WORK/known_hosts -o LogLevel=ERROR"
# The same with only the machine's ECDSA host key known and asked for
# (ssh-ecdsa-1); ssh takes an option's first value, so not appended.
ECDSA_OPTIONS="-F /dev/null -p $port -o IdentitiesOnly=yes -o BatchMode=yes -o ConnectTimeout=30 -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$WORK/known_hosts_ecdsa -o HostKeyAlgorithms=ecdsa-sha2-nistp256 -o LogLevel=ERROR"
# login NAME KEY USER COMMAND: its output, errors and status in $WORK.
login() {
    name=$1 key=$2 user=$3
    shift 3
    # shellcheck disable=SC2086
    ssh $OPTIONS -i "$WORK/$key" "$user@127.0.0.1" "$@" < /dev/null > "$WORK/$name.out" 2> "$WORK/$name.err"
    echo $? > "$WORK/$name.code"
}
(
    # Ten minutes: the keys typed before sshd listens (ssh-ecdsa-1's
    # ECDSA line made it more than the five minutes this was).
    waited=0
    until grep -aq 'sshd: listening on port 22 for the machine' "$LOG" 2>/dev/null; do
        [ $waited -ge 1200 ] && exit 1
        sleep 0.5
        waited=$((waited + 1))
    done
    # The machine's host key, as sshd said it: the only one trusted.
    hostkey=$(tr -d '\r' < "$LOG" | grep -a "^sshd: the machine's host key: ssh-ed25519 " | head -1 | sed "s/^sshd: the machine's host key: //" | cut -d' ' -f1,2)
    [ -n "$hostkey" ] || exit 1
    printf '[127.0.0.1]:%s %s\n' "$port" "$hostkey" > "$WORK/known_hosts"
    # And its ECDSA one (ssh-ecdsa-1), alone in a known_hosts of its own.
    ecdsakey=$(tr -d '\r' < "$LOG" | grep -a "^sshd: the machine's host key: ecdsa-sha2-nistp256 " | head -1 | sed "s/^sshd: the machine's host key: //" | cut -d' ' -f1,2)
    [ -n "$ecdsakey" ] && printf '[127.0.0.1]:%s %s\n' "$port" "$ecdsakey" > "$WORK/known_hosts_ecdsa"
    login home ann ann 'pwd; cat hers; ls /home; cat /etc/users; cat /system/share/probe; echo user $USER'
    login status ann ann 'exit 3'
    login annasbob ann bob 'echo no'
    login stranger stranger ann 'echo no'
    login admin ada ada 'echo no'
    # bob, an ordinary user, cannot keep sshd on or off at boot
    # (sshd-boot-1): his session has no init.services, so `service` may
    # not ask, and no /etc to write the file in.
    login bob bob bob 'echo user $USER; cat /home/ann/hers; service enable sshd; echo enable $?; service disable sshd; echo disable $?; echo sshd > /etc/init/enabled; echo write $?'
    # shellcheck disable=SC2086
    python3 -I "$HERE/sshusers-drive.py" "$WORK/pty.out" ann ssh -tt $OPTIONS -i "$WORK/ann" ann@127.0.0.1
    echo $? > "$WORK/pty.code"
    # shellcheck disable=SC2086
    ssh -T $OPTIONS -i "$WORK/ann" ann@127.0.0.1 < "$WORK/script" > "$WORK/script.out" 2> "$WORK/script.err"
    echo $? > "$WORK/script.code"
    # Ended by sshd's end (the machine kills it once this runs).
    login forever ann ann 'forever sleep'
    # The sshd init started again: the same host key (known_hosts as it
    # was, StrictHostKeyChecking yes) - keyd's, not one made per start.
    waited=0
    until [ "$(grep -ac 'sshd: listening on port 22 for the machine' "$LOG" 2>/dev/null)" -ge 2 ]; do
        [ $waited -ge 120 ] && break
        sleep 0.5
        waited=$((waited + 1))
    done
    login again ann ann 'echo again'
    # ECDSA both ways (ssh-ecdsa-1): only the ECDSA host key known and
    # asked for, ann's ECDSA key; then a stranger's ECDSA key.
    # shellcheck disable=SC2086
    ssh $ECDSA_OPTIONS -i "$WORK/ann_ecdsa" ann@127.0.0.1 'echo ecdsa $USER' < /dev/null > "$WORK/ecdsa.out" 2> "$WORK/ecdsa.err"
    echo $? > "$WORK/ecdsa.code"
    # shellcheck disable=SC2086
    ssh $ECDSA_OPTIONS -i "$WORK/stranger_ecdsa" ann@127.0.0.1 'echo no' < /dev/null > "$WORK/ecdsastranger.out" 2> "$WORK/ecdsastranger.err"
    echo $? > "$WORK/ecdsastranger.code"
    # An administrator once ssh.admins is yes (settings-guard-1): set on
    # the machine through settings.admin, which only an administrator's
    # session (and the machine's shell) has.
    waited=0
    until tr -d '\r' < "$LOG" | grep -aq '^\[settings\] ssh.admins=yes'; do
        [ $waited -ge 240 ] && break
        sleep 0.5
        waited=$((waited + 1))
    done
    login admin2 ada ada 'echo admin $USER; setting set ssh.admins no; echo set $?'
    touch "$WORK/done"
) &
peer=$!

# The machine waits for each session's end in turn (logind's lines),
# then kills sshd under the sixth.
STEPS="see~~:ready,-,type,a,command $(useradd ada sesame-ada-3) $(useradd ann sesame-ann-7) $(useradd bob sesame-bob-4) \
$(line "sshkey add ann $(pub ann)") $(line "sshkey add bob $(pub bob)") $(line "sshkey add ada $(pub ada)") \
$(line "sshkey add ann $(pub ann_ecdsa)") \
$(line 'echo hers > /home/ann/hers') $(line 'sshkey list ann') \
$(line "echo $RING > ring") $(line 'keyring unlock < ring') see~~:keyring:,unlocked $(line 'rm ring') \
see~~:listening,on,port,22,for \
see~~:session,1,ended see~~:session,2,ended see~~:session,3,ended see~~:session,4,ended see~~:session,5,ended \
see~~:(session,6) $(line 'service kill sshd') see~~:session,6,ended see~~:listening,on,port,22,for \
see~~:session,7,ended $(line 'service status sshd') \
$(line 'setting set ssh.admins yes') see~~:session,9,ended $(line 'setting get ssh.admins')"
NETDEV="user,id=n0,hostfwd=tcp:127.0.0.1:$port-:22"
echo "Booting with the machine's sshd: ann, bob and others log in from this host through logind (log: $LOG)..."
DISK="$DISK" SMP=2 KEYS="$STEPS" QEMU_ARGS="-netdev $NETDEV -device ${NIC:-virtio-net-pci},netdev=n0" \
    "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 300
# The last connection drops with sshd: a moment for ssh to say so.
waited=0
until [ -f "$WORK/done" ] || [ $waited -ge 60 ]; do
    sleep 0.5
    waited=$((waited + 1))
done
kill $peer 2>/dev/null
wait $peer 2>/dev/null

text() { tr -d '\r' < "$1"; }
said() {
    text "$LOG" | grep -aEq -- "$1" || fail "$2"
}
code() {
    [ "$(cat "$WORK/$1.code" 2>/dev/null)" = "$2" ] || fail "$3 (status $(cat "$WORK/$1.code" 2>/dev/null), $(head -c 300 "$WORK/$1.err" 2>/dev/null))"
}
out() {
    grep -aEq -- "$2" "$WORK/$1.out" || fail "$3: $(head -c 300 "$WORK/$1.out" 2>/dev/null)"
}
refused() {
    code "$1" 255 "$2 was let in"
    grep -q 'Permission denied (publickey)' "$WORK/$1.err" || fail "$2 was not told Permission denied: $(head -c 200 "$WORK/$1.err")"
}
[ -f "$WORK/done" ] || fail "this host's ssh did not finish its connections"
said '^useradd: ada is user 1000, an administrator' "ada was not made the first user"
said '^useradd: ann is user 1001,' "ann was not made"
said '^useradd: bob is user 1002,' "bob was not made"
# Kept on at boot by the disk (sshd-boot-1): started by init with no
# `service start`, after every service in init.conf had been.
said '^\[init\] kept on at boot \(/etc/init/enabled\): sshd$' "init did not read sshd kept on in /etc/init/enabled"
said '^\[init\] started sshd, kept on at boot' "init did not start the machine's sshd kept on at boot"
text "$LOG" | grep -aq '^\[init\] started sshd, when asked' && fail "sshd was started when asked, not kept on at boot"
ALL=$(text "$LOG" | grep -an '^\[init\] started: ' | head -1 | cut -d: -f1)
KEPT=$(text "$LOG" | grep -an '^\[init\] started sshd, kept on at boot' | head -1 | cut -d: -f1)
[ -n "$ALL" ] && [ "$KEPT" -gt "$ALL" ] || fail "sshd kept on at boot was started before init had started the services in init.conf"
said '^keyring: unlocked \(a new ring, made with this passphrase\)' "the system key ring was not made"
said '^sshd: listening on port 22 for the machine.s users, through logind; host key SHA256:' "the machine's sshd did not start on port 22"
said "^sshd: the machine's host key: ssh-ed25519 AAAA" "the machine's sshd did not say its host key"
said "^sshd: the machine's host key: ecdsa-sha2-nistp256 AAAAE2VjZHNh" "the machine's sshd did not say its ECDSA host key (keyd's kind 5)"
said '^sshkey: SHA256:[^ ]+ added for ann' "sshkey did not add ann's keys"
# 1: ann, as herself, in her view.
code home 0 "ann's command did not run"
out home '^/home/ann$' "ann's command did not start in her home"
out home '^hers$' "ann could not read her own file"
out home '^user ann$' "ann's command did not have USER=ann"
out home 'ann/' "ls /home did not show ann's home"
grep -aEq 'bob/' "$WORK/home.out" && fail "ann saw bob's home"
grep -aEq '/etc/users: no such file or directory' "$WORK/home.err" || fail "ann read the user list: $(head -c 300 "$WORK/home.err")"
# /system, read-only, over SSH too (users-system-1): the Makefile's
# probe package.
grep -aEq '^probe: the system, read only$' "$WORK/home.out" || fail "ann could not read /system over SSH: $(head -c 300 "$WORK/home.err")"
# 2: an Exec's status.
code status 3 "exit 3 did not come back as status 3"
# Refusals: another's key, a stranger's, an administrator while off.
refused annasbob "ann's key, as bob,"
refused stranger "a stranger's key"
refused admin "ada, an administrator while ssh.admins is not yes,"
said '^sshd: 10\.0\.2\.2: "bob" refused with SHA256:' "sshd did not log ann's key refused as bob"
said '^sshd: 10\.0\.2\.2: "ada" refused with SHA256:' "sshd did not log the administrator refused"
# 3: bob, as himself, without ann's files.
out bob '^user bob$' "bob's command did not run as bob"
grep -aEq '^hers$' "$WORK/bob.out" && fail "bob read ann's file"
said '^\[logind\] user 1001 from 10\.0\.2\.2, key SHA256:[^ ]+: logged in \(session 1\)' "logind did not log ann's session in"
said '^\[logind\] user 1002 from 10\.0\.2\.2, key SHA256:[^ ]+: logged in \(session 3\)' "logind did not log bob's session in"
# bob cannot turn sshd on or off at boot (sshd-boot-1).
out bob '^enable 1$' "bob's service enable sshd did not fail"
out bob '^disable 1$' "bob's service disable sshd did not fail"
grep -aq 'may not ask init about its services' "$WORK/bob.err" || fail "bob's service was not refused init.services: $(head -c 300 "$WORK/bob.err")"
grep -aEq '^write 0$' "$WORK/bob.out" && fail "bob wrote /etc/init/enabled"
text "$LOG" | grep -aEq '^\[init\] sshd (on|off) at boot, when asked' && fail "init changed sshd's start at boot while bob asked"
said '^\[logind\] user 1001.s session 2 ended, status 3' "logind did not say ann's exit 3"
# 4: ssh -tt: her shell on a terminal.
pty=$(cat "$WORK/pty.code" 2>/dev/null)
if [ "$pty" != 0 ]; then
    why=$(grep -a '^\[sshusers-drive\] step' "$WORK/pty.out" | head -1)
    fail "ssh -tt ann@: status $pty: ${why:-see $WORK/pty.out}"
fi
said '^\[logind\] user 1001.s session 4 ended' "logind did not end ann's shell"
# 5: ssh -T < script: sh on its input.
[ "$(cat "$WORK/script.code" 2>/dev/null)" = 5 ] || fail "ssh -T < script: status $(cat "$WORK/script.code" 2>/dev/null), not exit 5's ($(head -c 300 "$WORK/script.err"))"
[ "$(cat "$WORK/script.out")" = "one from sh" ] || fail "ssh -T < script: its output was not echo's: $(head -c 200 "$WORK/script.out")"
# 6: sshd killed under a session: logind ends it, init starts sshd again.
code forever 255 "a connection whose sshd was killed did not end as a lost one"
said '^\[init\] killing sshd, when asked' "sshd was not killed"
said '^\[logind\] user 1001.s session 6 ended' "logind did not end ann's command when sshd went"
[ "$(text "$LOG" | grep -ac '^sshd: listening on port 22 for the machine')" -ge 2 ] || fail "init did not start sshd again after it was killed"
# 7: the same host keys at both starts (keyd's, sshd-k7) - two of them,
# Ed25519 and ECDSA (ssh-ecdsa-1) - and the client that trusted the
# first took the second.
[ "$(text "$LOG" | grep -a "^sshd: the machine's host key: " | sort -u | wc -l)" -eq 2 ] \
    || fail "the host keys changed when sshd started again: $(text "$LOG" | grep -a "^sshd: the machine's host key: " | tr '\n' ' ')"
code again 0 "ann could not log in to the sshd init started again (its host key not the one known)"
out again '^again$' "ann's command after sshd's restart did not run"
said '^\[logind\] user 1001.s session 7 ended, status 0' "logind did not end ann's session 7"
said '^sshd running.*, on at boot$' "service status sshd did not say it runs and is on at boot"
# ECDSA (ssh-ecdsa-1): keyd's P-256 host key checked by OpenSSH, ann's
# ECDSA key let in through logind; a stranger's refused.
ann_ecdsa_print=$(ssh-keygen -l -f "$WORK/ann_ecdsa.pub" | cut -d' ' -f2)
code ecdsa 0 "ann's ECDSA key, with the machine's ECDSA host key alone known, was not let in"
out ecdsa '^ecdsa ann$' "ann's command over ECDSA did not run as ann"
said "^\[logind\] user 1001 from 10\.0\.2\.2, key $(echo "$ann_ecdsa_print" | sed 's/[+.]/\\&/g'): logged in \(session 8\)" "logind did not log ann in with her ECDSA key"
refused ecdsastranger "a stranger's ECDSA key"
# 8: ssh.admins (settings-guard-1): set by the machine's `setting` on
# settings.admin, then ada is let in; her remote session cannot turn it
# off again.
said '^setting: ssh.admins=yes' "the machine's setting could not set ssh.admins (settings.admin)"
said '^\[settings\] ssh.admins=yes' "settingsd did not take ssh.admins=yes on settings.admin"
text "$LOG" | grep -aq '^\[settings\] ssh.admins: refused' && fail "settingsd refused ssh.admins asked by the machine's setting: $(text "$LOG" | grep -a 'ssh.admins: refused' | head -1)"
code admin2 0 "ada, an administrator once ssh.admins is yes, was not let in"
out admin2 '^admin ada$' "ada's command did not run as ada"
out admin2 '^set 1$' "ada's remote session changed ssh.admins: a remote session has the settings to read only"
said '^\[logind\] user 1000 from 10\.0\.2\.2, key SHA256:[^ ]+: logged in \(session 9\), an administrator' "logind did not log ada in as an administrator"
said '^\[logind\] user 1000.s session 9 ended' "logind did not end ada's session 9"
text "$LOG" | grep -aq '^\[settings\] ssh.admins=no' && fail "ssh.admins was turned off from ada's remote session"
# keyd signed every session id (keyhost-1's Fresh): none refused for it.
text "$LOG" | grep -aq 'did not sign its session id' && fail "logind refused a session id as not signed by the host key just now"
text "$LOG" | grep -aE 'sshd: .*(panicked|page fault)|"sshd" killed|\[logind\] .*panicked' | head -1 | grep -q . && fail "sshd or logind failed: $(text "$LOG" | grep -aE 'panicked|page fault' | head -1)"
grep -a 'has not answered for' "$LOG" && fail "a service stopped answering during the test"
echo "sshusers: the machine's sshd (net.ssh, login.remote and keyring.host only), kept on at boot by the disk, on port 22 through logind - bob cannot turn it on or off, ann and bob each as themselves in their own views, exit 3's status, ann's key as bob, a stranger and an administrator refused, ssh -tt's shell, ssh -T's sh, a session ended when sshd was killed, the same host keys from keyd after init started it again, keyd's ECDSA P-256 host key and ann's ECDSA key, an administrator let in once the machine's setting set ssh.admins on settings.admin, and not able to turn it off over SSH"
exit 0
