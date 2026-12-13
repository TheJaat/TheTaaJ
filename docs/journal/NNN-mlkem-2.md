# mlkem-native as the audited suite's ML-KEM-768 (mlkem-2)

*Journal entry #NNN · mlkem-2, written on TheJat-WSL, 2026-12-12: mlkem-1's Not done, "the audited suite's ML-KEM is ours". Stacked on mlkem-1.*

## Why

TheTaaJ has two cryptographic suites (K177). `Ours` is code written here. `Audited` is code other people have checked, Monocypher and BearSSL, and the differential tests (K178) run the two against each other on random inputs every run. mlkem-1 added ML-KEM-768 for TLS's X25519MLKEM768. Neither Monocypher nor BearSSL has ML-KEM, so both suites ran ours. That meant the audited suite's post-quantum half was not audited, and ours had nothing to be compared with but the fixed vectors.

**mlkem-native** fills that gap. It comes from the PQ Code Package (Linux Foundation) and is the ML-KEM that AWS-LC and others now build on. Its C code has CBMC proofs of memory safety and type safety: no out-of-bounds access, no overflow, no undefined behaviour. Its AArch64 and x86_64 assembly has HOL-Light proofs of functional correctness. It is the strongest-checked ML-KEM there is, and it is plain C99 with no system dependencies, so it vendors the way BearSSL and Monocypher do.

## What it is

- **`ports/mlkem-native`**: mlkem-native v2.1.0, the release tag current on 2026-12-12 (commit 4d69d6b). It holds:
  - the library directory `mlkem/`, unchanged, minus the native backends TheTaaJ does not build: x86_64, RISC-V, POWER and Armv8.1-M;
  - its `LICENSE`: Apache-2.0 OR ISC OR MIT, at the user's choice; TheTaaJ takes MIT;
  - `UPSTREAM`: where it came from, how it was checked, what was left out and why;
  - `SHA256SUMS`, for the 83 files.
- **`crypto/c/mlkem_config.h`**: TheTaaJ's configuration, given as `MLK_CONFIG_FILE` in place of mlkem-native's own:
  - ML-KEM-768 only;
  - the namespace `taaj_mlkem_`;
  - `MLK_CONFIG_NO_RANDOMIZED_API`: only the deterministic ("derand") functions exist, so the randomness is the caller's. The 64 bytes of a key pair and the 32 of an encapsulation come from the same source as everything else, and mlkem-native has no `randombytes()` and keeps no state between calls;
  - on AArch64, the native backends: the Neon arithmetic and the Keccak assembly. On x86_64, the portable C (see the design decisions).
- **`crypto/build.rs`**: with `audited`, it compiles `mlkem_native.c`, the one unit that includes all of `src/`, with the same clang flags as BearSSL. On AArch64 it also builds `mlkem_native_asm.S`. Both go into libtaaj_audited.a.
- **`Audited`'s `mlkem768_keypair`, `mlkem768_encapsulate` and `mlkem768_decapsulate`**: they override the provided methods (ours) and call `taaj_mlkem_keypair_derand`, `taaj_mlkem_enc_derand` and `taaj_mlkem_dec`.
  - mlkem-native's secret key is FIPS 203's decapsulation key, the same 2400 bytes as ours, so the same `DecapsulationKey` type carries either suite's key. A new crate-private `DecapsulationKey::checked` wraps a key that a key generation has just made whole.
  - `crypto::audited::MLKEM_BACKEND` says which backend a build has. audited.rs's table of which library provides what now has a row for ML-KEM-768. SHA-3 and SHAKE stay ours: nothing outside ML-KEM uses them.
- **Tests:**
  - `vectors.rs`: NIST's ACVP cases and Wycheproof's ML-KEM-768 cases (keygen, encaps with the invalid-key cases, decaps with the implicit-rejection cases) now run through `Suite`, once per suite (`mlkem768_nist_each_suite`, `mlkem768_wycheproof_each_suite`).
  - `differential.rs`'s new `mlkem768` test (described below).
  - crypto-ct-test counts mlkem-native's branches.
  - crypto-timing has rows for the audited ML-KEM.
  - `tls/tests/openssl.rs`: our server, in each suite, to `openssl s_client` by group.

## Design decisions

| Question | Chosen | Why |
|---|---|---|
| Which mlkem-native | v2.1.0, the latest tag | v2.1 replays the HOL-Light proofs (HOLTrace), checks every 64-bit CBMC harness with two solvers, and keeps decapsulation's intermediate secrets out of the output buffer. |
| How it was checked, with no published checksums and an unsigned tag | the codeload tarball's SHA-256 recorded; every copied file's git blob hash compared with the same path in the tag commit's tree (GitHub's API): 83 of 83 the same | The tarball hash says what was downloaded on the day. The blob comparison ties each file to the commit the tag names, independently of the tarball. |
| How much of it | `mlkem/` and the licence; native backends only for AArch64 | The rest (tests, proofs, examples, scripts, CI) is not compiled. 980 KB instead of 1.7 MB. |
| Separate units or the one-file bundle | `mlkem_native.c` and `mlkem_native_asm.S` | The bundle is what upstream makes for this purpose. It keeps internal functions static where it can, and it is one compile step in build.rs. |
| Its randomized API | compiled out (`MLK_CONFIG_NO_RANDOMIZED_API`) | Randomness comes from TheTaaJ's own source, through the `Suite` method's arguments, as for every other algorithm. mlkem-native then needs no RNG and has no global state. |
| AArch64 backend | native: Neon arithmetic, scalar and hybrid Keccak, all proved with HOL-Light | It builds cleanly with our clang for `aarch64-unknown-none-elf`, warning-free. Neon is architectural on AArch64. TheTaaJ lets EL0 use FP/SIMD (CPACR_EL1.FPEN) and saves all 32 q registers on a switch. Only user programs link crypto; the kernel does not. |
| x86_64 backend | portable C | The x86_64 backend is AVX2, chosen when the library is compiled. Its own capability check is a compile-time constant unless `MLK_CONFIG_CUSTOM_CAPABILITY_FUNC` is set. QEMU's default CPU, the one most of the tests boot, has no AVX, so an AVX2 build would fault there. Doing it properly means both builds plus a CPUID check at run time: Not done. |
| Pairwise consistency test at key generation (`MLK_CONFIG_KEYGEN_PCT`) | off | It is a FIPS 140 module requirement and adds an encapsulation and a decapsulation to every key generation. The vectors and the differential test check the same thing, ahead of time. |
| `dec`'s refusal of a key that fails the hash check | not reached | A `DecapsulationKey` has passed `from_bytes`'s check, or came whole from a key generation. A `debug_assert` says so. |
| Branch counting for C | mlkem-native in branches.py, compiled with build.rs's flags, plus its AArch64 assembly disassembled | crypto-ct-test covered only Rust. BearSSL and Monocypher are still not counted (Not done). |
| Timing key generation | mlkem-native's own noise sampling (`poly_getnoise_eta1_4x`) and NTT, called from the example | Its API takes d, which gives both ρ and σ. Timing from d would show ρ's public rejection sampling as a "leak", as mlkem-1 found for ours. Calling its σ-side functions times what is secret. |

## The differential test

`differential.rs`'s `mlkem768` runs each round (CRYPTO_ROUNDS, default 200) from a new seed:

1. **Key pair.** The same random 64-byte seed must give both suites the same ek and dk.
2. **Encapsulation.** The same m must give the same shared secret and ciphertext.
3. **Both orders.** Ours encapsulates and mlkem-native decapsulates; then mlkem-native encapsulates and ours decapsulates. Each must give the encapsulator's secret.
4. **Changed ciphertexts.** Three rounds in four change the ciphertext: one bit, one byte, or all of it random. Both suites must give the same implicit-rejection key, and never the real key.
5. **Bad keys.** One round in eight gives ek one of t's coefficients set to a value from q to 4095. Both suites must refuse it.

## Bugs

### 1. The differential test's bad key was not bad: the coefficient landed in ρ

**Evidence:** the first run of `mlkem768` failed: "a key with a coefficient of 3793: ours true, audited true". Both suites accepted a key that was supposed to fail the modulus check.

**Cause:** the test, not the code. ek is t's 3 × 256 coefficients, 12 bits each (1152 bytes), followed by ρ (32 bytes). The test picked the coefficient index from `0..383*3`. That is a byte-count-shaped bound, not a coefficient count, so the index could reach past t's 768 coefficients, and the "coefficient" was written into ρ. ρ is any 32 bytes, so both suites rightly took the key. Both agreed, which is what a differential test checks, but the test meant to check a refusal and was checking acceptance.

**Fix:** pick the index from `0..3*256`, with a comment saying what the bytes are.

**Proof:** the failing seed (CRYPTO_SEED=1797036854146218672) passes, and so do 3000 rounds. A mutation, Audited's encapsulation ignoring mlkem-native's refusal, then fails at once: "a key with a coefficient of 3682: ours false, audited true".

### 2. A check that could never fire

**Evidence:** in the first version of the test, the "a changed ciphertext gave the real key" check compared `c_ours` with `c_audited` after one had just been copied from the other. It was always false, so the check never ran.

**Cause:** it should compare with the ciphertext before the change.

**Fix:** keep `original` and compare with that.

**Proof:** by reading. The condition now holds exactly when the ciphertext changed.

## How I checked it

- **Vendored files:** 83 of 83 match the tag commit's tree (git blob hashes from GitHub's API). The SHA-256 of each is in SHA256SUMS, and `sha256sum -c` passes.
- **Builds:** host, x86_64-unknown-none-elf and aarch64-unknown-none-elf, portable and native, all warning-free. The x86_64 native backend also builds (with `-mavx2 -mbmi2`), but it is not used (see the design decisions).
- **Crypto tests** (`cargo test --release --features c,audited`): unit 34, differential 13, vectors 21, wiping 2, all passing. Without features: 34 and 21.
  - The vectors: NIST's keygen, encaps and decaps (5 rejected) and the checks, and Wycheproof's 40 + 161, 133 and 6 cases, through each suite.
  - The differential test: 200 rounds per run, plus one run of 3000.
- **Wiping (K179):** `secrets_are_wiped` runs the ML-KEM cases for each suite. mlkem-native leaves none of σ, the noise bytes, r, y's noise, the message or the rejection key on the stack. KNOWN stays empty.
- **crypto-ct-test:** mlkem-native's 40 C functions that hold secrets, on both CPUs, and its 14 AArch64 assembly functions (all but `rej_uniform`, which samples the public A). 94 new counts. I read them as follows:
  - Each branch's flag-setting instruction was listed and grouped by form. Every one is one of:
    - a loop counter or fixed length (256, 128, 64, 32, 1088 for the ciphertext comparison, 136 for SHAKE256's rate, 24 Keccak rounds);
    - a pointer-overlap check the vectoriser added;
    - the result of `check_sk` or `check_pk`: the hash check on dk, and the modulus check on ek, which is public.
  - The assembly branches are all `cbnz` on a count decremented each pass, plus Keccak's round counter.
  - Mutation: a secret-dependent `if` in `poly_tomsg` gave "5 more than the 4 reviewed" on AArch64 and "6 more than the 3" on x86_64. The file was then restored and checked against SHA256SUMS.
- **Timing** (`crypto-timing`, CT_SECONDS=10, the control at |t| 5396):

  | Function, what is secret | Suite | max \|t\| |
  |---|---|---|
  | ML-KEM-768 decapsulate, whether the ciphertext is valid | ours | 1.7 |
  | ML-KEM-768 keypair, σ (ρ fixed) | ours | 0.7 |
  | ML-KEM-768 encapsulate, m | ours | 2.5 |
  | ML-KEM-768 decapsulate, whether the ciphertext is valid | audited | 1.7 |
  | ML-KEM-768 keypair, σ (noise sampling and NTT) | audited | 1.1 |
  | ML-KEM-768 encapsulate, m | audited | 1.1 |

  This was on the host (x86_64, the portable C). The AArch64 assembly was not timed (no AArch64 host). It has its branch counts and upstream's constant-time claim.
- **TLS** (`cargo test --features audited`): 37 unit and 6 OpenSSL tests pass.
  - `openssls_client_to_our_server_by_group` now runs our server in each suite. With the audited one, mlkem-native encapsulates to OpenSSL 3.5's ML-KEM key.
  - Mutation: flipping one bit of the audited suite's shared secret made OpenSSL refuse the record (alert 20, bad_record_mac), while ours passed.
  - `our_client_by_group` already ran each suite, so with Audited, mlkem-native's key generation and decapsulation meet OpenSSL's encapsulation.
- **Glue mutations:** Audited's encapsulation ignoring mlkem-native's refusal, and decapsulation given a ciphertext with one bit changed. The differential test catches both.
- **Coverage:** crypto 97.9% and tls 97.2%, unchanged. Floors 97 and 96.
- **Boot tests** (under the lock, one at a time): tls64, aarch64-tls, boot64 and aarch64 all passed.
  - On both CPUs, tlsget (the audited suite, so mlkem-native) negotiated X25519MLKEM768 with `s_server -groups X25519MLKEM768`. `s_client -groups X25519MLKEM768` reported "Negotiated TLS1.3 group: X25519MLKEM768" from tlsserve.
  - The AArch64 programs' libtaaj_audited.a holds the assembly object, which the C unit calls on that CPU. So the Neon backend ran on QEMU's AArch64 and agreed with OpenSSL.

## Not done

- **x86_64's AVX2 backend:** two builds of mlkem-native and a CPUID choice at run time (`MLK_CONFIG_CUSTOM_CAPABILITY_FUNC`), or a build for AVX2 machines only. The kernel already keeps the YMM registers (sched-6).
- **Timing the AArch64 assembly on a real AArch64 machine.** Here it has only branch counts.
- **BearSSL and Monocypher in crypto-ct-test.** Only mlkem-native's C is counted.
- **SHA-3 and SHAKE through the audited suite.** mlkem-native's Keccak is internal to it, and nothing else uses SHA-3.
- **clippy:** it is not installed for the host toolchain here, so it was not run.

## Testing note

`make crypto-ct-test` now also builds mlkem-native to assembly for both CPUs (in crypto/target/branches/mlkem-native) and takes a few seconds longer. A new branch in a vendored function fails like one in ours. Read it in the `.s` file and record it with `--update`. To check the vendored copy against its sums: `cd ports/mlkem-native && sha256sum -c SHA256SUMS`.
