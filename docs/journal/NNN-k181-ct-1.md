# K181's AArch64 routines in the constant-time check (k181-ct-1)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-17. On `git-ssh-1`. A fix to `k181-a64-1`, found while starting K180. TheTaaJ only.*

## What was wrong

`make crypto-ct-test`, part of test64, failed on `k181-a64-1` and every branch on it. That branch made the crypto crate choose the CPU's AES on AArch64, which added three conditional branches each to `Aes::encrypt`, `Aes::decrypt`, `Aes::encrypt_blocks` and `AesGcm::ctr`. branches.py stops at any count above the reviewed one, until someone reads the new branches. The branch's own tests (crypto host tests, hwcrypto64-test, aarch64-hwcrypto-test) don't run it, so it went unseen. The full test would have stopped there.

The new routines themselves weren't checked at all either: branches.py looked at `taaj_hw_*` on x86_64 only ("AArch64 has none yet").

## What was read

- **The 3 new branches in each of the four functions** are the same inlined `hw::offered()`: the byte `CHOSEN` tested for "detected yet" (bit 7, `tbz`), then for AES (bit 0, `tbz`), and after the first `detect()` the AES bit again (`tbnz`). All are on what the CPU has, which is public.
- **The AArch64 routines,** in crypto/src/hw.rs:
  - `taaj_hw_aes_encrypt`, 7 branches: the block count (`cbz x3`, `cmp x3, #4` with `b.lo` and `b.hs`, `subs x3` with `b.ne`) and the round counter (`subs x5` with `b.ne`, in the four-block and one-block loops);
  - `taaj_hw_aes_decrypt`, 1: the round counter;
  - `taaj_hw_sha256` and `taaj_hw_sha512`, 2 each: no blocks (`cbz x2`), and the block loop;
  - `taaj_hw_clmul`: none.

  No branch is on a key, a message or a hash state.

## What changed

- crypto/tools/branches.py checks hw.rs's routines on both CPUs.
- crypto/tools/branches.txt: the four AArch64 counts raised by 3, and the five routines' counts added, by hand. `--update` would also have lowered two mldsa-native counts that the other clang needs (night-c1-fix-7).

## Testing note

`make crypto-ct-test` passes again: branches.py, on both CPUs now. It is a part of test64, which passed in full-1217.
