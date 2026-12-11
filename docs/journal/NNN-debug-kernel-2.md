# The debugger's kernel side, 2: hardware single-step, breakpoints and watchpoints (debug-kernel-2)

*Journal entry #NNN · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10. On top of `debug-init-stopped` (and so `debug-kernel-1`). Development only that night: built and host-tested, not booted. It also closes a security hole older than the debugger (CVE-2018-8897's class; see Bugs).*

## Why

These are the last two of the four things TheJat-WSL's `debugserver` (K262, their mailbox 23) asked of the kernel:
- single-stepping by the CPU (x86's trap flag, AArch64's MDSCR_EL1.SS), instead of the debug server decoding instructions;
- hardware breakpoints and watchpoints (DR0-DR3; DBGBVR and DBGWVR).

The design went to the coordinator first. It was agreed with four conditions, each answered below. The op numbers were announced in mailbox 138.

## What was done

### The ABI (`abi/src/debug.rs`)

| | Value | What it does |
|---|---|---|
| `op::STEP` | 9 | Stopped thread `a` goes one instruction; the others stay stopped. |
| `op::HW_SET` | 10 | Sets slot `a`: address `b` (0 clears it), kind and length `c`. |
| `op::HW_SLOTS` | 11 | How many slots: breakpoints in the low 32 bits, watchpoints in the high 32. |
| `reason::STEP` | 3 | A step ended. |
| `reason::HARDWARE` | 5 | A slot matched; the slot's number is in bits 8-15. |
| `hw::EXECUTE` / `WRITE` / `READ_WRITE` | 0 / 1 / 3 | The kinds; the length is in bits 8-15. |
| `hw::WATCH_SLOTS` | 16 | On AArch64, the first watchpoint slot number. |

- On a CPU the kernel has no means for (RISC-V, so far), STEP, HW_SET and HW_SLOTS answer `UnknownCall`. Mailbox 138 said `Unsupported`, but the ABI has no such error, so a new one was not invented for this.

### `kernel64/src/hwdebug.rs` (new, in the host-tested library)

What a slot request may be, and the register values that say it:
- `check`: a user address, aligned to its length; a kind and length the CPU can watch (an x86 breakpoint is 1 byte, an AArch64 one 4; watchpoints are 1, 2, 4 or 8 bytes); on AArch64, the right kind of slot for it; no stray bits.
- `dr7`: the local enables, R/W and LEN. GD is never set.
- `bcr` and `watch`: AArch64's DBGBCR, DBGWVR and DBGWCR, matching at EL0 only.
- `debug_entry`: what x86's #DB entry does with a ring-0 #DB, decided by the CPU's real GS and CR3 (see Bugs).
- **Host tests:** 8, covering every rule.

### The CPU's registers

- **x86-64** (`arch/x86_64/debugregs.rs`): writes DR0-DR3 and DR7, and reads and resets DR6.
- **AArch64** (`arch/aarch64/debugregs.rs`):
  - writes the slots and MDSCR_EL1 (MDE, SS; KDE is never set);
  - at each CPU's start, opens the OS lock (OSLAR_EL1) and clears MDSCR_EL1;
  - reads the slot counts from ID_AA64DFR0_EL1.

### `debug.rs`

**Who loads the registers:** a process's slots and steps are in its debug state. Each CPU remembers a key for what its registers hold (`LOADED`).

**A step:**
- **Start:**
  - `op::STEP` lets only that thread go.
  - On the way back (`after_return`), its frame gets x86's trap flag or AArch64's PSTATE.SS.
  - On AArch64, MDSCR_EL1.SS is set for that thread only, through its key.
- **End:**
  - The CPU's debug exception (`stepped`) marks the step done.
  - At the next way back (`checkpoint`), the thread stops with STEP and its new pc.
- **The flag is never visible:** it is taken off at every way in and put back at the way out. Neither the debugger's registers nor a signal's saved context ever carry it.
- **What ends a step, and what does not:**
  - A page fault or an interrupt that brings the thread back to the same pc is not the end: the flag goes back on, and the instruction runs again.
  - A signal handler entered on the way back ends the step at the handler's first instruction (the documented choice for condition 2).
  - A system call ends the step at its return, once (`after_syscall`, on both CPUs).
  - **x86 only:** a step from where a system call returns goes back by `iretq` with the trap flag (`steps_from` in `syscall_handler`). `sysretq` would trap only after the second instruction.
- **From the entry:** `enter_user` takes a `step` flag (TF, or SPSR.SS), so a program started stopped can be stepped from its first instruction.

**A hardware slot:**
- A hit (x86's DR6 B0-B3, AArch64's exception classes 0x30 and 0x34) stops the thread with HARDWARE.
  - **The address reported:** the breakpoint's, or the watched word's.
  - **A watchpoint stop:** after the store on x86, before it on AArch64.
- **Going on past a breakpoint:**
  - On x86, by the resume flag.
  - On AArch64, CONTINUE or STEP makes the thread step once with its own slots off, then load them again.
- A hit on a slot that is no longer set is dropped, and the registers are reloaded without it.

**x86's #DB: a stack and a way in of its own (`debug_entry`, idt.rs):**
- **The stack** is IST 2: the lower 16 KiB of the double-fault stack. The boot CPU's double-fault stack grows from 16 to 32 KiB, and the double fault and the NMI keep their 16 KiB above it. split.rs maps the whole stack in a program's tables (K94), so the #DB part is there before the kernel's tables are loaded. A `const` assert in gdt.rs keeps both parts within every CPU's stack.
- **From user mode** it is any exception's way in. The common stub moves the frame to the thread's own stack at once, because a stop can wait there for a debugger.
- **In ring 0 it is paranoid,** as Linux's is: it does not trust the saved CS. It reads:
  - the two GS MSRs;
  - CR3;
  - the CPU's block, found by whichever MSR is in the kernel's half, which a program's tables map.
- **`hwdebug::debug_entry` decides** what to do with that state. It is a pure function placed on the entry pages (`.text.user_entry`), host-tested, and called by the assembly.
  - **The kernel's GS and tables:** the usual path.
  - **Otherwise the exception was held back** into the kernel's entry. The entry then:
    1. swaps GS and loads the kernel's tables, whichever is needed;
    2. counts the exception (`idt::held_back`);
    3. clears DR6 and the saved trap flag;
    4. puts GS and the tables back;
    5. returns by `iretq` to the entry it interrupted, which then does its usual work.
- **The gdb stub** now uses this stack too. It never leaves the CPU and sets no watchpoints, so nothing can come again inside it.

**Selftest:** `user/src/bin/stepee.rs` and `user/src/bin/stepcheck.rs`, run by `selftest::debugger()` on both CPUs.
- **stepee:** a program whose `_start` is assembly, with a table of where its interesting instructions are.
- **stepcheck:**
  - starts stepee stopped (`SPAWN_STOPPED`, through a launcher the self-test gives it);
  - checks the entry stop, the thread list, and that steps stop with the same thread id;
  - steps over a system call and over a page fault, and checks the flag stays hidden;
  - checks that bad slots are refused;
  - checks a watchpoint and a hardware breakpoint, and a step past the breakpoint;
  - steps into a signal's handler;
  - detaches with a step under way and a breakpoint set on the exit, then waits for exit code 0.
- **What the boot checks look for:** the kernel line `[selftest] debugger: ...`, in `check-boot.sh` (x86) and `aarch64-test.sh`.

## The coordinator's four conditions

1. **Detach cleans up.** `clear` removes every step and slot when the debugger closes its handle, ends, or (once Track B's J57 calls `debug::detach`) the process execs.
   - Each CPU's registers are cleared at its next switch or way back, because their key no longer matches.
   - A trap flag still set on a running thread raises one more #DB, which is dropped together with the flag (`stepped`).
   - A process's own end clears its debugging too (`ending`).
   - **Tested:** stepcheck's last check (detach mid-step with a breakpoint on the exit, then the exit code must be 0). `debug-test` boots both detach paths.
2. **Step edge cases, both CPUs, in stepcheck:**
   - **System call:** the stop comes once, just after it. x86's SYSCALL clears TF through FMASK, and the trap flag never enters the kernel's view.
   - **Page fault:** the step ends after the faulting store, not at it.
   - **Signal:** the step stops at the handler's first instruction.
   - **A `mov ss` before a `syscall`:** a step from it, or a read watch on what it loads, makes the CPU hold the exception back into the kernel's entry, which drops it (see Bugs). The step still ends once, at the system call's return.
   - **stepcheck checks the read watch:** on x86 the next stop is a breakpoint after the system call; on AArch64 the load stops first, as a watchpoint.
3. **The registers are written only when needed.** DR7 and the AArch64 controls are written at a switch, only if the arriving thread wants something other than what the CPU holds, and cleared at a switch to an undebugged thread.
   - **One addition:** a debugged thread whose own state changed (a new step, a step over a breakpoint, new slots) loads at its way back.
   - **GD** is never set.
   - **The swallowed ring-0 #DB** (the kernel touching a watched address while copying for a program) is counted. Every detach line says how many: "... touches of watched memory by the kernel not reported".
   - The count is for the whole machine since the last detach, because the handler may run where GS is not the kernel's.
4. **HW_SET checks** (`hwdebug::check`, host-tested): a user address, aligned to its length, and a kind and length the CPU supports. On x86 an execute breakpoint has length 1, and there is no 8-byte watch outside 64-bit code (every TheTaaJ program is 64-bit). Anything else is InvalidArgument.

## Bugs

### The `mov ss` debug exception into the kernel's entry (CVE-2018-8897's class): a security hole, closed

**What any program could do:** an x86 program needs no debugger and no rights for this. It:
1. sets the trap flag itself (`pushf; or; popf`);
2. loads SS (`mov ss, [m]`);
3. then makes a system call (`syscall`) or takes a breakpoint (`int3`; `int N` works too).

The CPU holds back the debug exception that `mov ss` raises until after the next instruction. So it arrives at the kernel's first instruction, in ring 0, with:
- the program's RSP (for `syscall`);
- the program's GS;
- with separate tables (K94), the program's tables.

A watchpoint on the word `mov ss` loads does the same. This is CVE-2018-8897 (Nick Peterson and Nemanja Mulasmajic, May 2018), which hit most of the kernels of the day.

**What TheTaaJ did before this branch:**
- #DB had no stack of its own, so the CPU pushed the frame onto the program's stack.
- The common stub saw ring 0 in the saved CS and did not swap GS, so the kernel's handler would run with the program's GS as its CPU block.
- Under separate tables, the handler was not even mapped, and the exception became a double fault: the machine's end.

**Evidence:** reading the paths. `syscall_entry` swaps GS at its first instruction, which the held-back exception comes before, and `isr_common` decides `swapgs` by the saved CS alone. The coordinator named it a security bug, not a debugger corner case. It has not been booted yet, so there is no crash log. The boot self-test below is the proof the night will give.

**The fix:** #DB has its own stack and its own paranoid way in (`debug_entry`, above). It decides by the CPU's real GS and CR3 (`hwdebug::debug_entry`), and drops a held-back exception after loading and then restoring the kernel's GS and tables.

**Proof, on two levels:**
- **Host test:** `a_debug_exception_before_the_kernels_entry_is_seen_by_the_cpus_state` covers every combination of GS, tables and early start.
- **Boot self-test:**
  - **`heldback`:** does `popf(TF); mov ss; syscall` and `popf(TF); mov ss; int3`, and must end with 0. The kernel line says how many exceptions were dropped in the entry. Emulators may not hold the trap back, and then it comes in user mode and is dropped there.
  - **stepcheck:** does the read-watch case under a debugger.
  - **Where the boot check looks:** `check-boot.sh` needs the held-back line. Boot it with and without `separate-tables`.

**Not affected:** AArch64. A program cannot set MDSCR_EL1.SS, and EL0 has no stack-segment load.

**Earlier drafts:** STEP refused to start from a `mov ss`, and read watches were refused under separate tables. Those refusals only kept the debugger from causing the hole; any program could still cause it. The paranoid entry replaced them.

### The trap flag in a stop's registers after a stepped system call (found at the night's booting, 2026-12-11)

- **Evidence:** TheJat-WSL's mailbox posts 27, 28 and 33: `[stepcheck] FAILED: the step flag showed in the registers` three times in `boot64-test`, at every CPU count. Repeated here before the fix, every time: KVM with 1 and 2 CPUs, and TCG with 2. Each run printed the three lines, and stepcheck ended with 160 (HIDDEN, 32, and WATCH, 128). So it is not a race: the code had never been booted (Risks, "None of this has run"), and the guess of debug state left on another CPU was not it.
- **Cause:** a step over a `syscall` stops at the system call's end (`after_syscall`), with the system call's frame. The CPU writes R11 from RFLAGS while the trap flag is still set, and only then clears it (FMASK). So the frame's `rflags` and `r11` hold TF. `SyscallFrame::set_step` is a no-op, because the way out cuts the flags to `USER_FLAGS` and puts a step's flag back itself. But `SyscallFrame::context()` handed `rflags` on as they were. The debugger therefore saw TF in the flags of every stop made at a system call's end: the step over the `yield`, and the step whose system call sent the signal, which stops at the handler.
- **Fix (TheKernel, `arch/x86_64/syscall.rs`):** `context()` takes TF off the flags and off R11's copy, `TRAP_FLAG` named. That is what the way back gives the program in any case, so a signal's saved context is the same as before in effect: `restore` already cut the flags to `USER_FLAGS`.
- **Proof:** a boot with a print of every stop's flags showed TF in none of the 26 stops. stepcheck then passed under KVM with 1, 4 and 20 CPUs, and under TCG with 2 (Testing note).

### The watchpoint's slot, by stepcheck's own mistake (same evidence)

- **Evidence:** `the watchpoint's stop was not HARDWARE, slot 0 of its kind`, every run. The print showed the stop as `reason 0x105`: HARDWARE, slot 1.
- **Cause:** the check was wrong for x86, not the kernel. On x86 the four slots are shared by both kinds, and stepcheck sets its watchpoint in slot 1 (`WATCH_SLOT`). The kernel names that slot as 1, the number HW_SET took. Only AArch64 numbers a watchpoint among the watchpoints, so its first is 0 (`debug::hardware`).
- **Fix (TheTaaJ, stepcheck):** the expected slot is `WATCH_REPORTED`: `WATCH_SLOT` on x86, 0 on AArch64. The kernel and TheJat-WSL's `debugserver` (which reads the slot from the stop) are unchanged.
- **Proof:** the same boots.

### `check-boot.sh` asked AArch64 for x86's `mov ss` line

- **Evidence:** TheJat-WSL's post 28: `aarch64-keys-test` fails on "the mov ss check (CVE-2018-8897 ...)".
- **Cause:** the line is printed by the PC's kernel only. `heldback` is an x86 program, and the hole is x86's.
- **Fix (TheKernel, `scripts/check-boot.sh`):** the expectation is inside `if [ "$ARCH" = pc ]`.
- **Proof:** `bash -n`. `aarch64-keys-test` is the night's.

## Risks (known only by booting)

- **None of this has run.** `stepcheck`'s bits name what failed: `[stepcheck] FAILED: ...` lines, and the self-test's FAILED line, which the boot checks see.
- **`debug_entry` is on the path of every #DB,** from user mode and from the kernel. So is the common stub's move of a user-mode #DB frame to the thread's stack.
  - **The held-back path itself** runs only where a CPU really holds the exception back: under KVM and on real PCs, maybe not under TCG.
  - **The night list therefore includes** a KVM boot with `separate-tables`.
- **A held-back watch hit is dropped, not reported:** a debugger's read watch on what a `mov ss` loads misses that one read on x86. stepcheck accepts both outcomes.
- **The selftest runs in every boot,** so a hang in it (a stop never let go) stalls the boot. stepcheck's waits time out after 300 ticks each.
- **Merging with RISC-V:** the prepared merge is `rv-devices-2-debug` (`rv-devices-2` with this branch merged in). It adds a no-op `set_step` to RISC-V's `UserFrame` and the `step` argument to its `enter_user`. STEP and HW_SET answer UnknownCall there.
- **Merging with Track B's `j57-4`** (TheKernel 350f565): when the two meet in `debug.rs`, its rule must hold for this branch's STEP, HW_SET, `after_return` and `checkpoint` changes:
  - `checkpoint` neither stops a thread nor keeps it stopped while the process must stop (a kill or an exec);
  - `debug::call` is refused with `Interrupted` while the target is not Running, or while an exec is stopping its threads;
  - for STEP, the same refusal, and a step under way while a kill or exec comes must not hold the thread.
- **On AArch64** the kernel keeps only the first four breakpoints and four watchpoints, even where the CPU has more.

## Testing note

- Builds: `make kernel64 kernel-aarch64` (all programs, both CPUs).
- `cargo check`: x86 with `gdb-stub` and with `separate-tables`; AArch64.
- `make unsafe-check`: clean.
- The kernel's host tests: 342 passed, `hwdebug`'s 8 among them, including the held-back decision.
- `hwdebug::debug_entry` was disassembled in the built kernel: it lies between `__user_entry_start` and `__user_entry_end`, and calls nothing.
- The ABI's host tests: 63 passed.
- stepee's table was read from both binaries and matches its code.
- **For the night:**
  - `boot64-test`, whose `check-boot.sh` needs the debugger self-test line.
  - `aarch64-test`, which needs the same.
  - `debug-test`.
  - A boot with `separate-tables`, under KVM, for the held-back path on a real CPU. The `[selftest] held back: ...` line should then count at least 2.
  - Under KVM and TCG both, since debug registers are emulated differently.
- **The night's fix (2026-12-11, the Bugs above), booted under the test lock:**
  - before it: stepcheck failed the same way under KVM with 1 and 2 CPUs and under TCG with 2 (exit 160);
  - after it: `[selftest] debugger: entry stop, ...` under KVM with 1, 4 and 20 CPUs and under TCG with 2. `check-boot.sh` passes on each of the four logs with its own CPU count, and nothing panics;
  - the `held back` line said 0 exceptions dropped in all of them. Neither QEMU's TCG nor this host's KVM held the trap back into the entry in a plain boot, so the separate-tables KVM boot above is still the night's.
