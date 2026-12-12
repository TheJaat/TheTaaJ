# RISC-V 64: a program's floating-point registers, and the idle loop's halt (arch-riscv64-5)

*Journal entry #NNN · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10. On top of `arch-riscv64-4`. Development only that night: built and host-tested, not booted.*

## What was missing

Track F's `hardfloat-1` builds TheTaaJ's programs hard-float on every architecture: an ELF note records the float ABI, and `imaged` refuses a mismatch. RISC-V's programs will therefore be built for lp64d, using f0-f31 and fcsr. The RISC-V kernel kept none of those registers. `arch-riscv64-4` started programs with FS off, so their first FP instruction would have ended them with SIGILL. With FS simply on, a thread would have read another thread's values, in another program.

Separately (Track A): `sched-13`'s idle loop calls `arch::halt_masked`, which only x86 and AArch64 have.

## What was done

**When to save, restore or clear: `kernel64::riscv64::fp`** (new, host-tested). It reads sstatus.FS, the hart's own note of its FP registers: Off (FP instructions trap), Initial (all zero), Clean (as last saved or restored), Dirty (written since; the hart sets this itself).

- **A thread leaving a hart** saves its registers into its record only if FS is Dirty. Clean means the record already holds them. Initial or Off means there is nothing to keep (`leave`).
- **A thread arriving** with registers kept gets them back, with FS Clean. With none kept, FS is Off (`arrive`). The hart's registers still hold the last thread's values, but no instruction of the new thread can read them.
- **A program's first FP instruction** then traps as an illegal instruction. If FS is Off (`first_use`), the kernel zeroes f0-f31 and fcsr, sets FS to Initial, and runs the instruction again. That is the only way from Off to on, so nothing passes between threads or programs. A thread that never uses floating point costs nothing at any switch.
- **An illegal instruction with FS on** is the program's own fault: SIGILL, as before.

**The registers themselves** (`arch/riscv64/context.rs`):
- `FpArea`, the 32 registers, fcsr and what is kept, is a new field of every thread's record (`threads.rs`, `fp`). It is zero for a new thread and never read before it is written.
- `fp_leave` and `fp_enter` are called by the switch, next to the thread pointer's save and load. On x86 and AArch64 they are empty (`FpArea` is empty there), because their switches keep the registers in the switch frame.
- `fp_save`, `fp_restore` and `fp_zero` are the kernel's only FP instructions, assembled under `.option arch, +d`. The kernel itself stays `riscv64imac`.
- FS is set to Off at each hart's start (`init_cpu`, `secondary_main`), since the firmware may leave it on with its own values.

**FS on the way back from a trap** (`traps.rs`): the return path, to a program and to the kernel alike, now takes FS from the hart, not from the frame. A switch inside the trap, or the first-use trap itself, changes what the hart's registers hold. Restoring the frame's older FS could turn them off after a restore (and the next use would then zero them: a program's values lost) or call them Clean when they are not.

**`halt_masked`** (`mod.rs`, exported in `arch/mod.rs` on its own line, as the other two are): `wfi` with sstatus.SIE clear. RISC-V's `wfi` ends when an interrupt is pending and enabled in `sie`, whatever the global SIE says, so an interrupt that came after the idle loop's last look ends it at once and is taken when the loop unmasks. This is the same reasoning as AArch64's, written in the comment. On this stack nothing calls it yet. **Merge order**: with `sched-13` on `main`, `arch-riscv64` to `-4` alone would not build for RISC-V (its idle loop would name a function RISC-V lacks): merge the RISC-V stack through this branch, or after `sched-13` only together with it.

## The test

`riscv64::fp`'s two tests:
- `the_table`: every case of `leave`, `arrive` and `first_use`.
- `no_thread_sees_another_s_registers_and_none_loses_its_own`: a model of 4 harts and 8 threads with the hardware's rules for FS (a write makes Dirty; Off traps, and the kernel's answer is the one above), 1,000,000 random steps:
  - switches of any thread not running elsewhere to any hart;
  - FP writes and reads;
  - threads ending and new ones taking their place, with a record of garbage (0xDEAD) that must never be read.

  Every read must give what that thread itself last wrote, or zero. Two deliberate mistakes were planted to see the test catch them; each was put back after:
  - a new thread arriving with FS Initial instead of Off (it would read the last thread's values);
  - a Clean thread leaving with nothing kept (it would lose its values).

  Both failed the test.

## Bugs

None found in the code; the gap was found by reading, with the coordinator's note about `hardfloat-1`.

## Risks (known only by booting)

- `.option arch, +d` in the kernel's assembly, and fcsr's `frcsr`/`fscsr`, were assembled and disassembled here (`fsd ft0, 0(a0)` and so on) but never run.
- A signal handler's FP use: the kernel's signal context (`abi::signal::Context`) holds no FP registers on any CPU; libc's `__taaj_signal_entry` keeps them around the handler on x86 and AArch64, and `user-riscv64-1` adds RISC-V's. (Corrected there: this line first said no CPU kept them.)
- Lazy first use means a trap per thread's first FP instruction. If programs use FP from their first instructions (libc's startup), every thread pays one trap: cheap, but unmeasured.

## Testing note

- `cargo test --lib --target x86_64-unknown-linux-gnu`: 347 passed, `riscv64::fp`'s 2 among them.
- `make kernel-riscv64`: builds, no warnings; `fp_save`/`fp_zero` disassembled. The unsafe lints on the RISC-V kernel: clean. `cargo check --release` for AArch64 and x86_64 (threads.rs's new field, the empty `fp_leave`/`fp_enter`): clean.
- For the night: `make riscv64-test`, all boots. Every boot runs kernel threads through `fp_leave`/`fp_enter` with FS Off. No program uses FP until `user/` and libc are built for riscv64 (lp64d).
