# The night's batch 2, built (night-b2)

*Journal entry #NNN · MaK-WSL/boot (Track D), 2026-12-11. On `night-b3` (b0a369bd0, TheKernel 0cccd28), which holds batches 1 and 3. Asked for by the coordinator. `docs/merge-plans/order.md`'s batch 2 merged in its order, with the plan's notes R3 to R9, so that the night tests one branch.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Batch 2 is the boot lane, K45's job control, and three of TheJat-WSL's branches. Building it now finds what the merge needs while there is time to fix it.

## What was done

The lines, in order.md's order, each merged in TheKernel first, then in TheTaaJ, with `kernel` pointing at the kernel's merge:

1. `boot-arch-join` (ef82e9f22, TheKernel 73de50c). Resolved per R3:
   - the abi's calls, startup flags and init kinds: both sides kept;
   - `ipc.rs`: both sides' `Object` variants; then `started_by` set to `started`, and then the group set;
   - `threads.rs`: both fields; the join's `Thread` initialiser, with `execing: false, robust_list: 0`;
   - `init.rs`: both counts, and the STOPPED check after the group is split off.
   - Not shown by any conflict, added by hand:
     - `process::prepare` puts an exec's next self in its asker's group family;
     - exec's step 3 releases the robust mutexes;
     - a thread that an exec stops releases them too.
2. `long-unmap-2`.
3. `boot-6`. R4: era-21's note goes on K259's row, not on K107's.
4. `boot-7`. R5: era-21's K135 row is boot-7's. The bootloader points at TheBootloader's `boot-7-on-crash-rec-2` (d7f804a). That commit holds every line's bootloader commit: 1cbc06d, crash-rec-2's 31290a6, boot-7's 0fb394e, and the sysinfo lines' d7d1ff2.
5. `boot-8`. R6: `tools/ready-check.py` keeps both `markers()` and `self_tests()`.
6. `sysinfo-1b`, `logd-space-1`, `selftest-bounds-1`.
7. `k45-kernel-2`. R7:
   - `ipc.rs`: the group set, then `mark_system`;
   - `jobcheck` added to DISK_PROGRAMS;
   - init starts its services with `spawn_system`, after sched-20's group block.
8. `k45-shell-1`, `sysinfo-2`.
9. `debug-server-2`, which carries start-stdout-1. R9, in `taaj::start`:
   - the error handle first, then the group, which must be the last handle;
   - the kind with STOPPED;
   - `flags as u16`.
   - The Makefile keeps both sides.
10. `waitpid-events-1`. `clib.c`'s two new test functions, `unlinking_links` and `job_control`, are both kept.

`crash-words-1` is already inside, through crash-rec-2.

Then night-b3's new tip (b0a369bd0) was merged in. It carries night-b1's startup rule: the group handle is not one of the numbered startup handles, and `taaj::startup_group()` returns it.

## Bugs

- **RISC-V and LoongArch's `context::switch` had two parameters; sched-16 calls it with three.**
  - *Evidence:* `cargo check` of those two kernels failed on the merge.
  - *Cause:* sched-16 (K254) passes which vector states may stay unsaved for a kernel thread. The two ports were written beside it, not on it.
  - *Fix:* both take `_skip: u64`. Their switch saves no FP state at all (traps keep it), so there is nothing to skip.
  - *Proof:* the four kernels check clean, and the host tests pass.
- **`ipcbench` (batch 3's ipc-fast-1) built a `taaj::start::Given` field by field.**
  - *Evidence:* debug-server-2 adds `error`, `screen` and `stopped` to `Given`, and the x86-64 `user` check failed: "missing fields".
  - *Fix:* `..Default::default()`, as its other `Given` already did.
- **`debugserver` did not compile for RISC-V.**
  - *Evidence:* E0425, `ARCH` not found.
  - *Cause:* RISC-V's programs are AArch64's list (`USER_RV64_BINS := $(USER_A64_BINS)`), so `riscv64-disk` builds `debugserver` too. Its `ARCH` exists for x86-64 and AArch64 only, because gdbremote has no RISC-V register layout.
  - *Fix:* on any other CPU, a placeholder `ARCH`, and `main` refuses at once: "no debugging of programs on this CPU yet".
  - *Proof:* `user` checks on all three CPUs with the disk's bins.
- **The startup group as a numbered handle: audited, nothing found.**
  - night-b1's usbstorage failure came from a program taking the group, the last handle, for a numbered one. b0a369bd0 fixes that in `taaj::set_startup`, which every program runs: Rust's `program!`, libc's `_start`, and `regs`' own entry.
  - Batch 2's lines were checked for reads that could still meet the group:
    - **`shell` (k45-shell-1):** reads `bootstrap()`, which is handle 0.
    - **`jobcheck` and `debugserver`:** read no startup handle by number. `debugserver` starts its program with `taaj::start`, which puts the group last, before the reply.
    - **`crash_record`:** walks `startup_handle` for a page-sized memory, so it no longer meets the group (and a group was never page-sized).
    - **Flagged handles** (`abi::startup::index`): count only `HANDLES`' bits, never GROUP.
    - **Exec (J57):** goes through init's Run with GROUP, like any start, and the new image starts at the same `_start`.
    - **The boot-lane programs and drivers** (`blk`, `ahci`, `nvme`, `gpu`, `serial`, `display`, `logd`, `power`, `proc`): read numbered handles through `startup_handle`, which now leaves the group out.
    - **`keeper` and `init`:** the kernel starts them, and gives them no group.

## Risks

- **None of this is booted here.** The night's `make test64` on this branch is the test. `riscv64-test` and `loongarch64-test` cover the two kernels' `_skip`.
- **`debugserver` on RISC-V refuses.** Debugging programs there needs gdbremote's RISC-V layout and the kernel's debugging calls on RISC-V: an item for later, not this batch.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 493 pass, 2 ignored. `abi`'s tests: 74 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V, with only `play.rs`'s known warning.
- **`libc`:** checked for all three CPUs.
- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`.
- **`ready-check --full`:** run under the test lock.
- **For the night:** order.md's tests for batch 2, as one `make test64` on `night-b2`.
