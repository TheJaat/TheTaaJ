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
# Test keys, for these tests only. Run from this directory.
set -eu
key() {
    openssl genpkey -algorithm ed25519 -out "$1.key.pem"
    openssl pkey -in "$1.key.pem" -outform DER | tail -c 32 > "$1.seed"
}
cert() { # NAME SUBJECT ISSUER EXTENSIONS FROM TO
    openssl req -new -key "$1.key.pem" -subj "/CN=$2" -out "$1.csr"
    if [ "$3" = self ]; then
        openssl x509 -req -in "$1.csr" -key "$1.key.pem" -not_before "$5" -not_after "$6" -extfile ext.cnf -extensions "$4" -out "$1.pem"
    else
        openssl x509 -req -in "$1.csr" -CA "$3.pem" -CAkey "$3.key.pem" -not_before "$5" -not_after "$6" -extfile ext.cnf -extensions "$4" -set_serial 0x$(openssl rand -hex 8) -out "$1.pem"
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
