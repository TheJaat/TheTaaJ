# Our crypto library

*Journal entry #NNN · K176, the first item of Era 29 and of the `crypto` lane (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "SHA-256/512, BLAKE2s/b, HMAC, HKDF, ChaCha20-Poly1305, AES-128/256-GCM, X25519, Ed25519, Argon2id; `no_std` Rust with a C interface; RFC test vectors and Wycheproof as host tests".*

## What it is

A new crate, `crypto/`, `no_std`, every algorithm written here:

| Module | What | Standard |
|---|---|---|
| `sha2` | SHA-256, SHA-512 | FIPS 180-4 |
| `blake2` | BLAKE2b, BLAKE2s: keyed or not, any output length | RFC 7693 |
| `hmac`, `hkdf` | over any `Hash` (SHA-2, BLAKE2b) | RFC 2104, RFC 5869 |
| `chacha20`, `poly1305`, `chacha20poly1305` | the AEAD TLS 1.3 and WireGuard use | RFC 8439 |
| `aes`, `gcm` | AES-128, -192, -256, and GCM with any nonce length | FIPS 197, SP 800-38D |
| `x25519` | key agreement | RFC 7748 |
| `ed25519` | signatures, strictly verified | RFC 8032 |
| `argon2` | Argon2id, for passwords | RFC 9106 |
| `ct` | comparing in constant time, wiping | |
| `c` | the C names, in libc: `#include <taaj/crypto.h>` | |

AES-192 was not asked for. It came free with the other two key sizes, and Wycheproof has cases for it.

**Not for real secrets yet.** The Era's rule, the user's decision of 2026-11-26: until this library has also passed the differential tests (K178) and the constant-time and wiping checks (K179), real secrets use an audited library (K177). Nothing in the system uses this one yet.

## How it is checked

Three ways, all in `cargo test` on the host (`make kernel64-test` runs it):

| Vectors | Cases | From |
|---|---|---|
| `rfc.txt` | 22 | The standards' own examples (FIPS 180-4 and 197, RFCs 4231, 5869, 7693, 7748, 8032, 8439, 9106) |
| `wycheproof-*.txt` | 1,886 | Google's Wycheproof (C2SP/wycheproof, Apache 2.0): HMAC, HKDF, both AEADs, X25519, Ed25519 - the edge cases that broke real libraries |
| `host-*.txt` | 1,392 | OpenSSL, through Python's `hashlib` and `cryptography`, for inputs a seeded generator picked: every SHA-2 length from 0 to 259, every BLAKE2 output size, keys longer than a block, AEAD lengths around 16 |

- **Where the expected answers come from.** `crypto/tools/vectors.py` makes all three files.
  - Wycheproof's are its own answers, converted from its JSON.
  - For the standards' inputs, the answers are OpenSSL's. Where I could compare, they are the ones printed in the standard. That covers FIPS 197's `69c4e0d8...`, RFC 7748's `c3da5537...`, RFC 8439's tag `1ae10b59...` and RFC 9106's `0d640df5...`.
  - No expected value was typed by hand. SHA-2's round constants weren't either: the script computed them with integer roots.
- **Wycheproof's three results.**
  - "Valid" cases must seal or verify to the case's exact bytes.
  - "Invalid" ones must be refused: changed tags, nonces of the wrong length, S above the group order, non-canonical points.
  - "Acceptable" X25519 cases, the points of small order, must give the RFC's answer. `x25519::shared` must then refuse the all-zero result.
- **Do the tests bite?** Every test passed the first time it was built, which is reason to doubt the tests. So I broke the library on purpose, twice:
  - with one bit of AES's affine constant wrong, 229 of the 316 GCM cases failed (the other 87 are invalid cases, refused either way);
  - with Ed25519's `d` off by one, 117 of 210 cases failed.
  - Both were put back.
- **Debug as well as release.** A debug build checks every addition for overflow, which is where limb arithmetic goes wrong. The tests pass there too.
- **On TheTaaJ:**
  - `ccrypto` (`libc/programs/ccrypto.c`) runs 25 checks through the C names: the standards' examples, refusals, both sides of an X25519 agreement, and a wipe.
  - `boot64-test` and `aarch64-keys-test` type `ccrypto` and expect `crypto: 25 checks, all passed`.
  - So the library runs where it is meant to: compiled for x86_64 and AArch64, `no_std`, inside `libc.a`.

## Design decisions

- **Constant time, by construction.** No branch and no table lookup depends on a secret:
  - **AES computes its S-box** (the inverse in GF(2^8) as x^254, then the affine map) rather than look it up. A table lookup's address depends on the key, and the cache remembers it: Bernstein showed in 2005 that the time of later accesses gives the key away. It costs speed: a few hundred operations for each S-box use, where a table takes one. The CPU's AES instructions are K181, once the kernel saves the vector registers.
  - **GHASH multiplies bit by bit with masks.** The usual 4-bit tables are indexed by H, a secret derived from the key.
  - **X25519's ladder and Ed25519's scalar multiplication** do the same work for every bit, choosing with a masked swap.
  - **Comparing tags** looks at every byte (`ct::equal`).
  - Whether the compiler kept all of this is K179's to check, on the machine code.
- **Open checks first.** `open` checks the tag before it decrypts. A wrong tag leaves the data exactly as it came, so nothing unchecked is ever decrypted (a test checks this).
- **Ed25519 is strict, as Wycheproof expects.** S must be below L (otherwise S + L would verify too: a malleable signature). The public key must be a canonical point. R is compared byte for byte with the encoding of S·B - k·A, which refuses a non-canonical R as well. The signing nonce comes from the key and the message, as RFC 8032 says, never from a random generator: one nonce used for two signatures gives the key away, which is how the PS3's was found (Sony's ECDSA nonce never changed).
- **Simple over fast.**
  - Field elements are 5 limbs of 51 bits, with no hand-unrolled squaring.
  - Inversion is exponentiation by p - 2 (a public exponent).
  - Scalars mod L are reduced one bit at a time, from the top: 512 doublings with a masked subtraction. Barrett reduction would be faster, but would leave more to get wrong.
  - Points are added with one complete formula, which doubles too.
  - It is a library to learn from and to be checked. Speed is for when it takes over (K180).
- **Secrets are wiped** with volatile writes, so the compiler can't drop them as dead stores: the AES round keys on drop, HMAC's padded key, HKDF's PRK, ChaCha's key stream, Ed25519's expanded key and nonce, Argon2's memory. K179 is to find what was missed.
- **`unsafe` only where it must be:**
  - the crate is `#![deny(unsafe_code)]`;
  - `ct::wipe` and the C names are the exceptions, each with its `SAFETY` comment;
  - `make unsafe-check` lints the crate with the `c` feature on;
  - `make miri` checks its unit tests.
- **The C names live in libc.** libc depends on the crate with the `c` feature and links it in (`extern crate crypto as _`). The header is `libc/include/taaj/crypto.h`: pointers and lengths, and 0 or -1.

## Bugs met

- **One compile error** in AES's key expansion: two borrows of the same array of words. Nothing else.
- **No vector failed.** I don't count that as proof of correctness, so I broke two constants to see the tests fail (above). They did.

## In other lanes' files

- **libc** (the `libc` lane, also TheJat-VM's, run from here):
  - `libc/Cargo.toml` and `libc/src/lib.rs` link the crate in;
  - `libc/include/taaj/crypto.h` is new;
  - `libc/programs/ccrypto.c` is new.
- **The typed sessions** (`Makefile`'s `C_PROGRAMS`, `C_KEYS`, `EXPECT_C`): `ccrypto` after `clib`.
- **`tools/unsafe-check.sh` and `tools/miri-check.sh`:** the crate added.
- **Stacked on `j66-proc`.** Its program goes in `/bin` as J55 put them, and the typed sessions are J55's.

## Checked

- `cargo test` in `crypto/`, release and debug: 12 tests over 3,300 cases.
- `boot64-test` and `aarch64-keys-test`, with `ccrypto`.
- `unsafe-check`.
- The full `make test64` is for the night.

## What is still missing

- **K177, the audited library beside it.** Then **K178**, the differential tests: random inputs to both on every run. Then **K179**, constant time and wiping, checked on the machine code.
- **Speed:** nothing is measured yet, and AES and GHASH are slow by design. A benchmark belongs with K181's CPU instructions.
- **Streaming AEADs**, for data bigger than memory: `seal` and `open` take whole messages. HMAC, the hashes and Poly1305 already take pieces.
- **Argon2id's secret and associated data** have no C name yet; the Rust function takes them.

## Testing note

| Do | You should see |
|---|---|
| `cd crypto && cargo test --release` | 12 tests passed: the standards' examples, Wycheproof, OpenSSL's answers |
| `ccrypto` at TheTaaJ's prompt | `crypto: 25 checks, all passed` |
| `python3 -I crypto/tools/vectors.py DIR` (DIR: Wycheproof's `testvectors_v1`) | The vector files again, byte for byte the same |

Automated: `make kernel64-test` (the host tests), `make boot64-test` and `make aarch64-keys-test` (`ccrypto`), all part of `make test64`.
