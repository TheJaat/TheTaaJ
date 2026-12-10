# Exec that keeps the pid, step 1: the rules, host-tested (j57-1)

*Journal entry #NNN · MaK-WSL/sched (Track B), 2026-12-11. On `main`. Boot tests: for the night (no boot behaviour changes).*

## Why

J57: today `exec` is spawn-and-wait (entry 100). A go-between stays, signals sent to it are passed on by hand, and the pid changes. K45 (job control) waits for a real exec.

The design was approved by the coordinator with four conditions, and reviewed by Track A with eight changes (2026-12-11). It is summarized in the mailbox, entry 147, which claims calls 85 `PROCESS_PREPARE` and 86 `PROCESS_EXEC`.

This first step builds the parts every later step leans on, where they can be tested hardest: on the host, with threads.

## What it is

### kernel64/src/exec.rs (the kernel's testable library)

- **`Life`, the one state word** (Track A's change 1): Running, then Execing or Ending, then Replaced or Ended. Each step is one compare-and-swap.
  - An exit or kill that meets Execing is told so (`Begin::Execing`): it waits, then ends the record `now` finds.
  - An exec that meets an end backs off.
  - An exec can back off before its point of no return (`exec_backed_off`), never after.
- **`Link`, the forward** (condition 2, change 7): a replaced record points at the record that replaced it.
  - At every exec, **every stub still alive is moved on to the newest record**, and the newest keeps weak references to them. A handle to any record of the process is therefore one hop from it, two while racing an exec.
  - `now()` is a loop bounded by `HOPS_MAX` (64), which a sound chain never reaches.
  - A stub in the middle that nobody holds is freed at once, because nothing points at it.
- **`send`, no lost signals** (change 2): the sender sets its bit, then reads the forward again and sets the bit on the record it leads to.
  - `replace` carries the bits over, sets the forward, then carries them over once more.
  - The carry and the sender's set are read-modify-writes of the same word (AcqRel). If the carry came first, the sender sees the forward.
- **`end_seen`, no exit code from an exec** (change 3): a waiter on an old record sees an end only when the record `now` finds has ended. A replaced record is never an end.
- **What it does not do yet:** it knows nothing of what a process holds. The kernel's `Process` embeds a `Link` in j57-2.

### abi

- `call::PROCESS_PREPARE = 85` and `call::PROCESS_EXEC = 86`, documented and taken. The kernel answers them from j57-2; until then they are unknown calls (NotSupported).

## Bugs

- **In my own first test, not the code:** `no_signal_is_lost_while_a_process_execs` asserted the first stub's bits were 0. A sender that sets a bit on a stub after the last carry leaves a copy there, as designed: a stub runs nothing and its bits are never delivered. The test now checks only what matters, that the process as it is now has every bit.

## How I checked it

- `cargo test --lib --target x86_64-unknown-linux-gnu` in `kernel/kernel64`: 339 pass. Six are new:
  - `exec_exit_and_kill_take_turns_by_one_word`: every pair of transitions.
  - `exec_and_end_race_and_exactly_one_wins`: 2000 rounds, two threads.
  - `a_thousand_execs_leave_two_records_and_one_hop` (condition 2's memory test):
    - 1000 execs with a handle to the first leave **2 records alive, not 1000**, and the first is one hop from the newest;
    - with handles kept to every hundredth record through another 1000 execs, 12 are alive, each one hop away;
    - dropped, 1 is left.
  - `no_signal_is_lost_while_a_process_execs`: 300 rounds. In each, 4 sender threads send 64 bits while the process execs 8 times, and the newest record must hold all 64. **The test fails if either half is removed:** the second carry (checked), or the sender's second read of the forward (checked).
  - `a_waiter_never_takes_an_exec_for_an_end`.
  - `now_stops_at_its_bound`: a hand-built chain of 67.
- `cargo test` in `kernel/abi`: 62 pass.
- The kernel's library builds for `x86_64-unknown-none` with no warnings.
- Boot tests: for the night. Nothing in a boot changes yet.

## Not done

Steps still to come:

- **j57-2:** the kernel's `Process` with a `Link` and `Life`. `end_current`, `kill` and `send_signal` go through them; `process_wait` and `notify` use `end_seen` and `now`; the process list skips Replaced records.
- **j57-3:** `PROCESS_PREPARE`.
  - Everything is allocated up front (change 6).
  - The Prepared is tied to the requesting process object itself (change 5).
  - The memory limit is the smaller of the file's and any limit from outside (condition 3, "the one rule").
  - Peak memory counts old plus new.
- **j57-4:** `PROCESS_EXEC`.
  - Other threads are stopped; handles closed except those passed on; the mask kept; the handler entry and the signal stack reset.
  - The debugger is detached with "replaced by exec" (Track D's `debug::detach`).
  - The caller's last CPU time is charged.
  - Old tables and ASID are freed only after the last switch away (change 4).
  - The stub drops its tables, threads, handles, mappings and late images (change 7).
- **j57-5:** init's Run with an `EXEC` flag (the next free bit after Track D's `STOPPED` 0x08), libc's `exec*`, and a boot test.

## For the coordinator

- No behaviour changes. TheKernel's `j57-1` adds a library module and two abi constants.
- Call numbers 85 and 86 are the abi's next after Track A's 82-84 (shlib-8, not merged yet). This branch adds them after 69, so a merge with shlib-8 joins the two blocks.

## Testing note

- `cargo test --lib --target x86_64-unknown-linux-gnu` in `kernel/kernel64`: 339 pass. Six are new (`exec::tests`):
  - exec, exit and kill by one word;
  - exec against end, 2000 races, exactly one wins;
  - 1000 execs leave 2 records, one hop;
  - no signal lost through 8 execs under 4 senders, 300 rounds; the test fails if either half of the protocol is removed;
  - a waiter never takes an exec for an end;
  - `now` stops at its bound.
- `cargo test` in `kernel/abi`: 62 pass. The kernel's library builds for `x86_64-unknown-none`.
- Boot tests: for the night (nothing in a boot changes).
