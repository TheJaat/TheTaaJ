#!/bin/sh
# sshpty-test.sh ARCH IMAGE DISK LOG - a terminal and a shell over SSH
# (K185 step 2, sshd-3): OpenSSH's ssh on this host logs in to TheTaaJ's
# sshd through QEMU's user network (hostfwd: a free port here to the
# machine's 2222), as sshd-test.sh does, and asks for a terminal.
#
# The disk has sshd (the Makefile's list, signed); this script puts a
# host key and an authorized_keys on it, made here by ssh-keygen. On the
# machine:
#
#   sshd -h /hostkey -a /authorized_keys -n 2 &
#
# and from here, once it says it listens, two connections:
#
#   ssh -tt (tools/sshpty-drive.py, on a pseudo-terminal of this host,
#   TERM=vt220, 30 x 100): stty size, echo $TERM, the terminal resized to
#   40 x 120 and stty size again, forever sleep and Ctrl+C, exit - the
#   machine's shell on a terminal made by sshd (pty-2's Session)
#   ssh -T < a script: `sh` runs the script it is given as its input
#   (echo, then exit 5): its output and status 5
#
# Passed over, and said so, without ssh or ssh-keygen here.
set -u
ARCH=$1
IMAGE=$2
DISK=$3
LOG=$4
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
WORK=$LOG.d

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

for tool in ssh ssh-keygen; do
    command -v "$tool" > /dev/null 2>&1 || { echo "sshpty-test: no $tool on this host: skipped"; exit 0; }
done

keys() {
    python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"
}

free_port() {
    python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'
}

rm -f "$LOG"
rm -rf "$WORK" && mkdir -p "$WORK" || fail "cannot make $WORK"
for key in host user; do
    ssh-keygen -q -t ed25519 -N '' -C "sshd-3 $key" -f "$WORK/$key" || fail "ssh-keygen could not make the $key key"
done
"$TFSTOOL" put "$DISK" hostkey "$WORK/host" > /dev/null || fail "cannot put the host key on the disk"
"$TFSTOOL" put "$DISK" authorized_keys "$WORK/user.pub" > /dev/null || fail "cannot put authorized_keys on the disk"

port=$(free_port)
printf '[127.0.0.1]:%s %s\n' "$port" "$(cut -d' ' -f1,2 "$WORK/host.pub")" > "$WORK/known_hosts"
printf 'echo one from sh\nexit 5\n' > "$WORK/script"

# Under TCG each step is slower.
WAIT=60
[ "$ARCH" = aarch64 ] && WAIT=180
OPTIONS="-F /dev/null -p $port -i $WORK/user -o IdentitiesOnly=yes -o BatchMode=yes -o ConnectTimeout=30 -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$WORK/known_hosts -o LogLevel=ERROR"
(
    waited=0
    until grep -aq 'sshd: listening on port 2222' "$LOG" 2>/dev/null; do
        [ $waited -ge 480 ] && exit 1
        sleep 0.5
        waited=$((waited + 1))
    done
    # shellcheck disable=SC2086
    SSHPTY_WAIT=$WAIT python3 -I "$HERE/sshpty-drive.py" "$WORK/pty.out" ssh -tt $OPTIONS tester@127.0.0.1
    echo $? > "$WORK/pty.code"
    # shellcheck disable=SC2086
    ssh -T $OPTIONS tester@127.0.0.1 < "$WORK/script" > "$WORK/script.out" 2> "$WORK/script.err"
    echo $? > "$WORK/script.code"
    touch "$WORK/done"
) &
peer=$!

# The firewall (K305) lets nothing in to a port a plain "net" program
# listens on without a rule: `netfilter in accept tcp port 2222` first
# (K305 review B4). Each test has its own disk, so the kept rule is
# this test's alone.
STEPS="$(keys 'netfilter in accept tcp port 2222') ret ~ $(keys 'sshd -h /hostkey -a /authorized_keys -n 2 &') ret see~~:sshd:,listening see~~:sshd:,2,connections,served ~"
NETDEV="user,id=n0,hostfwd=tcp:127.0.0.1:$port-:2222"
echo "Booting $ARCH with sshd, OpenSSH's ssh -tt using a terminal on it from this host (log: $LOG)..."
if [ "$ARCH" = aarch64 ]; then
    KEYS="$STEPS" QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -netdev $NETDEV -device virtio-net-device,netdev=n0" \
        "$SCRIPTS/aarch64-boot.sh" "$IMAGE" "$LOG" 900
else
    DISK="$DISK" SMP=2 KEYS="$STEPS" QEMU_ARGS="-netdev $NETDEV -device ${NIC:-virtio-net-pci},netdev=n0" \
        "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 300
fi
kill $peer 2>/dev/null
wait $peer 2>/dev/null

said() {
    grep -aEq "$1" "$LOG" || fail "$2"
}
[ -f "$WORK/done" ] || fail "this host's ssh did not finish its two connections"
said '^sshd: listening on port 2222; host key SHA256:' "sshd did not start"
code=$(cat "$WORK/pty.code" 2>/dev/null)
if [ "$code" != 0 ]; then
    why=$(grep -a '^\[sshpty-drive\] step' "$WORK/pty.out" | head -1)
    fail "ssh -tt: status $code: ${why:-see $WORK/pty.out}"
fi
said 'sshd: 10\.0\.2\.2: running a shell on a terminal' "sshd did not say it ran a shell on a terminal"
[ "$(cat "$WORK/script.code" 2>/dev/null)" = 5 ] || fail "ssh -T < script: status $(cat "$WORK/script.code" 2>/dev/null), not exit 5's ($(head -c 300 "$WORK/script.err"))"
[ "$(cat "$WORK/script.out")" = "one from sh" ] || fail "ssh -T < script: its output was not echo's: $(head -c 200 "$WORK/script.out")"
said 'sshd: 10\.0\.2\.2: running sh, its commands its input' "sshd did not say it ran sh for a shell with no terminal"
grep -aE 'sshd: .*(panicked|page fault)|"sshd" killed' "$LOG" | head -1 | grep -q . && fail "sshd failed: $(grep -aE 'sshd: .*(panicked|page fault)|"sshd" killed' "$LOG" | head -1)"
echo "sshpty: $ARCH: ssh -tt got TheTaaJ's shell on a terminal - its size (30 100, then 40 120 after a resize), the client's TERM, Ctrl+C, exit; ssh -T ran sh on its input (status 5)"
