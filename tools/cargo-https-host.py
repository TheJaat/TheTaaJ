#!/usr/bin/env python3
"""cargo-https-host.py - a crate registry over HTTPS on this host, as
crates.io serves its sparse index and crates (K261, k261-tls-1): what
tools/cargo-https-test.sh's cargo fetches from, on the host or on
TheTaaJ, without the internet.

    usage: cargo-https-host.py PORTFILE LOG CERT KEY REGISTRY [GITROOT]

REGISTRY is a local registry tools/cargo-mirror.py made (REGISTRY/index/
and REGISTRY/NAME-VERSION.crate). Listens on 127.0.0.1 (QEMU's user
network gives it to the machine as 10.0.2.2), HTTPS only, TLS 1.3 only,
with CERT (PEM: the leaf the test made, for index.taaj.test and
static.taaj.test) and KEY. Writes its port to PORTFILE, and to LOG a line
a request, "METHOD TARGET HOST STATUS", and for a handshake that failed
"TLS-FAILED REASON" (OpenSSL's words: the client's alert), also when
the alert ended a connection after the handshake but before a request. Keeps
connections open as HTTP/1.1 does, as crates.io does. Runs until killed.

    /config.json              {"dl": "https://static.taaj.test:PORT/crates"}
                              for a request to index.taaj.test, else the
                              name asked (cargo then asks
                              /crates/NAME/VERSION/download)
    /crates/NAME/VER/download REGISTRY/NAME-VER.crate
    /PATH                     REGISTRY/index/PATH: a crate's index file
                              (1/a, 2/ab, 3/a/abc, ab/cd/abcd...), 404 when
                              there is none - cargo's "no such crate"
    POST /echo                "LENGTH SHA256" of the body sent
    POST /echo-slow           the same, read 4 KiB at a time with a pause
    /until-close, /cut-short  a body with no length, ended by closing the
                              connection: with close_notify first, or
                              without it
    /git/REPO.git/...         with GITROOT (k261-rest-1): the bare
                              repositories under it, by the host's own
                              `git http-backend` (smart HTTP, fetching
                              only) - cargo's git dependencies
    /gitredir/REST            with GITROOT: 301 to http://HOST:PLAIN/git/
                              REST - clear text, which an https fetch
                              must refuse to follow; PLAIN is a second,
                              unencrypted server of the same
                              repositories (its port in PORTFILE.plain),
                              which logs each request as "PLAIN ..."
"""

import json
import os
import re
import ssl
import subprocess
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORTFILE, LOG, CERT, KEY, REGISTRY = sys.argv[1:6]
GITROOT = sys.argv[6] if len(sys.argv) > 6 else None
lock = threading.Lock()
port = 0
plain_port = 0


def log(line):
    with lock, open(LOG, "a") as f:
        f.write(line + "\n")


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def send(self, status, body, kind):
        log(f"{self.command} {self.path} {self.headers.get('Host', '-')} {status}")
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def git(self, mark=""):
        """A request under /git/, answered by `git http-backend` (a CGI
        program) over GITROOT; pushes are not served (http.receivepack
        unset)."""
        path, _, query = self.path[len("/git"):].partition("?")
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(length) if length else b""
        env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "GIT_PROJECT_ROOT": GITROOT,
            "GIT_HTTP_EXPORT_ALL": "1",
            "REQUEST_METHOD": self.command,
            "PATH_INFO": path,
            "QUERY_STRING": query,
            "CONTENT_TYPE": self.headers.get("Content-Type", ""),
            "CONTENT_LENGTH": str(len(body)),
            "REMOTE_ADDR": self.client_address[0],
            "SERVER_PROTOCOL": "HTTP/1.1",
            "GATEWAY_INTERFACE": "CGI/1.1",
        }
        if self.headers.get("Git-Protocol"):
            env["GIT_PROTOCOL"] = self.headers["Git-Protocol"]
        done = subprocess.run(["git", "http-backend"], input=body, env=env, capture_output=True)
        head, sep, out = done.stdout.partition(b"\r\n\r\n")
        if not sep:
            head, sep, out = done.stdout.partition(b"\n\n")
        status = 200
        headers = []
        for line in head.decode("latin-1").splitlines():
            name, _, value = line.partition(":")
            if name.lower() == "status":
                status = int(value.split()[0])
            elif name:
                headers.append((name, value.strip()))
        log(f"{mark}{self.command} {self.path} {self.headers.get('Host', '-')} {status}")
        self.send_response(status)
        for name, value in headers:
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    def do_GET(self):
        self.connection.served = True
        path = self.path.split("?", 1)[0]
        if GITROOT and path.startswith("/git/") and ".." not in path:
            return self.git()
        if GITROOT and path.startswith("/gitredir/"):
            host = self.headers.get("Host", "127.0.0.1").rsplit(":", 1)[0]
            log(f"{self.command} {self.path} {self.headers.get('Host', '-')} 301")
            self.send_response(301)
            self.send_header("Location", f"http://{host}:{plain_port}/git/{self.path[len('/gitredir/'):]}")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        try:
            if path == "/config.json":
                # The downloads from static.NAME for an index at
                # index.NAME, as crates.io's; else from the same name.
                host = (self.headers.get("Host") or f"127.0.0.1:{port}").rsplit(":", 1)[0]
                if host.startswith("index."):
                    host = "static." + host[len("index."):]
                body = json.dumps({"dl": f"https://{host}:{port}/crates", "api": None}).encode()
                self.send(200, body, "application/json")
                return
            if path in ("/until-close", "/cut-short"):
                # A body with no length, ended by the close
                # (tools/curl-taaj-tls-test.sh): with TLS's close_notify
                # first, or (/cut-short) the TCP connection closed
                # without it - what a truncation attack looks like.
                log(f"GET {path} {self.headers.get('Host', '-')} 200")
                self.send_response(200)
                self.send_header("Content-Type", "text/plain")
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(b"part of a body, ended by the close\n" * 100)
                self.wfile.flush()
                self.close_connection = True
                if path == "/until-close":
                    self.connection.settimeout(2)
                    try:
                        self.connection.unwrap()
                    except (ssl.SSLError, OSError):
                        pass
                return
            m = re.fullmatch(r"/crates/([A-Za-z0-9_-]+)/([0-9A-Za-z.+-]+)/download", path)
            if m:
                file = os.path.join(REGISTRY, f"{m.group(1)}-{m.group(2)}.crate")
                kind = "application/gzip"
            elif re.fullmatch(r"/[a-z0-9_/-]+", path) and ".." not in path:
                file = os.path.join(REGISTRY, "index", path[1:])
                kind = "text/plain"
            else:
                file = None
            if file and os.path.isfile(file):
                with open(file, "rb") as f:
                    self.send(200, f.read(), kind)
            else:
                self.send(404, b"not here\n", "text/plain")
        except (BrokenPipeError, ConnectionResetError):
            pass

    def do_POST(self):
        # /echo (tools/curl-taaj-tls-test.sh): the body's length and
        # sha256, so that a client's sending is checked too.
        self.connection.served = True
        if GITROOT and self.path.startswith("/git/") and ".." not in self.path:
            return self.git()
        import hashlib
        length = int(self.headers.get("Content-Length") or 0)
        if self.path == "/echo-slow":
            # Read slowly, so that the client's sends block.
            body = b""
            while len(body) < length:
                piece = self.rfile.read(min(4096, length - len(body)))
                if not piece:
                    break
                body += piece
                time.sleep(0.002)
        else:
            body = self.rfile.read(length)
        self.send(200, f"{len(body)} {hashlib.sha256(body).hexdigest()}\n".encode(), "text/plain")


class Plain(BaseHTTPRequestHandler):
    """The unencrypted server of /git/ (GITROOT): what an https fetch
    redirected to clear text would reach."""
    protocol_version = "HTTP/1.1"
    git = Handler.git

    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path.startswith("/git/") and ".." not in self.path:
            return self.git("PLAIN ")
        log(f"PLAIN {self.command} {self.path} 404")
        self.send_response(404)
        self.send_header("Content-Length", "0")
        self.end_headers()

    do_POST = do_GET


class Secure(ThreadingHTTPServer):
    """Each connection's handshake in its own thread, a failed one logged
    with OpenSSL's reason."""
    daemon_threads = True

    def __init__(self, address, handler, context):
        super().__init__(address, handler)
        self.context = context

    def finish_request(self, request, client_address):
        try:
            request = self.context.wrap_socket(request, server_side=True)
        except (ssl.SSLError, OSError) as error:
            log(f"TLS-FAILED {getattr(error, 'reason', None) or error}")
            request.close()
            return
        try:
            super().finish_request(request, client_address)
        except (ssl.SSLError, OSError) as error:
            # In TLS 1.3 the client checks the certificate after the
            # server's side of the handshake: its alert comes at the
            # first read. Logged when it ended a connection that served
            # nothing.
            if not getattr(request, "served", False):
                log(f"TLS-FAILED {getattr(error, 'reason', None) or error}")
        finally:
            try:
                request.close()
            except OSError:
                pass


context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.minimum_version = ssl.TLSVersion.TLSv1_3
context.load_cert_chain(CERT, KEY)
secure = Secure(("127.0.0.1", 0), Handler, context)
port = secure.server_address[1]
if GITROOT:
    plain = ThreadingHTTPServer(("127.0.0.1", 0), Plain)
    plain.daemon_threads = True
    plain_port = plain.server_address[1]
    threading.Thread(target=plain.serve_forever, daemon=True).start()
    with open(PORTFILE + ".plain", "w") as f:
        f.write(f"{plain_port}\n")
with open(PORTFILE + ".part", "w") as f:
    f.write(f"{port}\n")
os.replace(PORTFILE + ".part", PORTFILE)
secure.serve_forever()
