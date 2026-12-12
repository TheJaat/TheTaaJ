#!/usr/bin/env python3
"""Known answers for the ssh crate (tests/vectors.rs), made from RFC 4253,
RFC 8731, RFC 5647 and OpenSSH's PROTOCOL.chacha20poly1305 with Python's
`cryptography` (OpenSSL underneath) - no code shared with the crate, so
that the two agreeing means each read the documents the same way.

    python3 -I make-vectors.py > vectors.txt

Fixed inputs, so the output is the same each time (Ed25519 signatures
are deterministic). Not here: mlkem768x25519-sha256 (no ML-KEM in this
`cryptography`); the hybrid is checked against sshd (tests/openssh.rs).
"""

import hashlib
import struct

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric import ed25519, x25519
from cryptography.hazmat.primitives.ciphers import Cipher, algorithms
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
from cryptography.hazmat.primitives.poly1305 import Poly1305

RAW = serialization.Encoding.Raw, serialization.PublicFormat.Raw


def u32(n):
    return struct.pack(">I", n)


def string(b):
    return u32(len(b)) + b


def mpint(b):
    b = b.lstrip(b"\0")
    if b and b[0] & 0x80:
        b = b"\0" + b
    return string(b)


def out(name, value):
    print(f"{name} {value.hex()}")


client_secret = bytes(range(32))
server_secret = bytes(range(32, 64))
host_seed = bytes(range(64, 96))
client_version = b"SSH-2.0-TheTaaJ_1"
server_version = b"SSH-2.0-OpenSSH_10.2"
client_init = b"\x14" + bytes(16) + b"client's KEXINIT, any bytes will do"
server_init = b"\x14" + bytes(range(16)) + b"server's KEXINIT"

q_c = x25519.X25519PrivateKey.from_private_bytes(client_secret).public_key().public_bytes(*RAW)
server_key = x25519.X25519PrivateKey.from_private_bytes(server_secret)
q_s = server_key.public_key().public_bytes(*RAW)
shared = server_key.exchange(x25519.X25519PublicKey.from_public_bytes(q_c))
k = mpint(shared)  # RFC 8731 3.1: the 32 bytes as a big-endian number

host = ed25519.Ed25519PrivateKey.from_private_bytes(host_seed)
host_public = host.public_key().public_bytes(*RAW)
host_blob = string(b"ssh-ed25519") + string(host_public)

h = hashlib.sha256(
    string(client_version) + string(server_version) + string(client_init) + string(server_init)
    + string(host_blob) + string(q_c) + string(q_s) + k
).digest()
signature = string(b"ssh-ed25519") + string(host.sign(h))


def derive(letter, length, session_id=h):
    # RFC 4253 7.2: K1 = HASH(K || H || X || session_id), Kn = HASH(K || H || K1 || ... || Kn-1)
    material = hashlib.sha256(k + h + letter + session_id).digest()
    while len(material) < length:
        material += hashlib.sha256(k + h + material).digest()
    return material[:length]


out("client_secret", client_secret)
out("server_secret", server_secret)
out("client_version", client_version)
out("server_version", server_version)
out("client_init", client_init)
out("server_init", server_init)
out("q_c", q_c)
out("q_s", q_s)
out("k", k)
out("host_blob", host_blob)
out("h", h)
out("signature", signature)
for letter in b"ABCDEF":
    out(f"key_{chr(letter)}", derive(bytes([letter]), 100))
# After a second exchange the session id is still the first H (7.2):
# here a made-up earlier one.
earlier = hashlib.sha256(b"an earlier exchange").digest()
out("earlier_session_id", earlier)
out("key_C_later", derive(b"C", 64, earlier))


def packet(payload, padding):
    return u32(1 + len(payload) + len(padding)) + bytes([len(padding)]) + payload + padding


def chacha_djb(key, sequence, counter, data):
    # OpenSSL's 16-byte ChaCha20 IV is the state's last four words: here a
    # 64-bit counter and the 64-bit sequence number, as Bernstein's has them.
    nonce = struct.pack("<Q", counter) + struct.pack(">Q", sequence)
    return Cipher(algorithms.ChaCha20(key, nonce), mode=None).encryptor().update(data)


# chacha20-poly1305@openssh.com: K_2 the first 32 bytes, K_1 the last 32.
chacha_key = derive(b"C", 64)
main, header = chacha_key[:32], chacha_key[32:]
payload = b"\x05" + string(b"ssh-userauth")  # SERVICE_REQUEST
padding = bytes(range(0xa0, 0xa0 + 8 - (1 + len(payload)) % 8 + (8 if 8 - (1 + len(payload)) % 8 < 4 else 0)))
plain = packet(payload, padding)
assert (len(plain) - 4) % 8 == 0
sequence = 3
sealed = chacha_djb(header, sequence, 0, plain[:4]) + chacha_djb(main, sequence, 1, plain[4:])
poly_key = chacha_djb(main, sequence, 0, bytes(32))
tag = Poly1305.generate_tag(poly_key, sealed)
out("chacha_payload", payload)
out("chacha_sequence", u32(sequence))
out("chacha_packet", sealed + tag)

# aes256-gcm@openssh.com: the length the additional data; two packets, the
# IV's last 8 bytes counting (RFC 5647 7.1).
gcm_key, gcm_iv = derive(b"D", 32), derive(b"B", 12)
packets = b""
for n, payload in enumerate([b"\x02" + string(b"first"), b"\x02" + string(b"second, a little longer")]):
    pad = 16 - (1 + len(payload)) % 16
    if pad < 4:
        pad += 16
    plain = packet(payload, bytes([0x50 + n]) * pad)
    nonce = gcm_iv[:4] + struct.pack(">Q", int.from_bytes(gcm_iv[4:], "big") + n)
    packets += plain[:4] + AESGCM(gcm_key).encrypt(nonce, plain[4:], plain[:4])
    out(f"gcm_payload_{n}", payload)
out("gcm_packets", packets)
