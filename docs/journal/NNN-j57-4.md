# Exec that keeps the pid, step 4: PROCESS_EXEC (j57-4)

*Journal entry #NNN · MaK-WSL/sched (Track B), 2026-12-11. On `j57-3`. Boot tests: for the night.*

## Why

J57's fourth step is the exec itself. The calling process becomes the record prepared for it (j57-3) and keeps its pid. This step also does Track A's item 5: the old record is torn down only when none of its threads can be on any CPU, and nothing past the point of no return can fail.

## What it is

### Call 86, `PROCESS_EXEC(prepared, blocked)`

- `prepared`: the handle init sent back from PREPARE. `blocked`: the caller's signal mask (libc keeps it), which the new program is given.
- **Refused, with the handle kept:**
  - WrongType if the handle is not a Prepared;
  - AccessDenied unless the caller's process, as it is now, is the requester (Track A: `Weak::as_ptr` compared with `now()`).
- **Given up, with the handle gone:** Interrupted if the exec cannot begin. That happens when the process is ending, or another of its threads is exec'ing: the second compare-and-swap of Running to Execing (`begin_exec`) loses (Track A: prepare's `running()` check can go stale). The Prepared is dropped and its record goes.
- **Never returns** on success: the calling thread leaves, and the new program's main thread starts.

### In order (`process::exec`)

1. **The checks above.** The state word goes Running to Execing in one compare-and-swap, so an end begun first wins and the exec backs off.
2. **Stopping the old program.**
   - Its debugger is detached (Track A's item 8: "replaced by exec" is logged). Stopped threads go on, and are then stopped by the exec.
   - The calling thread is marked `execing`: none of its waits is cut short, by the exec or by a kill (the kill is carried over instead).
   - `exec_stopping` is set; every other thread is woken and joined. Each one leaves quietly at its next return towards the program (`stop_if_killed`): out of its record's list, then `threads::exit`, with no end of the process. `create_thread` refuses new threads meanwhile.
3. **The point of no return.** Nothing after this fails.
   - The old program's handles are closed.
   - Its CPU time goes to the new record.
   - Its priority, CPUs and ceiling go to the new record and to its parked main thread, which took the new record's own when it was made.
   - The count in its starter's account (`started_by`) moves over.
   - The log right is never more than the old program had.
   - Its ignored signals are kept.
   - The account's limit is lowered to the Prepared's (condition 3).
4. **The swap.** The new record becomes Running, then `exec::replace`. Its carry, run before and after the forward is set, moves:
   - a kill: the flag, and the code if the new record has none yet;
   - the pending signals, each **decided again by the new program's handlers** (Track A's review). The new program has none, so each signal does its default: an end, or nothing. A bit left pending would have handed it to a handler entry of 0 (`exec::decide`, host-tested);
   - on the first carry only, the list of whom to tell of the end, taken under its lock before the forward is set. A watcher that finds the list gone waits for the forward (`exec::register`).
5. **The new program starts.**
   - The gate opens with the mask and the ignored signals.
   - The parked thread takes a carried kill, if any.
   - It writes the two words at the top of its stack (`abi::startup::EXEC`, bit 20: the mask, then the ignored signals) and enters the program with `startup::EXEC` set in its startup word.
   - The calling thread leaves its record's list and exits.

### The old record, torn down to a stub (Track A's items 4 and 7)

- Each record counts its threads that are not yet reaped (`alive`): +1 when made (`try_spawn_in`), -1 in `reap`, after the thread is off every CPU and its stack is freed.
- When a replaced record's last thread is reaped (`thread_reaped`):
  - its tables and pages are freed, and its `own_pages` uncharged from the shared account;
  - its address-space tag (ASID) is given back (`Space::release`, new);
  - its mappings are cleared (shlib-8's `Mapping::Image` entries with them, once merged), and its AArch64 port window dropped;
  - the CPU time it used after the hand-over is added to the process as it is now.
- That is the same point at which an ordinary process's tables are freed today (the thread holds the record until it is reaped), so it is equally safe for a CPU that last ran it.
- What is left is the forward and the few words a waiter or a parent's handle reads.
- `Space::release` exists because a stub can live long (a parent's handle) and tags are few. A space without a tag is still correct: it is only forgotten at every switch.

### The process list

- During the swap, both of a pid's records can be Running and Execing at once. `process::all()` lists the new one only (Track A's item 4: never one pid twice).

### Signals, one decision for everything

- `send_signal` and the exec's carry now share one decision, `exec::decide(bit, caught, ignored, ignored by default)`: Pending, End or Nothing. It is host-tested.

### The debugger

- `debug::detach_all` lets go of a process entirely. Track D's `debug::detach` (TheKernel 4623318, on `debug-kernel-1`) does the same and logs it; this base does not have it yet. When both are merged, `detach_for_exec` should call it with "replaced by exec".

## Bugs

**A debugger could make an exec wait for ever** (Track A's review of this branch):
- Cause:
  - `detach_all` cleared `stop`, but the debugger kept its DEBUG handle. `debug::call` set `attached` again, and `op::STOP` set `stop` again, after or during the exec's detach.
  - On the way back to the program, `debug::checkpoint` runs before `stop_if_killed` (signals.rs). So a thread of the old program parked in `checkpoint`, waiting on `stop && !kill_requested()`, which ignored the exec's stopping.
  - The exec's `threads::join` waited for that thread for ever. A SIGKILL could not end it, because the exec's own waits ignore kills.
- Fix:
  - `checkpoint` neither stops nor stays stopped while the process must stop (a kill, or an exec stopping its threads): `exec::stays_stopped(stop, must_stop)`.
  - `debug::call` refuses with Interrupted once the target is not Running or an exec is stopping its threads (`exec::debuggable`). This is checked under the debug lock, which `detach_all` takes after the exec has begun: a call that saw the process running is undone by the detach, and a STOP after that is let go by `checkpoint`'s rule.
- Proof: the host test `a_debugger_cannot_hold_an_exec`.
- **For the merge with Track D's `debug-kernel-1` and `debug-kernel-2`:** their `checkpoint` must keep the same rule (`stays_stopped` with `must_stop`, not `kill_requested`), and their `call` the same refusal.

Two other points from Track A's review are built in here rather than fixed: pending bits are decided again, and EXEC checks `now()` and calls `begin_exec` again.

## How I checked it

- `cargo test --lib` in `kernel/kernel64` (host): 344 pass, among them `a_debugger_cannot_hold_an_exec`, and `a_signal_carried_by_an_exec_is_decided_by_the_new_programs_handlers` (a bit caught by the old program and not by the new one ends the program, never stays pending; ignored stays ignored).
- `cargo test` in `kernel/abi`: 62 pass.
- The kernel checks for x86_64 and AArch64 with no warnings, with empty program stand-ins (removed afterwards). A deliberate type error was caught, so the check really compiled.
- **Not boot-tested yet:** no program calls 86 until libc and init do (j57-5). Its boot test should run: an exec keeping the pid; a kill while exec'ing; a second thread exec'ing at the same time; a watcher (wait) on the pid across the exec; a parent's SIGCHLD; a debugger attached; and the tags given back (the boot's tag report).
- Boot tests: for the night. Every thread's reap, every send of a signal, every wait's interruption and every `all()` changed: boot64, smp64, signals, debug-test.

## Not done

- **j57-5:**
  - init's Run with an EXEC flag (the next free bit after STOPPED 0x08);
  - libc's `exec*`, reading the two words when `startup::EXEC` is set;
  - the ticket wrapper;
  - the boot test above.
- **At merge with `debug-kernel-1`/`-2`:** call Track D's `debug::detach`, and keep the checkpoint's and the call's exec rule (see Bugs).
- **At merge with `shlib-8`:** check the stub's mappings drop takes its images (`Mapping::Image`) with them.
- Waits that ignore kills today (a join, a wait for a pid) ignore the exec's stopping too. A thread in one leaves when it ends. That is as for a kill, and was not changed here.

## For the coordinator

- Merge after `j57-3`. TheKernel: `j57-4`.
- Changed on every path: thread reaping, signal sending, wait interruption and `all()`. This needs the full night test.
- `abi::startup::EXEC` is bit 20, claimed in the mailbox.

## Testing note

- `cargo test --lib` in `kernel/kernel64` (host): 344 pass, the carried-signal decision and the debugger's hold on an exec among them. `cargo test` in `kernel/abi`: 62 pass. The kernel checks for x86_64 and AArch64. Boot tests: for the night (no program calls 86 before j57-5).
