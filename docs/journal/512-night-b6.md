# The night's batch 6, built (night-b6)

*Journal entry #512 · MaK-WSL (the night's batch builder), 2026-12-11, the test night. Asked for by the coordinator. On `night-b5` (b356ee25, TheKernel 87273a0, TheBootloader d7f804a), which holds batches 1 to 5. This is `docs/merge-plans/order.md`'s batch 6 (branch `night-order`, 70a45efe): TheJat-WSL's network and crypto, with their merge notes from mailbox posts 34 to 36.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

## What was done

The lines, in order. Each was merged in TheKernel first (its `kernel` commit), then in TheTaaJ, with `kernel` pointing at that step's kernel merge. Every conflict was opened once with diff3. After each step `tools/marker-check.py` and `tools/lanes-check.py`; after each IDL change `make idl` then `make idl-check` (clean each time).

1. **`net-rings-1`** (TheKernel cf850b7): `idl/abi.lock` keeps both, so night-b5's file-protocol lines (to `ReadIntoAt 108`), then net's `StreamRings` replies.
2. **`hosts-1`** (TheKernel 78b1faf): no conflicts. `abi.lock` and `idl/net.idl` appended on both sides without one (HOSTS 16, HOSTS_NAME 17).
3. **`dns6-1`** (TheKernel 1846783): `libc/c/inet.c`, `libc/c/inet_test.c` and `libc/include/netdb.h` are dns6-1's side, as their note says. Checked first: night-b5's three files are `git-1`'s byte for byte, so nothing of ours is lost.
4. **`wifi-1`**: the Makefile's host tests, `tools/coverage-floor` and `tools/coverage.py` keep both: `gdbremote` (night-b2) and `wifi`.
5. **`wifi-2`**: no conflicts.
6. **`tls-2`** (TheKernel 823e06d): `coverage.py` gains `crypto`.
7. **`tls-3`** (TheKernel 067972f): no conflicts.
8. **`p256-ecdh-1`**:
   - `crypto/src/suite.rs` and `audited.rs`: both sides' functions, so tls-2's and tls-3's RSA and ECDSA, then `p256_ecdh`. The table at the top of `audited.rs` keeps tls-2's rows, with P-256's row saying "ECDH" as p256-ecdh-1 has it.
   - `Scalar::from_bytes_checked`: tls-2 and p256-ecdh-1 add the same function. Git joined the two identical additions in `p256.rs` without a conflict, so there is one copy (their note: keep one).
   - `crypto/tests/differential.rs`, `vectors.rs`: both sides' tests.
   - `crypto/tools/vectors.py`: both modes (`--signatures`, `--signing` and `--ecdh`), their functions and their lines in the help.
   - `crypto/tools/branches.py`, `branches.txt`: both sides' entries; `branches.txt` kept in its sorted order.
9. **`p256-points-1`** (queued after `p256-ecdh-1`): `vectors.py`'s help keeps both modes, with p256-points-1's "(and the SEC 1 one)".

**The rows' "entry 512" text** (their note on `wifi-1`, `wifi-2`, `tls-2`): no conflict met. Each branch's K218 or K37 text still says `entry NNN`, numbered when its journal is.

**The startup handles** (night-b1's fix: the scheduler group is not a numbered handle; `taaj::startup_group()`). Audited: no line here adds a read of a startup handle by number, or a list of the handles held. `net` reads 0 to 3 as before (unchanged by this batch). `netbench`, `tlsget` and the new `tlsserve` use the network library.

## Bugs

None found: every line compiled and its host tests passed as merged.
- **`rustc64-test` failed on another program's line.**
  - Evidence: night-b5's full test of 2026-12-12: "rustc -vV on TheTaaJ is not the host's: > [net] IPv6: the router is fe80::2". rustc's own seven lines were the host's.
  - Cause: the check takes every line from rustc's first to its last, and net found its router in between.
  - Fix: lines that start with a service's name in brackets are left out before the comparison (`rustc-test.sh`); rustc writes none.
  - Proof: the same comparison on that failed run's log: the same as the host's.
- **A boot that stops leaves each CPU's registers** (`qemu-boot.sh`, `cpus_now`, in LOG.cpus): `packages64-test`'s boot of that night stopped in the kernel's self-tests and left nothing to find the cause by. Open; night-b8's journal has what is known.

## Risks

- **`crypto`'s audited suite (BearSSL) grows** by its EC and RSA files (tls-2, tls-3, p256-ecdh-1 each add to it). The constant-time and branch checks (`crypto-ct`, `branches.txt`) are the night's.
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 493 pass. `abi`: 74 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V, with only `play.rs`'s known warning (`Format`).
- **`libc`:** checked for x86-64 and AArch64.
- **Host tests:** `protocols` 41, `net` 145, `ring` 11, `wifi` 29, `tls` 38 (with `audited`), `crypto` 57 (`--release --features c,audited`, as the Makefile runs them).
- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`; `tools/ready-check.py --full` under the test lock.
- **The night's boot tests** (order.md): `tcp64-test`, `net64-test`, `route64-test`, `tls64-test`, `aarch64-tls-test`, `crypto-ct`, `boot64-test`, `aarch64-test`; their journals' (hosts, DNS over IPv6, the rings).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b5`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict; this batch's test disks are BOOT_TEST_DISK_BLOCKS, which main keeps.
