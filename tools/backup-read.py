#!/usr/bin/env python3
"""backup-read.py - reads a TheTaaJ backup repository on any machine (K303,
backup-1), written from docs/design/backup.md's "The format" alone: the
proof that the format is portable, and a way to get files back without
TheTaaJ. Python 3 and its `cryptography` package (Argon2id, HKDF-SHA256,
ChaCha20-Poly1305); BLAKE2b is hashlib's; LZ4's block format is decoded
here.

  usage: backup-read.py REPO PASSWORD_FILE list
         backup-read.py REPO PASSWORD_FILE files BACKUP      a line per entry: path, kind, size, sha256, mode, link
         backup-read.py REPO PASSWORD_FILE restore BACKUP DEST
         backup-read.py REPO PASSWORD_FILE objects BACKUP PATH   the chunks of one file
         backup-read.py REPO PASSWORD_FILE verify

BACKUP: 4 or more hex digits of a backup's id, or "latest". The password
is the file's first line. Exit status 0, or 1 with what is wrong.
"""

import hashlib
import os
import stat
import struct
import sys

from cryptography.exceptions import InvalidTag
from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
from cryptography.hazmat.primitives.kdf.argon2 import Argon2id
from cryptography.hazmat.primitives.kdf.hkdf import HKDF

PLAIN_MAX = 16 << 20
KINDS = {"chunk": 1, "tree": 2, "list": 3, "snapshot": 4, "config": 5}


class Bad(Exception):
    pass


class R:
    def __init__(self, b):
        self.b, self.i = b, 0

    def take(self, n):
        if n < 0 or self.i + n > len(self.b):
            raise Bad("too short")
        p = self.b[self.i:self.i + n]
        self.i += n
        return p

    def u8(self):
        return self.take(1)[0]

    def u16(self):
        return struct.unpack("<H", self.take(2))[0]

    def u32(self):
        return struct.unpack("<I", self.take(4))[0]

    def u64(self):
        return struct.unpack("<Q", self.take(8))[0]

    def str16(self):
        return self.take(self.u16()).decode("utf-8")

    def bytes32(self, most):
        n = self.u32()
        if n > most:
            raise Bad("a value too long")
        return self.take(n)

    def end(self):
        if self.i != len(self.b):
            raise Bad("bytes left over")


def lz4_block(src, size):
    """LZ4's block format: sequences of literals and matches, exactly `size` out."""
    out = bytearray()
    i = 0
    while True:
        if i >= len(src):
            raise Bad("lz4: cut short")
        token = src[i]
        i += 1
        n = token >> 4
        if n == 15:
            while True:
                if i >= len(src):
                    raise Bad("lz4: cut short")
                b = src[i]
                i += 1
                n += b
                if b != 255:
                    break
        if i + n > len(src) or len(out) + n > size:
            raise Bad("lz4: literals past the end")
        out += src[i:i + n]
        i += n
        if i == len(src):
            break
        if i + 2 > len(src):
            raise Bad("lz4: cut short")
        offset = src[i] | src[i + 1] << 8
        i += 2
        if offset == 0 or offset > len(out):
            raise Bad("lz4: a bad offset")
        m = token & 15
        if m == 15:
            while True:
                if i >= len(src):
                    raise Bad("lz4: cut short")
                b = src[i]
                i += 1
                m += b
                if b != 255:
                    break
        m += 4
        if len(out) + m > size:
            raise Bad("lz4: a match past the end")
        start = len(out) - offset
        for k in range(m):
            out.append(out[start + k])
    if len(out) != size:
        raise Bad("lz4: not the size said")
    return bytes(out)


def hkdf(master, repo_id, info, n):
    return HKDF(algorithm=hashes.SHA256(), length=n, salt=repo_id, info=info).derive(master)


def valid_name(name):
    return 0 < len(name.encode()) <= 255 and name not in (".", "..") and "/" not in name and "\0" not in name


class Repo:
    def __init__(self, root, password):
        self.root = root
        self.damaged = []
        cfg = open(os.path.join(root, "config"), "rb").read()
        r = R(cfg)
        if r.take(8) != b"TAAJBKUP":
            raise Bad("config: not a TheTaaJ backup repository")
        if r.u32() != 1:
            raise Bad("config: a format version this reader does not know")
        self.id = r.take(16)
        master = None
        # The key files that can be ones, cheapest first, at most 8 tried
        # (as the format says: a hostile repository must not make opening
        # it take hours).
        candidates = []
        for name in sorted(n for n in os.listdir(os.path.join(root, "keys")) if not n.startswith(".t-")):
            b = open(os.path.join(root, "keys", name), "rb").read(137)
            if len(b) != 136 or b[:8] != b"TBKEY\0\0\0":
                continue
            version, kind = struct.unpack("<II", b[8:16])
            if version != 1 or kind != 1 or b[16:32] != self.id:
                continue
            memory, passes, lanes = struct.unpack("<III", b[32:44])
            if not (1 <= lanes <= 16 and 1 <= passes <= 64 and 8 * lanes <= memory <= 262144):
                continue
            candidates.append((memory * passes, name, b))
        candidates.sort()
        for _, _, b in candidates[:8]:
            memory, passes, lanes = struct.unpack("<III", b[32:44])
            salt, nonce, wrapped = b[44:76], b[76:88], b[88:136]
            kek = Argon2id(salt=salt, length=32, iterations=passes, lanes=lanes, memory_cost=memory).derive(password)
            try:
                master = ChaCha20Poly1305(kek).decrypt(nonce, wrapped, b[:76])
                break
            except InvalidTag:
                continue
        if master is None:
            raise Bad("the password opens no key file")
        self.ke = hkdf(master, self.id, b"taaj-backup 1 object key", 32)
        self.ki = hkdf(master, self.id, b"taaj-backup 1 id key", 32)
        body = self.open_bytes(cfg[28:], "config", None)
        self.config = body

    def open_bytes(self, b, kind, name):
        if len(b) < 76 or b[:4] != b"TBOB":
            raise Bad("not an object")
        if b[4] != KINDS[kind]:
            raise Bad("not a %s" % kind)
        codec = b[5]
        reserved, plain_n, stored_n = struct.unpack("<HII", b[6:16])
        oid = b[16:48]
        if reserved != 0 or plain_n > PLAIN_MAX or stored_n > PLAIN_MAX or len(b) != 76 + stored_n:
            raise Bad("a bad header")
        if codec not in (0, 1) or (codec == 0 and stored_n != plain_n) or (codec == 1 and not 1 <= stored_n < plain_n):
            raise Bad("a bad codec")
        try:
            stored = ChaCha20Poly1305(self.ke).decrypt(b[48:60], b[60:], b[:60])
        except InvalidTag:
            raise Bad("its tag does not match: damaged or changed")
        plain = stored if codec == 0 else lz4_block(stored, plain_n)
        h = hashlib.blake2b(bytes([KINDS[kind]]) + plain, digest_size=32, key=self.ki).digest()
        if h != oid or (name is not None and name != oid):
            raise Bad("its id is not its contents'")
        return plain

    def load(self, kind, oid):
        h = oid.hex()
        path = os.path.join(self.root, "data", h[:2], h[2:])
        if os.path.getsize(path) > PLAIN_MAX + 76:
            raise Bad("too big")
        return self.open_bytes(open(path, "rb").read(), kind, oid)

    def snapshots(self):
        """The backups that can be read; each that cannot is said, and
        the others still listed."""
        out = []
        for name in os.listdir(os.path.join(self.root, "snapshots")):
            if len(name) != 64:
                continue
            try:
                oid = bytes.fromhex(name)
                plain = self.open_bytes(open(os.path.join(self.root, "snapshots", name), "rb").read(PLAIN_MAX + 77), "snapshot", oid)
                out.append((oid, snapshot(plain)))
            except (Bad, ValueError, OSError, UnicodeDecodeError) as why:
                self.damaged.append("snapshots/%s: %s" % (name, why))
                print("backup-read: the backup %s cannot be read: %s" % (name[:12], why), file=sys.stderr)
        out.sort(key=lambda s: (s[1]["started"], s[0]))
        return out

    def find(self, prefix):
        snaps = self.snapshots()
        if prefix == "latest":
            if self.damaged:
                raise Bad("a backup cannot be read, and may be the newest: name the one you want by its id")
            if not snaps:
                raise Bad("no backups")
            return snaps[-1]
        found = [s for s in snaps if s[0].hex().startswith(prefix)]
        if len(found) != 1:
            raise Bad("no one backup's id starts with %s" % prefix)
        return found[0]

    def chunks(self, entry):
        if entry["form"] == 0:
            return entry["ids"]
        ids = []
        for lid in entry["ids"]:
            r = R(self.load("list", lid))
            n = r.u32()
            if n > 131072:
                raise Bad("a list too long")
            ids += [r.take(32) for _ in range(n)]
            r.end()
        return ids


def snapshot(plain):
    r = R(plain)
    if r.u32() != 1:
        raise Bad("a snapshot version this reader does not know")
    s = {"started": r.u64(), "finished": r.u64(), "tree": r.take(32), "source": r.str16(), "machine": r.str16(), "user": r.str16(), "consistent": r.u8()}
    s["files"], s["dirs"], s["links"], s["bytes"], s["new_bytes"], s["new_objects"] = [r.u64() for _ in range(6)]
    s["problems"] = [(r.str16(), r.str16()) for _ in range(r.u32())]
    s["excluded"] = [r.str16() for _ in range(r.u16())]
    s["parent"] = r.take(32)
    r.end()
    if s["consistent"] not in (0, 1):
        raise Bad("a bad consistent flag")
    return s


def tree(plain):
    r = R(plain)
    entries = []
    last = None
    for _ in range(r.u32()):
        e = {"name": r.str16()}
        if not valid_name(e["name"]):
            raise Bad("a name that is not one name: %r" % e["name"])
        if last is not None and e["name"].encode() <= last:
            raise Bad("names out of order")
        last = e["name"].encode()
        e["type"] = r.u8()
        e["mode"], e["owner"], e["group"] = r.u32(), r.u32(), r.u32()
        e["modified"], e["changed"], e["file"] = r.u64(), r.u64(), r.u64()
        if e["mode"] & ~0o7777:
            raise Bad("a bad mode")
        flags = r.u8()
        if flags & ~3:
            raise Bad("unknown flags")
        e["group_id"] = r.u64() if flags & 2 else None
        e["attributes"] = [(r.str16(), r.u32(), r.bytes32(65535)) for _ in range(r.u16())]
        for name, _, _ in e["attributes"]:
            if not 0 < len(name.encode()) <= 255 or "\0" in name:
                raise Bad("a bad attribute name")
        if e["type"] == 1:
            e["size"] = r.u64()
            e["form"] = r.u8()
            n = r.u32()
            if e["form"] not in (0, 1) or n * 32 > len(plain):
                raise Bad("a bad file entry")
            e["ids"] = [r.take(32) for _ in range(n)]
        elif e["type"] == 2:
            e["tree"] = r.take(32)
        elif e["type"] == 3:
            t = r.bytes32(4095)
            if not t or b"\0" in t:
                raise Bad("a bad link target")
            e["target"] = t.decode("utf-8")
        else:
            raise Bad("an unknown entry type")
        if flags and e["type"] != 1:
            raise Bad("flags on what is not a file")
        entries.append(e)
    r.end()
    return entries


def walk(repo, tid, path, depth=0, errors=None):
    """Every entry under tree `tid`. With `errors` (a list), a directory
    that cannot be read is added to it and left out; else it stops all."""
    if depth > 64:
        raise Bad("deeper than 64")
    try:
        entries = tree(repo.load("tree", tid))
    except (Bad, OSError, UnicodeDecodeError) as why:
        if errors is None:
            raise
        errors.append("%s: its directory cannot be read: %s" % (path or "/", why))
        return
    for e in entries:
        p = path + "/" + e["name"] if path else e["name"]
        yield p, e
        if e["type"] == 2:
            yield from walk(repo, e["tree"], p, depth + 1, errors)


def content(repo, e):
    out = hashlib.sha256()
    n = 0
    for cid in repo.chunks(e):
        c = repo.load("chunk", cid)
        out.update(c)
        n += len(c)
    if n != e["size"]:
        raise Bad("chunks hold %d bytes, the backup says %d" % (n, e["size"]))
    return out.hexdigest()


def main(argv):
    if len(argv) < 4:
        print(__doc__)
        return 2
    root, pwfile, command = argv[1], argv[2], argv[3]
    password = open(pwfile, "rb").read().split(b"\n")[0].rstrip(b"\r")
    repo = Repo(root, password)
    if command == "list":
        for oid, s in repo.snapshots():
            print("%s %s %d files %d bytes" % (oid.hex()[:12], s["source"], s["files"], s["bytes"]))
        return 0
    if command == "verify":
        bad = 0
        snaps = repo.snapshots()
        bad += len(repo.damaged)
        for oid, s in snaps:
            try:
                for p, e in walk(repo, s["tree"], ""):
                    if e["type"] == 1:
                        try:
                            content(repo, e)
                        except (Bad, OSError) as why:
                            print("DAMAGED %s: %s: %s" % (oid.hex()[:12], p, why))
                            bad += 1
            except (Bad, OSError, UnicodeDecodeError) as why:
                print("DAMAGED %s: a directory: %s" % (oid.hex()[:12], why))
                bad += 1
        print("verified" if not bad else "%d files damaged" % bad)
        return 1 if bad else 0
    if command == "files":
        oid, s = repo.find(argv[4])
        for p, e in walk(repo, s["tree"], ""):
            if e["type"] == 1:
                print("%s file %d %s %o" % (p, e["size"], content(repo, e), e["mode"]))
            elif e["type"] == 2:
                print("%s dir %o" % (p, e["mode"]))
            else:
                print("%s link %s" % (p, e["target"]))
        return 0
    if command == "objects":
        # The chunks of one file, as paths in the repository (the test
        # changes one on the disk).
        oid, s = repo.find(argv[4])
        for p, e in walk(repo, s["tree"], ""):
            if p == argv[5] and e["type"] == 1:
                for cid in repo.chunks(e):
                    print("data/%s/%s" % (cid.hex()[:2], cid.hex()[2:]))
        return 0
    if command == "restore":
        oid, s = repo.find(argv[4])
        dest = os.path.realpath(argv[5])
        os.makedirs(dest, exist_ok=False)
        # What cannot be restored is said and the rest restored; modes
        # without set-user and set-group bits (a restore, often run as
        # root, of a backup from elsewhere must not make setuid files);
        # exit status 1 if anything was not restored exactly.
        links, dirs, errors = [], [], []
        for p, e in walk(repo, s["tree"], "", errors=errors):
            where = os.path.join(dest, *p.split("/"))
            # Made only under dest, never through a link: links come last.
            if os.path.commonpath([dest, os.path.realpath(os.path.dirname(where))]) != dest:
                raise Bad("%s: would leave the destination" % p)
            if e["type"] == 2:
                os.mkdir(where, 0o700)
                dirs.append((where, e["mode"]))
            elif e["type"] == 3:
                links.append((e["target"], where))
            else:
                fd = os.open(where, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
                written = 0
                with os.fdopen(fd, "wb") as f:
                    try:
                        for cid in repo.chunks(e):
                            c = repo.load("chunk", cid)
                            if written + len(c) > e["size"]:
                                raise Bad("its chunks hold more than its size")
                            f.write(c)
                            written += len(c)
                    except (Bad, OSError) as why:
                        errors.append("%s: only its first %d bytes: %s" % (p, written, why))
                if written != e["size"] and not (errors and errors[-1].startswith(p + ":")):
                    errors.append("%s: its chunks hold %d bytes, the backup says %d" % (p, written, e["size"]))
                os.chmod(where, e["mode"] & 0o1777)
        for target, where in links:
            try:
                os.symlink(target, where)
            except OSError as why:
                errors.append("%s: the link not made: %s" % (where, why))
        for where, mode in reversed(dirs):
            os.chmod(where, mode & 0o1777)
        for why in errors:
            print("NOT RESTORED EXACTLY: %s" % why)
        print("restored into %s%s" % (dest, "" if not errors else "; %d not exactly" % len(errors)))
        return 1 if errors else 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv))
    except (Bad, OSError, UnicodeDecodeError) as why:
        print("backup-read: %s" % why)
        sys.exit(1)
