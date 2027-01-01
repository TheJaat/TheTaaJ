#!/bin/sh
# smb-server.sh - a Samba server of the tests' own (smb-1, K302): no
# root, on 127.0.0.1:PORT, its files, configuration, password database
# and logs all in DIR. For tools/smb-host-test.sh (the smb crate against
# it) and tools/smb-test.sh (TheTaaJ's smbfs against it, at 10.0.2.2).
#
#   usage: smb-server.sh DIR PORT PASSWORD
#
# Runs smbd in the foreground (the caller starts it in the background and
# kills it): the user is whoever runs it - smbd without root can serve
# only as itself - with PASSWORD. The shares:
#
#   share    DIR/share, read and write; encryption as the client asks
#   secret   the same directory, `smb encrypt = required`
#
# SMB 3.1.1 only (`server min protocol = SMB3_11`), signing mandatory, no
# guest (`map to guest = never`), no NetBIOS, no printers, no RPC.
#
# smbd is the host's, or SAMBA_ROOT's: Ubuntu's samba, samba-libs and
# their libraries unpacked there with dpkg-deb -x, no root needed (the
# smb-1 journal's testing note says how). Exit status 3 when there is no
# smbd: the callers pass their test over then.

set -eu
DIR=$1
PORT=$2
PASSWORD=$3

if [ -n "${SAMBA_ROOT:-}" ]; then
    SMBD=$SAMBA_ROOT/usr/sbin/smbd
    PDBEDIT=$SAMBA_ROOT/usr/bin/pdbedit
    LD_LIBRARY_PATH=$SAMBA_ROOT/usr/lib/x86_64-linux-gnu:$SAMBA_ROOT/usr/lib/x86_64-linux-gnu/samba${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}
    export LD_LIBRARY_PATH
else
    SMBD=$(command -v smbd || echo /usr/sbin/smbd)
    PDBEDIT=$(command -v pdbedit || echo /usr/bin/pdbedit)
fi
[ -x "$SMBD" ] && [ -x "$PDBEDIT" ] || { echo "smb-server: no smbd (SAMBA_ROOT names an unpacked Samba)" >&2; exit 3; }

DIR=$(cd "$DIR" && pwd)
mkdir -p "$DIR/private" "$DIR/lock" "$DIR/state" "$DIR/cache" "$DIR/pid" "$DIR/log" "$DIR/ncalrpc" "$DIR/share"
cat > "$DIR/smb.conf" <<EOF
[global]
  smb ports = $PORT
  bind interfaces only = yes
  interfaces = 127.0.0.1
  disable netbios = yes
  server role = standalone server
  private dir = $DIR/private
  lock directory = $DIR/lock
  state directory = $DIR/state
  cache directory = $DIR/cache
  pid directory = $DIR/pid
  ncalrpc dir = $DIR/ncalrpc
  binddns dir = $DIR/private
  log file = $DIR/log/log.%m
  log level = 1
  passdb backend = tdbsam:$DIR/private/passdb.tdb
  server min protocol = SMB3_11
  server signing = mandatory
  map to guest = never
  load printers = no
  printing = bsd
  printcap name = /dev/null
  disable spoolss = yes
  rpc_server:default = disabled
  usershare path =
[share]
  path = $DIR/share
  read only = no
[secret]
  path = $DIR/share
  read only = no
  smb encrypt = required
EOF
printf '%s\n%s\n' "$PASSWORD" "$PASSWORD" | "$PDBEDIT" --configfile="$DIR/smb.conf" -a -u "$(id -un)" -t > /dev/null
# A process group of its own (no --no-process-group): smbd ends its group
# when it is told to stop, and in the caller's group that was the caller
# - the test script itself (the smb-1 journal's Bug 5).
exec "$SMBD" --configfile="$DIR/smb.conf" --foreground --debug-stdout -d1
