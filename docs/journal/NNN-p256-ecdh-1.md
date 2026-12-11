# ECDH on P-256 (p256-ecdh-1)

*Journal entry #NNN · p256-ecdh-1, written on TheJat-WSL, 2026-12-11: for MaK-WSL's Bluetooth pairing (LE Secure Connections needs a P-256 DHKey). Stacked on wifi-2, whose `crypto::p256` it uses.*

## Why

Bluetooth's LE Secure Connections pairing agrees a key by ECDH on P-256. Each side has a private key and sends its public key, and both compute the DHKey, the X coordinate of their own private key times the other's public key. MaK-WSL's `btd` needs that one operation. wifi-2's `crypto::p256` already multiplies a point by a scalar, but as SAE uses it: on values that are secret only for one exchange, through `Suite::p256_mul`, which hands back the whole product.

ECDH is secret-key code, held to the same rules as tls-3's signing:
- the private key is long-lived;
- the peer's point comes from whoever is in radio range;
- an invalid point that is accepted (the invalid-curve attack) gives away the private key a few bits at a time;
- a timing that depends on the key gives it away too.

## What it is

- **`crypto::p256::ecdh(secret: &[u8; 32], peer: &[u8; 64]) -> Option<[u8; 32]>`** gives the shared secret: x of secret times peer, big-endian (SEC 1, 3.3.1; the primitive of NIST SP 800-56A). It returns None in each of these cases:
  - **The peer's point is not one.** Either coordinate is not below p, or the point is not on the curve (`EcPoint::from_bytes`). The identity has no affine x and y, so 64 bytes cannot name it: all zeros is off the curve.
  - **The secret is not in 1 to n - 1.** This is checked by mask (`Scalar::from_bytes_checked`), and the one branch is on the mask's result.
  - **The product is the identity.** P-256's cofactor is 1, so this cannot happen for a valid point and a valid secret. It is still refused, as a second line.
- **The multiplication** is the existing constant-time Montgomery ladder. x is made affine by Fp's fixed-exponent inverse, through `EcPoint::to_bytes`.
- **Wiping:**
  - `ecdh` wipes the secret scalar, the product, and the product's affine bytes.
  - The ladder now wipes its own two working points before returning (bug 1).
  - `EcPoint::wipe` is new.
- **`Scalar::from_bytes_checked`** gives the value and an all-ones mask if it is in 1 to n - 1. It is the same as tls-3's, which this branch does not have.
- **`Suite::p256_ecdh`** is in both suites, with `Err(BadKey)` for any refusal:
  - **Ours** calls `p256::ecdh`.
  - **Audited** uses BearSSL's `br_ec_p256_m31` `mul`, through the existing `__taaj_audited_p256_mul`: BearSSL decodes the point, refuses one off the curve, multiplies, and gives x.
  - **The secret's range is ours to decide in both suites.** BearSSL takes any 32 bytes as the scalar. So both refuse the same secrets.
  - **An all-zero result is refused.** That is how BearSSL encodes an identity product, and it reports success with it.
  - No BearSSL file is new.
- **Test vectors** (`crypto/tools/vectors.py --ecdh DIR`):
  - `tests/vectors/nist-ecdh-p256.txt` holds NIST CAVS's KAS ECC CDH primitive cases for P-256 (25, from `ecccdhtestvectors.zip`).
  - `tests/vectors/wycheproof-ecdh-p256.txt` holds Wycheproof's `ecdh_secp256r1_ecpoint_test.json` cases (354 of 355, 91 KB).
- **`make crypto-ct-test`** now counts `p256::ecdh`, its `shared_x` (the secret part, a function of its own so the check can find it), and `Scalar::from_bytes_checked`.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The interface | 32 bytes of secret and 64 of peer point (x \|\| y) in; 32 bytes of x out | SEC 1's 65 bytes with the 04 prefix: Bluetooth sends x and y without it, and the prefix is one more thing to check. A compressed point: Bluetooth does not use one |
| The answer | x only | The whole point: ECDH's shared secret is x (SEC 1, SP 800-56A, Bluetooth's DHKey), and y is one more secret to wipe |
| An invalid secret | None | Reducing it mod n: a key of 0 or n is a broken key, and silently making it another one hides that |
| The zero check on the secret | Kept, though an identity product refuses a secret of 0 anyway | Leaning on the identity check alone: it would then be the only thing between a zero key and an all-zero secret |
| Which side checks the range in Audited | Ours, before BearSSL | BearSSL's: it reduces or takes any scalar, so the two suites would refuse different secrets |
| The Bluetooth debug key | An ordinary valid point here | Refusing it in crypto: it is a valid key, published so that air traces can be read. Refusing it is Bluetooth's policy (`btd`'s), not the arithmetic's |
| Wycheproof's compressed-point case ("acceptable") | Left out | A 64-byte x \|\| y cannot carry it; its 8 encoding failures are kept as "none", the input a caller with 64 bytes cannot give |

## Bugs

### 1. The ladder left its working points on the stack

- **Evidence.** I read `EcPoint::multiply` while writing `ecdh`'s wiping. It returns r0, and r0 and r1 go out of scope unwiped.
- **Cause.** wifi-2 wrote the ladder for SAE, whose scalars are random per exchange. Nothing about them outlives the commit, so a leftover was not counted as a leak. With a long-lived ECDH key, the last r1 is the product plus the point, and both are computable from the key.
- **Fix.** `multiply` copies the product out, wipes r0 and r1 with `ct::wipe_value`, and returns the copy. `shared_x` wipes the copy.
- **Proof.** The tests pass with the wipes in place, and `crypto-ct-test`'s count for `EcPoint::multiply` is unchanged (1, the loop counter). I did not add a test that reads the stack for the ladder's leftovers. `tests/wiping.rs`'s method covers the AEADs' keys, not the ladder.

### 2. The zero check on the secret is not visible to any test

- **Evidence.** A mutation, `from_bytes_checked` returning only `below`, left every test passing. Without the zero check, a secret of 0 makes the ladder give the identity, and `shared_x` refuses that.
- **Cause.** This is two checks for one fault, not a fault. A secret of 0 is refused whichever way.
- **Fix.** None needed. The zero check stays (design decisions) and is written down here. A second mutation, `from_bytes_checked` returning only the non-zero mask, fails the test "ours: secret above n". So the upper bound is tested.

### 3. Small, caught at once

- **vectors.py's new mode first anchored on tls-2's `--signing` mode,** which this branch (from wifi-2) does not have. The script printed its usage, and the mode now sits at the start of `main()`.

## How I checked it

- **`crypto`, `cargo test --release --features c,audited`.** All pass, for ours and for BearSSL's:
  - **NIST CAVS's KAS ECC CDH primitive test, [P-256]:** all 25 cases (dIUT and QCAVS in, ZIUT out), exactly.
  - **Wycheproof's `ecdh_secp256r1_ecpoint` cases:** all 330 valid shared secrets exactly, and all 16 invalid-curve points refused. The 8 encoding failures (compressed, empty) cannot be given as 64 bytes.
  - **The Bluetooth Core Specification's P-256 sample data (Vol 3, Part H, Appendix D.1):**
    - Both private keys give their public keys.
    - Both sides give the DHKey `ec0234a3...73bfa698`.
    - Device A's key is the specification's debug key, used as an ordinary peer point.
    - I could not reach the specification's PDF from here. The values are as I have them from the appendix, and they are confirmed against each other by Python's `cryptography` (OpenSSL): both private keys give exactly these public keys, and ECDH gives exactly this DHKey.
  - **Refusals, by both suites:**
    - a point off the curve (y's last bit changed);
    - 64 zero bytes (where the identity would be);
    - x = p;
    - a secret of 0, n, or 0xff...ff.
  - **The differential test (`p256_ecdh`):**
    - Inputs: random secrets, and peers that are random multiples of the generator.
    - About one round in six flips a bit of the point, and others set the secret to 0, n, or all ones.
    - Both suites give the same shared secret or both refuse.
- **Mutations:** see bug 2. Dropping the upper bound is caught. Dropping the zero check is not, because the identity check covers it.
- **`make crypto-ct-test`** passes. New and read in the assembly, on x86-64 and AArch64:
  - **`p256 ecdh`: 2 branches.**
    - The first is on whether the peer's point decoded (public).
    - The second is `cmpq $0` / `je` on x86-64 and `cbz` on AArch64, on the range mask after `black_box`. The mask itself is computed with `sete`/`setne`/`and`, with no branch.
  - **`p256 shared_x`: 1 branch,** on whether the product was the identity. That cannot happen for a valid secret.
  - **`Scalar::from_bytes_checked`: 0.**
  - **`EcPoint::multiply` is still 1.**
- **Coverage:** `crypto` 97.8% of lines. This branch's `tools/coverage-floor` has no crypto line (tls-2 adds "crypto 97"), and 97.8 is above it.
- **Boot tests** (touched-parts): see the testing note.

## Not done

- **A stack test for the ladder's wipes** (bug 1): `tests/wiping.rs`'s method reads leftovers after a call, and the ladder's frame is deeper than the AEADs'.
- **Generating an ECDH key pair:** `btd` makes its own private key from the random source, and `Suite::p256_mul` with the generator gives the public key. A `keypair()` here would need the kernel's random source in crypto. *Closed by p256-points-1: `keypair` takes the random source as a function.*
- **Compressed points and the 04 prefix:** Bluetooth sends x and y raw. TLS's ECDHE on P-256 (secp256r1 key shares) would want the 65-byte form, and it is a later step for tls. *Closed by p256-points-1: `EcPoint::from_sec1`, `to_uncompressed`, `to_compressed`, `ecdh_uncompressed`.*
- **ECDH on P-384:** no user yet.

## Testing note

- `cd crypto && cargo test --release --features c,audited`; `make crypto-ct-test`.
- `cd crypto && python3 tools/vectors.py --ecdh DIR` remakes the two files from `KAS_ECC_CDH_PrimitiveTest.txt` (in NIST's `ecccdhtestvectors.zip`) and Wycheproof's `testvectors_v1/ecdh_secp256r1_ecpoint_test.json`, both put in DIR.
- Run on TheJat-WSL, 2026-12-11, one at a time under `/tmp/taaj-test64.lock` (touched-parts: crypto-ct, boot64, aarch64): crypto-ct-test passed, boot64-test passed ("disk check: all 10 checks passed"), aarch64-test "all passed".
