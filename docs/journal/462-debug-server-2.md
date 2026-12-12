# debugserver on the kernel's new debugging calls (debug-server-2)

*Journal entry #462 · debug-server-2, written on TheJat-WSL, 2026-12-11: K262's second step. debug-server-1 asked the kernel for four things; MaK-WSL built them (debug-kernel-1, debug-init-stopped, debug-kernel-2: their mailbox 138, 143, 150, 152). This branch puts them under gdb. Stacked on start-stdout-1, with origin/debug-kernel-2 merged in (TheTaaJ and TheKernel).*

## Why

debug-server-1 worked around what the calls lacked, and said so:
- every step was done in software, by decoding the next instruction;
- the program was one thread to gdb;
- it began wherever it happened to stop, inside `_start`;
- there were no hardware breakpoints or watchpoints.

Now the kernel has lasting thread ids and a list of them, a start stopped before the first instruction, the CPU's own single-step, and the CPU's debug registers. With them, gdb can show every thread, watch a variable being written, and break on code it cannot write into.

## What it is

- **`taaj::start`'s `Given::stopped`** sets init's `STOPPED` bit, so the program's first thread waits before its first instruction (`reason::ENTRY`). `debugserver` uses it: gdb finds the program at its ELF's entry, and the old `STOP` right after the start - a race - is gone.
- **Threads** (`op::THREADS`, and WAIT's lasting ids):
  - `qfThreadInfo` lists them. gdb's id is the kernel's plus one, because gdb's 0 means "any thread".
  - `Hg` chooses whose registers `g`, `G`, `p` and `P` are; `Hc` and `vCont;s:ID` choose the thread to step.
  - `T` says whether a thread is there, and `qC` which one is current. Every stop reply names its thread.
  - **All-stop:** one thread's stop stops the others at their next return to the program, each saying so once. debugserver takes those stops before it answers, so every thread is stopped when gdb reads it. After a STEP the others never went on, so there is nothing to wait for.
- **Single-step:** `s` and `vCont;s` ask the kernel first (`op::STEP`). It steps one thread by the CPU (x86's trap flag, AArch64's MDSCR_EL1.SS); the others stay stopped.
  - If the first step answers UnknownCall (RISC-V, or an older kernel), gdbremote falls back to debug-server-1's software stepper for the rest of the session.
  - debugserver says once when it steps by the CPU.
- **Hardware breakpoints and watchpoints** (`op::HW_SLOTS`, `op::HW_SET`):
  - `Z1`/`z1` (`hbreak`): an execute slot.
  - `Z2`/`z2` (`watch`) and `Z4`/`z4` (`awatch`): the write and read-write kinds, 1, 2, 4 or 8 bytes, aligned.
  - Stop replies say `hwbreak`, `watch:ADDR` or `awatch:ADDR`; qSupported says `hwbreak+`.
  - x86-64's four slots serve both kinds and are shared; AArch64's watchpoints are numbered from `hw::WATCH_SLOTS`. That is debugserver's business: gdbremote is given the slots' numbers.
  - `D` clears every slot.
- **`Debugee`** has five more methods - `threads`, `select`, `step`, `hardware_slots`, `set_hardware` - each defaulting to "cannot". A debugee without them gets debug-server-1's behaviour.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Read watchpoints (`Z3`, `rwatch`) | Not supported: answered empty | A read-write slot reported as a read: the kernel has no read-only kind, and x86 has none at all. gdbserver answers Z3 empty on x86 too, and gdb then makes read watches from access ones, comparing values itself |
| gdb's thread ids | The kernel's id + 1 | The id itself: a thread with id 0 would be gdb's "any thread" |
| All-stop | debugserver waits for each other thread's stop (half a second each at most) before answering | Answering at once: gdb reads every thread's registers at a stop, and a thread still on its way to stopping answers nothing |
| The CPU's step or the software one | The CPU's, found out by the first `s`; the software one kept | Software only: the CPU's steps through anything, far calls and `iret` included, and keeps the other threads still. The CPU's only: RISC-V answers UnknownCall |
| Hardware slot numbers | debugserver gives gdbremote the slots per kind | gdbremote knowing each CPU's numbering: TheTaaJ's ABI, not the protocol's |
| A thread blocked in a system call | Stops when the call returns (the kernel's rule); the test program waits with `sched_yield`, never blocked | Stopping it inside the call: the kernel's, not this branch's |

## Bugs

### 1. The test's two patterns, after its first run

- **Evidence.** debugserver64-test's first run with this branch: every new check passed - the entry at 0x4045ab, the watchpoint at the worker's store, two threads, the hardware breakpoint, the CPU's step - but two lines failed to match:
  - debug-server-1's check for "stopped at 0x...", now "stopped at its entry 0x...";
  - and gdb, with two threads known, says "Thread 1 hit Breakpoint 3, twice (n=36)".
- **Fix.** Both patterns take either form.
- **Proof.** The rerun (testing note).

No bug was found in the code itself: the host tests' pretend program, then the host's real gdb, then the machine all agreed.

## How I checked it

- **`cargo test` in `gdbremote/`: 24 tests** (6 new), and the length test.
  - **Threads:**
    - `?`, `qC`, `qfThreadInfo` with ids 5 and 9 (gdb's 6 and a);
    - `Hg` to a thread, to one not there, to "any" and to "all"; `T` alive and not;
    - an entry stop naming its thread;
    - without ids, one thread, 1.
  - **Stepping:**
    - `vCont;s:5` steps thread 4 by the CPU, with no breakpoint written into the code;
    - a thread not there is refused;
    - a CPU without a step is found out by the first `s`, which goes on in software, as does every step after, even if asked again;
    - a step the CPU refuses is an error, nothing changed.
  - **Hardware:**
    - `Z1` puts nothing into the code, and the stop says `hwbreak`;
    - `Z2`'s says `watch:7010`, `Z4`'s `awatch:7010`;
    - `Z3` is not supported;
    - four slots and no fifth, the same one twice is one, a slot the CPU refuses is an error;
    - `D` clears all;
    - no slots at all is "not supported".
  - **A program with none of the new calls** gets debug-server-1's behaviour.
  - **Failure paths:** a step whose next instruction has gdb's breakpoint shares it, and gdb's stays; a connection that takes nothing ends the session and the program.
  - The host's own gdb against the pretend program, as before.
- **`python3 tools/coverage.py gdbremote`:** 97.6% (floor 96).
- **`debugserver64-test`**, extended. On the machine, with the host's gdb 17.1:
  - `info registers rip` at the start: `0x4045ab <_start>`, the ELF's entry point (`readelf -h`). debugserver: "stopped at its entry 0x4045ab".
  - As before: `break main`, `step` into `square (n=6)`, `next`, `print result` = 36, the backtrace.
  - `watch counter` is "Hardware watchpoint 2: counter". `continue`: "Thread 2 hit Hardware watchpoint 2: counter", "Old value = 0", "New value = 7", in `worker` at its store.
  - `info threads`: two, "Thread 280" in `sched_yield` and "Thread 281" in `worker`.
  - `hbreak twice` is "Hardware assisted breakpoint 3"; `continue`: "Thread 1 hit Breakpoint 3, twice (n=36)".
  - `stepi`: rip from 0x40017b to 0x40017e; debugserver: "stepping by the CPU (op::STEP)".
  - `continue`: exited with code 07. The program's three lines are printed three ways, as in start-stdout-1.
- **Boot tests** (touched-parts: boot64, boot64-uefi, la57-64, debug64, debugserver64, aarch64-keys, smp64, aarch64; MaK's `stepcheck` runs in the kernel's boot self-test, in boot64 and aarch64): see the testing note.

## Not done

- **Read-only watchpoints** (`rwatch` by `Z3`): gdb emulates them; no CPU kind here.
- **Non-stop mode** (gdb's `set non-stop on`): all-stop only.
- **AArch64 with gdb**: this host's gdb is x86-64 only; gdbremote's AArch64 side is host-tested, and debugserver builds for it.
- **lldb**: not installed here.
- **Attaching to a running program**: still only its starter holds DEBUG.

## Requests

None. The four from debug-server-1 are done; the program-output one was start-stdout-1.

## Testing note

- `cd gdbremote && cargo test`; `python3 tools/coverage.py gdbremote`.
- Run on TheJat-WSL, 2026-12-11, one at a time under `/tmp/taaj-test64.lock`:
  - debugserver64-test passed, debug64-test passed, aarch64-test "all passed" (MaK-WSL's `stepcheck` passing in its self-test).
  - **Failing, in debug-kernel-2's own parts, merged here unchanged** (its journal left boot64 and aarch64 for the night, not run):
    - boot64-test, smp64-test, la57-64-test and boot64-uefi-test all stop at smp64's 20-CPU boot. There `stepcheck` fails every time (4 runs of 4): three times "the step flag showed in the registers" (stepcheck.rs line 131: RFLAGS.TF left in a stopped thread's registers after STEP), and once "the watchpoint's stop was not HARDWARE, slot 0 of its kind" (line 217). With fewer CPUs it passed in all 34 other boots that ran it.
    - aarch64-keys-test: `check-boot.sh`'s new "the mov ss check (CVE-2018-8897 ...)" is looked for on AArch64, where `heldback` (an x86 test) prints no such line.
  - Neither is changed here: the kernel's debug code and check-boot.sh are MaK-WSL's.
- `make debugserver64-test`: gdb's session is `build/debugserver64.log.gdb`.
- By hand, under QEMU with a forwarded port: on TheTaaJ, `debugserver --from 10.0.2.2 1234 PROGRAM`; on the host, `gdb PROGRAM`, `target remote 127.0.0.1:1234`, then `info threads`, `watch VAR`, `hbreak FUNCTION`, `stepi`.
