#!/usr/bin/env python3
"""vectors.py WYCHEPROOF_DIR - the crypto crate's test vectors (K176),
written to crypto/tests/vectors/ as one test a line, hex fields
separated by spaces, "-" for an empty one.

Two kinds:
  - wycheproof-*.txt: Google's Wycheproof cases (github.com/C2SP/
    wycheproof, testvectors_v1/, Apache 2.0), converted from their JSON.
    Each line ends with its result: valid, invalid or acceptable.
  - host-*.txt: made here, with Python's hashlib and the `cryptography`
    package (OpenSSL underneath): what an audited implementation says
    for the same inputs. Deterministic: the inputs come from a seeded
    generator, so running this again gives the same files.

`vectors.py --signatures WYCHEPROOF_DIR` makes only the signature files
(it needs only Wycheproof's ecdsa_secp256r1_sha256_test,
ecdsa_secp384r1_sha384_test,
rsa_signature_2048_sha256_test and rsa_pss_2048_sha256_mgf1_32_test).

`vectors.py --signing` makes only host-ecdsa-sign.txt (it needs no files).

`vectors.py --ecdh DIR` makes only the ECDH files (and the SEC 1 one), from NIST's
KAS_ECC_CDH_PrimitiveTest.txt and Wycheproof's
ecdh_secp256r1_ecpoint_test.json in DIR.

`vectors.py --mldsa DIR` makes only the ML-DSA-65 files (mldsa-1):
NIST's ACVP-Server ML-DSA-keyGen-FIPS204, ML-DSA-sigGen-FIPS204 and
ML-DSA-sigVer-FIPS204 (internalProjection.json, saved in DIR under those
names, with .json), and Wycheproof's mldsa_65_sign_noseed_test,
mldsa_65_sign_seed_test and mldsa_65_verify_test.

`vectors.py --mlkem DIR` makes only the ML-KEM-768 and SHA-3 files
(mlkem-1): from NIST's ACVP-Server (gen-val/json-files/, public domain),
ML-KEM-keyGen-FIPS203/internalProjection.json and
ML-KEM-encapDecap-FIPS203/internalProjection.json saved in DIR as
ML-KEM-keyGen-FIPS203.json and ML-KEM-encapDecap-FIPS203.json; and
Wycheproof's mlkem_768_test, mlkem_768_encaps_test,
mlkem_768_keygen_seed_test and mlkem_768_semi_expanded_decaps_test. Where
an output is long and not an input (Wycheproof's keys and ciphertexts
made from seeds) a line holds its SHA-256 instead, "#" before it - the
tests hash what they make; NIST's are whole.

`vectors.py --blake2 DIR` makes only blake2s-kat.txt (k180-2): the
BLAKE2 project's own known answers, testvectors/blake2s-kat.txt from
github.com/BLAKE2/BLAKE2 (CC0; commit eec32b71, SHA-256 a915b96f...2418)
saved in DIR. Each of its 256 cases keys with 00 01 .. 1f and hashes 00
01 .. of length 0 to 255; this checks that every case is so and writes
the length and the hash a line, a sixth of the original's size.

Run it again only to change the vectors; the tests read the files.
"""

import hashlib
import json
import os
import random
import sys

from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric import ed25519, x25519
from cryptography.hazmat.primitives.ciphers.aead import AESGCM, ChaCha20Poly1305
from cryptography.hazmat.primitives.kdf.argon2 import Argon2id
from cryptography.hazmat.primitives.kdf.hkdf import HKDF
from cryptography.hazmat.primitives import hmac as chmac
from cryptography.hazmat.primitives import serialization

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "tests", "vectors")


def h(data):
    return data.hex() if data else "-"


def write(name, lines):
    with open(os.path.join(OUT, name), "w") as out:
        out.write("".join(line + "\n" for line in lines))
    print(f"{name}: {len(lines)} tests")


def wycheproof(directory):
    def load(name):
        with open(os.path.join(directory, name + ".json")) as f:
            return json.load(f)

    def hx(text):
        return text if text else "-"

    for name, out in [("hmac_sha256_test", "wycheproof-hmac-sha256.txt"), ("hmac_sha512_test", "wycheproof-hmac-sha512.txt")]:
        lines = []
        for group in load(name)["testGroups"]:
            for t in group["tests"]:
                lines.append(f"{group['tagSize']} {hx(t['key'])} {hx(t['msg'])} {hx(t['tag'])} {t['result']}")
        write(out, lines)
    for name, out in [("hkdf_sha256_test", "wycheproof-hkdf-sha256.txt"), ("hkdf_sha512_test", "wycheproof-hkdf-sha512.txt")]:
        lines = []
        for group in load(name)["testGroups"]:
            for t in group["tests"]:
                lines.append(f"{hx(t['ikm'])} {hx(t['salt'])} {hx(t['info'])} {t['size']} {hx(t['okm'])} {t['result']}")
        write(out, lines)
    for name, out in [("chacha20_poly1305_test", "wycheproof-chacha20-poly1305.txt"), ("aes_gcm_test", "wycheproof-aes-gcm.txt")]:
        lines = []
        for group in load(name)["testGroups"]:
            for t in group["tests"]:
                lines.append(f"{hx(t['key'])} {hx(t['iv'])} {hx(t['aad'])} {hx(t['msg'])} {hx(t['ct'])} {hx(t['tag'])} {t['result']}")
        write(out, lines)
    lines = []
    for group in load("x25519_test")["testGroups"]:
        for t in group["tests"]:
            flags = ",".join(t["flags"]) or "-"
            lines.append(f"{t['public']} {t['private']} {t['shared']} {t['result']} {flags}")
    write("wycheproof-x25519.txt", lines)
    lines = []
    for group in load("ed25519_test")["testGroups"]:
        for t in group["tests"]:
            flags = ",".join(t["flags"]) or "-"
            lines.append(f"{group['publicKey']['pk']} {hx(t['msg'])} {hx(t['sig'])} {t['result']} {flags}")
    write("wycheproof-ed25519.txt", lines)


def host():
    rng = random.Random(176)

    def data(n):
        return bytes(rng.getrandbits(8) for _ in range(n))

    # SHA-2: every length around the block and padding edges, and more.
    lengths = sorted(set(list(range(0, 260)) + [300, 511, 512, 513, 1000, 4096]))
    lines = []
    for n in lengths:
        msg = data(n)
        lines.append(f"sha256 {h(msg)} {hashlib.sha256(msg).hexdigest()}")
        lines.append(f"sha512 {h(msg)} {hashlib.sha512(msg).hexdigest()}")
    write("host-sha2.txt", lines)

    # BLAKE2b and BLAKE2s: lengths, keys, and every output size.
    lines = []
    for n in [0, 1, 3, 63, 64, 65, 127, 128, 129, 255, 256, 257, 1000]:
        for out in [1, 16, 20, 31, 32]:
            for keylen in [0, 1, 16, 32]:
                msg, key = data(n), data(keylen)
                lines.append(f"s {out} {h(key)} {h(msg)} {hashlib.blake2s(msg, digest_size=out, key=key).hexdigest()}")
        for out in [1, 20, 32, 48, 63, 64]:
            for keylen in [0, 1, 32, 64]:
                msg, key = data(n), data(keylen)
                lines.append(f"b {out} {h(key)} {h(msg)} {hashlib.blake2b(msg, digest_size=out, key=key).hexdigest()}")
    write("host-blake2.txt", lines)

    # HMAC and HKDF, with keys longer than a block.
    lines = []
    for algorithm, name in [(hashes.SHA256(), "sha256"), (hashes.SHA512(), "sha512")]:
        for keylen in [0, 1, 32, 63, 64, 65, 127, 128, 129, 200]:
            key, msg = data(keylen), data(rng.randrange(0, 300))
            mac = chmac.HMAC(key, algorithm)
            mac.update(msg)
            lines.append(f"hmac-{name} {h(key)} {h(msg)} {h(mac.finalize())}")
        for size in [1, 32, 42, 64, 100, 255]:
            ikm, salt, info = data(22), data(rng.randrange(0, 80)), data(rng.randrange(0, 40))
            okm = HKDF(algorithm=algorithm, length=size, salt=salt or None, info=info).derive(ikm)
            lines.append(f"hkdf-{name} {h(ikm)} {h(salt)} {h(info)} {h(okm)}")
    write("host-hmac-hkdf.txt", lines)

    # The AEADs at lengths a test of 16-byte blocks could get wrong.
    lines = []
    for n in [0, 1, 15, 16, 17, 63, 64, 65, 255, 256, 1000]:
        for aadlen in [0, 1, 16, 33]:
            key, nonce, aad, msg = data(32), data(12), data(aadlen), data(n)
            sealed = ChaCha20Poly1305(key).encrypt(nonce, msg, aad or None)
            lines.append(f"chacha20-poly1305 {h(key)} {h(nonce)} {h(aad)} {h(msg)} {h(sealed[:-16])} {h(sealed[-16:])}")
            for keylen in [16, 24, 32]:
                key = data(keylen)
                sealed = AESGCM(key).encrypt(nonce, msg, aad or None)
                lines.append(f"aes-gcm {h(key)} {h(nonce)} {h(aad)} {h(msg)} {h(sealed[:-16])} {h(sealed[-16:])}")
    write("host-aead.txt", lines)

    # X25519 and Ed25519: keys from seeds, shared secrets, signatures.
    raw = serialization.Encoding.Raw
    lines = []
    for _ in range(40):
        a, b = data(32), data(32)
        pa = x25519.X25519PrivateKey.from_private_bytes(a)
        pb = x25519.X25519PrivateKey.from_private_bytes(b)
        public_b = pb.public_key().public_bytes(raw, serialization.PublicFormat.Raw)
        public_a = pa.public_key().public_bytes(raw, serialization.PublicFormat.Raw)
        lines.append(f"x25519 {h(a)} {h(public_a)} {h(public_b)} {h(pa.exchange(pb.public_key()))}")
    for n in [0, 1, 32, 64, 100, 1023]:
        for _ in range(4):
            seed, msg = data(32), data(n)
            key = ed25519.Ed25519PrivateKey.from_private_bytes(seed)
            public = key.public_key().public_bytes(raw, serialization.PublicFormat.Raw)
            lines.append(f"ed25519 {h(seed)} {h(public)} {h(msg)} {h(key.sign(msg))}")
    write("host-25519.txt", lines)

    # Argon2id: passes, memory, lanes, lengths, and the secret and the
    # associated data.
    lines = []
    for t, m, p, size in [(1, 8, 1, 32), (2, 16, 2, 32), (3, 32, 4, 32), (1, 64, 1, 64), (2, 64, 1, 100), (1, 65, 1, 16), (4, 24, 3, 4), (1, 256, 2, 65)]:
        for with_extras in [False, True]:
            password, salt = data(rng.randrange(0, 40)), data(16)
            secret, ad = (data(8), data(12)) if with_extras else (b"", b"")
            tag = Argon2id(salt=salt, length=size, iterations=t, lanes=p, memory_cost=m, ad=ad or None, secret=secret or None).derive(password)
            lines.append(f"argon2id {t} {m} {p} {h(password)} {h(salt)} {h(secret)} {h(ad)} {h(tag)}")
    write("host-argon2id.txt", lines)


def rfc():
    """The standards' own examples: their inputs, and what OpenSSL says
    for them (each matches the output printed in its standard)."""
    from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes

    lines = []
    for msg in [b"abc", b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"]:  # FIPS 180-4's
        lines.append(f"sha256 {h(msg)} {hashlib.sha256(msg).hexdigest()}")
        lines.append(f"sha512 {h(msg)} {hashlib.sha512(msg).hexdigest()}")
    # RFC 7693, appendices A and B.
    lines.append(f"blake2b {h(b'abc')} {hashlib.blake2b(b'abc').hexdigest()}")
    lines.append(f"blake2s {h(b'abc')} {hashlib.blake2s(b'abc').hexdigest()}")
    # RFC 4231's test cases 1, 2 and 6.
    for key, msg in [(b"\x0b" * 20, b"Hi There"), (b"Jefe", b"what do ya want for nothing?"), (b"\xaa" * 131, b"Test Using Larger Than Block-Size Key - Hash Key First")]:
        for algorithm, name in [(hashes.SHA256(), "sha256"), (hashes.SHA512(), "sha512")]:
            mac = chmac.HMAC(key, algorithm)
            mac.update(msg)
            lines.append(f"hmac-{name} {h(key)} {h(msg)} {h(mac.finalize())}")
    # RFC 5869's test case 1.
    ikm, salt, info = b"\x0b" * 22, bytes(range(13)), bytes(range(0xF0, 0xFA))
    lines.append(f"hkdf-sha256 {h(ikm)} {h(salt)} {h(info)} {h(HKDF(algorithm=hashes.SHA256(), length=42, salt=salt, info=info).derive(ikm))}")
    # FIPS 197's appendix C: one block, AES-128, -192 and -256.
    block = bytes.fromhex("00112233445566778899aabbccddeeff")
    for size in [16, 24, 32]:
        key = bytes(range(size))
        encryptor = Cipher(algorithms.AES(key), modes.ECB()).encryptor()
        lines.append(f"aes {h(key)} {h(block)} {h(encryptor.update(block) + encryptor.finalize())}")
    # RFC 8439's 2.8.2: the AEAD example.
    key = bytes(range(0x80, 0xA0))
    nonce = bytes.fromhex("070000004041424344454647")
    aad = bytes.fromhex("50515253c0c1c2c3c4c5c6c7")
    msg = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it."
    sealed = ChaCha20Poly1305(key).encrypt(nonce, msg, aad)
    lines.append(f"chacha20-poly1305 {h(key)} {h(nonce)} {h(aad)} {h(msg)} {h(sealed[:-16])} {h(sealed[-16:])}")
    # RFC 7748's 5.2 (the first) and 6.1 (Alice and Bob).
    raw = serialization.Encoding.Raw
    scalar = bytes.fromhex("a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4")
    u = bytes.fromhex("e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c")
    lines.append(f"x25519 {h(scalar)} {h(u)} {h(x25519.X25519PrivateKey.from_private_bytes(scalar).exchange(x25519.X25519PublicKey.from_public_bytes(u)))}")
    alice = bytes.fromhex("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a")
    lines.append(f"x25519-base {h(alice)} {h(x25519.X25519PrivateKey.from_private_bytes(alice).public_key().public_bytes(raw, serialization.PublicFormat.Raw))}")
    # RFC 8032's 7.1, tests 1 and 2.
    for seed, msg in [("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60", b""), ("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb", b"\x72")]:
        key = ed25519.Ed25519PrivateKey.from_private_bytes(bytes.fromhex(seed))
        public = key.public_key().public_bytes(raw, serialization.PublicFormat.Raw)
        lines.append(f"ed25519 {seed} {h(public)} {h(msg)} {h(key.sign(msg))}")
    # RFC 9106's 5.3: Argon2id.
    tag = Argon2id(salt=b"\x02" * 16, length=32, iterations=3, lanes=4, memory_cost=32, ad=b"\x04" * 12, secret=b"\x03" * 8).derive(b"\x01" * 32)
    lines.append(f"argon2id 3 32 4 {h(b'\x01' * 32)} {h(b'\x02' * 16)} {h(b'\x03' * 8)} {h(b'\x04' * 12)} {h(tag)}")
    write("rfc.txt", lines)


def signatures(directory):
    """RSA and ECDSA signatures (tls-2): Wycheproof's three files, and
    OpenSSL's for more keys and hashes. Each file has "key" lines (the
    public key) followed by the cases signed by it."""
    def load(name):
        with open(os.path.join(directory, name + ".json")) as f:
            return json.load(f)

    def fixed(text, size):
        return int(text, 16).to_bytes(size, "big").hex()

    for name, size, out in [("ecdsa_secp256r1_sha256_test", 32, "wycheproof-ecdsa-p256-sha256.txt"), ("ecdsa_secp384r1_sha384_test", 48, "wycheproof-ecdsa-p384-sha384.txt")]:
        lines = []
        for group in load(name)["testGroups"]:
            key = group["publicKey"]
            lines.append(f"key {fixed(key['wx'], size)} {fixed(key['wy'], size)}")
            for t in group["tests"]:
                lines.append(f"test {h(bytes.fromhex(t['msg']))} {h(bytes.fromhex(t['sig']))} {t['result']}")
        write(out, lines)
    for name, out in [("rsa_signature_2048_sha256_test", "wycheproof-rsa-pkcs1-2048-sha256.txt"), ("rsa_pss_2048_sha256_mgf1_32_test", "wycheproof-rsa-pss-2048-sha256.txt")]:
        lines = []
        for group in load(name)["testGroups"]:
            key = group["publicKey"]
            lines.append(f"key {key['modulus']} {key['publicExponent']}")
            for t in group["tests"]:
                lines.append(f"test {h(bytes.fromhex(t['msg']))} {h(bytes.fromhex(t['sig']))} {t['result']}")
        write(out, lines)

    # OpenSSL's: messages from a seeded generator, so the messages are
    # the same each run; the keys and PSS's salts are new each run (the
    # library makes them), so the files differ - each as good.
    from cryptography.hazmat.primitives.asymmetric import ec, padding, rsa
    rng = random.Random(2026_12_10)
    message = lambda: bytes(rng.randrange(256) for _ in range(rng.randrange(0, 200)))
    digests = [("sha256", hashes.SHA256()), ("sha384", hashes.SHA384()), ("sha512", hashes.SHA512())]
    lines = []
    for bits, e in [(2048, 65537), (3072, 65537), (4096, 65537), (2048, 3)]:
        key = rsa.generate_private_key(public_exponent=e, key_size=bits)
        numbers = key.public_key().public_numbers()
        lines.append(f"key {numbers.n.to_bytes(bits // 8, 'big').hex()} {numbers.e.to_bytes(3 if e > 255 else 1, 'big').hex()}")
        for name, algorithm in digests:
            for _ in range(2):
                m = message()
                lines.append(f"pkcs1 {name} {h(m)} {h(key.sign(m, padding.PKCS1v15(), algorithm))}")
                pss = padding.PSS(mgf=padding.MGF1(algorithm), salt_length=algorithm.digest_size)
                lines.append(f"pss {name} {h(m)} {h(key.sign(m, pss, algorithm))}")
    write("host-rsa.txt", lines)
    for curve, size, out in [(ec.SECP256R1(), 32, "host-ecdsa-p256.txt"), (ec.SECP384R1(), 48, "host-ecdsa-p384.txt")]:
        lines = []
        for _ in range(3):
            key = ec.generate_private_key(curve)
            numbers = key.public_key().public_numbers()
            lines.append(f"key {numbers.x.to_bytes(size, 'big').hex()} {numbers.y.to_bytes(size, 'big').hex()}")
            for name, algorithm in digests:
                for _ in range(3):
                    m = message()
                    lines.append(f"ecdsa {name} {h(m)} {h(key.sign(m, ec.ECDSA(algorithm)))}")
        write(out, lines)



def signing():
    """Signatures made (tls-3): OpenSSL's deterministic ECDSA on P-256
    (RFC 6979, deterministic_signing), keys and messages from a seeded
    generator - so the file is the same each run. Ours and BearSSL's must
    give these bytes exactly."""
    from cryptography.hazmat.primitives.asymmetric import ec
    from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature
    rng = random.Random(6979)
    message = lambda: bytes(rng.randrange(256) for _ in range(rng.randrange(0, 200)))
    digests = [("sha256", hashes.SHA256()), ("sha384", hashes.SHA384()), ("sha512", hashes.SHA512())]
    order = 0xFFFFFFFF00000000FFFFFFFFFFFFFFFFBCE6FAADA7179E84F3B9CAC2FC632551
    lines = []
    for _ in range(4):
        d = rng.randrange(1, order)
        key = ec.derive_private_key(d, ec.SECP256R1())
        lines.append(f"key {d.to_bytes(32, 'big').hex()}")
        for name, algorithm in digests:
            for _ in range(3):
                m = message()
                r, s = decode_dss_signature(key.sign(m, ec.ECDSA(algorithm, deterministic_signing=True)))
                lines.append(f"sign {name} {h(m)} {r.to_bytes(32, 'big').hex()}{s.to_bytes(32, 'big').hex()}")
    write("host-ecdsa-sign.txt", lines)


def ecdh(directory):
    """ECDH on P-256 (p256-ecdh-1): NIST CAVS's KAS ECC CDH primitive cases
    for P-256 (KAS_ECC_CDH_PrimitiveTest.txt, from ecccdhtestvectors.zip)
    and Wycheproof's ecdh_secp256r1_ecpoint_test.json - the cases whose
    public key is an uncompressed point (04 x y), which is what
    p256::ecdh takes, and as "none" the others Wycheproof calls invalid,
    which a caller with 64 bytes cannot even give."""
    lines = []
    section = False
    case = {}
    with open(os.path.join(directory, "KAS_ECC_CDH_PrimitiveTest.txt")) as f:
        for raw in f:
            line = raw.strip()
            if line.startswith("["):
                section = line == "[P-256]"
                continue
            if not section or " = " not in line:
                continue
            name, value = line.split(" = ")
            case[name] = value
            if name == "ZIUT":
                lines.append(f"{case['dIUT']} {case['QCAVSx']}{case['QCAVSy']} {case['ZIUT']}")
                case = {}
    write("nist-ecdh-p256.txt", lines)
    with open(os.path.join(directory, "ecdh_secp256r1_ecpoint_test.json")) as f:
        data = json.load(f)
    lines = []
    for group in data["testGroups"]:
        for t in group["tests"]:
            public = bytes.fromhex(t["public"])
            private = int(t["private"], 16).to_bytes(33, "big")[-32:] if len(t["private"]) <= 66 else None
            if private is None:
                continue
            if len(public) == 65 and public[0] == 4:
                lines.append(f"{private.hex()} {public[1:].hex()} {h(bytes.fromhex(t['shared']))} {t['result']}")
            elif t["result"] == "invalid":
                lines.append(f"{private.hex()} none - invalid")
    write("wycheproof-ecdh-p256.txt", lines)
    # Every case with its public key as Wycheproof gives it, SEC 1's
    # encoding (p256-points-1): uncompressed, compressed, or broken.
    lines = []
    for group in data["testGroups"]:
        for t in group["tests"]:
            private = int(t["private"], 16).to_bytes(33, "big")[-32:]
            lines.append(f"{private.hex()} {t['public'] or '-'} {t['shared'] or '-'} {t['result']}")
    write("wycheproof-ecdh-p256-sec1.txt", lines)


def blake2(directory):
    """BLAKE2s's known answers (k180-2), checked against hashlib too."""
    with open(os.path.join(directory, "blake2s-kat.txt")) as kat:
        text = kat.read()
    cases = [dict(line.split(":\t") for line in block.split("\n")) for block in text.strip().split("\n\n")]
    assert len(cases) == 256
    key = bytes(range(32))
    lines = []
    for n, case in enumerate(cases):
        assert case["in"] == bytes(range(n)).hex() and case["key"] == key.hex()
        assert case["hash"] == hashlib.blake2s(bytes(range(n)), key=key).hexdigest()
        lines.append(f"{n} {case['hash']}")
    write("blake2s-kat.txt", lines)


def mlkem(directory):
    """ML-KEM-768 (mlkem-1): NIST's ACVP cases and Wycheproof's; and SHA-3
    and SHAKE from hashlib (host-sha3.txt)."""
    def load(name):
        with open(os.path.join(directory, name + ".json")) as f:
            return json.load(f)

    def digest(text):
        return "#" + hashlib.sha256(bytes.fromhex(text)).hexdigest() if text else "-"

    def groups(data, function=None):
        for group in data["testGroups"]:
            if group["parameterSet"] == "ML-KEM-768" and (function is None or group.get("function") == function):
                yield from group["tests"]

    keygen = load("ML-KEM-keyGen-FIPS203")
    write("nist-mlkem768-keygen.txt", [f"{t['d']} {t['z']} {t['ek']} {t['dk']}" for t in groups(keygen)])
    encap = load("ML-KEM-encapDecap-FIPS203")
    write("nist-mlkem768-encaps.txt", [f"{t['ek']} {t['m']} {t['c']} {t['k']}" for t in groups(encap, "encapsulation")])
    # The shared secret either way: the key, or the implicit rejection's
    # J(z || c) for a modified ciphertext.
    write("nist-mlkem768-decaps.txt", [f"{t['dk']} {t['c']} {t['k']} {'valid' if t['testPassed'] else 'rejected'}" for t in groups(encap, "decapsulation")])
    lines = [f"ek {t['ek']} {'valid' if t['testPassed'] else 'invalid'}" for t in groups(encap, "encapsulationKeyCheck")]
    lines += [f"dk {t['dk']} {'valid' if t['testPassed'] else 'invalid'}" for t in groups(encap, "decapsulationKeyCheck")]
    write("nist-mlkem768-checks.txt", lines)

    # seed (d || z), SHA-256 of the ek it makes, c, K, result.
    write("wycheproof-mlkem768.txt", [f"{h(bytes.fromhex(t['seed']))} {digest(t.get('ek', ''))} {h(bytes.fromhex(t['c']))} {h(bytes.fromhex(t['K']))} {t['result']}" for t in groups(load("mlkem_768_test"))])
    # m, ek, SHA-256 of c, K, result.
    write("wycheproof-mlkem768-encaps.txt", [f"{t['m']} {t['ek']} {digest(t['c'])} {h(bytes.fromhex(t['K']))} {t['result']}" for t in groups(load("mlkem_768_encaps_test"))])
    write("wycheproof-mlkem768-keygen.txt", [f"{t['seed']} {digest(t['ek'])} {digest(t['dk'])}" for t in groups(load("mlkem_768_keygen_seed_test"))])
    write("wycheproof-mlkem768-decaps.txt", [f"{t['dk']} {h(bytes.fromhex(t['c']))} {h(bytes.fromhex(t.get('K', '')))} {t['result']}" for t in groups(load("mlkem_768_semi_expanded_decaps_test"))])

    # SHA3-256, SHA3-512, SHAKE128 and SHAKE256 (300 bytes) of messages of
    # lengths around the rates (72, 136, 168), from a seeded generator.
    generator = random.Random(203)
    lines = []
    for length in [0, 1, 3, 71, 72, 73, 135, 136, 137, 167, 168, 169, 200, 271, 272, 273, 336, 337, 1000]:
        message = bytes(generator.randrange(256) for _ in range(length))
        lines.append(" ".join([h(message), hashlib.sha3_256(message).hexdigest(), hashlib.sha3_512(message).hexdigest(),
                               hashlib.shake_128(message).hexdigest(300), hashlib.shake_256(message).hexdigest(300)]))
    write("host-sha3.txt", lines)


def mldsa(directory):
    """ML-DSA-65 (mldsa-1): NIST's ACVP cases and Wycheproof's. HashML-DSA's
    digests are made here, with hashlib, from the cases' messages."""
    def load(name):
        with open(os.path.join(directory, name + ".json")) as f:
            return json.load(f)

    def digest(text):
        return "#" + hashlib.sha256(bytes.fromhex(text)).hexdigest()

    def groups(data):
        for group in data["testGroups"]:
            if group["parameterSet"] == "ML-DSA-65":
                for test in group["tests"]:
                    yield group, test

    # ACVP's names for HashML-DSA's functions, ours, and hashlib's.
    hashes = {
        "SHA2-224": ("sha224", lambda m: hashlib.sha224(m).digest()),
        "SHA2-256": ("sha256", lambda m: hashlib.sha256(m).digest()),
        "SHA2-384": ("sha384", lambda m: hashlib.sha384(m).digest()),
        "SHA2-512": ("sha512", lambda m: hashlib.sha512(m).digest()),
        "SHA2-512/224": ("sha512_224", lambda m: hashlib.new("sha512_224", m).digest()),
        "SHA2-512/256": ("sha512_256", lambda m: hashlib.new("sha512_256", m).digest()),
        "SHA3-224": ("sha3_224", lambda m: hashlib.sha3_224(m).digest()),
        "SHA3-256": ("sha3_256", lambda m: hashlib.sha3_256(m).digest()),
        "SHA3-384": ("sha3_384", lambda m: hashlib.sha3_384(m).digest()),
        "SHA3-512": ("sha3_512", lambda m: hashlib.sha3_512(m).digest()),
        "SHAKE-128": ("shake128", lambda m: hashlib.shake_128(m).digest(32)),
        "SHAKE-256": ("shake256", lambda m: hashlib.shake_256(m).digest(64)),
    }

    def what(group, test):
        """The interface, and what it signs: pure MESSAGE CONTEXT; prehash
        HASH DIGEST CONTEXT; internal M'; mu MU."""
        if group["signatureInterface"] == "internal":
            return f"mu {test['mu']} -" if group["externalMu"] else f"internal {h(bytes.fromhex(test['message']))} -"
        if group["preHash"] == "preHash":
            name, function = hashes[test["hashAlg"]]
            return f"prehash:{name} {function(bytes.fromhex(test['message'])).hex()} {h(bytes.fromhex(test['context']))}"
        return f"pure {h(bytes.fromhex(test['message']))} {h(bytes.fromhex(test['context']))}"

    # ξ, SHA-256 of pk and of sk.
    write("nist-mldsa65-keygen.txt", [f"{t['seed']} {digest(t['pk'])} {digest(t['sk'])}" for _, t in groups(load("ML-DSA-keyGen-FIPS204"))])
    # sk, KIND DATA CONTEXT, rnd ("-": deterministic), SHA-256 of the signature.
    write("nist-mldsa65-sign.txt", [f"{t['sk']} {what(g, t)} {t.get('rnd', '-')} {digest(t['signature'])}" for g, t in groups(load("ML-DSA-sigGen-FIPS204"))])
    # pk, KIND DATA CONTEXT, signature, valid or invalid.
    write("nist-mldsa65-verify.txt", [f"{t['pk']} {what(g, t)} {t['signature']} {'valid' if t['testPassed'] else 'invalid'}" for g, t in groups(load("ML-DSA-sigVer-FIPS204"))])

    # Wycheproof: a "key" line (the signing key, the seed, or the public
    # key), then its tests. Signing: mu MU or pure MESSAGE CONTEXT, rnd,
    # SHA-256 of the signature, result. A context absent is empty.
    def tests(group, kinds):
        for t in group["tests"]:
            context = h(bytes.fromhex(t.get("ctx", "")))
            data = f"mu {t['mu']} -" if "Internal" in t["flags"] else f"pure {h(bytes.fromhex(t['msg']))} {context}"
            yield kinds(t, data)

    lines = []
    for name, field in [("mldsa_65_sign_noseed_test", "privateKey"), ("mldsa_65_sign_seed_test", "privateSeed")]:
        for group in load(name)["testGroups"]:
            lines.append(f"key {'sk' if field == 'privateKey' else 'seed'} {h(bytes.fromhex(group[field]))}")
            lines += tests(group, lambda t, data: f"{data} {t.get('rnd', '-')} {digest(t['sig']) if t['sig'] else '-'} {t['result']}")
    write("wycheproof-mldsa65-sign.txt", lines)
    lines = []
    for group in load("mldsa_65_verify_test")["testGroups"]:
        lines.append(f"key pk {h(bytes.fromhex(group['publicKey']))}")
        lines += tests(group, lambda t, data: f"{data} {h(bytes.fromhex(t['sig']))} {t['result']}")
    write("wycheproof-mldsa65-verify.txt", lines)


def main():
    if len(sys.argv) == 3 and sys.argv[1] == "--mldsa":
        os.makedirs(OUT, exist_ok=True)
        mldsa(sys.argv[2])
        return
    if len(sys.argv) == 3 and sys.argv[1] == "--blake2":
        os.makedirs(OUT, exist_ok=True)
        blake2(sys.argv[2])
        return
    if len(sys.argv) == 3 and sys.argv[1] == "--mlkem":
        os.makedirs(OUT, exist_ok=True)
        mlkem(sys.argv[2])
        return
    if len(sys.argv) == 2 and sys.argv[1] == "--signing":
        os.makedirs(OUT, exist_ok=True)
        signing()
        return
    if len(sys.argv) == 3 and sys.argv[1] == "--signatures":
        os.makedirs(OUT, exist_ok=True)
        signatures(sys.argv[2])
        return
    if len(sys.argv) == 3 and sys.argv[1] == "--ecdh":
        os.makedirs(OUT, exist_ok=True)
        ecdh(sys.argv[2])
        return
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    os.makedirs(OUT, exist_ok=True)
    wycheproof(sys.argv[1])
    host()
    rfc()
    signatures(sys.argv[1])
    signing()


main()
