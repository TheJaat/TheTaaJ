# The night's batch 15, built (night-b15)

*Journal entry #NNN · MaK-WSL (the night's batch builder), 2026-12-12, the test night. Asked for by the coordinator. On `night-b14` (455b5f5a, TheKernel 1d6a5f2), which holds batches 1 to 14. This is `docs/merge-plans/order.md`'s batch 15 (branch `night-order`, 70a45efe): the ahci stack, by `devices.md` (branch `devices-merge-plan`) lines 22 to 29a, its A, and `drivers.md`'s S.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

## What was done

Each line's TheKernel commit was merged first, then TheTaaJ, with `kernel` pointing at the result. Each conflict was opened once with diff3. After each step, `tools/marker-check.py` and `tools/lanes-check.py`.

1. **`ahci-ports-1`** (line 22).
   - `ahci/src/tests.rs`: both sides kept. Track E's PRD and TRIM tests come first, then the two-disk machine and its tests.
   - Its kernel commit was already in.
2. **`ahci-4kn-iommu`** (Track E's port of `ahci-4kn-1`). It carries lines 23 to 29 (`ahci-ports-2`, `ahci-ports-3`, `nvme-apst-1`, `ahci-alpm-1`, `dmi-quirks-1`, `ahci-ncq-log-1`, `ahci-4kn-1`), which came in with it.
   - **Why at once, not line by line.** devices.md line 27 says this branch "merges at line 29's place, and at no other". Merging `ahci-ports-2` alone first would have meant doing drivers.md's S again by hand, against Track E's `iommu-2` to `-4` and `blk-discard-1` (in since batch 4). That is work Track E already did in `ahci-4kn-iommu`, and nobody has checked a second copy of it.
   - **TheKernel (3a2e8fe):** our side in each of the three conflicts. `abi`'s `MACHINE_INFO` (74) is in `call` once, with 80 and 81 (devices.md A, met in night-b14). `ipc.rs`'s `machine_info` is there once. `main.rs` keeps K27's interrupt remapping after the IOMMU report. What the merge added is the stack's test scripts: `ahci-test.sh` (the second disk on port 4, the link-power line) and `nvme-test.sh` (APST, the N60z board).
   - **`ahci/src/lib.rs`, `ahci/src/tests.rs` and `user/src/bin/ahci.rs`:** git found four merge bases, and its virtual base gave conflicts that make no sense.
     - I merged these three again with `git merge-file`, with night-b14's copy as the base. That copy is batch 4's `blk-discard-1` with `iommu-4`; trim-2 does not touch these files.
     - `lib.rs` and `ahci.rs` merged without a conflict. `tests.rs` had eight conflicts. Each was ahci-ports-1's change on our side, and the same change plus 4Kn's `unit()`, `gather` and `scatter` on Track E's side. Track E's side was taken in each.
     - Track E's side already holds ahci-ports-1's tests, at another place, so our copy of them was dropped. No test function is lost or written twice (compared by name).
     - The result is byte for byte Track E's `ahci-4kn-iommu`. Our resolution of `blk-discard-1` with `iommu-4` was already the same as Track E's.
   - **`user/src/bin/blk.rs`:** ours. Track E's differs only in the order of two struct fields and one line break.
   - **`Makefile`:** ours. The stack itself changes it in one place, `dmi-quirks-1`'s removal of an empty line in `TEST64_PARTS`, and ours has no such line.
   - **`idl/abi.lock`:** ours. `make idl-check` passes.
   - `docs/items/era-15.md`'s K83 row: both sides' additions.
3. **`ahci-4kn-iommu-resend`** (line 29a, 951d2bb38): rows only. Its kernel commit is the same as `ahci-4kn-iommu`'s.

**Rows:** `power-events-1`'s row in `who-does-what.md` lost the stack's additions at step 2. The row merge kept our longer row, because the several merge bases hid that both sides had changed it.
- I rebuilt it from ahci-ports-1's copy (the common one) and both sides' additions. The line in the branch list that came in twice is written once.
- The fix is in its own commit.
- Every other row of Track E's in theirs is in ours, with its text unchanged or longer. The U9 and U10 rows are main's decisions, taken out before.

**The startup handles** (night-b1's rule): no change needed. `ahci` and `nvme` read their five handles with `taaj::startup_handle`, as before. init's `start_test_driver` sends the second disk's handles on the description channel; these are not startup handles.

**Authors:** every commit in this batch is authored and committed by `The-Jat`, in TheTaaJ and in TheKernel. Checked before the push.

## Bugs

1. **power-events-1's "Now" row lost the ahci stack's lines.** *Evidence:* after step 2, `ahci-ports-3`, `nvme-apst-1`, `ahci-alpm-1`, `dmi-quirks-1`, `ahci-ncq-log-1` and `ahci-4kn-1` were nowhere in `who-does-what.md`. *Cause:* the night's row merge keeps the longer row when it cannot see both sides' changes. With four merge bases, the base row it compared against was not the one both sides started from. *Fix:* the row was rebuilt from `ahci-ports-1`'s copy and both sides' additions (commit 4c7044a5). *Proof:* every line's name is in the row once.

## Risks

- **Lines 23 to 28 are not separate steps here.** If the night needs to find which of them broke a test, it can bisect inside `ahci-4kn-iommu`'s own history.
- **drivers.md's S is Track E's resolution, unchanged.** That is the resolution devices.md asks for. Its host tests pass here (ahci 51, nvme 34).
- **QEMU gives no 4Kn disk and no queued-command refusal.** Those paths are covered by host tests only (devices.md's boot list).
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors. The one warning is x86-64's `threads::set_energy_saving` never being used, which sched.md expects. Host tests: 573 pass; `abi`: 79 pass.
- **`user` and `libc`:** `user` checked for x86-64, AArch64 and RISC-V; `libc` for x86-64, AArch64 and RISC-V. No errors, no warnings.
- **Host tests:** `ahci` 51, `nvme` 34, `devices` 68. The three and four test-only warnings in `ahci` and `nvme` are the ones devices.md lists.
- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py` and `tools/journal-check.py` pass. `ready-check --full` is not run here, because the runner runs it.
- **The night's boot tests** (order.md): `ahci64-test` (a disk per port, the installer's names, link power), `nvme64-test` (APST, and the N60z quirk), `suspend64-test`, `sysinfo64-test`.

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b14`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). TheKernel's `ahci-test.sh` conflicted: this batch's q35 line had "32768 sectors (16 MiB)" written in, where `main` works the size out; its `$SECTORS` and `$MIB` are used. The second disk is the test's own, 48 MiB, made by it, so its numbers stay.
