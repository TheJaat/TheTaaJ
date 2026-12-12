# The night's batch 2, built (night-b2)

*Journal entry #464 · MaK-WSL/boot (Track D), 2026-12-11. On `night-b3` (b0a369bd0, TheKernel 0cccd28), which holds batches 1 and 3. Asked for by the coordinator. `docs/merge-plans/order.md`'s batch 2 merged in its order, with the plan's notes R3 to R9, so that the night tests one branch.*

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

- **Every boot stopped in hardfloat-1's FP self-test: "a new thread's FP registers are not the reset state" (`selftest/fpu.rs:327`).**
  - *Evidence:* every boot of night-b2 as pushed (74582c9c, TheKernel 5917f70) panicked there, in `[selftest] fpu`, the boot's first threads test. It is the exact failure hardfloat-1's journal entry shows for its "scratch 1", a kernel whose switch loads no FP state.
  - *Cause:* the two lines are each right alone and wrong together. sched-16 (K254, TheKernel cea0c41, on main as entry 364) leaves out the save and the load of the vector registers for a kernel thread (`arch::SKIP_SAVE`, `SKIP_LOAD`; `process.is_none()` in `threads::schedule_as`): the kernel is built soft float, so its threads never use them. hardfloat-1's self-test (TheKernel f5b285a) proves the switch with two *kernel* threads (`threads::spawn`) that fill every vector register. Once merged with K254, the new thread arrives without its reset frame being loaded, so it finds the first thread's values. And the two threads would lose their own registers at every preemption too: the self-test's second check.
  - *Not a leak to programs; main's sched-16 stands.* A program's thread is always saved when it leaves and loaded whole when it arrives, its new frame holding the reset state (`initial_stack`). A thread's `process` is set when it is made and never changed, so a frame left unsaved as a kernel thread's is never loaded as a program's. The skipped registers are only ever seen by kernel code that does not read them. Main has no hardfloat-1, so main boots. The fix matters for main when hardfloat-1 is merged there.
  - *Fix (TheKernel):* `threads::spawn_fp`, a kernel thread whose vector registers are its own. It sets `Thread::own_fp` before the thread is queued, so even its first arrival loads its reset frame. `Thread::keeps_fp()` (a process, or `own_fp`) decides the skip in place of `process.is_none()`. The self-test makes its two threads with `spawn_fp`. They then go through the same save and load as a program's threads, with skipped kernel threads (the idle thread) switched in between: the test still checks what it was written for, and K254's skip with it. The test's expectation is unchanged; nothing is skipped. Every other kernel thread keeps K254's saving.
  - *Proof:* see the testing note below.

## Risks

- **None of this is booted here.** The night's `make test64` on this branch is the test. `riscv64-test` and `loongarch64-test` cover the two kernels' `_skip`.
- **`debugserver` on RISC-V refuses.** Debugging programs there needs gdbremote's RISC-V layout and the kernel's debugging calls on RISC-V: an item for later, not this batch.

- **ready-check's unsafe-check failed in the night runner's tree: "couldn't read .../user/target/riscv64-cc/riscv64gc-unknown-none-elf/release/hello", then `build/c-riscv64/ctls`.**
  - Evidence: night-b2's second try (2026-12-12) stopped in ready-check before make test64. The same `make unsafe-check` in a fresh worktree gave the same errors.
  - Cause: `tools/unsafe-check.sh` lints the RISC-V kernel (K169), and that kernel takes the RISC-V user programs and the C program `ctls` in with `include_bytes!`. `unsafe-check` depended only on `user64` and `user-aarch64`, so a tree that had never built the RISC-V programs could not compile the kernel it was linting. Developers' trees had them from earlier builds.
  - Fix: `unsafe-check` also depends on `user-riscv64` and `cprogs-riscv64`, with a comment saying why.
  - Proof: `make unsafe-check` in that fresh worktree then passed ("every unsafe block, impl and public unsafe fn says why").

- **ready-check failed again in the runner's tree: crypto's build script, `error: unable to create target: 'No available targets are compatible with triple "riscv64-unknown-unknown-elf"'`.**
  - Evidence: try 4 (with ready-check keeping error lines) showed it; the same `make unsafe-check` in a worktree without `host-tools/` passed.
  - Cause: the Makefile puts `host-tools/llvm-23.1.5/bin` first on PATH when it exists, and `tools/build-host-llvm.sh` builds LLVM 23 for X86 and AArch64 only. The runner's tree has it, so `clang` there could not compile RISC-V C (crypto's C in `user-riscv64`, libc and `ctls` in `cprogs-riscv64`). The branches' own trees had no host-tools, fell back to the system's clang, and passed.
  - Fix: `user-riscv64`, `cprogs-riscv64`, `kernel-riscv64`, `riscv64-disk` and `kernel-loongarch64` build with `PATH := $(SYSTEM_PATH)` (the system's clang, LLVM 18.1.3 here), as `tools-check` and `libc-test` already do, with a comment saying why. (Building LLVM 23 for RISC-V and LoongArch too is the other way; it is a long build, for after the night.)
  - Proof: with the runner's LLVM 23 linked into the worktree's `host-tools/` and the RISC-V outputs deleted, `make unsafe-check` passed.

- **The fix above was not whole: ready-check failed once more, in `crypto`'s build script, from unsafe-check's own lint.**
  - Evidence: the runner's next try (2026-12-12, 06:58 UTC) got through `user-riscv64` and `cprogs-riscv64` and stopped inside `tools/unsafe-check.sh`.
  - Cause: the script lints libc for RISC-V itself, and runs with the Makefile's PATH, LLVM 23 first. The proof given above was wrong: `libc/target/riscv64gc-unknown-none-elf` still held crypto's objects from a run before LLVM 23 was linked in, so nothing was compiled.
  - Fix: the Makefile hands the script `SYSTEM_PATH`, and its two RISC-V lints run with it.
  - Proof: with LLVM 23 in `host-tools/` and every RISC-V output deleted (user/, libc/, the kernel's and `build/`'s), `make unsafe-check` and `make riscv64-test` passed.

- **The first full test (2026-12-12, 08:30 UTC): the causes of its thirteen failed parts.** Four are bugs (two in libc, one in the kernel's exec, one in the shell), two of them hidden behind `cexec`'s path; one is main's (`wake-lost-1`); the others are tests that the batch had outgrown.

- **An exec'd C program read its signal mask from the wrong place: a program that sent itself SIGTERM went on ("and its signal: killed by SIGTERM", `aarch64-ground2-test`).**
  - Evidence: process 67 `ground2` of `build/aarch64/ground2.log`, after an exec, "exited with code 99": `raise(SIGTERM)` returned. On the PC the same step passed.
  - Cause: libc's `_start` finds the top of the stack from the address of a local variable, rounded up to a page, and reads the old program's mask just under it (j57-5). That needs a frame under a page. With hardfloat-1 the Rust half is built with build-std, and the message buffers of `set_startup` and `command_line` are inlined into `_start`: its frame was more than 16 KiB on both CPUs (disassembled), so the top came out four pages too low. The mask was then whatever the stack held there: zeros on the PC, a word with SIGTERM's bit on AArch64, which made it a blocked signal. `pthread_getattr_np`'s stack top (K25) was four pages too low as well, on both.
  - Fix: `_start` only finds the top, and calls `begin`, never inlined, with it. The address is worked out once.
  - Proof: `_start`'s frame is 16 bytes on AArch64 and 8 on the PC (disassembled).
- **C programs got Rust's `log1p`, `expm1`, `sinh`, `tgamma` and `lgamma_r`, not libc's (`conformance64-test`, `aarch64-conformance-test`: eight and nine math tests that passed before).**
  - Evidence: "bad fp exception: RN log1p(-0x1p+0)=-inf, want DIVBYZERO got 0". `llvm-nm` on `libc.a` showed both: `T log1p` in `log1p.o`, and `W log1p` in the `compiler_builtins` object.
  - Cause: also hardfloat-1. Rust's support library for a target with floating-point registers has every maths function, and build-std makes it one object. Anything a program needs of that object brings in its weak maths too, and the linker then never comes to ours. Rust's do not raise C's exception flags.
  - Fix: `LIBC_RUST_PRIVATE` (Makefile) makes local every name both halves define: 33 more on each CPU. `tools/thin-archive.py` now stops the build if there is one, so a new toolchain cannot bring this back.
  - Proof: no name is in both, in `libc.a` for the PC, AArch64 and RISC-V.
- **`cexec` could not exec itself: "no such file or directory" (`boot64-test`, `boot64-uefi-test`, `aarch64-keys-test`).** It asked for `/cexec`, and the disk keeps programs in `/bin` since batch 3. The same failure is in AArch64's `keys.log`, where nothing checks for it. Because `cexec` stopped there, its check that the mask crosses an exec never ran, which hid the first bug. Fix: `/bin/cexec`.
- **What an exec'd program printed never reached the log (found by TheJat-WSL, their mailbox 43, with the path above fixed on their machine).**
  - Evidence: `cexec` after its exec "exited with code 0", so every check had passed, but "cexec: N checks, all passed" is not in the serial log, which the boot tests read.
  - Cause: a program on the screen writes to the display and, on the PC, to the kernel's log (K111: only with the right to). `process::start` gives that right from `abi::startup::LOG`; `process::prepare`, the exec's way in (J57), did not, so it stayed false, and the exec's "never more than the old program had" kept it so. Programs with no display to write to lost their output whole.
  - Fix (TheKernel): `give_log_right`, called by both. An exec still never adds the right.
  - Proof: `boot64-test`, whose EXPECT_C wants the line.
- **Each `fg` left an ended process behind (`boot64-test`: "running programs left processes, threads or channels behind", once `cexec` passed).**
  - Evidence: the last `ps` had one process more than the first, `168 forever ended (-1102)`, and the shell one handle more. Process 168 is the job that the test stops with Ctrl+Z, continues with `bg`, brings back with `fg` and ends with Ctrl+C.
  - Cause: `to_foreground` (k45-shell-1) waits with `attend`, which takes the ended job off the list. A background job's process handles are the job's own: a command's are closed by `wait_for`'s caller, and a background job's by `report_jobs`. Here nobody closed them.
  - Fix: `to_foreground` closes them, when the job ends and when the wait fails.
- **Proof of the fixes above** (2026-12-12, `~/scratch-taaj/b2fix`, under the test lock): `aarch64-ground2-test`, `trace64-test`, `logspace64-test`, `crashstop64-test`, `aarch64-crashrec-test`, `aarch64-smmu-test`, `conformance64-test` and `aarch64-conformance-test` passed; then, with the shell's fix, `boot64-test` ("cexec: 23 checks, all passed"; 23 processes, 29 threads and 101 channels at both `ps`) and `aarch64-keys-test`. `coverage` was measured on the host for net, gfx and gui only. `boot64-uefi-test` was left to the next full test.
- **`aarch64-git-test` hung in `git fsck`: not this batch's, not fixed here.**
  - Evidence: the log stops in "Checking object directories" five minutes before the script gave up. Batch 3's second try stopped at the same place, and passed on its retry.
  - Likely cause, not proved: git's progress display runs on SIGALRM, and libc could wait for its own descriptor table when a signal came at the wrong moment, `wake-lost-1`'s first bug. So `wake-lost-1` is now tested right after this batch.
- **`coverage`: net 96.8% (floor 97), gfx 99.6% (100), gui 94.1% (95).** The batch's new code came with too few tests. Fix: tests for the toolkit's grid and large labels, subpixel glyphs and cut glyphs, an empty glyph, and the HTTP client's refusals. Now 97.2, 100 and 95.5; the floors stay.
- **`aarch64-crashrec-test`: "Disk full".** Its 8 MiB boot partition holds two kernels, and they have grown. Fix: 16 MiB.
- **`trace64-test`: no trace.** It waits for "the last", from `trace`'s "the last 12 events". debug-kernel-2's self-test now says "since the last detach" at boot, so the wait ended at once, and the machine was stopped before the two seconds were over. Fix: it waits for the whole phrase.
- **`crashstop64-test`: "init-2: the next boot's loader did not hand init's record over".** The boot never began: its log file was never made. The script counted its 150 seconds from when it asked `boot-slots.sh` for a turn, and the machine was full. Fix: the time counts from QEMU's start, in `crashwords-test.sh` too, which printed the same "cannot open" and passed by luck.
- **`logspace64-test`: "two copies of a 51 KiB program did not fit".** They did fit: the program is 47,176 bytes now, and the test looked for 51,272. Fix: the size is read from the disk.
- **`aarch64-smmu-test`: "16 refusals".** All 16 are edu's one write after its mapping closed, at the right page. QEMU translates its 64 bytes in pieces there, and the SMMU reports each one. This test had never been booted (iommu-4 left it for the night). Fix: every refusal must be that write's, however many.

- **After the second full test passed (2026-12-12, 11:53 UTC; `aarch64-git-test` on its retry), merge-item refused the batch: "422-docs-ch15-quotes.md: no commit since main added it - is it main's own?".**
  - Cause: `entry_order` asks `git log --diff-filter=A` which commit added each entry, and git log leaves merges out. Two entries here (`docs-ch15-quotes`, `debug-kernel-2-j57`) were written inside a merge commit, as is `term-4` in batch 8.
  - Fix (`tools/merge-item.py`): with no ordinary commit found, the merges are asked too (`-m --full-history`), and the oldest is taken.
  - Proof: the whole `--batch` merge run on local copies of both repositories, before the real one.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 493 pass, 2 ignored. `abi`'s tests: 74 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V, with only `play.rs`'s known warning.
- **`libc`:** checked for all three CPUs.
- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`.
- **`ready-check --full`:** run under the test lock.
- **For the night:** order.md's tests for batch 2, as one `make test64` on `night-b2`.
- **The FP self-test fix (Bugs, above),** in `~/scratch-taaj/b2fix`, booted under the test lock. Every boot printed `[selftest] fpu: new threads start with the reset FP state; two threads on one CPU kept their ... vector registers and rounding modes across 8 and 8 switches`:
  - `make smp64-test` (20, 2 and 1 CPUs) on all three of the PC's save modes:
    - KVM, QEMU's default CPU: FXSAVE (512 bytes);
    - KVM, `TAAJ_CPU=host`: XSAVEC (832 bytes);
    - TCG (`TAAJ_ACCEL=tcg`), `TAAJ_CPU=max`: XSAVE (832 bytes);
    - TCG, QEMU's default CPU: FXSAVE.
  - `make aarch64-test`: all passed, with 33 boots showing the fpu line.
  - `make kernel64-test`: everything passed. The kernel's host tests were 493 passed, 2 ignored. `libc-test` was run with LLVM 18.1.3 on `PATH`: this machine's `make` wrapper does not cover a tree under `~/scratch-taaj`, and LLVM 21 has no sanitizer runtimes here.
  - `cargo check --release` for AArch64, RISC-V and LoongArch, and the x86-64 kernel built by the boots: no errors, no warnings.
