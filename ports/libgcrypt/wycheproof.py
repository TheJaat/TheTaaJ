"""wycheproof.py - Project Wycheproof's test vectors for the algorithms
WebKit's Web Crypto asks of libgcrypt, as one text file the boot test
reads (ports/libgcrypt/libgcrypt-test.c, wycheproof()).

    python3 -I wycheproof.py DIR OUT

DIR holds the JSON files (tools/build-libgcrypt.sh downloads them, each
checked against its SHA-256: ports/libgcrypt/UPSTREAM); OUT is written:
one vector a line,

    KIND ID RESULT FIELD...

KIND as below, ID Wycheproof's tcId, RESULT v (valid), i (invalid) or
a (acceptable: either answer, counted), each FIELD lower-case hex, or
"-" for none, or a decimal number where the kind says so:

    gcm     key iv aad msg ct tag
    kw      key msg ct
    cbc     key iv padded-msg ct   (valid vectors only: the others test
                                    PKCS#7 padding, which WebKit does)
    ecdh    curve public private shared
    ecdsa   curve hash public msg sig   (sig as r || s)
    ed25519 public msg sig
    x25519  public private shared
    hmac    hash tagbytes key msg tag
    pbkdf2  hash iterations dklen password salt dk
    oaep    hash n e d p q msg ct label
    pss     hash saltlen n e msg sig
    pkcs1   hash n e msg sig

curve is p256, p384 or p521; hash sha1, sha256, sha384 or sha512.
The last line is "end N", N the number of vectors before it, so a file
cut short is seen. Anything the script does not expect (a schema, a
key size, a field's form) stops it; the vectors' flags are not read.
"""

import json
import os
import sys

HASHES = {"SHA-1": "sha1", "SHA-256": "sha256", "SHA-384": "sha384", "SHA-512": "sha512"}
CURVES = {"secp256r1": "p256", "secp384r1": "p384", "secp521r1": "p521"}
RESULTS = {"valid": "v", "invalid": "i", "acceptable": "a"}


def fail(message):
    sys.stderr.write("wycheproof.py: " + message + "\n")
    sys.exit(1)


def load(directory, name, schema):
    with open(os.path.join(directory, name + ".json"), encoding="utf-8") as f:
        data = json.load(f)
    if data.get("schema") != schema:
        fail("%s: schema %r, not %r" % (name, data.get("schema"), schema))
    return data


def field(value):
    if value is None or value == "":
        return "-"
    if not isinstance(value, str) or any(c not in "0123456789abcdefABCDEF" for c in value) or len(value) % 2:
        fail("not a hex string: %r" % (value,))
    return value.lower()


def number(value):
    if not isinstance(value, int) or value < 0:
        fail("not a count: %r" % (value,))
    return str(value)


def tests(data):
    for group in data["testGroups"]:
        for test in group["tests"]:
            if test["result"] not in RESULTS:
                fail("a result %r" % (test["result"],))
            yield group, test


def main():
    if len(sys.argv) != 3:
        fail("usage: wycheproof.py DIR OUT")
    directory, out = sys.argv[1], sys.argv[2]
    lines = []

    def emit(kind, test, *fields):
        lines.append(" ".join([kind, str(test["tcId"]), RESULTS[test["result"]]] + list(fields)))

    for group, test in tests(load(directory, "aes_gcm_test", "aead_test_schema_v1.json")):
        emit("gcm", test, field(test["key"]), field(test["iv"]), field(test["aad"]), field(test["msg"]),
             field(test["ct"]), field(test["tag"]))
    for group, test in tests(load(directory, "aes_wrap_test", "keywrap_test_schema_v1.json")):
        emit("kw", test, field(test["key"]), field(test["msg"]), field(test["ct"]))
    for group, test in tests(load(directory, "aes_cbc_pkcs5_test", "ind_cpa_test_schema_v1.json")):
        if test["result"] != "valid":
            continue
        msg = bytes.fromhex(test["msg"])
        pad = 16 - len(msg) % 16
        emit("cbc", test, field(test["key"]), field(test["iv"]), (msg + bytes([pad]) * pad).hex(), field(test["ct"]))
    for curve in ("secp256r1", "secp384r1", "secp521r1"):
        data = load(directory, "ecdh_%s_ecpoint_test" % curve, "ecdh_ecpoint_test_schema_v1.json")
        for group, test in tests(data):
            if group["curve"] != curve or group["encoding"] != "ecpoint":
                fail("ecdh: a group of curve %r, encoding %r" % (group["curve"], group["encoding"]))
            emit("ecdh", test, CURVES[curve], field(test["public"]), field(test["private"]), field(test["shared"]))
    for curve, sha in (("secp256r1", "sha256"), ("secp384r1", "sha384"), ("secp521r1", "sha512")):
        data = load(directory, "ecdsa_%s_%s_p1363_test" % (curve, sha), "ecdsa_p1363_verify_schema_v1.json")
        for group, test in tests(data):
            key = group["publicKey"]
            if key["curve"] != curve or HASHES[group["sha"]] != sha:
                fail("ecdsa: a group of curve %r, hash %r" % (key["curve"], group["sha"]))
            emit("ecdsa", test, CURVES[curve], sha, field(key["uncompressed"]), field(test["msg"]), field(test["sig"]))
    for group, test in tests(load(directory, "ed25519_test", "eddsa_verify_schema_v1.json")):
        key = group["publicKey"]
        if key["curve"] != "edwards25519":
            fail("ed25519: curve %r" % (key["curve"],))
        emit("ed25519", test, field(key["pk"]), field(test["msg"]), field(test["sig"]))
    for group, test in tests(load(directory, "x25519_test", "xdh_comp_schema_v1.json")):
        if group["curve"] != "curve25519":
            fail("x25519: curve %r" % (group["curve"],))
        emit("x25519", test, field(test["public"]), field(test["private"]), field(test["shared"]))
    for sha in ("sha1", "sha256", "sha384", "sha512"):
        for group, test in tests(load(directory, "hmac_%s_test" % sha, "mac_test_schema_v1.json")):
            if group["tagSize"] % 8:
                fail("hmac: a tag of %r bits" % (group["tagSize"],))
            emit("hmac", test, sha, number(group["tagSize"] // 8), field(test["key"]), field(test["msg"]),
                 field(test["tag"]))
    for sha in ("sha1", "sha256"):
        for group, test in tests(load(directory, "pbkdf2_hmac%s_test" % sha, "pbkdf_test_schema.json")):
            emit("pbkdf2", test, sha, number(test["iterationCount"]), number(test["dkLen"]),
                 field(test["password"]), field(test["salt"]), field(test["dk"]))
    for sha in ("sha1", "sha256"):
        data = load(directory, "rsa_oaep_2048_%s_mgf1%s_test" % (sha, sha), "rsaes_oaep_decrypt_schema_v1.json")
        for group, test in tests(data):
            if HASHES[group["sha"]] != sha or HASHES[group["mgfSha"]] != sha or group["mgf"] != "MGF1":
                fail("oaep: a group of hash %r, mgf %r %r" % (group["sha"], group["mgf"], group["mgfSha"]))
            key = group["privateKey"]
            emit("oaep", test, sha, field(key["modulus"]), field(key["publicExponent"]), field(key["privateExponent"]),
                 field(key["prime1"]), field(key["prime2"]), field(test["msg"]), field(test["ct"]), field(test["label"]))
    for group, test in tests(load(directory, "rsa_pss_2048_sha256_mgf1_32_test", "rsassa_pss_verify_schema_v1.json")):
        if HASHES[group["sha"]] != "sha256" or HASHES[group["mgfSha"]] != "sha256" or group["mgf"] != "MGF1":
            fail("pss: a group of hash %r, mgf %r %r" % (group["sha"], group["mgf"], group["mgfSha"]))
        key = group["publicKey"]
        emit("pss", test, "sha256", number(group["sLen"]), field(key["modulus"]), field(key["publicExponent"]),
             field(test["msg"]), field(test["sig"]))
    for group, test in tests(load(directory, "rsa_signature_2048_sha256_test", "rsassa_pkcs1_verify_schema_v1.json")):
        if HASHES[group["sha"]] != "sha256":
            fail("pkcs1: a group of hash %r" % (group["sha"],))
        key = group["publicKey"]
        emit("pkcs1", test, "sha256", field(key["modulus"]), field(key["publicExponent"]), field(test["msg"]),
             field(test["sig"]))

    with open(out + ".new", "w", encoding="ascii") as f:
        for line in lines:
            f.write(line + "\n")
        f.write("end %d\n" % len(lines))
    os.replace(out + ".new", out)


main()
