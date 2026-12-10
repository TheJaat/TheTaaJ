# TLS servers with ECDSA P-256 keys (tls-3)

*Journal entry #NNN · tls-3, written on TheJat-WSL, 2026-12-10: tls-2's Not done, "a server with an RSA or ECDSA key" - its ECDSA half. Stacked on tls-2.*

## Why

TheTaaJ's TLS server could sign only with Ed25519. Few clients take an Ed25519 certificate: browsers do not, and a public CA does not issue one. ECDSA on P-256 is what nearly every client expects of a server today. So a TheTaaJ server that anyone else should reach needs an ECDSA key: signing, where tls-2 only checked.

Signing is secret-key code. A verifier handles public values; a signer handles the private key and a nonce, and either one leaking - through a timing, a branch, a weak random number - gives the key away. ECDSA is unforgiving: a few bits of a few nonces are enough to recover the key with a lattice attack. So this step is held to the crate's strictest rules.

## What it is

- **`crypto::ecdsa::sign_p256(private, hashed, digest)`**: r || s.
  - **The nonce is RFC 6979's**: HMAC-DRBG under the message's own hash, seeded with the private key and the hash. No randomness, so no random source can weaken it, and the same key and message always give the same signature.
  - **k G** comes from P-256's constant-time Montgomery ladder.
  - **1/k** is k^(n-2) with a fixed exponent, every multiplication done and kept by mask (`Scalar::invert`).
  - **r and s** come from masked Montgomery arithmetic: s = (e + r d)/k.
  - **The candidate k's range** (1 to n - 1) is checked by mask (`Scalar::from_bytes_checked`, bug 1). The one branch left is the RFC's own decision to take k or draw again, which goes the other way about once in 2^32 keys.
  - **Wiped after use**: the private scalar, k, 1/k, and the DRBG's K and V.
  - **s is not made "low"** (s <= n/2): TLS neither asks for that nor refuses a high s. RFC 6979's examples, OpenSSL's deterministic signatures and BearSSL's signer all give s as computed, and these are compared with them byte for byte.
  - **`public_p256(private)`**: the public key, by the same ladder.
  - **`encode_der`**: r || s as DER.
- **`Scalar::is_zero`** now reads every limb, whatever the first (the private key and the nonce are asked it).
- **`Suite::ecdsa_p256_sign`**, in both suites. `Audited` uses BearSSL's `br_ecdsa_i31_sign_raw` over `ec_p256_m31`, whose nonce is RFC 6979's too (`hmac_drbg.c`: two files more from the same checked tarball).
- **`tls`**:
  - **`ServerConfig::key: ServerKey`** is `Ed25519(seed)` or `EcdsaP256(scalar)`; the server refuses a key that is not its leaf certificate's.
  - With an ECDSA key the server needs the client to offer `ecdsa_secp256r1_sha256` (else handshake_failure), and signs CertificateVerify with it. With Ed25519, as before.
  - The key is wiped when the connection ends, and the caller's copy as soon as the server has it.
- **`tls::keyfile::read`**: a server's key from a file.
  - It reads PKCS #8 (RFC 5208 and 5958) holding an EC key (RFC 5915) or Ed25519 (RFC 8410), or SEC 1's ECPrivateKey alone.
  - Strictly: x509's DER rules, P-256 only, the scalar 32 bytes in 1 to n - 1, a public key if given equal to d G, nothing after.
  - Errors: `Malformed`, `Unsupported`, `BadKey`.
- **`tlsserve PORT COUNT KEY CERTIFICATE...`** (on the TLS tests' disks; its manifest: the ordinary `net`, the files to read): a page over TLS 1.3 from the machine, with the audited suite, as `tlsget` uses for real secrets.
- **The test files** (`make-certs.sh keys`): the existing test keys as DER, made from their PEM files - PKCS #8 for the ECDSA, Ed25519 and RSA leaves and SEC 1 with and without the public key.
- **tls64-test and aarch64-tls-test**: the machine runs `tlsserve` with the ECDSA chain. The host's `openssl s_client`, through a forwarded port and trusting only the ECDSA root, checks the chain, the name and the CertificateVerify, and gets the page. Then tls-2's `tlsget` checks as before.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The nonce | RFC 6979, deterministic | A random k: a weak or repeated random number gives the key away (as it did for the PlayStation 3, and for Android's Bitcoin wallets in 2013); RFC 6979 needs no randomness at all, and can be checked byte for byte |
| k's range check | A mask, one branch on its result | `Scalar::from_bytes`: its comparison was compiled into branches on k's top words (bug 1) |
| Low s | Not normalized | Normalizing: TLS does not ask; it would make our signatures differ from RFC 6979's examples, OpenSSL's and BearSSL's, which are the checks |
| Where the hash comes from | SHA-256 for TLS's scheme; `sign_p256` takes SHA-384 and -512 too (RFC 6979's examples have them) | SHA-256 only: the examples are what show the DRBG right |
| Key files | PKCS #8 and SEC 1 DER, strict | PEM: base64 around the same DER, for a later step; encrypted PKCS #8: a passphrase on a server is for another day |
| The suite in `tlsserve` | `crypto::Audited`, as `tlsget` | Ours: the house's rule for real secrets |
| RSA signing | Not in this step | Its secret-key arithmetic (CRT exponentiation with a private exponent, blinding) is much larger to make constant time |

## Bugs

### 1. The nonce's range check branched on the nonce

- **Evidence.** `make crypto-ct-test`, with the signing path added to branches.py: three conditional branches in `Nonces::next` where one was expected. Read in the assembly, two of them were `cmpq` and `jb` on the candidate k's top 64-bit words, against n's.
- **Cause.** `Scalar::from_bytes` answers with an `Option`, from `below()`'s `bool`. With the borrow wanted only as a yes or no, the compiler turned the subtraction into comparisons with early exits - on a secret value. For a random k they nearly always go the same way, but which way, and how far, is a fact about k's top bits.
- **Fix.** `Scalar::from_bytes_checked`: the borrow and k's non-zero-ness become one mask through `black_box`; `Nonces::next` branches only on that mask, the RFC's take-or-retry.
- **Proof.** `crypto-ct-test`: `Nonces::next` has one branch on each CPU, read in the assembly: a `cmpq $0` / `jne` (x86-64) and a `cbnz` (AArch64) on the mask.

### 2. The test key files: `openssl pkey -outform DER` wrote SEC 1, not PKCS #8

- **Evidence.** The first files called `*.key.der` were 121 bytes, the same for both "formats"; `openssl asn1parse` showed both were ECPrivateKey.
- **Cause.** OpenSSL writes an EC key's DER in its traditional (SEC 1) form unless asked for PKCS #8.
- **Fix.** `openssl pkcs8 -topk8 -nocrypt` for the PKCS #8 files, named `*.pk8.der`; SEC 1 named `*.sec1.der`. `make-certs.sh keys` makes them.

### 3. tlsserve on every test disk left one under the minimum free space

- **Evidence.** tls64-test's first run stopped before booting: "FAIL: disk-room: build/tls64.log.disk has 173 blocks free of 3072 (692 KiB) after its files".
- **Cause.** `tlsserve` (241 KB) was in `DISK_PROGRAMS`, so it went on every test disk. The 12 MiB ones were left under `TEST_DISK_MIN_FREE` (192 blocks), and every test using one would have stopped the same way.
- **Fix.** `tlsserve` is put only on the two TLS tests' disks, which are now the boot tests' size (16 MiB, `BOOT_TEST_DISK_BLOCKS`). Every other disk is as before.
- **Proof.** The tests in the testing note, rerun.

## How I checked it

- **`crypto`, `cargo test --release --features c,audited`** - all pass, for ours and for BearSSL's:
  - **RFC 6979's A.2.5** for P-256, SHA-256, -384 and -512, "sample" and "test": k itself, then r and s, exactly. The public key from the private one, as A.2.5 gives it. Each signature checks in DER.
  - **OpenSSL's deterministic ECDSA** (host-ecdsa-sign.txt: 36 signatures by 4 keys, each hash; made by `vectors.py --signing`, the same file every run): each suite gives the same bytes.
  - **Every message of Wycheproof's P-256 file** signed with A.2.5's key: each signature checks with both suites' verifiers.
  - **The differential test**: random keys, messages and hashes, the same signature bytes from ours and BearSSL's; keys of 0 and above n refused by both.
  - **Refusals**: a key of 0 or n or more, a hash of the wrong length; `encode_der`'s padding and shortest forms, read back by the strict reader.
- **`make crypto-ct-test`**: passes; new and reviewed:
  - `sign_with`: 1 branch, on whether k G came back as the identity, which it cannot for k in 1 to n - 1;
  - `Nonces::next`: 1, the take-or-retry;
  - `Scalar::invert`: 1, the loop counter;
  - `Scalar::mul` and `Scalar::is_zero`: 0.
- **`tls`, `cargo test --features audited`: 34 tests** (2 new) and the OpenSSL tests (1 new):
  - **Our client and our server with the ECDSA chain**, both suites: the handshake, a line across.
  - **The server refuses** a key that is not the leaf's, and a key of 0. A client that does not offer `ecdsa_secp256r1_sha256` gets handshake_failure from an ECDSA server, not from an Ed25519 one.
  - **Key files**: PKCS #8 and both SEC 1 forms give the same scalar, whose public key is the leaf certificate's; Ed25519's PKCS #8 gives the test seed. P-384 and RSA are Unsupported; a public key that is not the key's and a scalar of 0 are BadKey. Every file cut at every length is an error, every byte changed is no panic, and a byte after the end is refused.
  - **`openssl s_client` to our ECDSA server**, both cipher suites: "Verify return code: 0 (ok)", the peer signature type ECDSA, the echo.
- **Coverage**: `crypto` 97.5% (floor 97), `tls` 96.8% (floor 96).
- **Boot tests** (touched-parts: tls64, aarch64-tls, crypto-ct, boot64, aarch64): see the testing note.

## Not done

- **RSA signing** (a server with an RSA key): the private-key arithmetic, constant time and blinded, is a step of its own.
- **PEM key files**, and encrypted PKCS #8.
- **ECDSA P-384 signing** (`ecdsa_secp384r1_sha384`): P-256 is what clients expect; P-384's arithmetic is there, for checking.
- **Choosing between several keys** by what the client offers: a server has one key.
- **A server's chain checked against a root** before serving: the server checks only that its key is the leaf's.

## Testing note

- `cd crypto && cargo test --release --features c,audited`; `make crypto-ct-test`.
- `cd tls && cargo test --features audited` (the OpenSSL tests need `openssl` on the host).
- `make tls64-test` and `make aarch64-tls-test`: s_client's view of the machine's server is `build/tls64.log.sclient` (and aarch64's).
- Run on TheJat-WSL, 2026-12-10, one at a time under `/tmp/taaj-test64.lock`: tls64-test and aarch64-tls-test passed - on both CPUs s_client said "Verify return code: 0 (ok)", "Peer signature type: ecdsa_secp256r1_sha256" and got the page - crypto-ct-test passed, boot64-test passed, aarch64-test "all passed"; no openssl left after them.
- On TheTaaJ: `tlsserve 8443 1 ec-leaf.pk8.der ec-leaf.der ec-intermediate.der`; from another machine, `openssl s_client -connect ADDRESS:8443 -CAfile ec-root.pem -servername taaj.test`.
