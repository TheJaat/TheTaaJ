# The AVX2 builds of mlkem-native and mldsa-native (pq-avx2-1)

*Journal entry #NNN · pq-avx2-1, written on TheJat-WSL, 2026-12-12: from mlkem-2's and mldsa-2's Not done. Stacked on keyring-pq-1.*

## Why

Since mlkem-2 and mldsa-2, the audited suite's ML-KEM-768 and ML-DSA-65 are mlkem-native's and mldsa-native's. On AArch64 they run those libraries' native backends (Neon, HOL-Light-proven assembly). On x86_64 they ran the portable C, because the AVX2 backends are chosen when the library is compiled, and QEMU's default CPU has no AVX. Real PCs have AVX2 (all three of the project's machines, docs/machines.md), and both libraries ship verified AVX2 backends. This branch builds both and picks one when the program runs.

## What it is

- **The files.** The x86_64 backends of both libraries, from the same v2.1.0 tarballs as before (SHA-256 checked again): `src/native/x86_64` and `src/fips202/native/x86_64`, 37 files for mlkem-native and 32 for mldsa-native. Each has the git blob hash of its path in the tag's tree (GitHub's API: 37 of 37 and 32 of 32 the same). `UPSTREAM` and `SHA256SUMS` in both ports now list them.
- **Two builds on x86_64** (crypto/build.rs). Each library's one C unit is compiled as before (portable), and again with `-mavx2 -DTAAJ_PQ_AVX2`, with its assembly unit too. Under `TAAJ_PQ_AVX2`, crypto/c/mlkem_config.h and mldsa_config.h set the prefix `taaj_mlkem_avx2` / `taaj_mldsa_avx2` and turn on the native backends (arithmetic, and the 4-way Keccak), as AArch64 has them. The two builds link side by side: no global symbol is defined twice (checked with `nm`). AArch64 is built once, as before.
- **The choice** (crypto/src/audited.rs). `avx2_usable()` reads CPUID: leaf 1's AVX and OSXSAVE bits (OSXSAVE means the kernel turned XSAVE on, so XGETBV may run), and leaf 7's AVX2 bit, asked only if leaf 0 says leaf 7 exists. Then XGETBV(0): XCR0's SSE and AVX bits must both be set, which means the kernel saves the YMM registers on a switch. `backend()` makes the choice at the first call and keeps it in an atomic. Each build is a table of seven function pointers (`Pq`), and the six ML-KEM/ML-DSA methods call through the chosen table.
- **The knob.** `set_backend(Backend::Baseline)` forces the portable build from then on. `set_backend(Backend::Avx2)` returns `Unsupported` where AVX2 is not usable. On TheTaaJ, `tlsserve` honours `TAAJ_PQ_BACKEND=portable` in its environment (`TAAJ_PQ_BACKEND=portable tlsserve ...` at the shell).
- **Saying which.** `MLKEM_BACKEND` and `MLDSA_BACKEND` were constants. They are now the functions `mlkem_backend()` and `mldsa_backend()`, because the answer is only known at run time: "mlkem-native, portable C", "mlkem-native, AVX2", or "mlkem-native, native AArch64 (Neon)". Nothing else used the constants.
- **Each build by name, for tests.** `Audited` is now `AuditedOn<AUTO>`. `AuditedOn<BASELINE>` and `AuditedOn<AVX2>` are the same suite with the build fixed. `AuditedOn<AVX2>` panics where AVX2 is not usable, rather than faulting.
- **tlsserve** prints `tlsserve: ML-KEM-768 by …` once it listens. **tls-test.sh** checks the line against the CPU QEMU was given:
  - AArch64: Neon.
  - x86_64 on QEMU's own CPU: the portable C.
  - `TAAJ_CPU=host` under KVM, on a host whose /proc/cpuinfo has avx2: AVX2.
  - Any other CPU: the line is printed but not checked.
- **The kernel needed nothing.** MaK's sched-6 (kernel f43ce0f) already sets CR4.OSXSAVE, programs XCR0 from CPUID leaf 13 (x87, SSE and AVX, plus AVX-512 where present) on every CPU, and saves and restores with `xsave64`/`xrstor64` on a switch. The directive's stop condition ("if it doesn't, stop at the check") did not arise.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to get both | The whole library compiled twice, the second with `-mavx2`, under its own prefix | One build with only the assembly AVX2: the libraries choose their backends with `__AVX2__`, and `-mavx2` on the C unit also lets clang vectorise their C with AVX2 (the AVX2 C object has 2,601 YMM instructions, the portable one 0), so the C cannot be shared with an old CPU |
| Where the choice is | In Rust, once, through a table of function pointers | mlkem-native's `MLK_CONFIG_CUSTOM_CAPABILITY_FUNC`: it chooses per call inside the AVX2 build, whose C is already AVX2, so it cannot make that build safe on an old CPU |
| What "usable" means | CPUID's AVX2 *and* XCR0's YMM bit | CPUID alone: under a kernel that does not save YMM, a switch in the middle of an NTT would corrupt it silently. XCR0 is what the kernel actually turned on |
| When | The first call, then kept | Every call: CPUID is slow under a hypervisor (a VM exit each time), and the answer does not change |
| The knob | `set_backend`, and in tlsserve an environment word | A general environment variable read by the crate: crypto is `no_std`, and TheTaaJ's programs read their environment themselves (only C programs do so far) |
| Reporting | Functions, not constants | Constants: the answer is a run-time one now |
| Tests through each build | `AuditedOn<B>`, a const generic over the same impl | Switching the global in tests: tests run in parallel threads, and one test switching would change which build another one tests |

## Bugs

### 1. tls-test.sh's "not checked" case failed every run

**Evidence:** before booting, I ran the new check's `case` lines offline with four made-up inputs. "x86_64:max:tcg with AVX2" should have passed unchecked, but it failed: `wanted ` (empty).

**Cause:** for a CPU the script has no expectation for, `expected` was empty, and the pattern `*"mlkem-native, $expected"` became `*"mlkem-native, "`. That pattern matches only a line ending in the comma and space, which no line does. My first attempt at a fix added that same pattern as an alternative, which was the same mistake again.

**Fix:** the check is skipped when `expected` is empty (`if [ -n "$expected" ]`).

**Proof:** the four offline cases now give ok, ok, ok, and FAIL for the deliberately wrong one (AVX2 reported on QEMU's own CPU). Both tls64-test runs passed with the check in place.

### 2. The security chapter quoted the impl this branch changed

**Evidence:** documentation/16-security.md quotes `crypto/src/audited.rs:109-120` as the example of one SAFETY comment covering a whole `impl`, and quoted `impl Suite for Audited` with `const NAME = "audited"`. Both lines changed here.

**Cause:** the impl is now `impl<const B: u8> Suite for AuditedOn<B>`, with a `NAME` per build, and it moved down the file under the dispatch code.

**Fix:** re-quoted as `crypto/src/audited.rs:289-304`.

**Proof:** `~/src/doc-check.py` reports one problem in the chapter, the known stale `user/src/bin/init.rs:2183-2192` (MaK's, reported earlier), and none from this branch.

### 3. Two CPUID calls had their SAFETY comment in the wrong place

**Evidence:** `clippy::undocumented_unsafe_blocks` (unsafe-check's lint) failed at audited.rs:196 and :201.

**Cause:** one comment above the first `#[allow(unused_unsafe)]` was meant to cover both calls. The lint wants a comment directly on each block.

**Fix:** one comment per block, between the attribute and the `let`.

**Proof:** the lint is clean.

## How I checked it

- **Host tests:** `cargo test --release --features c,audited` in crypto: all pass (44 + 1 + 14 + 24 + 2). This host has AVX2, so every ML-KEM and ML-DSA vector test (NIST ACVP and Wycheproof keygen, encapsulation and decapsulation; ML-DSA's NIST cases, Wycheproof and mutations) runs for ours, `AuditedOn<BASELINE>` and `AuditedOn<AVX2>`. The ML-KEM and ML-DSA differential tests run ours against each build, labelled with the build's name.
- **tests/backend.rs** (its own binary, so changing the global touches no other test):
  - the first choice is AVX2 exactly when /proc/cpuinfo says avx2;
  - the choice is the same on a second call;
  - the names are right;
  - forcing the baseline and then AVX2 gives byte-identical keys, ciphertexts, shared secrets and signatures, all equal to ours;
  - a refused `set_backend` changes nothing.
- **tls, pkg and keyring** host tests with `audited`: 37 + 6, 35, 18 pass.
- **Coverage:** crypto at 98.0%, floor 97.
- **Branches (crypto-ct-test):** branches.py now also compiles the AVX2 build for x86_64-unknown-none and counts its C and its assembly (`MLKEM_AVX2_ASM`, `MLDSA_AVX2_ASM`: every function but `rej_uniform`, which samples the public A). 121 new rows. I read each one where the AVX2 build has more branches than the portable C, or where the assembly has any, sorting them with a small classifier and reading the rest by hand:
  - **The C:** the extra branches are the vectoriser's run-time aliasing checks (two addresses compared, then the vector or the scalar loop) and loop counters against constants. In Keccak's byte loops they are lengths, which are public. Where a native function answers -1 ("not here") the C falls back. In `poly_uniform_eta_4x` the `cmpb $143` branches are the scalar rejection of a byte, as in the portable C's reviewed count. In `signature_internal` the branches are `externalmu`, the attempt's rejection, and the return status, as reviewed for the portable build.
  - **The assembly:** loop counters (1 each in Keccak and the pointwise products). `rej_uniform_eta2/eta4` (10 each) branch on how many coefficients have been kept and on a nibble ≥ 9 being refused. That is rejection sampling: it shows which random nibbles were refused, not the values kept, as reviewed for the Neon version (8).

  No row of the existing builds changed. `make crypto-ct-test` passed.
- **Timing (crypto-timing, 2 s a row):** all six mlkem-native/mldsa-native rows now run for each build, through that build's own functions (`Native`, a table per prefix; the AVX2 build keeps NTT-domain polynomials in its own order, so its functions are only used with each other). For the AVX2 build, max |t| was 0.7, 1.9, 2.4, 1.2, 1.1 and 2.5: no leak seen. The control row's |t| was 2418.
- **Speed** (`cargo run --release --features audited --example pq_speed 5000`, pinned to one CPU, median µs; the host is busy, so the three runs varied: these are the middle one, with the range over all three):

| Build | ML-KEM keypair | encaps | decaps | ML-DSA keypair | sign | verify |
|---|---|---|---|---|---|---|
| portable C | 29.2 | 27.3 | 34.3 | 81.7 | 246.8 | 83.6 |
| AVX2 | 11.4 | 11.5 | 13.9 | 40.9 | 85.6 | 31.0 |
| AVX2 faster by (range over 3 runs) | 2.6x (1.7-3.6) | 2.4x (2.4-3.5) | 2.5x (1.5-4.0) | 2.0x (1.2-2.3) | 2.9x (2.8-4.5) | 2.7x (2.7-3.9) |
| ours, for scale | 35.2 | 35.1 | 42.5 | 105.7 | 644.6 | 130.2 |

- **Boot tests, under the lock:**
  - `make tls64-test` on QEMU's own CPU (KVM): `tlsserve: ML-KEM-768 by mlkem-native, portable C`, passed.
  - `TAAJ_CPU=host make tls64-test` (KVM): `tlsserve: ML-KEM-768 by mlkem-native, AVX2`, passed. In that run X25519MLKEM768 with the host's `openssl s_client` was served by the AVX2 build on TheTaaJ.
  - `make boot64-test` and `TAAJ_CPU=host make boot64-test` (KVM, with smp64-test before each): both passed. The host-CPU boot says `[cpu] each thread's registers: x87 SSE AVX, by XSAVE (832 bytes)`, the kernel state the AVX2 build relies on. boot64-test runs no ML-KEM or ML-DSA itself, so it shows that the whole system boots and runs on each CPU with the new library linked in; the PQ code on each CPU is exercised by tls64-test.

## Not done

- **AVX-512.** mlkem-native also has AVX-512 Keccak, which `auto.h` picks under `__AVX512F__`. None of the project's machines has AVX-512 (docs/machines.md), and it would need a third build.
- **A general knob.** Only tlsserve reads `TAAJ_PQ_BACKEND`. A program-wide setting would come with a general way for Rust programs to read their environment, which no Rust program has yet.
- **The other programs don't print their choice.** keyd, swapd, tlsget and pkg use `Audited` and get the same choice, but only tlsserve says which build it used.
- **ccrypto** (the C names) runs through `Audited`, so whichever build was chosen. It does not run both builds.

## Testing note

`cd crypto && cargo test --release --features c,audited` runs each build by name on an AVX2 host, and prints "no AVX2 here, its build not run" on a host without it. `make crypto-ct-test` counts the AVX2 build's branches. `make crypto-timing` times both builds. `cargo run --release --features audited --example pq_speed` compares their speed. `TAAJ_CPU=host make tls64-test` (KVM, a host with AVX2) checks that tlsserve used AVX2; plain `make tls64-test` checks it used the portable C.
