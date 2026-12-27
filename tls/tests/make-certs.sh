#!/bin/sh
# make-certs.sh - the test certificates of the tls crate (K37), made once
# with OpenSSL and kept: Ed25519 keys and signatures throughout.
#
#   root.der          a CA, the trust anchor
#   intermediate.der  a CA under it (pathlen 0)
#   leaf.der          a server under the intermediate: taaj.test,
#                     *.wild.taaj.test and 10.0.2.2
#   expired.der       as leaf, valid only in 2020
#   other-root.der    a CA nobody trusts, and other-leaf.der under it
#   by-leaf.der       taaj.test signed with other-leaf's key: a leaf,
#                     not a CA, that may not sign certificates even when
#                     trusted itself (pinned)
#   critical.der      as leaf, with an extension marked critical that no
#                     one understands
#   nonames.der       as leaf, with no subject alternative names
#   signonly.der      as leaf, its key usage for certificates only
#   clientonly.der    as leaf, its extended key usage a client's only
#   rsa.der           as leaf, with an RSA key (signed by the intermediate)
#   *.seed            each key's 32-byte private seed (RFC 8032)
#   *.pem             the same keys and certificates for openssl s_server
#
# `make-certs.sh public-web` (tls-2) makes only these, keeping the rest:
#   rsa-root.der          an RSA-4096 CA (sha256WithRSAEncryption, itself)
#   rsa-intermediate.der  RSA-2048 under it, signed with SHA-384
#   rsa-leaf.der          RSA-2048 under that, SHA-256: taaj.test, 10.0.2.2
#   ec-root.der           a P-384 CA (ecdsa-with-SHA384)
#   ec-intermediate.der   P-384 under it
#   ec-leaf.der           P-256 under that, signed with SHA-384 - as Let's
#                         Encrypt's E-series chains are
#   ec384-leaf.der        P-384 under the same intermediate
#   rsa-small.der         as rsa-leaf, a 1024-bit key: refused
#   rsa-sha1.der          as rsa-leaf, signed with SHA-1: refused
#   ec-p521.der           as ec-leaf, a P-521 key: refused
#   rsa-chain.pem, ec-chain.pem, ec384-chain.pem, and their *.key.pem,
#                         for s_server
#
# `make-certs.sh keys` (tls-3) makes, from the *.key.pem already there, the
# private keys as a server reads them (tls::keyfile), DER:
#   ec-leaf.pk8.der, ec384-leaf.pk8.der, leaf.pk8.der, rsa-leaf.pk8.der
#                         PKCS #8 (openssl pkcs8 -topk8)
#   ec-leaf.sec1.der      SEC 1 (openssl ec), with the curve and public key
#   ec-leaf.sec1-nopub.der  the same without the public key
#
# `make-certs.sh clients` (k218-eap-1) makes client certificates, for a
# client that answers a CertificateRequest:
#   ec-client.der         a P-256 client under ec-intermediate (clientAuth)
#   ec-client.pk8.der     its key, PKCS #8; ec-client-chain.pem for openssl
#   ec-client.scalar      its private scalar, 32 bytes, as `keyring import
#                         sign-p256` takes it (k218-eap-2)
#   ed-client.der         an Ed25519 client under intermediate (clientAuth),
#                         ed-client.seed its key
#
# Test keys, for these tests only. Run from this directory.
set -eu
key() {
    openssl genpkey -algorithm ed25519 -out "$1.key.pem"
    openssl pkey -in "$1.key.pem" -outform DER | tail -c 32 > "$1.seed"
}
cert() { # NAME SUBJECT ISSUER EXTENSIONS FROM TO [DIGEST]
    openssl req -new -key "$1.key.pem" -subj "/CN=$2" -out "$1.csr"
    digest=${7:+-$7}
    if [ "$3" = self ]; then
        openssl x509 -req -in "$1.csr" -key "$1.key.pem" $digest -not_before "$5" -not_after "$6" -extfile ext.cnf -extensions "$4" -out "$1.pem"
    else
        openssl x509 -req -in "$1.csr" -CA "$3.pem" -CAkey "$3.key.pem" $digest -not_before "$5" -not_after "$6" -extfile ext.cnf -extensions "$4" -set_serial 0x$(openssl rand -hex 8) -out "$1.pem"
    fi
    openssl x509 -in "$1.pem" -outform DER -out "$1.der"
    rm -f "$1.csr"
}
cat > ext.cnf <<'CNF'
[ca]
basicConstraints = critical, CA:TRUE
keyUsage = critical, keyCertSign, cRLSign
[intermediate]
basicConstraints = critical, CA:TRUE, pathlen:0
keyUsage = critical, keyCertSign
[leaf]
basicConstraints = critical, CA:FALSE
keyUsage = critical, digitalSignature
extendedKeyUsage = serverAuth
subjectAltName = DNS:taaj.test, DNS:*.wild.taaj.test, IP:10.0.2.2
[critical]
basicConstraints = critical, CA:FALSE
subjectAltName = DNS:taaj.test
1.2.3.4 = critical, ASN1:UTF8String:nobody knows
[nonames]
basicConstraints = critical, CA:FALSE
keyUsage = critical, digitalSignature
[signonly]
basicConstraints = critical, CA:FALSE
keyUsage = critical, keyCertSign
subjectAltName = DNS:taaj.test
[clientonly]
basicConstraints = critical, CA:FALSE
extendedKeyUsage = clientAuth
subjectAltName = DNS:taaj.test
CNF
FROM=20260101000000Z
TO=20460101000000Z
if [ "${1:-all}" = keys ]; then
    for key in ec-leaf ec384-leaf leaf rsa-leaf; do
        openssl pkcs8 -topk8 -nocrypt -in "$key.key.pem" -outform DER -out "$key.pk8.der"
    done
    openssl ec -in ec-leaf.key.pem -outform DER -out ec-leaf.sec1.der
    openssl ec -in ec-leaf.key.pem -no_public -outform DER -out ec-leaf.sec1-nopub.der
    rm -f ext.cnf
    exit 0
fi
if [ "${1:-all}" = clients ]; then
    ec() { openssl genpkey -algorithm ec -pkeyopt ec_paramgen_curve:"$2" -out "$1.key.pem"; }
    ec ec-client P-256; cert ec-client "ann@taaj.test" ec-intermediate clientonly $FROM $TO sha256
    openssl pkcs8 -topk8 -nocrypt -in ec-client.key.pem -outform DER -out ec-client.pk8.der
    # SEC 1's ECPrivateKey: 30 77 02 01 01 04 20, then the scalar.
    openssl ec -in ec-client.key.pem -outform DER | head -c 39 | tail -c 32 > ec-client.scalar
    cat ec-client.pem ec-intermediate.pem > ec-client-chain.pem
    key ed-client; cert ed-client "ann@taaj.test" intermediate clientonly $FROM $TO
    rm -f ext.cnf
    exit 0
fi
if [ "${1:-all}" = public-web ]; then
    rsa() { openssl genpkey -algorithm rsa -pkeyopt rsa_keygen_bits:"$2" -out "$1.key.pem"; }
    ec() { openssl genpkey -algorithm ec -pkeyopt ec_paramgen_curve:"$2" -out "$1.key.pem"; }
    rsa rsa-root 4096; cert rsa-root "TheTaaJ test RSA root" self ca $FROM $TO sha256
    rsa rsa-intermediate 2048; cert rsa-intermediate "TheTaaJ test RSA intermediate" rsa-root intermediate $FROM $TO sha384
    rsa rsa-leaf 2048; cert rsa-leaf "taaj.test" rsa-intermediate leaf $FROM $TO sha256
    ec ec-root P-384; cert ec-root "TheTaaJ test ECDSA root" self ca $FROM $TO sha384
    ec ec-intermediate P-384; cert ec-intermediate "TheTaaJ test ECDSA intermediate" ec-root intermediate $FROM $TO sha384
    ec ec-leaf P-256; cert ec-leaf "taaj.test" ec-intermediate leaf $FROM $TO sha384
    ec ec384-leaf P-384; cert ec384-leaf "taaj.test" ec-intermediate leaf $FROM $TO sha384
    rsa rsa-small 1024; cert rsa-small "taaj.test" rsa-intermediate leaf $FROM $TO sha256
    rsa rsa-sha1 2048; cert rsa-sha1 "taaj.test" rsa-intermediate leaf $FROM $TO sha1
    ec ec-p521 P-521; cert ec-p521 "taaj.test" ec-intermediate leaf $FROM $TO sha384
    cat rsa-leaf.pem rsa-intermediate.pem > rsa-chain.pem
    cat ec-leaf.pem ec-intermediate.pem > ec-chain.pem
    cat ec384-leaf.pem ec-intermediate.pem > ec384-chain.pem
    rm -f ext.cnf
    exit 0
fi
key root; cert root "TheTaaJ test root" self ca $FROM $TO
key intermediate; cert intermediate "TheTaaJ test intermediate" root intermediate $FROM $TO
key leaf; cert leaf "taaj.test" intermediate leaf $FROM $TO
key expired; cert expired "taaj.test" intermediate leaf 20200101000000Z 20201231000000Z
key other-root; cert other-root "Someone else's root" self ca $FROM $TO
key other-leaf; cert other-leaf "taaj.test" other-root leaf $FROM $TO
for kind in critical nonames signonly clientonly; do
    key $kind; cert $kind "taaj.test" intermediate $kind $FROM $TO
done
openssl genpkey -algorithm rsa -pkeyopt rsa_keygen_bits:2048 -out rsa.key.pem
cert rsa "taaj.test" intermediate leaf $FROM $TO
key by-leaf; cert by-leaf "taaj.test" other-leaf leaf $FROM $TO
cat leaf.pem intermediate.pem > chain.pem
rm -f ext.cnf
