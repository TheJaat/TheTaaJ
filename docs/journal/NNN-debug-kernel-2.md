# The debugger's kernel side, 2: hardware single-step, breakpoints and watchpoints (debug-kernel-2)

*Journal entry #NNN · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10. On top of `debug-init-stopped` (and so `debug-kernel-1`). Development only that night: built and host-tested, not booted.*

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
- `moves_ss`: whether an instruction is `mov ss` (see condition 2).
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

**x86's #DB on a stack of its own:**
- It is IST 2: the lower 16 KiB of the double-fault stack. The boot CPU's double-fault stack grows from 16 to 32 KiB, and the double fault and the NMI keep their 16 KiB above it.
- **From user mode,** the entry stub moves the frame to the thread's own stack at once, because a stop can wait there for a debugger.
- **In the kernel,** the handler touches only DR6, a global counter and the frame's flags. GS may still be the program's there (see condition 2).
- **With the gdb stub feature,** #DB stays on the thread's stack as before.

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
   - **Also guarded:** a STEP from a `mov ss` is refused on x86, because the debug exception after it would be held back past a following `syscall`, into the kernel with the program's stack and GS.
3. **The registers are written only when needed.** DR7 and the AArch64 controls are written at a switch, only if the arriving thread wants something other than what the CPU holds, and cleared at a switch to an undebugged thread.
   - **One addition:** a debugged thread whose own state changed (a new step, a step over a breakpoint, new slots) loads at its way back.
   - **GD** is never set.
   - **The swallowed ring-0 #DB** (the kernel touching a watched address while copying for a program) is counted. Every detach line says how many: "... touches of watched memory by the kernel not reported".
   - The count is for the whole machine since the last detach, because the handler may run where GS is not the kernel's.
4. **HW_SET checks** (`hwdebug::check`, host-tested): a user address, aligned to its length, and a kind and length the CPU supports. On x86 an execute breakpoint has length 1, and there is no 8-byte watch outside 64-bit code (every TheTaaJ program is 64-bit). Anything else is InvalidArgument.

## Bugs

None found in this step's code by its host tests and builds. Found while designing it:
- **A trap flag set by the program itself:** an x86 program can set TF itself (`popf`) and then do `mov ss; syscall`. The #DB is then delivered at the kernel's `syscall` entry, in ring 0, before the kernel's stack and GS are set.
  - **Before this branch** that #DB had no stack of its own (it was pushed on the program's stack) and fell into the kernel-exception path.
  - **Now** it lands on its own stack, and the ring-0 branch touches no GS.
  - **With separate tables (K94) on,** the kernel's handler is not yet mapped at that instant. Not fixed; see Risks.

## Risks (known only by booting)

- **None of this has run.** `stepcheck`'s bits name what failed: `[stepcheck] FAILED: ...` lines, and the self-test's FAILED line, which the boot checks see.
- **A program's own `mov ss; syscall` under separate tables:** with K94's tables on (Intel CPUs that leak, or the `separate-tables` feature), a #DB held back by `mov ss` past a `syscall` arrives before the kernel's tables are loaded. This was already so before this branch.
  - The debugger cannot cause it: STEP refuses `mov ss`, and read watchpoints are refused with separate tables on.
  - A program setting its own trap flag still can.
- **The entry stub's change** (#DB frames from user mode moved to the thread's stack) is on the path of every #DB.
- **The selftest runs in every boot,** so a hang in it (a stop never let go) stalls the boot. stepcheck's waits time out after 300 ticks each.
- **Merging with RISC-V** (`rv-devices-*`): its `UserFrame` needs `set_step`, and its `enter_user` the new `step` argument (false). STEP and HW_SET answer UnknownCall there.
- **On AArch64** the kernel keeps only the first four breakpoints and four watchpoints, even where the CPU has more.

## Testing note

- Builds: `make kernel64 kernel-aarch64` (all programs, both CPUs).
- `cargo check`: x86 with `gdb-stub` and with `separate-tables`; AArch64.
- `make unsafe-check`: clean.
- The kernel's host tests: 342 passed, `hwdebug`'s 8 among them.
- The ABI's host tests: 63 passed.
- stepee's table was read from both binaries and matches its code.
- **For the night:**
  - `boot64-test`, whose `check-boot.sh` needs the debugger self-test line.
  - `aarch64-test`, which needs the same.
  - `debug-test`.
  - A boot with `separate-tables`.
  - Under KVM and TCG both, since debug registers are emulated differently.
