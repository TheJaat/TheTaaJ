# Exec that keeps the pid, step 2: the process record on the rules (j57-2)

*Journal entry #NNN · MaK-WSL/sched (Track B), 2026-12-11. On `j57-1`. Boot tests: for the night.*

## Why

J57's second step (design: mailbox 147; Track A's review; the coordinator's conditions). j57-1 built the rules in `kernel64::exec`, host-tested. This step puts the kernel's `Process` on them, so that every way a process ends, is signalled, is waited for or is listed already goes through them before an exec can happen (j57-3 and j57-4).

## What it is

All of it is in `kernel64/src/process.rs`.

- **`Process` embeds an `exec::Link`** (it is an `exec::Record`).
  - Its `ending: AtomicBool` is gone: the state word `link.life` takes its place (Track A's change 1).
  - The first thread to end the process wins Running to Ending, as the boolean's compare-and-swap did.
  - After the exit code is published, the state goes to Ended.
- **`end_current`:**
  - An end that meets an exec under way (`Begin::Execing`) becomes a kill of the process. The exec carries the kill to the new record (j57-4), or, if the exec backs off, the kill ends this one.
  - The thread ends itself either way.
  - Without an exec, nothing changes: Won is exactly the old boolean's success.
- **`Process::exit_code`:** the end of the record the process is now (`exec::end_seen`), never a replaced record's (change 3). Every waiter goes through it: `PROCESS_WAIT`, `object_wait`'s process arm, and the process list.
- **`Process::now`:** the newest record. It logs and keeps the record if the chain is ever longer than `HOPS_MAX`.
- **`Process::replaced`:** whether this record is a stub.
- **`kill_with`, `notify_on_end` and `send_signal`** act on `now()`.
  - A caught signal's bit is set by `exec::send`: set, then the forward read again (change 2).
  - The threads woken are those of the record the bit reached.
- **`process::all()`** skips replaced records (change 6's "the process list skips Replaced records"). A process is listed once, as it is now.

## Bugs

**Three races, found by Track A's review of this branch (read, not built) and fixed here before j57-3.** Each one lost an act sent to a process while it execs:

1. **A kill could be lost.**
   - Cause: `kill_with` looked up `now()`, then set the kill request. If an exec set its forward between the two, the kill landed on the old record after the exec's carry. That record is a stub, which runs nothing.
   - Fix: `exec::deliver`. The kill is set, then the forward is read again, and the kill is set again on the record it leads to. The exec's carry must move the kill's flag and code (written in exec.rs's rules, for j57-4).
   - This also covers `end_current`'s Execing case, which is a kill.
2. **A forwarded signal was decided by the old program's handlers.**
   - Cause: `send_signal` decided once, on the record it was sent to: pending if caught, an end if ending by default, nothing if ignored. It then let the bit follow the forward.
   - Fix: the signal is decided again by each record `deliver` reaches, with that record's handlers, and that record's threads are woken.
3. **A watcher's entry (PROCESS_NOTIFY) could be left on a stub, or the watcher told "ended" when the process had only exec'd.**
   - Fix: `exec::register`. The entry goes on the record's list under its lock.
     - If the list is gone and there is a forward, the entry follows it.
     - If the list is gone, there is no forward, and the state is Execing, it waits for the forward (rule: an exec moves the list under the lock, then sets the forward).
     - Only an ended record tells the watcher at once.

4. **A race in my first `register`, found by its own test** (1 full run in 12):
   - Cause: it read the forward, then the state. An exec that finished between the two reads (forward set, then Replaced) looked like an end, and the watcher was told "ended".
   - Fix: the state is read first. An exec sets the forward before it says Replaced, so a Replaced state's forward is always seen.
   - Proof: after the fix, 30 runs of the exec tests in a row pass.

**Proof:** a host test for each race (see below). The kill test fails 5 times in 5 when `kill` acts on `now()` instead of delivering, the old code's pattern. The watcher test panics in 3 runs of 3 without the Execing wait.

## How I checked it

- **Nothing can be replaced yet** (no exec until j57-4). So every path here behaves as before:
  - `begin_end` is Won where the boolean won and No where it lost;
  - `now()` is the record itself;
  - `end_seen` is the record once Ended, which `end_current` sets right after the exit code;
  - `send` sets the bit once.
- `cargo test --lib` in `kernel/kernel64` on the host: 341 pass. New with the fixes:
  - `a_kill_sent_while_a_process_execs_is_never_lost`: 20,000 rounds. A killer and three execs start together at a barrier; the newest record must be killed.
  - `a_watcher_registered_while_a_process_execs_is_told_once`: 500 rounds. Four threads register 32 watchers while the process execs 6 times; each must be on the newest record exactly once. An ended process tells the watcher at once.
- **The kernel checks for x86_64 and AArch64 with no warnings.**
  - Checked with empty stand-ins for the programs it embeds, which were removed afterwards.
  - A deliberate type error in `process.rs` failed both checks (checked), so the file is compiled for both.
- Boot tests: for the night. The whole of `make test64`'s process tests, because exit, kill, signals and wait all pass through here: boot64, spawn64, signal tests, services64, the `wait` tests.

## Not done

- **j57-3:** `PROCESS_PREPARE`.
- **j57-4:** `PROCESS_EXEC`. It carries the kill request, kill code, pending signals and the notify list under the notify lock, then sets the forward and carries again.
- **j57-5:** init and libc.

## For the coordinator

- Merge after `j57-1`. TheKernel: `j57-2`.
- It changes how every process's end is recorded, with no change in behaviour meant. It needs a full night test before merging.

## Testing note

- `cargo test --lib` in `kernel/kernel64` (host): 341 pass, among them the kill and watcher races of Track A's review (each fails without its fix).
- The kernel checks for x86_64 and AArch64, with no warnings. Empty program stand-ins were used and then removed; a deliberate error proved `process.rs` was compiled for both.
- Boot tests: for the night. All of `make test64`'s process tests: exit, kill, signals and wait pass through the changed code.
