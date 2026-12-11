# P-256 points in SEC 1's formats, and key pairs (p256-points-1)

*Journal entry #NNN · p256-points-1, written on TheJat-WSL, 2026-12-11: p256-ecdh-1's Not done. Stacked on p256-ecdh-1 (and so on wifi-2).*

## Why

p256-ecdh-1 took the peer's point only as 64 bytes, x || y. That is how Bluetooth and SAE send it, but not how others do:
- **TLS 1.3's P-256 key share** is SEC 1's uncompressed form, `04 || x || y` (RFC 8446, 4.2.8.2). Nothing else is allowed.
- **Certificates and other protocols** may carry the compressed form, `02`/`03 || x`, 33 bytes.
- **Wycheproof's one compressed ECDH case** had to be left out of p256-ecdh-1.

Every user of ECDH also needs a key pair to start with: a private key drawn in 1 to n - 1, and its public point. MaK-WSL's `btd` was going to write that draw itself, which is one more place to get it wrong.

## What it is

- **`EcPoint::from_sec1(bytes)`** decodes SEC 1 (2.3.4) strictly:
  - **65 bytes `04 || x || y`:** both coordinates below p, the point on the curve (`from_bytes`, as before).
  - **33 bytes `02 || x` or `03 || x`:**
    - x must be below p;
    - y is the square root of x³ - 3x + b, which is rhs^((p+1)/4) because p ≡ 3 mod 4. It is computed by the fixed-exponent power `Fp::sqrt`, with the sign picked by mask (`from_x`, as SAE's map uses);
    - y is then checked by squaring, because an x with no point has no root and the power gives garbage.

    The point is public, but the code is the same constant-time path a secret one would take.
  - **Anything else is None:** the identity's `00`, any other prefix, a prefix that doesn't match the length, any other length, or nothing at all.
- **`EcPoint::to_uncompressed() -> Option<[u8; 65]>`** and **`to_compressed() -> Option<[u8; 33]>`**: None for the identity, which SEC 1 encodes as `00` and which no caller should send.
- **`p256::ecdh_uncompressed(secret, &[u8; 65])`**: `ecdh` for TLS's key share, refusing any prefix but `04`. It takes the uncompressed form only, by its type, because RFC 8446 allows nothing else. A caller with a compressed point decodes it with `from_sec1` and passes `to_bytes()` to `ecdh`.
- **`p256::keypair(random) -> Option<(SecretKey, [u8; 64])>`:**
  - It draws 32 bytes from `random` until they are in 1 to n - 1 (`Scalar::from_bytes_checked`, by mask), at most 32 times. That is the same bound as SAE's `draw`. A draw is refused about once in 2^32, so 32 refusals in a row mean the source is broken, and the answer is None.
  - The public key is secret × G by the constant-time ladder (`public_of`, its own function for the branch count), with the product wiped.
  - **`SecretKey` wipes itself on drop** (`ct::wipe`). The caller reads it through `as_bytes()` and cannot forget to wipe it. Its `Debug` shows no bytes. A refused draw is a `SecretKey` too, so it is wiped as well.
- **Test vectors:** `vectors.py --ecdh DIR` now also writes `tests/vectors/wycheproof-ecdh-p256-sec1.txt`, which has all 355 cases with the public key exactly as Wycheproof gives it. The two earlier files come out byte for byte the same.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the formats live | `EcPoint::from_sec1` / `to_uncompressed` / `to_compressed`, with `ecdh` still taking x \|\| y | `ecdh` taking any SEC 1 form: TLS must refuse compressed shares, and an `ecdh` that took them would let a TLS caller forget to |
| The 65-byte ECDH entry | `ecdh_uncompressed(&[u8; 65])` | Accepting a slice: the length is then a run-time check every caller can get wrong |
| y for a compressed point | rhs^((p+1)/4), the fixed power, then squared to check | Tonelli-Shanks: needless for p ≡ 3 mod 4. A variable-time power: the point is public, but one path for public and secret is less to review |
| The secret key | `SecretKey`, wiped on drop | Returning `[u8; 32]` and documenting "wipe it": the caller would forget |
| `keypair`'s random source | `&mut dyn FnMut() -> [u8; 32]`, the caller's | Reading the kernel's random call in crypto: crypto is `no_std` and has no system calls, and the tests need a source they control |
| Draws | At most 32, then None | Drawing forever: a broken source (all zeros) would hang the caller |
| P-384's formats | Not in this step | This branch's base, wifi-2, has no P-384 module (it came with tls-2). They follow once the two meet |

## Bugs

### 1. A test that passed in release overflowed in debug

- **Evidence.** `tools/coverage.py crypto` failed with `p256_keypair`, while `cargo test --release` passed.
- **Cause.** The test's random source computed `i as u8 * 13` for i up to 31. That overflows a u8 from i = 20. A release build wraps, but a debug build panics, and coverage runs debug builds.
- **Fix.** `(i as u8).wrapping_mul(13)`.
- **Proof.** `cargo test --features c,audited --test vectors p256` (debug) passes, and so does coverage.

### 2. Wycheproof alone does not catch a missing curve check on compressed points

- **Evidence.** A mutation (from_sec1 skipping the squaring check) left the Wycheproof SEC 1 test passing.
- **Cause.** Wycheproof's invalid compressed cases are bad lengths and prefixes, not an x with no point on the curve.
- **Fix.** Our own refusal test has x = 1, whose rhs is not a square (computed with Python), with both prefixes. The mutation fails it ("compressed x = 1, which has no point"). A second mutation, the compressed prefix not following y's low bit, fails the round trip.

## How I checked it

- **`crypto`, `cargo test --release --features c,audited`:** all pass.
  - **Wycheproof `ecdh_secp256r1_ecpoint`, every case,** each public key decoded by `from_sec1` and then put through `ecdh`:
    - all 330 valid uncompressed points give the shared secret exactly, through `ecdh_uncompressed` too;
    - the one compressed point (Wycheproof's "acceptable") gives it too;
    - all 24 invalid cases are refused: 16 invalid-curve points, and 8 compressed or empty encodings with bad lengths or prefixes.
  - **Round trips,** for each of NIST's 25 CDH peer points:
    - uncompressed and back;
    - compressed and back, with y recovered from x;
    - the other prefix gives -P.
    - The generator's compressed form is `036b17d1…98c296`, as OpenSSL gives it.
  - **Refused:**
    - `00` and an empty input;
    - each form a byte short and a byte long;
    - x || y without a prefix;
    - prefixes 00, 01, 05, 06, 07 and ff on both lengths;
    - 04 on 33 bytes and 02 on 65;
    - an uncompressed point off the curve;
    - compressed x = 1 with both prefixes (no point);
    - x = p in both forms, and y = p;
    - `ecdh_uncompressed` with 02.
  - **`keypair`:**
    - With draws of 0, n and 2^256 - 1 before a good one, it makes four calls and takes the fourth.
    - The public key is ours and BearSSL's secret × G, and for RFC 6979 A.2.5's key it is the RFC's own public key.
    - Two pairs agree by ECDH.
    - A source of zeros is given up on after exactly 32 draws.
    - `Debug` shows `SecretKey(..)`.
- **Mutations:** see bug 2. Both are caught.
- **`make crypto-ct-test`** passes. New and read in the assembly, on x86-64 and AArch64:
  - **`keypair`: 3** - the range mask after `black_box`, the 32-draw loop counter, and `public_of`'s Option. The range check's compares feed set and mask instructions, with no jumps.
  - **`public_of`: 0.**
  - **`EcPoint::from_sec1`: 7,** all on public input:
    - the length and the prefix: 4;
    - `Fp::from_bytes`'s x < p comparison, `jb`/`jne` on x's words: 2;
    - the on-curve mask after `black_box`: 1.

    The square root and the sign are calls (`from_x`, `Fp::pow`) with no branch of their own.
- **Coverage:** `crypto` 97.8% (tls-2's floor, 97).
- **Boot tests** (touched-parts): see the testing note.

## Not done

- **P-384's SEC 1 formats:** see the design decisions.
- **TLS's P-256 key share** (`secp256r1` in key_share): this step gives tls what it needs, `keypair` and `ecdh_uncompressed`. Offering it in tls's handshake is tls's own step.
- **Hybrid encodings `06`/`07`** (X9.62): refused. SEC 1 dropped them, and nobody sends them.

## Testing note

- `cd crypto && cargo test --release --features c,audited`; also in debug, as coverage does; `make crypto-ct-test`.
- Run on TheJat-WSL, 2026-12-11, one at a time under `/tmp/taaj-test64.lock`, beside MaK-WSL's test night (touched-parts: crypto-ct, boot64, aarch64): crypto-ct-test passed, boot64-test passed ("crypto: 50 checks, all passed", "disk check: all 10 checks passed"), aarch64-test "all passed".
