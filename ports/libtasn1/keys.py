"""keys.py - the DER keys in Project Wycheproof's files, with each key's
numbers, as one text file libtasn1's boot test reads
(ports/libtasn1/libtasn1-test.c, known_keys()).

    python3 -I keys.py DIR OUT

DIR holds the JSON files (tools/build-libtasn1.sh downloads them, each
checked against its SHA-256: ports/libtasn1/UPSTREAM); OUT is written:
one key a line, each distinct DER once, in the files' order,

    spki ec CURVE DER POINT
    spki ed25519 DER KEY
    spki rsa DER RSAPUBLICKEY N E
    pkcs8 rsa DER N E D P Q DP DQ QI

CURVE is p256, p384 or p521; DER the key's SubjectPublicKeyInfo
(publicKeyDer) or PrivateKeyInfo (privateKeyPkcs8); POINT the
uncompressed point; KEY Ed25519's 32 bytes; RSAPUBLICKEY the
RSAPublicKey inside the SPKI (publicKeyAsn); N, E, D, P, Q, DP, DQ, QI
the RSA key's INTEGERs as the JSON gives them (DER's content bytes,
a leading zero byte where the top bit is set). Every field is lower-case
hex. The last line is "end N", N the number of keys before it, so a
file cut short is seen. Anything the script does not expect (a schema,
a curve, a field's form) stops it.
"""

import json
import os
import sys

CURVES = {"secp256r1": "p256", "secp384r1": "p384", "secp521r1": "p521"}
FILES = [
    ("ecdsa_secp256r1_sha256_p1363_test", "ecdsa_p1363_verify_schema_v1.json", "ec"),
    ("ecdsa_secp384r1_sha384_p1363_test", "ecdsa_p1363_verify_schema_v1.json", "ec"),
    ("ecdsa_secp521r1_sha512_p1363_test", "ecdsa_p1363_verify_schema_v1.json", "ec"),
    ("ed25519_test", "eddsa_verify_schema_v1.json", "ed25519"),
    ("rsa_signature_2048_sha256_test", "rsassa_pkcs1_verify_schema_v1.json", "rsa"),
    ("rsa_pss_2048_sha256_mgf1_32_test", "rsassa_pss_verify_schema_v1.json", "rsa"),
    ("rsa_oaep_2048_sha1_mgf1sha1_test", "rsaes_oaep_decrypt_schema_v1.json", "pkcs8"),
    ("rsa_oaep_2048_sha256_mgf1sha256_test", "rsaes_oaep_decrypt_schema_v1.json", "pkcs8"),
]


def fail(message):
    sys.stderr.write("keys.py: " + message + "\n")
    sys.exit(1)


def field(value):
    if not isinstance(value, str) or not value or len(value) % 2 or any(c not in "0123456789abcdefABCDEF" for c in value):
        fail("not a hex string: %r" % (value,))
    return value.lower()


def main():
    if len(sys.argv) != 3:
        fail("usage: keys.py DIR OUT")
    directory, out = sys.argv[1], sys.argv[2]
    lines = []
    seen = set()
    for name, schema, kind in FILES:
        with open(os.path.join(directory, name + ".json"), encoding="utf-8") as f:
            data = json.load(f)
        if data.get("schema") != schema:
            fail("%s: schema %r, not %r" % (name, data.get("schema"), schema))
        for group in data["testGroups"]:
            if kind == "pkcs8":
                der = field(group["privateKeyPkcs8"])
                key = group["privateKey"]
                fields = ["pkcs8", "rsa", der] + [field(key[k]) for k in ("modulus", "publicExponent", "privateExponent",
                                                                           "prime1", "prime2", "exponent1", "exponent2",
                                                                           "coefficient")]
            else:
                der = field(group["publicKeyDer"])
                key = group["publicKey"]
                if kind == "ec":
                    if key.get("curve") not in CURVES:
                        fail("%s: a curve %r" % (name, key.get("curve")))
                    fields = ["spki", "ec", CURVES[key["curve"]], der, field(key["uncompressed"])]
                elif kind == "ed25519":
                    if key.get("curve") != "edwards25519":
                        fail("%s: a curve %r" % (name, key.get("curve")))
                    fields = ["spki", "ed25519", der, field(key["pk"])]
                else:
                    fields = ["spki", "rsa", der, field(group["publicKeyAsn"]), field(key["modulus"]),
                              field(key["publicExponent"])]
            if der in seen:
                continue
            seen.add(der)
            lines.append(" ".join(fields))
    if not lines:
        fail("no keys")
    with open(out + ".part", "w", encoding="ascii") as f:
        for line in lines:
            f.write(line + "\n")
        f.write("end %d\n" % len(lines))
    os.replace(out + ".part", out)


main()
