# mldsa-native as the audited suite's ML-DSA-65 (mldsa-2)

*Journal entry #NNN · mldsa-2, written on TheJat-WSL, 2026-12-12: the second half of the ML-DSA directive, split from mldsa-1 ("ours is mldsa-1 and the audited one is mldsa-2"). Stacked on mldsa-1.*

## Why

mldsa-1 added ML-DSA-65 (FIPS 204) for whatever TheTaaJ signs once it moves past Ed25519. Neither Monocypher nor BearSSL has ML-DSA, so both suites ran ours: the audited suite's signatures were not audited, and ours could be compared only with the fixed vectors. This is the same gap mlkem-2 closed for ML-KEM.

**mldsa-native** closes it. It is mlkem-native's sibling in the PQ Code Package (Linux Foundation), a fork of the Dilithium reference code:

- its C has CBMC proofs of memory and type safety (no out-of-bounds access, no integer overflow);
- its AArch64 and x86_64 assembly has HOL-Light proofs of functional correctness, memory safety and secret-independent timing;
- its constant-time claims are also tested with valgrind.

It is plain C99 with no system dependencies, so it vendors the way mlkem-native did.

## What it is

- **`ports/mldsa-native`**: mldsa-native v2.1.0, the release tag current on 2026-12-12 (commit c9999d7). It holds:
  - the library directory `mldsa/`, unchanged, minus the native backends TheTaaJ does not build: x86_64, RV32IM and Armv8.1-M;
  - its `LICENSE`: Apache-2.0 OR ISC OR MIT, at the user's choice; TheTaaJ takes MIT;
  - `UPSTREAM`: where it came from, how it was checked, what was left out and why;
  - `SHA256SUMS`, for the 79 files.
- **`crypto/c/mldsa_config.h`**: TheTaaJ's configuration, given as `MLD_CONFIG_FILE`:
  - ML-DSA-65 only, the namespace `taaj_mldsa_`;
  - `MLD_CONFIG_NO_RANDOMIZED_API`: no `randombytes()`, no state between calls. The 32-byte seed of a key pair and the 32-byte rnd of a signature are the caller's, as for every other algorithm;
  - on AArch64 the native backends (Neon arithmetic and Keccak); on x86_64 the portable C, as for mlkem-native.
- **`crypto/build.rs`**: mlkem-native's build step is now a loop over both libraries: each one's bundled C unit, and on AArch64 its bundled assembly unit, into libtaaj_audited.a. Their prefixes keep their names apart, so the two link side by side.
- **`Audited`'s `mldsa65_keypair`, `mldsa65_sign` and `mldsa65_verify`** override the provided methods (ours):
  - key generation is `taaj_mldsa_keypair_internal` on ξ. Its secret key has ours' layout, so the same `SigningKey` carries either suite's; the crate-private `SigningKey::checked` (removed in mldsa-1 for want of a caller) is back for it;
  - signing is `taaj_mldsa_signature_internal` on the message with the prefix 0 ‖ |ctx| ‖ ctx, the prefix made by mldsa-native's own `prepare_domain_separation_prefix`. That is FIPS 204's ML-DSA.Sign with rnd given: rnd of zeros is the deterministic variant;
  - verification is `taaj_mldsa_verify`, which takes the context itself;
  - a context over 255 bytes is refused here, before C is called, as audited.rs does for every length: `Length` for signing, `Forged` for verifying, as ours;
  - `crypto::audited::MLDSA_BACKEND` says which backend a build has.
- **The C names**: `taaj_audited_mldsa65_*` go through `Audited`'s methods (c.rs's `c_names!`), so they are mldsa-native's now; crypto.h says so.
- **Tests:**
  - `vectors.rs`: unchanged. The NIST ACVP and Wycheproof cases and the mutations already ran through each suite (mldsa-1); now the audited run is mldsa-native's;
  - `differential.rs`'s new `mldsa65` test (below);
  - `wiping.rs`: its stack is looked at 256 KiB deep, not 64 (Bug 2); the heap's ML-DSA cases apply to ours only;
  - ccrypto on TheTaaJ: 3 checks across the suites (75 in all);
  - crypto-ct-test counts mldsa-native's branches; crypto-timing has rows for it.

## Design decisions

| Question | Chosen | Why |
|---|---|---|
| Which mldsa-native | v2.1.0, the latest tag (2026-11-26) | The same release line as the mlkem-native beside it. |
| How it was checked, with no published checksums and an unsigned tag | the codeload tarball's SHA-256 recorded; every copied file's git blob hash compared with the same path in the tag commit's tree (GitHub's API): 79 of 79 the same | As for mlkem-native: the tarball hash says what was downloaded; the blob comparison ties each file to the commit the tag names. |
| How much of it | `mldsa/` and the licence; native backends only for AArch64 | The rest (tests, proofs, examples, scripts) is not compiled. |
| x86_64 backend | portable C | As mlkem-2: AVX2 is chosen at compile time, and QEMU's usual CPU has none. |
| Signing with a context | `signature_internal` with the prefix from `prepare_domain_separation_prefix` | With the randomized API compiled out, `signature` (which draws rnd itself) is gone. `signature_internal` with rnd given is exactly ML-DSA.Sign, and the prefix comes from mldsa-native, not from us, so a mistake in ours would not be copied into the comparison. |
| Where its working memory lives | the stack (its default), not `MLD_CONFIG_CUSTOM_ALLOC_FREE` | Up to 68 KiB for a signature (its `MLD_TOTAL_ALLOC_65_SIGN`). TheTaaJ's programs get 8 MiB of stack unless they ask (abi::stack::DEFAULT). A custom allocator would need a malloc in every Rust program that links it. mldsa-native wipes the stack it used before returning. |
| `MLD_CONFIG_REDUCE_RAM` | off | It trades speed for memory (12 KiB instead of 68 KiB), and memory is not short. |
| Pairwise consistency test (`MLD_CONFIG_KEYGEN_PCT`) | off | It needs the randomized API, and the vectors and differential test check the same thing ahead of time. |
| Signing's "attempts exhausted" refusal | returned as `Length` | mldsa-native's default bound is the largest its counter holds, far past FIPS 204's 821 (failure < 2^-256). It cannot happen; if it did, the signature is zeroed and must not be returned as one. |
| mldsa-native's branches after z's check | recorded as upstream's design, not changed | See "Its constant time" below. |

## Its constant time, read

The directive asked that a signature's attempt leak only accept or reject. Ours (mldsa-1) does that: one branch per attempt, on the four checks folded into one bit. mldsa-native branches more, by design, and says why in sign.c:

1. **z's check**: `z_invalid`, marked public (`MLD_CT_TESTING_DECLASSIFY`).
2. **Once z is accepted**, the low bits' check (`w0_invalid`) and ct0's (`h_invalid`), each marked public, each a branch out of the attempt.
3. **The hints** are made and packed with a branch on each hint bit and on the count reaching ω.

Its argument (comments in sign.c, after the Dilithium Round 3 specification, section 5.5): which check rejected an attempt is independent of the key once z is accepted; and after all norm checks w0, w1 and h can be computed from the signature and the public key. So a timing observer learns which check failed, not just that one did. That is more than ours leaks, and an accepted line of argument for Dilithium; it is upstream's choice, and changing it would mean patching vendored code, so it is recorded here and in branches.txt.

The rest is as its README says:

- ExpandS's sampling of s1 and s2 (`poly_uniform_eta_4x`, and the AArch64 `rej_uniform_eta4`) branches on each candidate's accept or reject (a nibble above 8). The trace shows which candidates were refused, never the values kept. Ours (mldsa-1) writes every candidate and moves its index by the flag, so it does not branch even there.
- `rej_uniform` (the public A) is variable-time and is not counted.

## The differential test

`differential.rs`'s `mldsa65` runs each round (CRYPTO_ROUNDS, default 200) from a new seed:

1. **Key pair.** The same random 32-byte seed must give both suites the same public and secret key.
2. **Signature.** A random message (0 to 300 bytes) and context (0 to 255), with rnd all zeros half the time (the deterministic variant) and random otherwise, must give byte-for-byte the same signature from both.
3. **Both ways.** mldsa-native verifies ours, and ours verifies mldsa-native's.
4. **A change, refused by both.** Then one of: a bit of the signature, a bit of the public key, a bit of the message (or a byte added to an empty one), a bit of the context or a byte added to it, or a signature of random bytes. Both must say `Forged`.
5. **A context of 256 to 300 bytes** (one round in 16): both refuse to sign it (`Length`) and to verify in it (`Forged`).

## Bugs

### 1. `verify` declared with a length it does not take

**Evidence:** the first test run: `mldsa65_nist_each_suite` failed with "audited: verify pure ... left: false, right: true", the mutations test with `Err(Forged)` for a good signature, and the Wycheproof test died with SIGSEGV.

**Cause:** audited.rs declared `taaj_mldsa_verify(sig, siglen, m, mlen, ctx, ctxlen, pk)`, the shape of the reference code's `crypto_sign_verify`. mldsa-native's `verify` has no signature length (its `sig` is a fixed-size array), so every argument after `sig` was off by one: the message pointer was taken as 3309, the context as the message, the public key as a length. Nothing in Rust can check an `extern "C"` declaration against the header.

**Fix:** the declaration as mldsa_native.h has it, with a comment saying why there is no length; the other three declarations checked against the header too.

**Proof:** every vector test passes through the audited suite (ACVP 25 + 120 + 60, Wycheproof 183 + 210, the mutations), and the differential test's "both ways" steps pass 3000 rounds.

### 2. The stack test looked 64 KiB deep; mldsa-native's signing goes deeper

**Evidence:** to check that `secrets_are_wiped` can see mldsa-native's leftovers, I configured a `mld_zeroize` that does nothing (`MLD_CONFIG_CUSTOM_ZEROIZE`). The test then found key generation's ρ′ left behind, but nothing from signing: neither ρ″ nor y's bytes, which were certainly left.

**Cause:** the test copies `DEPTH` bytes below its frame, 64 KiB. That was enough for ours and for mlkem-native; mldsa-native's signature uses up to 68 KiB of stack, and its secrets lay below what was looked at. The test was blind there, so its "nothing" for the audited ML-DSA meant nothing.

**Fix:** `DEPTH` is 256 KiB, with a comment saying why.

**Proof:** with the no-op zeroize, the test now reports all three: "audited ML-DSA-65 keypair: ML-DSA's ρ'", "audited ML-DSA-65 sign: ML-DSA's ρ''" and "audited ML-DSA-65 sign: ML-DSA's y bytes". With mldsa-native's own zeroize restored, it finds nothing in either suite, and KNOWN stays empty.

### 3. The heap test asked mldsa-native to free blocks it never allocates

**Evidence:** "audited: ML-DSA-65 keypair's vectors: no block freed to check".

**Cause:** mldsa-1's heap cases check that what ours frees (its expanded key and workspace) was wiped, and fail if nothing is freed, so that a case cannot pass by checking nothing. mldsa-native allocates nothing on the heap.

**Fix:** each heap case now says whether the suite must free a block there: Argon2id for both, ML-DSA for ours only. The check is `checked > 0 == on_heap`, so the audited suite starting to use the heap would fail it too. mldsa-native's working memory is checked by the stack cases (Bug 2).

**Proof:** the report shows "0 of 2 freed blocks not zeroed" for ours and "0 of 0" for the audited ML-DSA cases.

## How I checked it

- **Vendored files:** 79 of 79 match the tag commit's tree (git blob hashes from GitHub's API); `sha256sum -c SHA256SUMS` passes.
- **Builds:** host, x86_64-unknown-none and aarch64-unknown-none-softfloat, warning-free.
- **Crypto tests** (`cargo test --release --features c,audited`): unit 44, differential 14, vectors 24, wiping 2, all passing.
  - The differential test: 200 rounds a run, and one run of 3000.
  - Mutation: the audited suite signing without its context (the prefix made with length 0). The differential test fails at once: "signature: ours [191, 41, ...], audited [...]".
- **Wiping:** see Bugs 2 and 3; mldsa-native leaves none of ρ′, ρ″ or y's bytes on the stack.
- **crypto-ct-test:** branches.py's mlkem-native code is now one function for both libraries. For mldsa-native it counts 54 C functions on each CPU (key generation and signing, down to the polynomials and Keccak; not A's sampling, the challenge, t1 or verification) and 12 AArch64 assembly functions (all but `rej_uniform`). 120 new counts; every existing count unchanged. I listed each branch with the instructions that set its flags and read them:
  - loop counters and fixed lengths (256, 128, 6, 5, the NTT's layers and offsets, SHAKE256's rate 136);
  - the vectoriser's checks: `len >= 4` and pointer overlap;
  - `signature_internal`'s `externalmu`, its attempt counter, and the branches upstream marks public: z's, the low bits' and ct0's checks, and the hint bits and their count against ω (above);
  - ExpandS's accept or reject of each candidate (above);
  - the assembly's: counts of what is left to store, and loop counters.
  - Mutation: `poly_caddq` given a secret `if (a->coeffs[i] < 0)` gave "8 more than the 1 reviewed", and its callers more, on x86_64 (on AArch64 caddq is the assembly). The file was then restored from git.
- **Timing** (`crypto-timing`, CT_SECONDS=10): the control at |t| 4957.

  | Function, what is secret | Suite | Samples | max \|t\| |
  |---|---|---|---|
  | ML-DSA-65 sign, one attempt: ρ'' (y, z, the checks) | ours | 57,000 | 1.1 |
  | ML-DSA-65 keypair after ExpandS: s1, s2 (ρ fixed) | ours | 106,000 | 0.7 |
  | ML-DSA-65 sign, an attempt's y to w1: ρ'' (ExpandMask, A y, Decompose) | audited | 370,000 | 2.3 |
  | ML-DSA-65 sign, an attempt's z and its check: s1 (c, y fixed) | audited | 538,000 | 2.2 |
  | ML-DSA-65 keypair after ExpandS: s1, s2 (ρ fixed) | audited | 379,000 | 0.6 |

  mldsa-native signs whole, attempts and all, so its rows call its own functions as its signing does: y from ρ″ to w1 (what c̃ is hashed from), and z = y + c·s1 with its norm check, whose result is kept, not branched on. What comes after z's check is public by its design (above) and is not timed as secret. On the host: x86_64, the portable C.
- **Coverage:** crypto 98.0% and tls 97.2% (floors 97 and 96); every crate at or above its floor.
- **On TheTaaJ:** boot64-test and aarch64-keys-test, under the lock, one at a time: both passed.
  - ccrypto printed "crypto: 75 checks, all passed" on x86_64 and on AArch64: the audited suite's 11 ML-DSA checks are mldsa-native's (the same Wycheproof signatures as ours), and the 3 checks across the suites (the same deterministic signature from both, each verifying the other's) pass on both CPUs.
  - On AArch64 that is the Neon backend and its HOL-Light-proven assembly, on QEMU.

## Not done

- **x86_64's AVX2 backend** for mldsa-native, as for mlkem-native: two builds and a CPUID choice at run time.
- **Timing the AArch64 assembly** on an AArch64 machine; here it has branch counts and upstream's HOL-Light proofs.
- **HashML-DSA through the audited suite.** mldsa-native has `signature_pre_hash_internal`; ours signs a digest (mldsa-1), but the `Suite` has no prehash method yet, so neither is compared.
- **Using ML-DSA** in pkg, the keyring or TLS; ML-DSA-44 and -87.
- **clippy:** not installed here.

## Testing note

`make crypto-ct-test` now builds mldsa-native to assembly for both CPUs too (crypto/target/branches/mldsa-native). A new branch in a vendored function fails like one in ours: read it in the `.s` file, then `--update`. To check the vendored copy: `cd ports/mldsa-native && sha256sum -c SHA256SUMS`. The stack test is now 256 KiB deep; a function that needs more must raise `DEPTH` in wiping.rs.
