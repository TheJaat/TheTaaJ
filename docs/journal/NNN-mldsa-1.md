# ML-DSA-65, post-quantum signatures (mldsa-1)

*Journal entry #NNN · mldsa-1, written on TheJat-WSL, 2026-12-12: what TheTaaJ signs (packages, updates) can move past Ed25519 when it wants to. Stacked on mlkem-2. The audited half, mldsa-native as the audited suite's ML-DSA, is mldsa-2.*

## Why

mlkem-1 and mlkem-2 made TheTaaJ's key exchange post-quantum (X25519MLKEM768). Its signatures are still Ed25519, and Ed25519 falls to Shor's algorithm as X25519 does. A key exchange broken later exposes old traffic. A signature scheme broken later is worse for an operating system: whoever can forge the package key can ship an update that every machine trusts.

ML-DSA, NIST's lattice signature (FIPS 204, 2024, formerly CRYSTALS-Dilithium), is the standard replacement. ML-DSA-65 is its middle parameter set, NIST security category 3, beside ML-KEM-768. This entry is the algorithm in the crypto crate, ready for pkg to use. Moving pkg's signatures to it, or to a hybrid of it with Ed25519, is a decision for later.

## What it is

- **`crypto::mldsa`**: ML-DSA-65 as FIPS 204 writes it, one function per algorithm. The parameters: q = 8380417, (k, l) = (6, 5), η = 4, τ = 49, γ1 = 2^19, γ2 = (q-1)/32, ω = 55, λ = 192.
  - **`keypair(ξ)`** (KeyGen_internal, algorithm 6) gives a `SigningKey` (4032 bytes, wiped on drop) and the public key (1952 bytes).
    - `SigningKey::from_bytes` refuses a key whose s1 or s2 has a coefficient outside -η..=η. No key generation makes one, and Wycheproof requires the refusal.
    - `public_key()` remakes the public key from the signing key.
  - **`sign(key, message, context, rnd)`** (algorithm 2) gives a 3309-byte signature.
    - It is hedged when `rnd` is 32 random bytes, FIPS 204's default, and deterministic with zeros (`sign_deterministic`).
    - The context is at most 255 bytes; a longer one gives None.
  - **`verify(public, message, context, signature)`** (algorithm 3).
  - **HashML-DSA** (algorithms 4 and 5): `sign_prehashed` and `verify_prehashed` take a digest the caller made, and the hash that made it (`PreHash`: SHA-224/256/384/512, SHA-512/224 and /256, SHA3-224/256/384/512, SHAKE128/256). They check the digest's length and put the hash's OID in M'.
  - **The internal forms** NIST's ACVP tests:
    - `sign_internal` and `verify_internal` on M' as given;
    - `sign_mu` and `verify_mu` on μ (FIPS 204's "external μ").
- **`Suite::mldsa65_keypair`, `mldsa65_sign` and `mldsa65_verify`**: provided methods, ours in both suites until mldsa-2.
  - Sign returns Length for a context over 255 bytes; verify returns Forged.
- **The C names** `taaj_mldsa65_keypair`, `_sign` and `_verify`, and `taaj_audited_mldsa65_*`, in libc's `taaj/crypto.h`, with the sizes as `TAAJ_MLDSA65_*`.
  - `ccrypto`, which boot64-test and aarch64-test run on TheTaaJ, checks them for both suites.
  - The checks: Wycheproof's deterministic signatures from the seed of 42s, with and without a context; that they verify, but not without the context, for another message, or with one bit changed; a hedged signature verifying; and the refusals of a 256-byte context and of a secret key that is not one.
  - 11 checks a suite; ccrypto now says "crypto: 72 checks, all passed".
- **Vectors**: `tools/vectors.py --mldsa DIR` makes five files, about 4.1 MB.
  - From NIST's ACVP-Server: keyGen (25 cases), sigGen (120) and sigVer (60).
  - From Wycheproof: `mldsa_65_sign_noseed_test`, `_sign_seed_test` and `_verify_test`.
  - HashML-DSA's digests are made by hashlib from the cases' messages.

## How it is constant time

| What is secret | How it is handled |
|---|---|
| Arithmetic mod q | A Barrett reduction through a 128-bit product, then masked subtractions. No `%` or `/` on a secret (KyberSlash, mlkem-1). The NTT and its inverse are FIPS 204's algorithms 41 and 42, over a table of ζ^BitRev8(i) made at compile time. |
| Decompose, Power2Round, MakeHint | The reference code's shifts and multiplications. The hint is "do the high bits differ", taken from an XOR by a shift. |
| The four checks of an attempt (‖z‖ < γ1-β, ‖LowBits(w-cs2)‖ < γ2-β, ‖ct0‖ < γ2, at most ω hints) | All computed every time, each folded into one bit without a branch (`at_least`, `exceeds`), and the bit passed through `black_box`. The loop branches on that bit alone, accept or reject. So the number of attempts leaks, as FIPS 204 allows (it is a geometric variable independent of the key). Which check failed does not, nor by how much. |
| c and c~ | SampleInBall is rejection sampling on its bytes, so it branches. c~ is in the signature. For rejected attempts, c~ is a random-oracle output and reveals nothing about the key: the Dilithium round-3 specification, section 5.5, which mldsa-native also cites when it declassifies c~. |
| s1, s2 from ρ' | RejBoundedPoly refuses nibbles above 2η, and its loop runs until 256 are taken. The value η - b is written whether or not the nibble is taken (a refused one is overwritten), so the only data-dependent branch is the loop's count. That count says which nibbles were refused, nothing about the values kept. |
| A from ρ | Rejection, but ρ is public: it is in the public key. |
| Signing key validity | `from_bytes` folds every nibble's check into one bit, then branches once: valid or not. |

## Design decisions

| Question | Chosen | Why |
|---|---|---|
| Parameter set | ML-DSA-65 only | Category 3, beside ML-KEM-768. Signature 3309 bytes, public key 1952. -44 would be smaller and is category 2; -87 is much larger. One set is what the brief asked for. |
| What leaks per attempt | one bit, accept or reject | mldsa-native lets each check's result and even which polynomial failed leak (round-3 section 5.5 says that is fine), and branches early. Folding into one bit costs computing ct0 and the hints on rejected attempts too (up to 12 more products and inverse NTTs an attempt: cs2 and ct0, which mldsa-native skips once z fails). In exchange, "which check" needs no argument at all. |
| The ‖ct0‖ ≥ γ2 check | kept, though it cannot fail | c has τ = 49 coefficients of ±1 and \|t0\| ≤ 2^12, so \|ct0\| ≤ 200704 < γ2 = 261888 for ML-DSA-65 (the check can fail for ML-DSA-44). The standard writes it, so it stays. A test states the bound and checks it on ten attempts. See Bugs: the mutation survived. |
| Memory | A and the expanded key (47 KiB), and an attempt's workspace (37 KiB), on the heap, wiped on drop | Kept on the stack, signing would need about 90 KiB of it. A library should not spend that much of a program's stack, and the wiping test only searches 64 KiB below the caller. Verification and key generation sample A's entries one at a time as they use them, since each is used once, so they hold no matrix. |
| A in the expanded key | wiped too | It is public, but wiping is cheap beside signing, and then no freed block holds anything: the wiping test's heap check passes without an exception. |
| HashML-DSA | included, on a digest the caller made | It was cheap: the OID and the length are all it needs, and the twelve hash functions stay the caller's business (hashlib makes the test digests). FIPS 204's ACVP tests it. |
| SampleInBall, ExpandMask, ExpandA | squeezed a block at a time (168 or 136 bytes), and used in pieces | It is the same output as squeezing 3 bytes, or 1, at a time. Sponge already wipes on drop. |
| The hints in the signature (HintBitPack) | branches on h | Only after acceptance, when h is the signature's. The encoding is a separate function (`encode`) from the secret part (`check`), so crypto-ct-test counts them apart and the timing test can time `check` alone. |
| Timing | one attempt's `check` alone, from ρ''; key generation after ExpandS, from s1 and s2 with ρ fixed | Timing a whole signature measures the number of attempts, which may leak, and encoding, which only accepted attempts do. Timing key generation from ξ measures A's and ExpandS's rejection counts, both allowed. Each part is timed with what may vary taken out, as mlkem-1 did for ρ. |

## Bugs

No bug in the code reached a test. The 25 + 120 + 60 ACVP cases and Wycheproof's 393 all passed on the first run. Because that is as worrying as it is pleasing, the tests were then tested (below), and one finding came of it.

### 1. A mutation no test can kill: the ct0 check cannot fail for ML-DSA-65

**Evidence:** eight mutations of mldsa.rs were each run against the vectors. Seven failed them:
- the hint-count check removed;
- the low-bits check removed;
- UseHint with r0 ≥ 0 for r0 > 0;
- HintBitUnpack without its trailing-zero check;
- verification without the z bound;
- `from_bytes` accepting a nibble of 9;
- ExpandS taking a nibble of 9.

One passed every test: the ‖ct0‖∞ ≥ γ2 check removed from signing.

**Cause:** not a gap in the tests. The check cannot fail for these parameters: c has 49 coefficients ±1, t0's are at most 2^12, so ct0's are at most 200704, below γ2 = 261888. NIST's "rejection case" KATs cover the other checks; for this one there is nothing to cover.

**Fix:** none to the code; FIPS 204 has the check, so it stays. The bound is now a test (`the_ct0_check_cannot_fail`). It checks τ·2^12 < γ2, and that ten real attempts' ct0 stay within τ·2^12.

**Proof:** the test passes. The same mutation remains invisible to every test, as it must.

## How I checked it

- **Unit tests** (10):
  - the ζ table against FIPS 204's appendix B, and ζ a primitive 512th root;
  - arithmetic;
  - **Decompose and Power2Round against FIPS 204's definitions for every value mod q** (8,380,417 of them);
  - UseHint(MakeHint) = HighBits on a grid;
  - the NTT against a schoolbook negacyclic product;
  - packing round trips;
  - signing and verifying: deterministic is repeatable, hedged differs, contexts up to 255 bytes, every HashML-DSA hash;
  - bad keys and malformed hints refused;
  - an attempt alone, and key generation after ExpandS, agreeing with the whole;
  - the ct0 bound.
- **Vectors** (`tests/vectors.rs`, each suite):
  - ACVP: keyGen 25; sigGen 120 (pure, HashML-DSA, internal and μ, 30 each, deterministic and hedged); sigVer 60 (12 valid; 48 with z, the hints or the commitment changed, or the message).
  - Wycheproof: 174 valid and 9 invalid signing cases. The invalid ones: context too long, key lengths, s1 or s2 out of range. Among the valid are NIST's rejection-case and rejection-count KATs. Then 79 valid and 131 invalid verifying cases.
- **Mutations of the inputs** (`mldsa65_mutations`, each suite): one bit flipped in each of the signature's 3309 bytes, in every 7th byte of the public key, and in each bit of the message; a wrong context, and none. Every one fails.
- **Mutations of the code:** the eight above, the wipes, and the branches (below).
- **Wiping** (`tests/wiping.rs`), on both kinds of memory:
  - The stack: key generation leaves neither ρ' nor s1's first sampled bytes; signing leaves neither ρ'' nor the first attempt's y bytes.
  - The heap: the blocks key generation and signing free are all zeros.
  - Mutations: without wiping ρ'' the test names "ML-DSA's ρ''"; without wiping the expanded key it says "1 of 2 blocks freed unwiped".
- **crypto-ct-test:** 13 ML-DSA functions, both CPUs. I read every branch and grouped them by the instruction that sets its flags. They are:
  - loop counters and fixed sizes;
  - bounds checks, which go to `panic_bounds_check`;
  - Vec lengths, and `vec![ZERO; n]`'s fill loops;
  - the Sponge's own `squeezing` flag;
  - a constant flag of a `.chain()` in a wipe loop;
  - `from_bytes`'s one valid/invalid decision;
  - `sign_mu`'s one accept/reject per attempt, the value `check` returns through `black_box`.
  - `check` has 92 branches on each CPU, all counters and bounds.
  - Mutation: an early return on the low-bits check gave "6 more than reviewed" on each CPU.
- **Timing** (crypto-timing, 10 s a row, the control at |t| 5932):
  - ML-DSA-65 sign, one attempt, ρ'' secret: |t| 1.2, 62,000 samples;
  - key generation after ExpandS, s1 and s2 secret: |t| 1.1, 111,000 samples.
  - Both "no leak seen". The c~ that changes with ρ'' (SampleInBall's rejection) did not show either.
- **Coverage:** crypto 98.0% (floor 97).
- **On TheTaaJ** (under the lock, one at a time): boot64-test, aarch64-test and aarch64-keys-test all passed.
  - ccrypto printed "crypto: 72 checks, all passed" on x86_64 (boot64-test) and on AArch64 (aarch64-keys-test).
  - aarch64-test itself does not run ccrypto; on AArch64 only aarch64-keys-test does, which I learned by looking for the line in aarch64-test's log first.

## Not done

- **The audited suite's ML-DSA:** mldsa-native v2.1.0 (CBMC and HOL-Light proofs like mlkem-native), vendored the same way, with a differential test both ways. That is mldsa-2.
- **Using it:** pkg's signatures, the keyring's signing keys, TLS's ML-DSA certificates (draft-ietf-tls-mldsa). Each is a choice to make, hybrid or not.
- **ML-DSA-44 and -87.** The code is written for one parameter set, as constants.
- **HashML-DSA's hashing.** The caller makes the digest; the crate has SHA-256/384/512 and SHA3-256/512, but not SHA-224, SHA-512/t or SHA3-224/384.
- **Timing on AArch64.** It was measured on the x86_64 host.

## Testing note

`cargo test --release --features c,audited` in crypto runs everything, about 2 s more than before. `tools/vectors.py --mldsa DIR` remakes the vector files from the five JSON files named in its doc comment. To time signing's secret part, use `make crypto-timing` and its "ML-DSA-65 sign, one attempt" row: whole signatures vary with the number of attempts by design.
