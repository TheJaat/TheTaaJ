# The CPU's own crypto instructions (aes-ni-1)

*Journal entry #NNN · aes-ni-1 (K181), written on TheJat-WSL, 2026-12-12. Stacked on pq-avx2-1.*

## Why

Our crypto crate's AES computes its S-box instead of looking it up, so that the cache cannot leak the key (K176). That makes it slow: about 2 MB/s for AES-GCM. GHASH multiplies bit by bit for the same reason, and SHA-256 and SHA-512 are plain Rust. Most x86 CPUs have instructions for all of these: AES-NI (a round in one instruction, no table), PCLMULQDQ (carry-less multiplication, for GHASH), SHA-NI (SHA-256), and on the newest CPUs SHA512. ARMv8 has its own set. K181 is to use them where they exist, with the same answers as without them.

## What it is

- **`crypto::hw`**, a new module:
  - **What the CPU offers:** CPUID's AES, PCLMULQDQ, SHA and SHA512 bits, each with SSSE3 and SSE4.1, which the routines also use. SHA512 also needs AVX2 and the kernel saving the YMM registers (OSXSAVE, then XCR0, as in pq-avx2-1).
  - **The choice:** made at the first call and kept in an atomic. `features()` is what the crate uses; `offered()` is what the CPU has.
  - **The knob:** `set_portable(true)` forces the portable code from then on; `false` asks the CPU again. `describe()` names the choice: "portable", or e.g. "AES-NI and PCLMULQDQ, SHA-NI, SHA512".
- **The routines are assembly** (`global_asm!`), five System V functions:
  - AES encryption, four blocks at a time and then one at a time;
  - AES decryption of one block (the equivalent inverse cipher, AESIMC as it goes);
  - the four 64-bit carry-less products of two 128-bit values;
  - SHA-256 with SHA-NI;
  - SHA-512 with VSHA512RNDS2/MSG1/MSG2 in YMM.

  Each clears the vector registers it used before it returns (SHA-512 with `vzeroall`).
- **Where they are used:**
  - `Aes::encrypt` and `decrypt`, and the new `encrypt_blocks`. The round keys are still made by the portable key expansion, and AES-NI uses them as they are.
  - `AesGcm`'s counter mode now encrypts eight counter blocks at a time, so AES-NI can overlap them.
  - GHASH's multiply. PCLMULQDQ gives the product; the reduction is a few shifts in Rust (the derivation is in `gf128_multiply`'s comment).
  - SHA-256's and SHA-512's compression functions.

  CCM, CMAC, the key wrap, HMAC, HKDF, PBKDF2 and Ed25519 (SHA-512) get the speed through these.
- **C:** `taaj_crypto_engine()` names what ours runs on, and `taaj_crypto_portable(int)` is the knob (crypto.h). **ccrypto** prints `crypto: ours runs on …` and now runs its 36 checks three times: ours on what the CPU offers, ours forced portable, then the audited suite. That gives 111 checks, where there were 75.
- **The portable code is unchanged.** Its encryption moved into `encrypt_portable`, and that is the only edit.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to reach the instructions | `global_asm!` functions | Rust intrinsics with `#[target_feature]`: TheTaaJ's Rust targets are soft-float, and rustc refuses (an error, `x86_softfloat_sse`): "enabling the `sse` target feature on the current target is unsupported due to LLVM backend issues". C with intrinsics via build.rs: the crate builds C only for the `audited` feature, and ours would then need clang everywhere |
| The routines' boundary | Whole loops in assembly (all blocks; all rounds) | One instruction per `asm!`: needs XMM operands, which the soft-float targets also refuse |
| The key schedule | The portable one, reused | AESKEYGENASSIST: faster for a new key, but a key is expanded once per connection, and keeping one schedule means both paths use the same round keys |
| GHASH's reduction | In Rust, from PCLMULQDQ's four products | All in assembly (Intel's two-phase reduction with PCLMULQDQ): faster, but this one can be read next to its derivation, and GCM already runs at 0.8 GB/s with it |
| Chosen when | Once, then kept | Per call: CPUID is slow under a hypervisor |
| The knob | `hw::set_portable`, `TAAJ_CRYPTO_HW=portable` in the tests, `taaj_crypto_portable` from C | A cargo feature: a build-time choice could not test both paths in one build |
| AArch64 | Not yet (see Not done) | Guessing the features: an instruction the CPU lacks ends the program |

## Bugs

### 1. branches.py counted the rest of the crate as SHA-512

**Evidence:** the first count gave `hw asm taaj_hw_sha512` 77 conditional branches. The routine has one, its block loop.

**Cause:** the counter stopped at the next `taaj_hw_` label or `.macro`. SHA-512 is the last routine, so it ran on into the Rust functions that rustc emits after the global assembly.

**Fix:** the count also stops at `.section`, `.text` and a mangled Rust label.

**Proof:** taaj_hw_sha512 counts 1. The other routines count 6 (AES encryption: the four-at-a-time and one-at-a-time loops), 1, 0 and 1. All of them are block and round counters.

### 2. Every AES block carried the CPUID code

**Evidence:** branches.py: `Aes::encrypt` 8 branches where 4 were reviewed, `Aes::decrypt` 14 where 6 were. Reading them showed CPUID's bit tests (`testl $524800`, which is SSSE3 and SSE4.1; `testl $402653184`, which is OSXSAVE and AVX) inlined into each function.

**Cause:** `detect` was inlined into `bits()`, and `bits()` into every caller.

**Fix:** `detect` is `#[cold] #[inline(never)]`.

**Proof:** `Aes::encrypt` is back to its reviewed 4. `Aes::decrypt` has 9: the 6 reviewed, plus the one-time choice and the feature test. All of these are on the CPU's features, which are public.

### 3. A doc header's promise became false

**Evidence:** aes.rs's header said "the CPU's own AES instructions are K181's, once the kernel saves the vector registers".

**Cause:** written before sched-6. The kernel saves them now, and this branch is K181.

**Fix:** the header now says where AES-NI is used.

**Proof:** the header matches the code.

### 4. Three of the security chapter's quotes were stale, one of them since pq-avx2-1

**Evidence:** `~/src/doc-check.py` on documentation/16-security.md: `crypto/src/audited.rs:289-304` was not found, and neither were `crypto/tests/differential.rs:72-82` and `142-156`.

**Cause:** the two differential.rs quotes moved because this branch added `knob()` and its calls. The audited.rs quote is pq-avx2-1's: I re-quoted it there and then, in the same branch, added a line above it (the CPUID SAFETY comments) without running doc-check again. So pq-avx2-1 went out with it stale by one line.

**Fix:** re-pointed to 290-305, 82-92 and 154-169.

**Proof:** doc-check now reports only the known stale `user/src/bin/init.rs:2183-2192` quote (MaK's).

## How I checked it

- **This host** (Intel Core Ultra 9 275HX) offers all four: AES, PCLMULQDQ, SHA-NI and SHA512 (CPUID leaf 7.1 EAX bit 0; Linux 6.6 has no /proc/cpuinfo flag for it yet).
- **tests/hardware.rs** (its own binary; its tests take turns, since the knob is per process) runs each operation on the portable code, then on the hardware path, and compares the answers. Inputs come from a seeded SplitMix64 (CRYPTO_SEED replays a run). No crate from outside, so no proptest; this is the same idea by hand:
  - AES with 128-, 192- and 256-bit keys: 0 to 12 blocks, `encrypt_blocks` against `encrypt` one by one, and `decrypt` back. 300 cases.
  - AES-GCM: every length from 0 to 299 bytes, then random lengths to 5000; at offsets 0 to 15 in the buffer (unaligned); 12-byte and other nonces; random AAD; a flipped byte must be refused. 400 cases.
  - SHA-256, SHA-512 and SHA-384: lengths 0 to 299, then to 10,000; at offsets 0 to 15; fed whole and in up to four random pieces. 400 cases.
  - CMAC, the key wrap and unwrap, HMAC-SHA-256 and HMAC-SHA-512.
  - The choice itself, against /proc/cpuinfo's aes, pclmulqdq and sha_ni, and the knob.
- **Mutants:** five hand-made breaks of the hardware code, each caught by tests/hardware.rs:
  - the GHASH reduction's last fold dropped: 1 test failed;
  - SHA-512's schedule turned the wrong way (`vpermq 0x93`): 2 tests;
  - SHA-256's `palignr` by 8 instead of 4: 2 tests;
  - one AES block given the wrong round key: 2 tests;
  - decryption without AESIMC: 2 tests.
- **Vectors and the differential test, both ways:** every test in vectors.rs and differential.rs calls `knob()` first, and `TAAJ_CRYPTO_HW=portable` makes them run portable. kernel64-test's list in the Makefile now runs both files a second time with it. Both ways: 24 and 14 tests passed.
- **All crypto host tests** pass (44 + 1 + 14 + 5 + 24 + 2). So do tls (37 + 6), pkg (35), keyring (18), wifi (29) and net (122).
- **Coverage:** crypto 97.8%, floor 97.
- **The unsafe lints** are clean. clippy has nothing new; the `chunks_exact` warnings in aes.rs were already there.
- **branches.py** counts the five routines and the new Rust functions on x86_64 (Bugs 1 and 2). `make crypto-ct-test` passed.
- **Timing** (`make crypto-timing`, 2 s a row): ours's rows now run twice, labelled "ours (AES-NI and PCLMULQDQ, SHA-NI, SHA512)" and "ours (portable)". On the hardware: HMAC-SHA-256 max |t| 2.0, AES-128-GCM seal 1.3, AES-256-GCM 1.3, Ed25519 sign (SHA-512) 1.5; no leak seen in any row of either run, and the control row (|t| 3048) leaks as it should. On the hardware the AES-GCM rows get 16 to 19 times as many samples in the same time (691,000 against 43,000).
- **Throughput** (`cargo run --release --example hw_speed 200`, 16 KiB messages, MB/s, median; three runs pinned to one CPU, the middle one shown):

| Ours on | AES-128-GCM seal | ChaCha20-Poly1305 seal | SHA-256 | SHA-512 |
|---|---|---|---|---|
| portable | 2 | 593 | 408 | 625 |
| AES-NI and PCLMULQDQ, SHA-NI, SHA512 | 828 | 591 | 4081 | 5023 |
| faster by (range over 3 runs) | 338x (331-364) | 1.0x (ChaCha20 has no instructions) | 10x (10.0-10.5) | 8x (8.0-8.4) |

- **Boot tests, under the lock:** all five passed.

| Test | CPU | ccrypto said |
|---|---|---|
| boot64-test | QEMU's own (KVM) | `crypto: ours runs on portable`, `crypto: 111 checks, all passed` |
| boot64-test | `TAAJ_CPU=host` (KVM) | `crypto: ours runs on AES-NI and PCLMULQDQ, SHA-NI, SHA-512 portable`, `crypto: 111 checks, all passed` |
| tls64-test | QEMU's own | passed (the audited suite: see Not done) |
| tls64-test | `TAAJ_CPU=host` | passed |
| aarch64-keys-test | cortex-a72 (TCG) | `crypto: ours runs on portable`, `crypto: 111 checks, all passed` |

  So QEMU's default x86 CPU has no AES-NI, and that boot took the portable path. Under `-cpu host` the machine ran ours on AES-NI, PCLMULQDQ and SHA-NI, then ran the same 36 checks again portable. SHA512 was not offered there, although this host has it. QEMU 10.2.1 knows the feature (`-cpu help` lists `sha512`), so it is most likely WSL's Linux 6.6 KVM, which predates SHA512 and does not pass leaf 7.1's bit to a guest. The choice took only what the CPU said, as it should. The SHA512 routine is tested on the host (tests/hardware.rs, the vectors and the differential test) but has not run inside TheTaaJ.

## Not done

- **AArch64 (ARMv8 AES, PMULL, SHA2, SHA512).** A program cannot learn what the CPU has. ID_AA64ISAR0_EL1 read at EL0 traps (EC 0x18, or 0x00 undefined), and TheTaaJ's kernel ends the program for it: it has no emulation of the read (arch/aarch64/vectors.rs). The kernel also passes no feature word: `system_info` has none, and there are no aux values. So AArch64 runs the portable code and `offered()` says so. **The request for MaK** (arch is MaK's): one of the following.
  - (a) Emulate MRS of the ID registers from EL0, as Linux does (trap EC 0x18, write the sanitised value into the target register, step past). The library would then read ID_AA64ISAR0_EL1 itself.
  - (b) Give each program the features as a word at startup, or through a call. HWCAP-style bits would do: AES, PMULL, SHA1, SHA2, SHA512 from ID_AA64ISAR0_EL1's fields [7:4] and [15:12].

  Either way, the crate then gets its ARMv8 routines: written the same way (assembly), tested on QEMU's cortex-a72 (AES, PMULL, SHA2) and `-cpu max` (SHA512 too) under TCG, through ccrypto's three runs.
- **The TLS boot test does not exercise this.** tlsserve and tlsget use `crypto::Audited`, so BearSSL does their AES-GCM and SHA. I ran tls64-test both ways as asked (they pass and show nothing new). ccrypto in boot64-test is what runs ours on the machine.
- **Faster GCM:** GHASH over four blocks at once (aggregated reduction), and the multiplication in the same routine as CTR. That would be 2-4x more; 0.8 GB/s is enough for now.
- **VAES/VPCLMULQDQ** (AES and GHASH on 256 or 512 bits at once): this CPU has them, but they need YMM or ZMM and a third set of routines.

## Testing note

- `cd crypto && cargo test --release --features c,audited` runs the hardware path and tests/hardware.rs. `TAAJ_CRYPTO_HW=portable cargo test --release --features c,audited --test vectors --test differential` runs the portable one; `make kernel64-test` runs both.
- `cargo run --release --example hw_speed` measures throughput.
- `make crypto-timing` has rows for ours on the hardware and on the portable code.
- On TheTaaJ, ccrypto's first line says what ours ran on. QEMU's own CPU: portable. `TAAJ_CPU=host` under KVM: the host's instructions.
