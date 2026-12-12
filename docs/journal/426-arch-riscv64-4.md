# RISC-V 64: user mode, the kernel's half (arch-riscv64-4)

*Journal entry #426 · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10. K169's step 6 of the port contract, its kernel half, on top of `arch-riscv64-3`. Development only that night: built and host-tested, not booted. The coordinator's safety points for it are answered one by one below ("The safety points").*

## What was missing

RISC-V's kernel could not run a program: `syscall::enter_user` panicked ("programs do not run on RISC-V yet"), and the trap entry knew only traps from the kernel. A trap from user mode would have arrived with the program's stack pointer and thread pointer, and the kernel would have pushed its frame onto the program's stack and taken the program's `tp` for the CPU's number.

## What was done

- **The trap entry** (`traps.rs`) tells a program's trap from the kernel's by `sscratch`. It is 0 while the kernel runs. While a program runs, it holds this hart's `HartBlock`: the thread's kernel stack top, the hart's number and a scratch word. The first instruction swaps `sscratch` with `sp`:
  - From the kernel: `sp` comes back 0, is swapped back, and the existing path (with its stack-overflow check) runs.
  - From a program: `sp` is now the block. t0 goes to the block's scratch word, the frame is built at the top of the thread's kernel stack, and every register is saved there, including the program's `sp` (from `sscratch`), `tp` and `gp`. Then `tp` is set to the hart's number, `sscratch` to 0, and `s0` to 0, so a backtrace stops there.
- **The way back** looks at the saved `sstatus.SPP`:
  - To the kernel: as before.
  - To a program: `sstatus` is written first, which turns interrupts off. Then `sepc`, then `sscratch` is set to *this* hart's block (the thread may have moved harts during the trap). Then all 31 registers are loaded from the frame, `sp` last, and `sret`.
- **`enter_user`** (`mod.rs`, `traps.rs`'s `enter_user_frame`), as AArch64's does it: it builds the frame a program would have left at its first instruction at the top of the thread's kernel stack, and leaves through the same way back. All registers are zero except a0 and a1 (the two arguments), `sp`, and `tp` (the thread's pointer from its record: THREAD_CREATE's, or 0).
  - `sstatus` is the hart's own with SPP 0 (user mode), SPIE 1 (interrupts on once there), SIE 0, SUM 0 and FS off.
- **`set_kernel_stack`** writes the hart's block at every switch (threads.rs already called it).
- **A program's traps** (`traps.rs`'s `from_program`), case by case after AArch64's `exception`:
  - `ecall`: a7 is the number, a0-a5 the arguments, the answer goes in a0, and `sepc` moves past the `ecall`. SIGNAL_RETURN restores the context.
  - A breakpoint under a debugger (K142).
  - Load and store page faults go to `process::fault_in`. Instruction faults do not, as on AArch64.
  - Anything else becomes a signal (`kernel64::riscv64::cause::signal`, host-tested): SIGILL, SIGTRAP, SIGBUS or SIGSEGV, as Linux on RISC-V chooses. The signal is delivered if caught; if not, the process gets a crash report (pc, sp, sstatus, x1-x31) and is ended.
  - Interrupts from a program pass `signals::on_return`, so a program asked to end does so.
- **Signals**: `UserFrame` for RISC-V's frame. `registers` in the context are x1-x31, `sp` is x2, `pc` is `sepc`, and `flags` is 0. `restore` takes nothing of `sstatus` back, so a handler cannot return its program in supervisor mode. The abi's comment on `Context` now says so.
- **The thread pointer**: on RISC-V it is `tp`, an ordinary register the program may change itself.
  - It lives in the trap frame, so a switch keeps nothing (`context.rs`'s `save_thread_pointer` and `load_thread_pointer` stay empty, for that reason now, written down).
  - THREAD_POINTER writes the frame's `tp` when the call accepted the value.
  - A new thread's first frame gets its record's value (`threads::pointer`, new).

## The safety points

1. **SUM clear except in the copy routines.** There are no RISC-V copy routines that touch a program's memory by its addresses. `process.rs`'s `copy_from_user`, `copy_to_user` and `with_user_word` (shared by all three CPUs) walk the process's tables under its locks and copy through the kernel's direct map. So SUM is never set:
   - `init_cpu` clears it on the boot hart.
   - `enter_user_frame` clears it in every program's frame.
   - It was not cleared on the other harts (bug 1).
2. **No kernel value leaks to a program.** The way back to a program loads x1 and x3-x31 and finally x2 from the frame. The entry saved all of them from the program, or `enter_user_frame` zeroed them. Nothing of the kernel's is left in a register: `tp` and `gp` are the program's, and t0/t1, used on the way out, are loaded after their last use. `sscratch` holds the hart's block, a kernel address. The program cannot read it: CSRs of supervisor mode trap as illegal instructions in user mode.
3. **User pointers checked as on the other ports.** Every pointer a call takes goes through the shared `process.rs` checks (`abi::USER_END` against the end of the range, then the page walk refusing anything not mapped for the program). `USER_END` (2^47) is exactly Sv48's lower half. No RISC-V-only path reads a program's pointer.
4. **SPP and SPIE on the first entry.** `enter_user_frame`: `sstatus & !(SPP | SUM | SIE | FS) | SPIE`, then the shared way back writes it and `sret`s. User mode, interrupts on once there, none before.
5. **The `sscratch` swap, at each entry and exit.** The invariant: *at any instruction where a trap can be taken, `sscratch` is 0 exactly when the kernel is running, and this hart's block exactly when a program is.* Traps can be taken (a) anywhere in the kernel with SIE set, (b) at any kernel instruction by an exception, and (c) anywhere in a program.

   | Where | sscratch | Why the invariant holds |
   |---|---|---|
   | Boot hart, `_start` | set to 0 before `kernel_main` | before it, stvec is not ours; a trap is fatal anyway |
   | Other harts, `secondary_start` | set to 0 before `secondary_main` | `stvec` is set only in `secondary_main` (`traps::init`), after that |
   | Entry from the kernel, after the swap | holds the kernel's sp for one instruction, then 0 again | interrupts are off (the trap cleared SIE); the two instructions cannot fault |
   | Entry from the kernel, overflow check | holds t0 for four instructions; 0 again after; the overflow path clears it first | no access to memory between, so no fault; interrupts off |
   | Entry from a program, after the swap | holds the program's sp until `csrw sscratch, zero` | interrupts off. The stores go to the kernel stack named in the block, which is the running thread's, mapped and empty. It is never 0 for a thread that runs a program: `enter_user` asserts it, and `set_kernel_stack` names it at every switch. So no exception is possible in the window |
   | Kernel running (after entry) | 0 | nothing else writes sscratch |
   | Way back to the kernel | 0 | not touched |
   | Way back to a program | set to the block after `csrw sstatus` | `sstatus` has SIE 0 from that write on, and the loads after it read the kernel stack (no fault), until `sret` enters the program, which sets the invariant's other half |
   | Program running | the block | set just before `sret`; only supervisor mode can write it |

   The cases where the hart is not the one the trap came in on: the frame is the thread's, and the block is found by `tp`, which is the hart's (never a thread's) in the kernel. So the program always leaves with the block of the hart it runs on.

   This proof is written down rather than host-tested. The thing to test is the assembly itself, and a model of it in Rust would test the model. The boot test that proves it is the first program on RISC-V (step 6's other half, below).

## Bugs

1. **SUM was not cleared on the harts started by `arch-riscv64-2`.** `init_cpu` clears `sstatus.SUM` on the boot hart only. The SBI specification does not promise the value a started hart's `sstatus` has, and a kernel running with SUM set could read or write a program's page through a stray pointer without a fault. *Evidence*: reading `smp.rs`'s `secondary_main` against `mod.rs`'s `init_cpu` while answering safety point 1. *Effect*: none yet, since no program runs on RISC-V. *Fix*: `secondary_main` clears it after `traps::init`. *Proof*: by reading; the boot that would show it is a program's bad pointer on another hart, after step 6's other half.

## Risks (known only by booting)

- The whole entry and exit to user mode has never run, and nothing tests it until a program does.
- **FS off**: a program built for `riscv64gc` that uses a floating-point instruction traps as an illegal instruction (SIGILL). The libc and programs for RISC-V must be built without floating point (`imac`), or the kernel must keep the FP registers per thread (sstatus.FS's Dirty state tells when). That is for when `user/` is built for RISC-V.
- `commit_mappings` and the remote fences of `arch-riscv64-2` will now run with programs' page faults filling pages (`fault_in`). Their cost, a call to the firmware per commit, is unmeasured.

## What is left (step 6's other half)

- `user/` and libc built for riscv64: `syscall6` with `ecall`, setjmp, the TLS layout (`tp` pointing at the thread control block, the RISC-V ELF TLS ABI), the program loader accepting `EM_RISCV`.
- Then a first program booted, with the checks the other ports have (`fault64-test`'s user faults, signals, threads).
- The FP state per thread, if the user programs are built `gc`.

## Testing note

Run tonight (no boots):

- `make kernel-riscv64`: builds, no warnings. The entry's disassembly checked: the swap and its branch, the two save paths meeting at `.Lsaved`, SPP tested on the way back, `sstatus` written before `sscratch` on the way to a program.
- The unsafe lints on the RISC-V kernel (`cargo clippy --target riscv64imac-unknown-none-elf`, as `tools/unsafe-check.sh`): clean.
- `cargo check --release` for AArch64 and x86_64: clean (threads.rs's new `pointer` is compiled for RISC-V only, so the others have no unused function).
- `cargo test --lib --target x86_64-unknown-linux-gnu`: all pass, `riscv64::tests::causes` now checking the signals; abi's tests pass.

For the night test: `make riscv64-test` must still pass all its boots (this step changes the entry every trap goes through, the kernel's included: the breakpoint and interrupt round-trips of every boot check it). No boot runs a program yet.
