#!/usr/bin/env python3
"""Host test of tools/source-archive.py (k230-llvmpipe-1): crafted archives
- the good one, recompressed, and each kind it must refuse.

    python3 tools/source-archive-test.py
"""

import gzip
import io
import os
import subprocess
import sys
import tarfile
import tempfile

TOOL = os.path.join(os.path.dirname(os.path.abspath(__file__)), "source-archive.py")
failures = 0


def run(*args):
    r = subprocess.run([sys.executable, "-I", TOOL, *args], capture_output=True, text=True)
    return r.returncode, (r.stdout + r.stderr).strip()


def add(tar, name, data=None, kind=tarfile.REGTYPE, mode=0o644, link=""):
    info = tarfile.TarInfo(name)
    info.type = kind
    info.mode = mode
    info.linkname = link
    if data is not None:
        info.size = len(data)
        tar.addfile(info, io.BytesIO(data))
    else:
        tar.addfile(info)


def archive(path, extra=(), mode_flip=False, top="glslang-16.7.0", level=9):
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.PAX_FORMAT) as tar:
        add(tar, top + "/", kind=tarfile.DIRTYPE, mode=0o755)
        add(tar, top + "/CMakeLists.txt", b"project(x)\n", mode=0o755 if mode_flip else 0o644)
        add(tar, top + "/src/", kind=tarfile.DIRTYPE, mode=0o755)
        add(tar, top + "/src/a.c", b"int a;\n")
        for item in extra:
            add(tar, *item[0:1], **item[1])
    with open(path, "wb") as f:
        f.write(gzip.compress(raw.getvalue(), compresslevel=level, mtime=0))


def expect(what, ok, got):
    global failures
    print(("ok   " if ok else "FAIL ") + what + ": " + got.splitlines()[-1] if got else what)
    failures += not ok


with tempfile.TemporaryDirectory() as d:
    good = os.path.join(d, "good.tar.gz")
    archive(good)
    code, pin = run("hash", good)
    expect("the good archive hashed", code == 0 and len(pin) == 64, pin)
    other = os.path.join(d, "other.tar.gz")
    archive(other, level=1)
    code, out = run("hash", other)
    expect("recompressed: the same files' hash", code == 0 and out == pin, out)
    dest = os.path.join(d, "out")
    code, out = run("extract", other, dest, pin)
    extracted = sorted(os.path.relpath(os.path.join(r, f), dest) for r, _, fs in os.walk(dest) for f in fs)
    expect("recompressed: extracted, the top taken off",
           code == 0 and extracted == ["CMakeLists.txt", "src/a.c"], out + f" {extracted}")
    flip = os.path.join(d, "flip.tar.gz")
    archive(flip, mode_flip=True)
    code, out = run("extract", flip, os.path.join(d, "flip"), pin)
    expect("a mode flipped: refused", code != 0 and not os.path.exists(os.path.join(d, "flip", "CMakeLists.txt")), out)
    T = "glslang-16.7.0/"
    bad = {
        "a FIFO": [(T + "fifo", {"kind": tarfile.FIFOTYPE})],
        "a symbolic link": [(T + "link", {"kind": tarfile.SYMTYPE, "link": "../../etc/passwd"})],
        "a hard link": [(T + "hard", {"kind": tarfile.LNKTYPE, "link": T + "src/a.c"})],
        "a .. name": [(T + "../escape", {"data": b"x"})],
        "an absolute name": [("/tmp/escape", {"data": b"x"})],
        "a newline in a name": [(T + "a\nb", {"data": b"x"})],
        "two top-level directories": [("other/x", {"data": b"x"})],
        "a duplicate": [(T + "src/a.c", {"data": b"int b;\n"})],
        "a device": [(T + "dev", {"kind": tarfile.CHRTYPE})],
    }
    for what, extra in bad.items():
        path = os.path.join(d, "bad.tar.gz")
        archive(path, extra=extra)
        target = os.path.join(d, "bad-out")
        code, out = run("extract", path, target, pin)
        expect(what + ": refused", code != 0 and not os.path.exists(target), out)
    code, out = run("hash", os.path.join(d, "missing.tar.gz"))
    expect("not an archive: refused", code != 0, out)

sys.exit(1 if failures else 0)
