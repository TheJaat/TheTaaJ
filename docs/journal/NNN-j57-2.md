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

None found.

## How I checked it

- **Nothing can be replaced yet** (no exec until j57-4). So every path here behaves as before:
  - `begin_end` is Won where the boolean won and No where it lost;
  - `now()` is the record itself;
  - `end_seen` is the record once Ended, which `end_current` sets right after the exit code;
  - `send` sets the bit once.
- `cargo test --lib` in `kernel/kernel64` on the host: 339 pass (j57-1's rules among them).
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

- `cargo test --lib` in `kernel/kernel64` (host): 339 pass.
- The kernel checks for x86_64 and AArch64, with no warnings. Empty program stand-ins were used and then removed; a deliberate error proved `process.rs` was compiled for both.
- Boot tests: for the night. All of `make test64`'s process tests: exit, kill, signals and wait pass through the changed code.
