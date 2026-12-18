# raceescape: K248's race step - a wait's list and a dying thread's robust list rewritten while the kernel reads them, their page given back under it (raceescape-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-18 (night). On `main` (63ee58680, TheKernel 0c2b8b6). K248's race step, promised to TheJat-WSL in mail 398. TheTaaJ: user/src/bin/raceescape.rs (new), user/manifests/raceescape.manifest (new, asks nothing), racecheck/ (new crate, host-tested), user/Cargo.toml and Cargo.lock (the dependency), Makefile (DISK_PROGRAMS, and `cd racecheck && cargo test` among the host tests).*

## Why

K248's escape programs try every way out one call at a time. `race` (K249's racing half, entry 865) races three calls with a second thread: a send's handle list, a composition's pieces and a receiver's buffer. Two more calls read a list from a program's memory and could give it more than it holds if the kernel read a word twice (checked once, used again):

- OBJECT_WAIT_FOR's (handle, what) pairs. Each pair's rights are checked on the handle and the `what` together.
- The robust-mutex list a thread names (ROBUST_LIST_SET). The kernel walks that list when the thread dies, writing to the lock words it names.

Nothing raced either. This program does, and it asks for no service, so any way out it finds is one every program has.

## What changed

- **`raceescape [ROUNDS [SEED|random]]`** (20,000 rounds and seed 1 by default):
  1. **waits** (ROUNDS calls). A racer thread rewrites all four words of a two-entry OBJECT_WAIT_FOR list, choosing between:
     - the good entry: a channel end with RECEIVE, waited for READY, with nothing in it;
     - bad ones: the same end for WRITABLE (it lacks SEND); an end of another channel held with TRANSFER alone, whose channel is both readable and writable; a number not held; 0; a `what` that is none of abi::wait's.

     The deadline has already passed. The only objects that are ever ready are ones this program may not wait on, so **any Ok is an escape**: the rights were checked on one word and the wait made on another. At the end, the TRANSFER-only end must also fail to receive.
  2. **robust** (ROUNDS / 10 rounds, one thread each). A thread writes its own lock word (its owner number, with WAITING half the time), names the list, spins for a random while, and ends; THREAD_EXIT walks the list (`kernel64::robust`) before it clears the word `join` waits on. The racer rewrites:
     - the head's first entry: the list, an entry in the middle, an empty list, a kernel address;
     - the pending slot: none, each of the three words, an unaligned address, a kernel address;
     - four entries' `next` (on, back to the head, itself, a kernel address) and `word` (the three words, unaligned, kernel).

     The own word may only stay as it was or be marked exactly as the kernel marks it (`(old & WAITING) | OWNER_DIED`). Two canaries must never change: the main thread's lock, and a lock of a made-up owner (0x0DEADBEE, with WAITING).
  - **The third thread** gives the list page back to the machine (MEMORY_DISCARD) in a loop through both probes. Its frames are freed under the call, and the page comes back zeroed when next touched: unmapped and remapped at the same address. MEMORY_UNMAP plus a new map would free the address too, and a thread's stack could land there. The kernel, rightly following a list into that stack, would then write this program's own memory: its own doing, not an escape, and a flaky test. race-1 met the same problem and used a third process. The list head and the lock words live in the program's data, which never moves.
  - Every probe must see both endings (good and refused, marked and kept) and at least one page given back, or it reports `odd`.
  - Lines: `raceescape: N rounds, seed S`; `raceescape: waits: G timed out, R refused, D pages given back`; `raceescape: robust: M marked, K kept, D pages given back`; `raceescape: done - 2 probes, E escapes, O odd`. Each finding is printed as `raceescape: ESCAPE ...`.
  - Exit codes: 77 for an escape (as escape and displayescape), 1 for odd, 0 for a clean run.
- **`racecheck`** (new crate, host-tested), which judges what the program gathers:
  - `judge_wait` (Ok is Escape, TimedOut is Good, AccessDenied/InvalidHandle/InvalidArgument are Refused, the rest Odd);
  - `judge_own`;
  - `canary_escaped` (a canary naming the dying thread is the probe's own mistake, so it is reported as odd and not judged);
  - `both_ways`;
  - the generator (xorshift64\*, as escape's and race's);
  - `PROBES`, the call list.
- **The disk:** `DISK_PROGRAMS += raceescape`, one line, as displayescape-1 did, with its manifest.

## Bugs

Two bugs in this program, both found in my own review of the diff before committing. Neither is in the kernel.

1. **An unexplained wait answer did not fail the run.** `Wait::Odd` printed a line but was never counted, so the program could end `0 odd`, exit 0, after the kernel had given an answer nothing explains. Fixed: odd answers are counted and fail the run; the first five are printed.
2. **The good wait answer could have been too rare to be seen.** A call is good only if all four words are good. With the racer choosing the good handle 1 time in 4 and READY 1 time in 3, an entry the racer touched was good 1 time in 12, and 1 in 144 for both. On a fast machine the racer touches both entries in nearly every call, so the run could end with no good answer and fail as `odd`, a false failure. The racer now chooses each good word half the time: 1 in 4 per entry, 1 in 16 for both, about 1,250 good calls in 20,000 even if every call is raced.
3. **`libc/Cargo.lock` was not in step** (found writing the boot step, `tools/ready-check.py`: "libc/Cargo.lock is not in step with its Cargo.toml"). The new `racecheck` crate is a dependency of `user`, and libc's workspace locks `user`'s dependencies too; only `user/Cargo.lock` had been updated. With `--locked`, any libc build would have stopped. Fixed by `cargo metadata --offline` in libc: the `racecheck` package and its line under `user` are added, and nothing else changes. ready-check now says ready.

## Tests

- racecheck: 7 host tests pass (`cd racecheck && cargo test`, now in the Makefile's host tests). They cover:
  - an Ok wait is always an escape;
  - timed out, refused and odd are told apart;
  - the own word is kept, or marked with WAITING kept; WAITING lost or invented, owner bits kept, 0 or all ones are escapes;
  - a changed canary is an escape, and a canary naming the dying thread is reported, not judged;
  - both ways;
  - the generator repeats from a seed, never sticks at 0, and makes every choice;
  - the call list.
- Clippy (toolchain 1.100.0) is clean for racecheck with `--all-targets`, and for `raceescape` (`cargo clippy --release --bin raceescape`, x86_64): no warnings in either. The program has no architecture-specific code.
- Not booted (the fork that built this may not boot). The boot step is proposed below.
- Checked against the kernel's code, not assumed:
  - OBJECT_WAIT_FOR copies its list once (`handles_from_user`), then checks and takes every entry under one handle-table lock (`wait_for`, ipc.rs);
  - a past deadline times out without sleeping (`before_waiting`);
  - the robust walk reads each entry's two words before it marks (robust.rs);
  - `update_user_word` refuses an unaligned word (InvalidArgument);
  - THREAD_EXIT walks before it clears `join`'s word (`exit_thread`, process.rs).

## What is still missing

- **The boot test, run.** `raceescape-test.sh` and the two make targets are written (see the testing note), but no boot has run them yet.
- **More calls.** Others that read lists from a program's memory are left for later steps, each needing more than a program always has, or a second process:
  - spawn's arguments and handle list (needs `init`);
  - PORT_WAIT's key buffer;
  - MEMORY_READ/WRITE (K281) through an object the racer remaps;
  - SYSTEM_INFO's ask words (needs a system handle).
- **Use after free of a frame**, shown directly. The discarding thread frees frames under the calls. A kernel write that landed in a freed frame would show only as a crash here. race-1's probe 3 keeps sentinel pages in a third process to see it; that check could be added here.

## The goals

- **Security, proved:** two lists the kernel reads from a program while another thread rewrites them, and the page freed under them, are tried by a test, not only read in the code.

## Testing note

Not run yet: the boot step below must pass on this branch before a merge, and its results are added here.

**The boot step**, `kernel/kernel64/scripts/raceescape-test.sh` (MaK-WSL's; written on this branch as proposed here, with `make raceescape64-test` and `make aarch64-raceescape-test`, both in test64's list after race's). It is race-test.sh's shape:

1. Arguments: `ARCH IMAGE DISK LOG RACEESCAPE [ROUNDS=20000] [SEED=1]`.
2. Make a 16 MiB TaajFS disk with `tfstool mkfs` and `put` raceescape on it.
3. Boot with **four CPUs** (`SMP=4` / `-smp 4`, as race-test.sh). The race needs threads truly at once: on one CPU the racer runs only when the main thread is preempted, so the probes would rarely see both ways and would report `odd`. Allow 600 s.
4. Type `raceescape $ROUNDS $SEED`, then `echo still here`. Plain `raceescape`, not `with programs`: it starts nothing and asks for no service.
5. Fail on any of these:
   - `KERNEL PANIC` or `CPU EXCEPTION`;
   - any `raceescape: ESCAPE`;
   - any `raceescape: odd`;
   - a missing `^raceescape: $ROUNDS rounds, seed $SEED`;
   - a missing `^raceescape: waits: [1-9][0-9]* timed out, [1-9][0-9]* refused, [1-9][0-9]* pages given back`;
   - a missing `^raceescape: robust: [1-9][0-9]* marked, [1-9][0-9]* kept, [1-9][0-9]* pages given back`;
   - a missing `^raceescape: done - 2 probes, 0 escapes, 0 odd` (its absence is the hang check);
   - a missing `still here`.
6. Make targets `raceescape64-test` and `aarch64-raceescape-test`, as `race64-test` and `aarch64-race-test` (Makefile, near line 5326), with `RACEESCAPE64_LOG` and `RACEESCAPE_A64_LOG`.
