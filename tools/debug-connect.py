#!/usr/bin/env python3
"""debug-connect.py - the host's gdb or lldb to TheTaaJ's debugserver,
with the session's secret (debug-auth-1).

debugserver takes a connection only from its one allowed address, and
then only if its first 33 bytes are the session's secret - 32 lowercase
hexadecimal digits and a newline - which it wrote where its output was
sent, on the machine. Neither debugger sends such a line, so this script
stands between:

    tools/debug-connect.py [--secret-file FILE] --gdb HOST PORT [GDB-ARGUMENT ...] [--then GDB-ARGUMENT ...]
    tools/debug-connect.py [--secret-file FILE] --lldb HOST PORT [LLDB-ARGUMENT ...] [--then LLDB-ARGUMENT ...]

It reads the secret first - typed at the terminal, not echoed, or from
FILE (a regular file of the caller's, not a link, readable by nobody else:
mode 0600 or tighter) - then makes a directory only the caller may enter
(mode 0700) with a Unix socket in it, and starts the debugger with its
arguments, then the connection to that socket, then the arguments after
--then:

    gdb ... -ex 'target remote | debug-connect.py --forward SOCKET' ...
    lldb ... -o 'process connect -p gdb-remote unix-connect://SOCKET' ...

It takes one connection there; only then does it connect to debugserver
over TCP, send the secret, and copy both ways until either side ends - so
the debugger's loading of symbols never uses debugserver's ten seconds.
The socket and its directory are removed when the debugger ends.
$GDB and $LLDB, if set, name the debugger to run. There is
no TCP port on the host: one would let any local program in first.

Connect only while debugserver says it is waiting: once its session has
begun, or it has ended, its port is closed, and any program on the
machine could listen there in its place - the debugger would then talk
to that program. The secret only decides who may connect. The protocol is not encrypted:
across a real network anyone on the path can watch the session, or take
it over once the secret has been sent. Use a tunnel there.

    tools/debug-connect.py --self-test      the checks of this script
"""

import getpass
import os
import select
import shlex
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
import threading
import time

DIGITS = 32
HEX = set("0123456789abcdef")


class Refused(Exception):
    pass


def secret_from_text(text):
    """The secret's line to send, from what the person gave: 32 hex
    digits (any case, lowered), spaces around them trimmed."""
    digits = text.strip().lower()
    if len(digits) != DIGITS or not set(digits) <= HEX:
        raise Refused("the secret must be 32 hexadecimal digits")
    return (digits + "\n").encode("ascii")


def secret_from_file(path):
    """The secret in FILE: opened without following a link, and only a
    regular file of the caller's that nobody else may read or write."""
    try:
        descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | getattr(os, "O_CLOEXEC", 0))
    except OSError as error:
        raise Refused("%s: %s" % (path, error.strerror)) from None
    try:
        info = os.fstat(descriptor)
        if not stat.S_ISREG(info.st_mode):
            raise Refused("%s: not a regular file" % path)
        if info.st_uid != os.getuid():
            raise Refused("%s: not yours" % path)
        if info.st_mode & 0o077:
            raise Refused("%s: others may read or write it (mode %o): chmod 600" % (path, info.st_mode & 0o777))
        text = os.read(descriptor, 256).decode("ascii", "replace")
    finally:
        os.close(descriptor)
    return secret_from_text(text)


def secret_from_terminal():
    try:
        return secret_from_text(getpass.getpass("debugserver's secret for this session: "))
    except (EOFError, KeyboardInterrupt):
        raise Refused("no secret given") from None


def relay(one, other):
    """Copies both ways between two sockets until both sides have ended
    (one side's end passed on as the end of what the other is sent); a
    failure ends it at once."""
    pairs = {one: other, other: one}
    open_ = [one, other]
    while open_:
        ready, _, _ = select.select(open_, [], [])
        for source in ready:
            try:
                data = source.recv(65536)
            except OSError:
                return
            if not data:
                open_.remove(source)
                try:
                    pairs[source].shutdown(socket.SHUT_WR)
                except OSError:
                    return
                continue
            try:
                pairs[source].sendall(data)
            except OSError:
                return


def forward(path):
    """gdb's pipe target: this program's input and output to and from
    the socket at PATH. It knows no secret."""
    link = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    link.connect(path)
    stdin, stdout = sys.stdin.fileno(), sys.stdout.fileno()
    watched = [stdin, link]
    while True:
        ready, _, _ = select.select(watched, [], [])
        if stdin in ready:
            data = os.read(stdin, 65536)
            if data:
                link.sendall(data)
            else:
                # The debugger has no more to say: passed on, and what
                # is still coming read to its end.
                link.shutdown(socket.SHUT_WR)
                watched = [link]
        if link in ready:
            data = link.recv(65536)
            if not data:
                return 0
            while data:
                data = data[os.write(stdout, data):]


def debugger_command(kind, path, before, after):
    if kind == "gdb":
        # gdb runs its pipe target through the shell: every word quoted.
        target = "target remote | %s %s --forward %s" % (shlex.quote(sys.executable), shlex.quote(os.path.abspath(__file__)), shlex.quote(path))
        return [os.environ.get("GDB", "gdb")] + before + ["-ex", target] + after
    return [os.environ.get("LLDB", "lldb")] + before + ["-o", "process connect -p gdb-remote unix-connect://%s" % path] + after


def session(secret, host, port, command_for, stdin=None, stdout=None):
    """The debugger started on a fresh socket; its one connection joined
    to debugserver's, the secret sent first. The debugger's exit code."""
    directory = tempfile.mkdtemp(prefix="debug-connect-")
    os.chmod(directory, 0o700)
    path = os.path.join(directory, "link")
    # lldb's URL takes the path as it is: nothing in it may need quoting.
    if any(c.isspace() or c in "'\"\\%?#" for c in path):
        shutil.rmtree(directory, ignore_errors=True)
        raise Refused("the temporary directory's path %r has characters a URL or a debugger's command would take apart: set TMPDIR" % directory)
    listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    debugger = None
    try:
        listener.bind(path)
        listener.listen(1)
        debugger = subprocess.Popen(command_for(path), stdin=stdin, stdout=stdout)
        listener.settimeout(0.5)
        link = None
        while link is None:
            try:
                link, _ = listener.accept()
            except socket.timeout:
                if debugger.poll() is not None:
                    return debugger.returncode
        listener.close()
        link.settimeout(None)
        try:
            remote = socket.create_connection((host, port), timeout=30)
        except OSError as error:
            sys.stderr.write("debug-connect: %s:%d: %s\n" % (host, port, error.strerror or error))
            link.close()
            return debugger.wait()
        remote.settimeout(None)
        remote.sendall(secret)
        relay(link, remote)
        link.close()
        remote.close()
        return debugger.wait()
    finally:
        listener.close()
        if debugger is not None and debugger.poll() is None:
            try:
                debugger.wait(timeout=600)
            except subprocess.TimeoutExpired:
                debugger.kill()
        shutil.rmtree(directory, ignore_errors=True)


def self_test():
    failures = []
    os.environ.pop("GDB", None)
    os.environ.pop("LLDB", None)

    def check(good, what):
        print("%s: %s" % ("ok" if good else "FAILED", what))
        if not good:
            failures.append(what)

    def refused(function, *arguments):
        try:
            function(*arguments)
        except Refused:
            return True
        return False

    secret = "0123456789abcdef0123456789abcdef"
    with tempfile.TemporaryDirectory() as scratch:
        good = os.path.join(scratch, "good")
        with open(good, "w") as f:
            f.write(secret.upper() + "\n")
        os.chmod(good, 0o600)
        check(secret_from_file(good) == (secret + "\n").encode(), "a 0600 file of the caller's is read; upper case lowered")
        for mode in (0o640, 0o604, 0o620, 0o644):
            os.chmod(good, mode)
            check(refused(secret_from_file, good), "a file of mode %o is refused" % mode)
        os.chmod(good, 0o600)
        link = os.path.join(scratch, "link")
        os.symlink(good, link)
        check(refused(secret_from_file, link), "a symbolic link is refused")
        check(refused(secret_from_file, scratch), "a directory is refused")
        short = os.path.join(scratch, "short")
        with open(short, "w") as f:
            f.write(secret[:31])
        os.chmod(short, 0o600)
        check(refused(secret_from_file, short), "31 digits are refused")
        for text in (secret + "0", secret[:-1] + "g", ""):
            check(refused(secret_from_text, text), "%r is refused" % text)

        # The relay end to end, against a pretend debugserver: the secret
        # line first, the debugger's bytes after; the TCP connection made
        # only after the debugger's to the socket.
        server = socket.socket()
        server.bind(("127.0.0.1", 0))
        server.listen(1)
        port = server.getsockname()[1]
        seen = {}

        def pretend():
            connection, _ = server.accept()
            seen["accepted"] = time.monotonic()
            data = b""
            while len(data) < 33 + 5:
                more = connection.recv(100)
                if not more:
                    break
                data += more
            seen["data"] = data
            connection.sendall(b"world")
            connection.close()

        thread = threading.Thread(target=pretend, daemon=True)
        thread.start()
        marker = os.path.join(scratch, "connected-at")
        # The pretend debugger: waits a second, says when it connects,
        # sends "hello" through the forwarder and prints what comes back.
        code = (
            "import subprocess, sys, time\n"
            "time.sleep(1)\n"
            "open(sys.argv[1], 'w').write(repr(time.monotonic()))\n"
            "p = subprocess.run([sys.executable, sys.argv[2], '--forward', sys.argv[3]], input=b'hello', capture_output=True, timeout=20)\n"
            "sys.stdout.buffer.write(p.stdout)\n"
        )
        output = os.path.join(scratch, "output")
        paths = []

        def pretend_debugger(path):
            paths.append(path)
            return [sys.executable, "-c", code, marker, os.path.abspath(__file__), path]

        with open(output, "wb") as out:
            result = session((secret + "\n").encode(), "127.0.0.1", port, pretend_debugger, stdin=subprocess.DEVNULL, stdout=out)
        thread.join(5)
        with open(output, "rb") as f:
            answer = f.read()
        check(result == 0, "the pretend debugger ended well")
        check(seen.get("data") == (secret + "\nhello").encode(), "debugserver was sent the secret's line, then the debugger's bytes")
        check(answer == b"world", "debugserver's answer reached the debugger")
        connected = float(open(marker).read()) if os.path.exists(marker) else None
        check(connected is not None and seen.get("accepted", 0) >= connected, "the TCP connection was made only after the debugger's")
        check(len(paths) == 1 and not os.path.exists(os.path.dirname(paths[0])), "the socket's directory was removed")
        server.close()

        # The commands made for each debugger.
        gdb = debugger_command("gdb", "/x/link", ["-nx", "prog"], ["-x", "s"])
        check(gdb[:3] == ["gdb", "-nx", "prog"] and gdb[3] == "-ex" and gdb[4].startswith("target remote | ") and gdb[4].endswith("--forward /x/link") and gdb[5:] == ["-x", "s"], "gdb's command line")
        odd = debugger_command("gdb", "/a b/$(x);y", [], [])[2]
        check(shlex.split(odd[len("target remote | "):])[-1] == "/a b/$(x);y", "gdb's pipe command quotes the socket's path")
        lldb = debugger_command("lldb", "/x/link", ["prog"], ["-s", "f"])
        check(lldb == ["lldb", "prog", "-o", "process connect -p gdb-remote unix-connect:///x/link", "-s", "f"], "lldb's command line")
    print("debug-connect self-test: %s" % ("passed" if not failures else "%d FAILED" % len(failures)))
    return 0 if not failures else 1


def usage():
    sys.stderr.write("usage: debug-connect.py [--secret-file FILE] --gdb|--lldb HOST PORT [ARGUMENT ...] [--then ARGUMENT ...]\n"
                     "       debug-connect.py --self-test\n")
    return 2


def main(arguments):
    if arguments[:1] == ["--self-test"]:
        return self_test()
    if arguments[:1] == ["--forward"] and len(arguments) == 2:
        return forward(arguments[1])
    secret_file = None
    if arguments[:1] == ["--secret-file"] and len(arguments) >= 2:
        secret_file, arguments = arguments[1], arguments[2:]
    if len(arguments) < 3 or arguments[0] not in ("--gdb", "--lldb"):
        return usage()
    kind, host, port_text, rest = arguments[0][2:], arguments[1], arguments[2], arguments[3:]
    try:
        port = int(port_text)
        if not 0 < port < 65536:
            raise ValueError
    except ValueError:
        return usage()
    if "--then" in rest:
        at = rest.index("--then")
        before, after = rest[:at], rest[at + 1:]
    else:
        before, after = rest, []
    try:
        secret = secret_from_file(secret_file) if secret_file else secret_from_terminal()
    except Refused as why:
        sys.stderr.write("debug-connect: %s\n" % why)
        return 1
    try:
        return session(secret, host, port, lambda path: debugger_command(kind, path, before, after))
    except Refused as why:
        sys.stderr.write("debug-connect: %s\n" % why)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
