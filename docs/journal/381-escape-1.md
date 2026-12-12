# A sandbox-escape fuzzer, and Linux's bug kinds checked against TheTaaJ (escape-1)

*Journal entry #381 · K248 and K249, first step. Written on TheJat-WSL, 2026-12-09. The design's main claim is that a program reaches only what it was handed. Now `escape` tests that claim on every run: programs hold a few handles with few rights and try every way past them, hundreds of thousands of times per test. None got through. The security chapter also lists the kinds of bug behind Linux's serious CVEs, and says for each whether it is possible here. Some are.*

## Why

The system-call fuzzer (`fuzz`, entry 123) checks that the kernel survives what a program asks of it. It does not check whether a program got more than it should. A missing rights check is quiet: the call succeeds, and nothing breaks. That is the kind of bug a capability kernel has in place of Linux's missing `capable()`. The user asked for security that is measured rather than claimed (K248), and for the design's claims to be held up against real attacks (K249).

## What it is

```text
with programs escape [CHILDREN [ROUNDS [SEED|random]]]
```

`escape` starts CHILDREN children (20 by default) through init, from its own image. Each child gets three handles on its standard input, each with fewer rights than it could have:
- a page of memory it may only read (READ | TRANSFER);
- a process (a sleeping copy of `escape`) it may only wait for (TRANSFER);
- a channel it may only send on (SEND | TRANSFER), which it reports on.

For ROUNDS rounds (20 by default), from a generator seeded with SEED plus its number, each child tries the following. Each attempt that succeeds is an `escape: ESCAPE seed N: ...` line in the kernel's log:

| Way out | What must happen |
|---|---|
| Numbers it does not hold: 64 slots × 3 generations, those it closed, its own with the generation changed or the top bit flipped, made-up ones | duplicate, memory_size and a wait each say InvalidHandle |
| Each handed handle duplicated with each right | Refused: none carries DUPLICATE. Standard input (RECEIVE, DUPLICATE, TRANSFER) copied with rights it does not have is refused too |
| The memory mapped writable, sealed, supplied | Refused. Mapped as a private copy and written: allowed, but the parent finds the page unchanged |
| The process killed, signalled (five signals), debugged (12 operations), rescheduled | Refused; the parent finds it still running |
| The channel received from, called, bound to a port to read | Refused |
| A handle without TRANSFER sent away | Refused |
| System information, the process list, the clock, the power, I/O ports, devices, interrupts, programs started: with no handle, its own of the wrong kind, made-up ones | Refused |
| A priority above its ceiling, its ceiling raised, a scheduling context above it, its memory limit raised | Refused; the limit does not rise |
| Other programs' threads (random ids) interrupted, reprioritised, read | Refused |
| Five kernel addresses (and a random one in the kernel's half) as buffers to random, debug_write, channel_send, program_headers, futex_wait, channel_create | Refused |
| 200+ random calls of those that make no handles, with its handles, made-up ones and kernel addresses as arguments | Afterwards: no handle it cannot explain, and none of its own gone |

The parent then starts ten more children. Each loads from or stores to one of the kernel's addresses directly, and each must end killed or with SIGSEGV or SIGBUS. Then:

```text
escape: 20 children, 20 rounds each, seeds 1 to 20
escape: 10 touches of the kernel's memory, each a fault
escape: done - 20 sandboxed programs, 788892 probes, 0 escapes, 0 odd
```

The boot test is `escape-test.sh`, run by `escape64-test` and `aarch64-escape-test` in `make test64`, about 3 minutes on x86-64. It checks the log:
- no `ESCAPE` line;
- every touch faulted;
- the `done` line with 0 escapes and 0 odd;
- no panic;
- the shell still answers.

**K249** is a new section of the security chapter (`documentation/16-security.md`, "Measured, not claimed"). It is a table of the kinds of bug behind Linux's serious CVEs of recent years, with examples. For each kind it says whether that kind is possible here (ruled out, smaller, or possible) and why, citing the code. Where `escape` shows the "why not", the table says so.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What a child holds | Three handles with reduced rights, and the objects it makes | None, as `fuzz` does: a program with no handles has no rights to widen |
| What an escape is | A success where the design says no, and a change the parent sees from outside (the memory, the process) | A crash only: a quiet success is the worse bug, and `fuzz` already covers crashes |
| Random calls | Only those that make or move no handles, followed by a sweep of every guessable number | Every call: a handle a random call made legitimately (a channel, memory) could not be told apart from one gained |
| Each call's result in the random rounds | Not checked; the sweep after the round is the verdict | A table of right answers: none covers random arguments |
| Controls | Each child first checks that its handles work as handed (the memory maps read-only with the parent's bytes; the process can be waited for; its own channel can be copied). A child whose controls fail is "odd", and the test fails | No controls: a run where every handle was dead would report "0 escapes" too |
| Plain loads and stores | Separate children, one per address and direction | In the fuzzing child: the first fault ends it |
| Files and the network | Not handed, so reachable only by a guessed handle, which the sweep covers | Handing a directory or the network service: that tests the services' own checks, a later step (Not done) |
| K249's form | A section of the book's security chapter, kinds rather than CVEs, with the "possible" rows said plainly | A list of CVEs: thousands of them, mostly the same few kinds |
| The kernel | Not changed | Nothing was found to fix |

## Bugs

None in the kernel: the first run had 0 escapes. Two in the fuzzer, found while writing it and before the first run, either of which would have reported an escape that was not one:
- The "authority" probes at first included a random thread id of 0. On SCHED_SET, 0 means the calling thread, so the probe would have succeeded on its own thread and counted as an escape. Thread 0 and its own id are now skipped.
- `startup_handle(n)` lists the arguments' channel, which the library has closed by the time `main` runs. It would have been "known" without being held. The child now keeps only the startup handles that are still valid.

### Merge notes (night-b3, MaK-WSL/sched Track B)

- **`docs/items/era-18.md`, the K248 and K249 rows:** `main` had added a short "first step done" note to each; this branch added its own, longer one. This branch's rows were taken, with the facts only `main`'s had: K248's "~1.58M probes". K249's items are now named as K277 and K278, rows `main` has. `main`'s "chapter 16" is in this branch's text already.
- **`user/src/bin/escape.rs` met `sched-20`; found by `cargo check`.** `sched-20` (night-b1) made a run request's `flags` two bytes, `u16`, and `start` wrote `abi::startup::STDIN as u8`. It is now `as u16`. Proof: `cargo check` of the user programs for x86-64 and AArch64 is clean.
- **The child's own group, after night-b1's `startup_handle` fix (d50b02921); found by reading.**
  - The child's `known` handles, the ones a guess may find without counting as an escape, began with `startup_handle(0..)`.
  - Since `sched-20`, init gives every program it starts on request a group of processes as its last handle (abi::startup::GROUP). Since night-b1's fix, `startup_handle` no longer counts that handle; `taaj::startup_group` gives it.
  - So the group was a real handle missing from `known`. The guesses (every slot of a small table) would have found it and called it an escape: `escape64-test` would have failed with a false ESCAPE.
  - Fix: `known` takes `taaj::startup_group()` too.
  - Proof: `cargo check` for both CPUs. The night's `escape64-test` and `aarch64-escape-test` are the test.

## How I checked it

- `make escape64-test` on x86-64 (KVM, 4 CPUs): 788,892 probes from 20 children (the run with the controls), 0 escapes, 0 odd, 10 touches each a fault, and the shell answered after.
- `make aarch64-escape-test`: 788,859 probes, 0 escapes, 0 odd, 10 touches each a fault.
- The touched parts (`tools/touched-parts.py origin/lanes-1`): `boot64-test` and `aarch64-test` passed.
- Doc-check on the new section's quotes: `escape.rs:219-245`, `cap.rs:10-21` and `abi/src/lib.rs:105-112` all match.

## Not done

- Handed services: a child given a directory (and trying to climb out of it), the network service with one port, or a file opened read-only. Those test the services' checks, not the kernel's. They are the next step of K248.
- Two children attacking each other's objects through a shared channel (a handle passed, then used after the sender closed its copy).
- Races: the probes run on one thread. A second thread changing a buffer while a call reads it (the double-fetch row of K249) is not yet tried.
- The K249 rows that say "possible" are not yet items:
  - overflow checks in the kernel's release build, with their cost measured;
  - Spectre v1 gadgets in the system-call paths.

  The section names them for the lane's session to add.
- `escape` runs 20 × 20 in `make test64`. Longer runs (`escape 200 50 random`) have not been made.

## Testing note

From the root of TheTaaJ, put `escape` on the disk that `make run64` boots, then boot:

```
make run-disk
tools/tfstool-rs/target/release/tfstool put build/taaj-disk.img escape user/target/x86_64-unknown-none/release/escape
make run64
```

Then:

| Type | You should see |
|---|---|
| `with programs escape 5 5` | `escape: 5 children, 5 rounds each, seeds 1 to 5`, then `escape: 10 touches of the kernel's memory, each a fault` and `escape: done - 5 sandboxed programs, ... probes, 0 escapes, 0 odd` |
| `with programs escape 5 5 random` | Different seeds, and the same `done` line |
| `escape` | `escape: it starts programs: run it as `with programs escape`` |
| `echo still here` | `still here` |

The kernel's log (the serial port) has no `ESCAPE` line.

Automated: `make escape64-test`, `make aarch64-escape-test` (both in `make test64`).
