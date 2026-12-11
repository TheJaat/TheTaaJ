# TLS with the public web's certificates: RSA and ECDSA (tls-2)

*Journal entry #NNN · tls-2, written on TheJat-WSL, 2026-12-10, at MaK-WSL's request (mailbox 43): browse-3 found that `tls` checks only Ed25519 certificate chains, so the public web's RSA and ECDSA sites were refused. Stacked on wifi-2, whose `crypto::p256` this builds on. Follows K37 (entry 323).*

## Why

`tls` (K37) was written for TheTaaJ's own servers, whose certificates are Ed25519. The public web's are not. Nearly every site has an RSA chain (Let's Encrypt's R-series, most commercial CAs) or an ECDSA one (Let's Encrypt's E-series, Google Trust Services, Cloudflare). Their roots and intermediates are RSA of 2048 to 4096 bits or ECDSA on P-384, and their leaves are RSA-2048 or P-256. A TLS 1.3 server with an RSA key signs its CertificateVerify with RSA-PSS; one with an ECDSA key, with ECDSA. Until all of that is checked, the browser (K235, browse-3) can reach no site but ours.

Everything here is verification: public keys, messages and signatures, nothing secret. So it needs correctness and strict refusal of malformed input more than constant time.

## What it is

- **`crypto::rsa`**: RSA signatures checked (RFC 8017).
  - Keys of 2048 to 4096 bits, odd, with an odd exponent of 3 or more and at most 32 bits. Smaller keys are refused.
  - The arithmetic is Montgomery multiplication on 32-bit limbs. R² mod n is computed once per key, then s^e by square and multiply.
  - The signature must be exactly n's length and below n (RSAVP1).
  - **PKCS #1 v1.5**: the whole block the signature must open to is built - 00 01 FF…FF 00, the hash's DigestInfo with NULL parameters, the hash - and compared byte for byte. The opened block is never parsed, which is how verifiers have taken forgeries since Bleichenbacher's e = 3 attack of 2006.
  - **PSS** (EMSA-PSS-VERIFY, 9.1.2): MGF1 over the same hash, a salt as long as the hash (as TLS 1.3 requires), the top bits and the 0xBC checked, and H′ compared.
  - `PublicKey::check` is the key's checks without the arithmetic, for reading certificates.
- **`crypto::ecdsa`**: ECDSA checked (FIPS 186-5, 6.4.2) on P-256 and P-384.
  - The DER signature is read strictly: one SEQUENCE of two INTEGERs, short lengths, each in its shortest form and positive, nothing after. The same r and s in another encoding is refused, so a signature has one form.
  - r and s must be in [1, n − 1]. The hash is cut to the curve's size; u₁G + u₂Q must not be the identity, and its x mod n must equal r.
- **`crypto::p384`**: NIST P-384 for verification, on the same code as P-256. A new `crypto::montgomery` holds P-256's Montgomery arithmetic, now generic over the limb count (4 for P-256, 6 for P-384), and the complete addition formula both curves share.
- **`crypto::p256`**: `Scalar::invert` and `Scalar::is_zero`, for ECDSA.
- **`crypto::sha2`**: SHA-384 (SHA-512 from FIPS 180's other initial state, cut to 48 bytes).
- **`Suite`** has four new methods: `rsa_pkcs1_verify`, `rsa_pss_verify`, `ecdsa_p256_verify`, `ecdsa_p384_verify`.
  - Ours are the modules above.
  - `Audited`'s are BearSSL's 0.6 code, copied unchanged from the same checked tarball as before (25 files; `ports/bearssl/UPSTREAM` lists them):
    - `br_rsa_i31_pkcs1_vrfy`, its padding check included;
    - `br_ecdsa_i31_vrfy_raw` over `ec_p256_m31` and `ec_prime_i31`.
  - BearSSL 0.6 has no PSS: there `Audited` opens the signature with BearSSL's RSA (`br_rsa_i31_public`), and ours reads the PSS block.
  - Ours decides which keys are allowed and reads ECDSA's DER, so both suites refuse the same things.
- **`tls::x509`**:
  - `PublicKey` (Ed25519, P-256, P-384, RSA) and `Algorithm` (Ed25519, ECDSA, RSA PKCS #1, RSA-PSS, each with its hash), and `verify`, which checks a signature only when the key and the algorithm go together.
  - **Certificates' signature algorithms**: Ed25519 (no parameters), ecdsa-with-SHA256/384/512 (no parameters), sha256/384/512WithRSAEncryption (NULL parameters, exactly). SHA-1, MD5 and PSS in a certificate are UnsupportedCertificate.
  - **Keys**:
    - rsaEncryption with NULL; the RSAPublicKey's two INTEGERs positive and minimal; refused unless 2048 to 4096 bits.
    - id-ecPublicKey on prime256v1 or secp384r1, uncompressed, the point on its curve. Other curves (P-521) are UnsupportedCertificate.
  - Name chaining, validity times, basicConstraints, keyUsage and the rest are as before, for every key kind.
- **`tls`**:
  - The ClientHello's `signature_algorithms` holds nine schemes: ed25519, ecdsa_secp256r1_sha256, ecdsa_secp384r1_sha384, rsa_pss_rsae_sha256/384/512, and rsa_pkcs1_sha256/384/512. Without `signature_algorithms_cert`, the list also says what certificates may be signed with (RFC 8446, 4.2.3), so PKCS #1 is in it: the public web's RSA chains are signed with it.
  - **CertificateVerify**: the scheme must be one we offered and fit the leaf's key - an ECDSA scheme names its curve; RSA-PSS needs an RSA key. PKCS #1 v1.5 is refused there (RFC 8446 forbids it). A scheme that does not fit is IllegalParameter; a signature that does not check, DecryptError.
  - As a server, it still signs with Ed25519 only.
- **`tlsget`**: its message for an anchor it cannot read names the key kinds it can.
- **Test certificates** (`tls/tests/make-certs.sh public-web`, which makes only these and keeps the rest):
  - an RSA chain: a 4096-bit root signing a 2048-bit intermediate with SHA-384, which signs a 2048-bit leaf with SHA-256;
  - an ECDSA chain: a P-384 root and intermediate, with P-256 and P-384 leaves signed with SHA-384, as Let's Encrypt's E-series are;
  - and three leaves that must be refused: a 1024-bit RSA key, a SHA-1 signature, a P-521 key.
- **`tls64-test` and `aarch64-tls-test`** (TheKernel's `kernel64/scripts/tls-test.sh`):
  - `tlsget` on the machine to three `openssl s_server`s on the host - RSA, ECDSA with a P-256 leaf, ECDSA with a P-384 leaf - each chain checked to its root on the disk, and each page read;
  - then the RSA server asked with the ECDSA root, which is refused.
- **Coverage**: `crypto` is in `tools/coverage.py` now, with a floor of 97.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Whose RSA and ECDSA | Ours, with BearSSL's beside them in `Audited`, the Wycheproof and OpenSSL cases run on both, and a differential test | BearSSL's alone (the fallback MaK-WSL allowed): the house's rule is its own implementation beside an audited one, as for every algorithm since K177; RSA verification is small enough to write |
| PKCS #1 v1.5 | The expected block built and compared whole | Parsing the opened block for its DigestInfo: Bleichenbacher's 2006 forgery for e = 3, and its returns in libraries that parsed loosely |
| RSA sizes | 2048 to 4096 bits; e odd, 3 to 2³² − 1 | Under 2048: breakable, and not issued since 2013. Over 4096: no public CA uses it, and each doubling costs eight times. A larger e: no real key has one |
| PSS's salt | The hash's length only | Any length: TLS 1.3 fixes it, and a certificate signed with PSS is refused anyway (no public CA issues them) |
| ECDSA's DER | Strict: shortest forms, positive, nothing after | BER's leniency: one signature in many encodings - malleable, and a known source of checking bugs (Wycheproof's ~300 invalid encodings each) |
| P-384 | Built now, on the same arithmetic as P-256 (`montgomery`, generic over limbs) | Not done: Let's Encrypt's and Google's ECDSA roots and intermediates are P-384, so ECDSA chains would still fail. A second copy of P-256's code for six limbs: two places for one bug |
| Where the key checks happen | When the certificate is read: size, oddness, the exponent, the point on its curve; the arithmetic only when a signature is checked | All at reading: R² mod n for every root on every connection (bug 1) |
| Constant time | Not needed for this code, and not counted by `crypto-ct-test`: all of it is public values | P-384's arithmetic is constant time anyway, being P-256's |
| PKCS #1 schemes in ClientHello | Offered | Left out: RFC 8446 says the list then governs certificates too, and servers with RSA chains would have to refuse us |

## How it was written

From the bottom up:
1. SHA-384.
2. RSA, PKCS #1 v1.5 and PSS, against Wycheproof and OpenSSL.
3. ECDSA on P-256 (`Scalar::invert`), against the same.
4. BearSSL's RSA and ECDSA in `Audited`, and the differential test.
5. P-256's Montgomery code made generic, then P-384 on it.
6. `x509`'s keys and algorithms, then `tls`'s CertificateVerify and ClientHello.
7. The test chains with OpenSSL, the tests against `s_server`, and last the boot test.

## Bugs

### 1. Every root's RSA arithmetic was done on every connection

- **Evidence.** Self-review: reading a certificate called `rsa::PublicKey::new` to check its key, and `Anchors::check` reads every trust anchor on every connection.
- **Cause.** `new` also computes R² mod n for Montgomery's arithmetic: 8192 modular doublings for a 4096-bit key. A browser trusting a hundred RSA roots would do that a hundred times before checking one signature.
- **Fix.** `rsa::PublicKey::check` does the key's checks - size, oddness, the exponent - and nothing else. `x509` uses it; the arithmetic is done only for a key whose signature is checked.
- **Proof.** `tls`'s tests went from 25 s to 14 s (most of them read the test roots many times), and every test passes as before.

### 2. PSS's decoding could have read past a short block

- **Evidence.** Self-review, when PSS's decoding was split out so that `Audited` could use it after BearSSL's RSA: `pss_opened` took any slice, and indexed `em[em_length - 1]`.
- **Cause.** Within `PublicKey` the opened block was always n's length. As a function of its own, a shorter block - from a future caller's mistake - would have panicked.
- **Fix.** The block must be EM's length or one byte longer (with a zero top byte); otherwise the signature is Forged. Then the indexing follows.
- **Proof.** All PSS cases pass for both suites.

### 3. The test's servers kept the shared test lock after the test ended (2 h 27 min), blocking all boot tests

- **Evidence.** The coordinator (2026-12-10): the three `openssl s_server`s that the first tls64-test started (RSA, ec-leaf, ec384-leaf) were still running 2 h 27 min after it passed, holding `/tmp/taaj-test64.lock`. Every boot test on the machine waited, mine included, until they were killed by hand.
- **Cause.** Two faults in `tls-test.sh`.
  - **The servers were never stopped.** `server` was called as `port=$(server ...)`, in a subshell, so `servers="$servers $!"` changed the subshell's copy; the script's own list stayed empty, and its `kill $servers` killed nothing.
  - **They kept the lock.** `flock` runs the test with the lock's descriptor open, and a child inherits every open descriptor. So the servers held the lock for as long as they lived.
- **Fix.**
  - Each server is started from the script's own shell, its port chosen first, so its pid is recorded.
  - It is started through a small `python3` wrapper that closes every descriptor above 2 (`os.closerange`), whatever number `flock` gave the lock, and then becomes `s_server` (`execvp`, the same pid).
  - A trap on EXIT, INT and TERM stops every server, however the script ends.
- **Proof.** A server started this way under `flock` on a lock file of its own had only stdin, stdout, stderr and its socket open, and was gone when its shell ended, with no one holding the lock. After `make tls64-test` and `make aarch64-tls-test`, `pgrep -f "s_server.*tls/tests/certs"` finds nothing, and `lslocks` shows nothing of mine on `taaj-test64` (testing note).

## How I checked it

- **`crypto`, `cargo test --release --features c,audited`**: all pass for ours and for the audited suite.
  - **Wycheproof** (`tests/vectors/wycheproof-*.txt`, made by `tools/vectors.py --signatures`):
    - ecdsa_secp256r1_sha256: 484 cases (174 valid, 310 invalid);
    - ecdsa_secp384r1_sha384: 504 cases (194 valid, 310 invalid);
    - rsa_signature_2048_sha256: 259 cases;
    - rsa_pss_2048_sha256_mgf1_32: 108 cases.
    - Every valid case checks, every invalid one is refused, in both suites. Among the invalid ones: ECDSA lengths in long form, with leading zeros, wrong or indefinite; r and s replaced by r ± n or r + 256n; DigestInfos with long or wrong lengths, removed, or with bytes appended.
  - **OpenSSL's** (through Python's `cryptography`):
    - RSA: 48 signatures - keys of 2048, 3072 and 4096 bits and one with e = 3; PKCS #1 and PSS; SHA-256, -384 and -512;
    - ECDSA: 27 on P-256 and 27 on P-384, with each hash.
    - Each checks; with any one bit changed, or another message's hash, it does not.
  - **The differential test**: OpenSSL's signatures changed at random (a bit of the signature, the hash or the key) and checked by both suites, with the same answer each time. The same for P-256 and P-384 keys.
  - **Unit tests**:
    - SHA-384 against FIPS 180's examples, whole and in pieces;
    - RSA keys out of range (2040 and 4097 bits, even, e of 0, 1, 2, or more than 32 bits);
    - ECDSA's strict DER and the ranges of r and s;
    - P-384's constants rebuilt by doubling, k × G against OpenSSL, inverses, and points off the curve.
- **`tls`, `cargo test --features audited`: 32 tests** (3 new), and the OpenSSL tests (1 new).
  - **The chains**, for both suites:
    - the RSA and ECDSA chains each check to their roots, with the right key kind back, by name and by address;
    - the 1024-bit, SHA-1 and P-521 leaves are UnsupportedCertificate;
    - the wrong intermediate, no intermediate, and the other root untrusted are UnknownCa.
  - **Every byte changed**: every byte of the RSA and the ECDSA leaf, and every third byte of their intermediates. Each is refused, or (where the byte is not signed or changes nothing read) gives the same key; never a panic.
  - **Keys and algorithms must match**: ec-leaf's signature checks only with its issuer's key and its own algorithm.
  - **Against `openssl s_server`**, for both suites:
    - RSA with `-sigalgs` forcing rsa_pss_rsae_sha256, then _sha384, then _sha512;
    - ECDSA with a P-256 leaf, and with a P-384 leaf;
    - each a page read over TLS 1.3.
    - To be sure CertificateVerify is really checked, I made the client take rsa_pss_rsae_sha384 as SHA-256 for one run: the test failed with DecryptError on that server, as it should. Then I put the line back.
  - The existing tests are unchanged in what they check. Two needed new expectations: the ClientHello's signature list is now nine schemes long; and the "rsa" leaf (an RSA key under the Ed25519 intermediate) is accepted now.
- **`make crypto-ct-test`**: passes, every count as reviewed. P-256's functions are the same after the move to `montgomery`. The new code - RSA, ECDSA, P-384 - is not in its list: it handles public values only.
- **`python3 tools/coverage.py tls crypto`**: `tls` 96.6% (floor 96), `crypto` 97.1% (new floor 97).
- **Boot tests** (touched-parts: boot64-test, aarch64-test, tls64-test, aarch64-tls-test; and tcp64-test, whose `tlsget` uses the changed client with the Ed25519 chain): see the testing note.

## Not done

- **RSA-PSS keys** (id-RSASSA-PSS, `rsa_pss_pss_*`) and PSS-signed certificates: no public CA issues them.
- **P-521**, and ECDSA with compressed points.
- **A server with an RSA or ECDSA key**: as a server, `tls` still signs with Ed25519.
- **`signature_algorithms_cert`**: not sent, so the one list governs both. That is what RFC 8446 says to do when the lists are the same.
- **A differential test of PSS's padding** against an implementation other than ours: BearSSL 0.6 has none, so `Audited`'s PSS uses BearSSL's RSA arithmetic and our block reading. Wycheproof's 108 cases and OpenSSL's 24 signatures are the independent checks.
- **The browser's root store**: which roots TheTaaJ trusts is browse-3's (MaK-WSL's).

## Testing note

- `cd crypto && cargo test --release --features c,audited`; `make crypto-ct-test`.
- `cd tls && cargo test --features audited` (the OpenSSL tests need `openssl` on the host; they say so when it is missing).
- `make tls64-test` and `make aarch64-tls-test`: "tls64-test passed" and "aarch64-tls-test passed"; their logs are `build/tls64.log` and `build/aarch64/tls.log`, with s_server's beside them.
- Run on TheJat-WSL, 2026-12-10, one at a time under `/tmp/taaj-test64.lock`, after bug 3's fix:
  - tls64-test passed;
  - aarch64-tls-test passed;
  - boot64-test passed;
  - aarch64-test "all passed" (its "KERNEL STACK OVERFLOW" lines are the fault-stack boots, on purpose);
  - tcp64-test passed (its `tlsget`, with the Ed25519 chain, through the changed client).
- After each of them, no `openssl s_server` was left running (`pgrep -x openssl` found none), and no lock holder was this tree's.
- On TheTaaJ: `tlsget ADDRESS PORT NAME ROOT.der` with an RSA or ECDSA root.
- `tools/ready-check.py` will find this branch's unnumbered entries (lanes-1's, spawn-1's, wifi-1's, wifi-2's and this one) until the earlier ones are merged.
