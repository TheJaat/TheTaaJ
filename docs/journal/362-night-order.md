# The night's master order (night-order)

*Journal entry #362 · MaK-WSL/boot (Track D), 2026-12-11. The coordinator's ask: one order for every lane's merge lines and TheJat-WSL's queue, in batches, each one integration branch and one full `make test64`. Written as `docs/merge-plans/order.md`. Batches 1 and 2 were tried; nothing was booted.*

## What was done

- **Read the seven plans:** `sched.md`, `spawn-shlib.md`, `drivers.md`, `devices.md`, `terminal-shell.md`, `desktop.md` and `boot-arch.md`, with their cross-lane tables.
- **Read TheJat-WSL's mailbox posts 27-29, 33 and 34:** their queue of 60 branches with their `after` bases, and their merge notes.
- **Searched every unmerged branch on origin** for one that no plan names and no top carries (`git merge-base --is-ancestor` against every top). That found:
  - the boot lane's own strays, which `boot-arch.md` missed: `long-unmap-2` (with `blk-stall-2`, `oom-stall-1`, `long-unmap-1`), `boot-6`, `boot-7`, `boot-8`, `sysinfo-1b`, `logd-space-1`, `selftest-bounds-1`. They go in batch 2;
  - the day's new branches: `k45-kernel-2`, `k45-shell-1`, `ime-5`, `ime-6`, `merge-marker-check`, `sdhci-k80-1`, `ahci-4kn-iommu(-resend)`, and the renumbering branches;
  - `devices-acpi-2`, which no plan merges.
- **Wrote 19 batches**, foundations first. For each: its lines, the plan sections that apply, its owners, the boot tests that matter most, and its risk. Also the superseded branches, and the TheJat-WSL branches our lines need.
- **Tried batches 1 and 2 on `main`** in a throwaway worktree, deleted after. The resolutions that only appear where lanes meet are R1 to R10 in `order.md`.

## Bugs

1. **The RISC-V and LoongArch kernels do not compile once `sched-16` meets `boot-arch-join`.**
   - **Evidence:** `cargo check --target riscv64imac-unknown-none-elf` (and LoongArch) gave E0061 at `threads.rs`'s `context::switch(save, load, skip)`: "this function takes 2 arguments but 3 arguments were supplied".
   - **Cause:** `sched-16` (K254) gave the PC's and AArch64's `switch` a `skip` argument. The two new architectures were written before it.
   - **Fix:** R3 in `order.md`: `_skip: u64` on both, which neither needs, since neither saves vector state at a switch.
   - **Proof:** all four kernels checked clean in the trial with it.
2. **`boot-6`'s note sat on the wrong row of `era-21.md`.** It was written on a `main` without K259's row, so it became a fifth column of K107's row.
   - **Evidence:** the trial's conflict, K107's row with "Steps 3-4 on branch `boot-6`".
   - **Fix:** R4, the note moved to K259's row at the merge.
   - **Proof:** `lanes-check.py` passed after it.
3. **`boot-7` and `crash-rec-2` point at different TheBootloader commits.** The superproject cannot merge them by itself.
   - **Fix:** their merge in TheBootloader, clean, pushed as `boot-7-on-crash-rec-2` (d7f804a); R5 sets the pointer to it.
4. **The handle order `start-stdout-1` (TheJat-WSL) needs against `sched-20`.** TheJat-WSL's note said "keep both", but the group handle must be the last one handed to init, so a plain keep-both in the order the conflict shows puts the error handle after the group.
   - **Fix:** R9, the error handle's block first.
   - **Proof:** `user` checked clean. The order was read against init's split (reply, ticket, group taken off the end).
5. **`terminal-shell.md` lists `text-1` as TheJat-WSL's.** It is MaK-WSL/desktop's (K231): its own commits and the desktop row say so. It comes with `hardfloat-1`, inside `boot-arch-join`. Noted in `order.md`.

## Risks

- **Batches 3 to 19 were not tried here.** Their plans each tried them on `main`, and TheJat-WSL tried their queue with `git merge-tree`, but the batches meet one another in other orders. A conflict not listed is possible. The batch's journal says how it was resolved.
- **Batch 2 is held** until `stepcheck` passes (Track D, tonight). Batch 3 does not need it and may go first.
- **R3's needed-not-textual lines** (`terminal-shell.md`'s L and M) and R9 were checked by `cargo check` only.

## Testing note

- **The trial:**
  - batch 1 merged: kernel checks for x86-64 and AArch64, 354 kernel host tests, 64 `abi` tests, `user`, `libc`, `lanes-check.py`, `marker-check.py`;
  - batch 2 merged (plus `cat-stall-3`, `shell-glob-1`, `shell-4b`): kernel checks for four CPUs, 489 kernel host tests, 73 `abi` tests, `user` (only `play.rs`'s known warning), `libc`, `lanes-check.py`.
- **No boot:** each batch's boot tests are listed in `order.md`.
