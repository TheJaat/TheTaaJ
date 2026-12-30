# crypto-fast-1: the crypto crate on the CPU's instructions, beside OpenSSL

*Journal entry · TheJat-WSL, 2026-12-29 (M6, speed). On stack-night-5 (662eef33e). TheTaaJ: `crypto/src/hw.rs` (the new routines: ChaCha20 on AVX2 and Neon, GHASH and AES counter mode eight blocks at a time, GHASH and counter mode on VAES and VPCLMULQDQ, AES's SubWord; `set_narrow`, `chacha_engine`, `gcm_engine`), `crypto/src/{gcm,aes,chacha20,poly1305,field25519,scalar25519,ed25519,sha2}.rs`, `crypto/src/ed25519_table.rs` (made by `crypto/tools/ed25519-table.py`), `crypto/src/bench.rs` and `crypto/examples/cryptobench.rs`, `crypto/examples/constant_time.rs`, `crypto/tests/hardware.rs`, `crypto/tools/branches.py` and `branches.txt`, `user/src/bin/cryptobench.rs`, `user/src/bin/hwcrypto.rs`, `tools/cryptobench-guest.sh`, the Makefile (`cryptobench64`), `user/.cargo/config.toml` and `libc/.cargo/config.toml` (the crate at opt-level 3), `documentation/16-security.md`. TheKernel: nothing.*

## Why

The crypto crate (K176) carries the system's real secrets: TLS, SSH, keyd, the encrypted volumes and swap, signed programs and packages (K180). It was written simple first (entry 189), and K181 put AES, GHASH and SHA-2 on the CPU's instructions one block at a time. The user wants the system faster than the others, borrowing their best ways. So this branch measures each algorithm beside OpenSSL on the same CPU, then closes the gaps without weakening anything: the portable constant-time code stays as the fallback, and every new path passes the same vectors, Wycheproof, the OpenSSL differential tests and K179's constant-time checks.

## Measured first

`cryptobench` times each algorithm the system's secrets go through: on the host (`cd crypto && cargo run --release --example cryptobench [portable] [WORD...]`) and on TheTaaJ (the `cryptobench` program; `make cryptobench64` boots it under KVM with the host's CPU). Bulk rows are 16 KiB messages in MB/s; the rest in operations a second; each row is the best of five runs, as `openssl speed` reports a whole run. The AES-GCM rows set the key up for each message, as `Suite::aes_gcm_seal` does for each TLS record; the "key kept" rows set it up once, as `openssl speed` does.

OpenSSL is 3.5.5 (`openssl speed -seconds 2 -bytes 16384 -evp ...`, and `-evp` with the curve names). The host is an Intel Core Ultra 9 275HX under WSL 2 (AVX2, VAES, VPCLMULQDQ, SHA-NI; no AVX-512). Everything was run on one CPU (`taskset -c 4`), with the shared lock against other measurements. OpenSSL's own numbers move about 10% from core to core.

| Row (16 KiB; ops/s for the curves) | Before, host | After, host | After, forced portable | After, TheTaaJ (KVM, host CPU) | OpenSSL 3.5.5, host |
|---|---|---|---|---|---|
| AES-128-GCM seal, key per message | 805 MB/s | 7880 | 2.5 | 6131 | - |
| AES-256-GCM seal, key per message | 770 | 7066 | 1.8 | 5804 | - |
| AES-128-GCM seal, key kept | - | 9958 | 2.5 | 7727 | 10300 |
| AES-256-GCM seal, key kept | - | 8677 | 1.8 | 5869 | 8775 |
| ChaCha20-Poly1305 seal | 582 | 2305 | 682 | 2123 | 2800-3600 |
| SHA-256 | 3568 | 4805 | 418 | 4289 | 4583 |
| SHA-512 | 4958 | 5461 | 621 | 438 (the guest is not offered SHA512) | 1197 |
| BLAKE2s-256 | 779 | 805 | 840 | 612 | 833 |
| BLAKE2b-512 | 1324 | 1382 | 1378 | 983 | 1370 |
| X25519 | 24.6k | 30.9k | 32.6k | 25.3k | 43.6k |
| Ed25519 sign | 5.3k | 52.6k | 50.0k | 39.9k | 50.5k |
| Ed25519 verify | 4.7k | 24.3k | 23.1k | 20.4k | 20.3k |
| Argon2id t=3 m=64MiB p=4 (one thread) | 7.3 | 7.9 | 7.9 | 6.2 | 7.4 (`openssl kdf ... threads:1`) |

"Forced portable" is `cryptobench portable`: the CPU's instructions are not used, and the curve and Poly1305 work above is part of the portable code. The AES-GCM portable rows are the computed S-box (entry 189), which is slow on purpose. Before this branch, the TheTaaJ column was lower than the host's for a second reason: user programs are built for size (`opt-level = "s"`). At "s", X25519 ran at 12.7k, Ed25519 sign at 16.9k and verify at 9.5k on TheTaaJ. The crypto crate is now built at `opt-level = 3` in both profiles, user's and libc's. That doubled those three, and the programs together grew by 1.6 MB (3.3%; tlsget by 100 KB). Rows on TheTaaJ move 10-20% from run to run (KVM under WSL).

## What changed

- **AES-GCM.** GHASH takes whole blocks eight at a time with H^1..H^8 (Karatsuba, one reduction for all eight), and counter mode encrypts eight blocks at a time, in assembly (`taaj_hw_ghash`, `taaj_hw_aes_ctr32`). Where the CPU has VAES and VPCLMULQDQ, the same on 256-bit registers, two blocks to a register (`taaj_hw_ghash_wide`, `taaj_hw_aes_ctr32_wide`). AArch64: PMULL and four-block AES. H's powers are made once per key and wiped with it. Tails, and everything with `set_portable(true)`, take the old code.
- **AES's key schedule.** The computed S-box (entry 189: no table, no secret address) took about 2 µs a key, more than sealing 16 KiB on the new routines, and the Suite sets a key up for every record. Where the CPU has AES-NI (or AArch64's AESE), SubWord is now one AESENCLAST with a zero round key on the word in all four columns (ShiftRows moves nothing between equal columns). That took AES-128-GCM with the key set up each time from 4473 to 7736 MB/s.
- **ChaCha20.** Eight blocks at a time on AVX2, four on Neon (`taaj_hw_chacha20`), the state words spread across lanes; the counter wraps at 2^32 as the portable code's. Bernstein's 64-bit-counter variant (SSH) runs on it only up to where the low half would wrap; the rest a block at a time.
- **Poly1305** on 64-bit words, 130 bits in three (OpenSSL's way), in place of three limbs of 44, 44 and 42 bits (six multiplications a block, not nine); the old code is kept in a test that compares them.
- **SHA-256, SHA-512.** Whole runs of blocks go to the SHA-NI (SHA512, ARMv8) routine in one call, which keeps the state in registers across blocks; it was called a block at a time.
- **X25519 and Ed25519.** The field has its own squaring (15 products, not 25) and ref10's addition chain for inversion and for the square root's power. Ed25519 multiplies by the base point with a table of its multiples (32 x 8 points, ref10's way): each lookup reads all eight entries and keeps one with masks, and negates with a mask, so no address and no branch depends on the secret. Verifying uses a variable-time double multiplication (sliding windows, a·A + b·B) as ref10 does: everything in it is public. Points are added in extended coordinates (Hisil, Wong, Carter, Dawson 2008).
- **Scalar reduction mod L** by Barrett's method (HAC 14.42, 64-bit words), in place of a bit at a time; the old way is kept in a test that compares them.
- **The crate built fast on TheTaaJ.** `[profile.release.package.crypto] opt-level = 3` in `user/.cargo/config.toml` and `libc/.cargo/config.toml`; the rest stays at "s" (see the table).
- **Run-time choice.** CPUID (x86-64: AVX2 with the OS saving YMM, for ChaCha20; VAES and VPCLMULQDQ for the wide GCM) and HWCAP (AArch64), into `hw`'s CHOSEN bits as before. `TAAJ_CRYPTO_HW=portable` and `hw::set_portable` force the portable code, and the new `hw::set_narrow` forces the 128-bit GCM routines, so each path is tested on a CPU that has the wider one.
- **Kernel context.** The kernel does not link the crate: no kernel or bootloader Cargo.toml depends on it, and the kernel's own SHA-256 and ChaCha20 (`sha256.rs`, `chacha.rs`) are separate and scalar. Every user of the crate (libc, tls, ssh, keyring, net, the file systems, wifi, bluetooth, pkg, tpm2, users, the tools) runs in user space, where the kernel saves the vector registers on a switch (XSAVE on x86-64, q0-q31 on AArch64). The routines still clear the vector registers they used before returning (`vzeroall` or `movi`), so no key material stays in them.

## The evidence, per algorithm (K180)

| Algorithm | New path | Checked by |
|---|---|---|
| AES-128/192/256-GCM | AES-NI + PCLMULQDQ 8 blocks; VAES + VPCLMULQDQ; AArch64 AES + PMULL | RFC, Wycheproof and OpenSSL vectors on the CPU's path and forced portable; `hardware` test: portable against hardware at every length to 600, long nonces and AADs, both GCM widths; `hwcrypto` on x86-64 max, cortex-a72 and AArch64 max; dudect rows at 64 bytes and 1 KiB, ours on the CPU and portable; branches.py counts the routines' branches (lengths and loop counters only) |
| AES key schedule | AESENCLAST / AESE for SubWord | the same AES and GCM vectors, both paths; the instruction's time does not depend on the data |
| ChaCha20, ChaCha20-Poly1305 | AVX2 8 blocks, Neon 4 | RFC 8439 and Wycheproof vectors, both paths; `hardware`: every length and a counter about to wrap, Bernstein's counter across its low half's wrap; `hwcrypto` on both CPUs; dudect at 64 bytes and 1 KiB |
| Poly1305 | 64-bit words | vectors; a test against the old 44-bit code over random keys and lengths; dudect; branches.py |
| SHA-256, SHA-512 | runs of blocks in one call | vectors, NIST's; `hardware` in pieces |
| X25519 | squaring, addition chain | RFC 7748 and Wycheproof vectors; tests against the plain multiply and power; dudect |
| Ed25519 sign | base-point table, masked lookup | RFC 8032 and Wycheproof; a test that the table is the base point's multiples; tests against the plain double-and-add; dudect; branches.py (the lookup's two branches are its loop) |
| Ed25519 verify | sliding-window double multiplication | Wycheproof's 150 cases, the strict checks unchanged; a test against the plain way; public inputs only |
| Scalar mod L | Barrett | a test against the bit-at-a-time way, random 64-byte inputs and the edges; vectors |
| BLAKE2s/b, Argon2id | unchanged | |

## Not done

- **ChaCha20-Poly1305 is still behind OpenSSL.** ChaCha20 alone is close (about 4.8 GB/s); Poly1305 on scalar 64-bit words is the rest. OpenSSL computes Poly1305 on AVX2 (four blocks in parallel, base 2^26) and interleaves it with the cipher; not done here.
- **BLAKE2s and BLAKE2b** are unchanged and scalar, a little behind OpenSSL; an SSE4.1/AVX2 compression function would help.
- **Argon2id** is unchanged: its time is BLAKE2b's compression over 64 MiB, single-threaded.
- **AES-GCM open** takes the same routines (GHASH then counter mode, in two passes); the stitched one-pass form OpenSSL uses is not done.
- **Not measured on real AArch64**: the Neon and PMULL routines are checked under QEMU only (`aarch64-hwcrypto-test`, `aarch64-keys-test`).

## Bugs

1. **Ed25519's double multiplication with scalars of 2^253 and over.** The first test fed it random 32-byte scalars and failed: ref10's `slide` loses the top carry above 2^253. Real k and S are below L, so the test now masks its scalars, and `double_multiply_public` asserts the bound.
2. **AArch64 GHASH used v8.** Its low half is callee-saved under AAPCS64. Moved to v27 before it ran.
3. **The key schedule cost more than the sealing.** With the new GCM routines, a 16 KiB seal that set up its key took 4473 MB/s against 9955 with the key kept: the computed S-box took about 2 µs a key. Fixed with AESENCLAST/AESE (above).
4. **SHA-2 called its routine a block at a time.** It now passes whole runs (SHA-256 3568 MB/s before this branch, 4490-4805 after).
5. **The 64-byte dudect rows never reached the vector code**, which starts at 8 blocks (ChaCha20) and 1 block (GCM). Added 1 KiB rows for ChaCha20-Poly1305 and AES-256-GCM.
6. **Review, round 1** (no bug found; hardening):
   - H's powers were returned by value, leaving a copy on the stack. `ghash_table` now writes into the `AesGcm` in place.
   - The scalar bounds were debug checks only. `double_multiply_public` and `scalar25519::reduce` now assert. `base_multiply` keeps a debug check: a hard one branched on the secret's top byte, and branches.py counted the new branch.
7. **Warnings on riscv64 and loongarch64**: the GHASH table and two `mut`s are unused where there are no routines. Allowed there.

## Tests

- crypto host tests, `cargo test --release --features c,audited`: lib 53, hardware 7 (new: ChaCha20 at every length and counter, both GCM widths, long nonces and AADs), vectors 26, differential 17 and the rest pass. The same vectors, differential and hardware tests pass with `TAAJ_CRYPTO_HW=portable`, and the lib and hardware tests pass in debug too. New unit tests compare the new code with the old: square/invert/pow_p58, the base-point table, both multiplications, slide, Barrett, Poly1305 against the 44-bit limbs, and GCM's counter wrap on both widths.
- Builds: aarch64-unknown-none (the Neon and PMULL routines assemble), riscv64imac and loongarch64 (no routines, no warnings).
- K179's checks: `crypto/tools/branches.py` reads every new function and routine. Its counts in branches.txt were updated after reading each new branch, which are on lengths and loop counters only. The ML-KEM and ML-DSA C rows keep their larger counts. dudect (`examples/constant_time`, 5 s a row, and 20 s for the 1 KiB rows) shows no leak in any row, for ours on the CPU's instructions, ours portable, and the audited suite; max |t| was 3.2, and the control showed 3284.
- Boots, all passing on the final code (the crate at opt-level 3): hwcrypto64-test (x86-64 max under KVM: AVX2 ChaCha20, VAES and VPCLMULQDQ GCM, then the 128-bit routines; 5860 checks) and aarch64-hwcrypto-test (cortex-a72 and max: Neon ChaCha20, PMULL GCM; 4960 and 5560 checks), boot64-test and aarch64-keys-test (ccrypto: 111 checks), tls64-test, ssh64-test, keyring64-test, crypt-restart64-test, signcheck64-test. `make cryptobench64` gives the TheTaaJ column above.
- One boot64-test, before the opt-level change, stopped in smp64-test with 20 CPUs: the kernel's self-test panicked with "CPU 19 ran nothing after it came back" (K256 offline and online). The kernel is untouched here, and the next two boot64-test runs passed, so this looks like a timing flake under host load. It is worth a look in TheKernel.
- An independent review in two rounds. Round 1 found no bug; its hardening points are Bug 6. Round 2 was clean.

## Testing note

On TheTaaJ, `cryptobench` prints what each algorithm runs on and its speed (`cryptobench portable` the portable code's; words after it pick rows), and `hwcrypto` checks the CPU's routines against the portable code, now with ChaCha20 and both GCM widths. On the host, `cd crypto && cargo run --release --example cryptobench` and `openssl speed -evp aes-128-gcm` side by side. Nothing to set: the fastest path the CPU has is chosen at start.
