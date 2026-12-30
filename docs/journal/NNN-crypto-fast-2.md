# crypto-fast-2: Poly1305 on AVX2 and X25519 on MULX and ADX, beside OpenSSL

*Journal entry · TheJat-WSL, 2026-12-30 (M6, speed). On crypto-fast-1 (dee8be6b3). TheTaaJ:
- `crypto/src/hw.rs`: `taaj_hw_poly1305`, `taaj_hw_fe64_mul` and `taaj_hw_fe64_sqr`; the MULX bit; `Features::mulx` and `x25519_engine`.
- `crypto/src/poly1305.rs`: the vector table, and the conversions to and from 26-bit limbs.
- `crypto/src/x25519.rs`: the `wide` ladder.
- Tests and tools: `crypto/tests/hardware.rs`, `crypto/examples/constant_time.rs`, `crypto/tools/branches.py` and `branches.txt`.
- Programs and docs: `user/src/bin/hwcrypto.rs`, `user/src/bin/cryptobench.rs`, `documentation/16-security.md`.

TheKernel: nothing.*

## Why

crypto-fast-1 left two rows well behind OpenSSL on the same CPU:
- ChaCha20-Poly1305 at about 70%. ChaCha20 alone ran at 4.8 GB/s; Poly1305 on scalar 64-bit words was the rest.
- X25519 at about 70%: 30.9k a second against 43.6k.

This branch takes OpenSSL's and BoringSSL's ways for both, with the portable code still the fallback.

## What changed

- **Poly1305, four blocks at a time on AVX2** (`taaj_hw_poly1305`). Each of the four 64-bit lanes holds a Horner sum of every fourth block, multiplied by r^4 per group of four. The numbers are in five 26-bit limbs, so that `vpmuludq` (32×32→64 bits) can multiply them, and 5·r folds back what passes 2^130.
  - The last product is by each lane's own power. The unpack leaves the lanes in block order 0, 2, 1, 3, so the powers are r^4, r^2, r^3 and r. The lanes are then added and carried.
  - The running h goes into lane 0 with the first block.
  - `poly1305.rs` makes the table the first time a run of at least 256 bytes comes (VECTOR_FROM). The table holds r's powers, wholly reduced and in limbs, then the mask and 2^24. It converts h to limbs and back; afterwards h2 is at most 4, as the scalar step leaves it.
  - Shorter runs, the tail and AArch64 stay on the 64-bit scalar code.
  - The table is wiped with the state, but only when it was made: most messages are short.
- **X25519 on four 64-bit words** where the CPU has BMI2 and ADX (`taaj_hw_fe64_mul`, `taaj_hw_fe64_sqr`, `x25519::wide`), as OpenSSL's x25519-x86_64 does it.
  - A number is any 256-bit value; 2^256 = 38 mod p.
  - The product's rows are added with two carry chains at once: ADCX for the low halves, ADOX for the high halves.
  - The high 256 bits are folded in times 38, then the carry out times 38, then a last wrap, chosen with a mask.
  - add, sub, mul_small and the canonical bytes are in Rust, carries only. The ladder, its masked swap and the inversion chain are the portable code's.
  - The routines keep the callee-saved registers and clear the scratch ones. The detection bit is MULX (CPUID 7 EBX 8 and 19); `set_portable` turns it off.
- **Measured detail:** returning the routines' result through `MaybeUninit`, rather than zeroing it first, took X25519 from 37.2k to 44.0k a second. The calls are 2,550 per X25519, so the stores before each one counted.

## Before and after, against OpenSSL

The host is a Core Ultra 9 275HX under WSL 2, with everything pinned to one CPU (`taskset -c 4`). Each figure is two runs of each, taken back to back with OpenSSL 3.5.5 (`openssl speed -seconds 2 -bytes 16384 -evp chacha20-poly1305`, `openssl speed ecdhx25519`).

| Row | crypto-fast-1 | crypto-fast-2 | Forced portable | OpenSSL | TheTaaJ before / after (KVM) |
|---|---|---|---|---|---|
| ChaCha20-Poly1305 seal, 16 KiB | 2305 MB/s | 3170, 3238 | 679 | 3498, 3575 | 2123 / 3042 |
| X25519 | 30.9k/s | 43.9k, 42.2k | 32.4k | 45.8k, 47.1k | 25.3k / 39.9k |

Both rows are now at 90-96% of OpenSSL's: ChaCha20-Poly1305 at 91%, X25519 at 90-96%. The other rows are unchanged since crypto-fast-1.

## Constant time

- **Branches.** branches.py reads the three new routines and the new Rust; branches.txt was updated after reading each new branch:
  - `taaj_hw_poly1305`: two branches, both on the group count.
  - The fe64 routines: none.
  - `x25519::x25519`: 8, now that the `wide` ladder is inlined into it. They are the CPU-bit dispatch, the ladder's counter and `square_times`' loop counters.
  - `Poly1305::blocks`: 7, on the length, VECTOR_FROM, the CPU bits and `has_table`.
- **dudect** (`examples/constant_time`, 20-30 s a row): on the final code, no leak in any row, for ours on the CPU's instructions, ours portable, and the audited suite. X25519 on MULX: |t| 1.2 (and 0.7 in an earlier run). ChaCha20-Poly1305 and AES-256-GCM over 1 KiB: 1.0 and 1.6. Poly1305 over 1 KiB on AVX2: 2.6.
- **Poly1305 over 1 KiB, the key (new row), on AVX2.** Before that final run, this row moved from run to run: |t| of 13.9, 7.3, 7.9 and 1.2 across four runs, against 1.3-3.4 for the portable code and the audited suite.
  - Its fixed class is the all-zero key, so r = 0 and every table entry and product is zero. With the fixed key 0x5a instead, the same row gave 2.3.
  - A second harness (inputs made beforehand, 40 million samples, the routine alone and the whole MAC) gave |t| ≤ 3.9, with the sign changing between runs, for both fixed keys.
  - The code has no secret-dependent branch or address. What is left looks like the CPU's power and frequency responding to all-zero operands in the wide multiplies (the Hertzbleed kind of effect), which constant-time code cannot rule out. Real keys cannot be zero: r is 106 random bits.
  - The ChaCha20-Poly1305 row over 1 KiB, whose Poly1305 key is always random, shows no leak.

## Not done

- **Poly1305 on Neon (AArch64).** There is no real AArch64 here to measure it on, and QEMU's timing says nothing. AArch64 keeps the 64-bit scalar code.
- **AVX-512** (eight blocks at a time): this CPU has none.
- **Ed25519** still uses the 51-bit field. Signing is already at OpenSSL's rate; the four-word field could serve it as well.
- **ChaCha20 and Poly1305 in one pass**, as OpenSSL stitches them, would close the last 9%.

## Bugs

1. **The Poly1305 routine lost every group but the last.** In the loop, the product was carried in ymm5-ymm9, and the next message was loaded into the same registers before the product was moved back to ymm0-ymm4. The differential tests caught it at once (the tags differed from BearSSL's, Monocypher's and the hibernate images'). The moves are now in.
2. **Review, round 1** (no bug found; its checker compared the real routines and field code with exact arithmetic on 21,156 edge and random pairs: no mismatch):
   - The rare carries (add's and mul_small's wrap, sub's second borrow, the routines' last +38, to_bytes on [2^255, 2^256)) never come up with random ladder values. A unit test inside `wide` now runs each operation on the edge values against the portable field.
   - `vector_table` copied a power for each lane; it now indexes in place.
   - Every Poly1305 wiped its 640-byte table on drop, even short messages that never made it. It now wipes only a table that was made.
   - hwcrypto's edge points gained p + 1 and two small-order points.
3. **Round 2** was clean.

## Tests

- **crypto host tests:** `cargo test --release --features c,audited` passes: lib 54 (new: the rare-carries test), hardware 9 (new: Poly1305 in pieces and at the extremes; X25519 on random and edge points, small-order ones included), vectors 26, differential 17. With `TAAJ_CRYPTO_HW=portable`, vectors, differential and hardware pass too, and the lib and hardware tests pass in debug.
- **Cross builds:** aarch64-unknown-none, riscv64imac and loongarch64 build with no warnings. The new code is x86-64 only; AArch64 keeps the scalar Poly1305 and the 51-bit field.
- **Boots:**
  - hwcrypto64-test (x86-64 max under KVM): "X25519 on: MULX and ADX, 4 words"; Poly1305 150 cases and X25519 120 cases agree with the portable code; 6,670 checks.
  - aarch64-hwcrypto-test (cortex-a72 and max): the portable code only, as expected; 5,230 and 5,830 checks.
  - tls64-test and ssh64-test.
  - `make cryptobench64` gave the TheTaaJ column.
- **Independent review:** two rounds, round 2 clean.

## Testing note

On TheTaaJ, `hwcrypto` (hwcrypto64-test) now checks Poly1305 and X25519 against the portable code, and prints "X25519 on: MULX and ADX, 4 words". `cryptobench` names the X25519 engine. On the host: `cd crypto && cargo run --release --example cryptobench ChaCha X25519` beside `openssl speed -evp chacha20-poly1305` and `openssl speed ecdhx25519`. Nothing to set.
