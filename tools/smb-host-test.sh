#!/bin/sh
# smb-host-test.sh - the smb crate against a real Samba on this host
# (smb-1, K302): `cargo test` with SMB_TEST_SERVER set, so its
# a_real_server test runs - written, read back, listed, renamed and
# removed over AES-256-GCM and AES-128-GCM with GMAC signing, a wrong
# password refused, a missing share refused, the encrypted-only share.
#
#   usage: smb-host-test.sh SCRATCH
#
# SCRATCH is a directory of the test's own (Samba's files and logs);
# it is deleted first. Passed over, and said so, when there is no smbd
# (tools/smb-server.sh; SAMBA_ROOT names an unpacked one).

set -u
SCRATCH=${1:?usage: smb-host-test.sh SCRATCH}
HERE=$(cd "$(dirname "$0")" && pwd)
rm -rf "$SCRATCH"
mkdir -p "$SCRATCH"
PORT=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
PASSWORD="host-test-$(od -An -N6 -tx1 /dev/urandom | tr -d ' \n')"
"$HERE/smb-server.sh" "$SCRATCH" "$PORT" "$PASSWORD" > "$SCRATCH/smbd.log" 2>&1 &
SERVER=$!
trap 'kill $SERVER 2>/dev/null' EXIT INT TERM
ticks=0
until python3 -I -c 'import socket, sys; socket.create_connection(("127.0.0.1", int(sys.argv[1])), 1)' "$PORT" 2>/dev/null; do
    if ! kill -0 $SERVER 2>/dev/null; then
        wait $SERVER
        [ $? -eq 3 ] && { echo "smb-host-test: no smbd here: passed over"; exit 0; }
        cat "$SCRATCH/smbd.log"
        echo "FAIL: smbd did not start"
        exit 1
    fi
    ticks=$((ticks + 1))
    [ $ticks -lt 100 ] || { cat "$SCRATCH/smbd.log"; echo "FAIL: smbd did not listen on $PORT"; exit 1; }
    sleep 0.1
done
cd "$HERE/../smb" || exit 1
SMB_TEST_SERVER=127.0.0.1:$PORT SMB_TEST_SHARE=share SMB_TEST_ENCRYPTED=secret SMB_TEST_USER=$(id -un) SMB_TEST_PASSWORD=$PASSWORD \
    cargo test --release a_real_server -- --nocapture 2>&1 | tee "$SCRATCH/cargo.log" | grep -E 'real server:|test result|panicked|FAILED'
grep -q 'test result: ok. 1 passed' "$SCRATCH/cargo.log" || { echo "FAIL: the smb crate against Samba (log: $SCRATCH/cargo.log)"; exit 1; }
echo "smb-host-test passed: the smb crate against Samba ($(grep -m1 -o "smbd version [^ ]*" "$SCRATCH/smbd.log")) on 127.0.0.1:$PORT"
