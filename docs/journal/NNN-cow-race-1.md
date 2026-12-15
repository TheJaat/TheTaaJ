# A read during another thread's copy-on-write copy killed the program (cow-race-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-15. On `main` (40b3818e27). Found by a loop of 100 `aarch64-thread-test` runs on `m0` (2026-12-15, 02:35 to 04:04Z), run to catch round 12 of J95 again: 5 runs failed this way, 1 by round 12.*

## Bugs

1. **The C program `threads` was killed at its start for reading its own data.**
   - Evidence: 5 runs of the 100 (22, 39, 66, 72 and 79; 02:35 to 04:04Z; logs in `~/scratch-taaj/r12/loop/fail-N`). All five have the same lines (in run 66 two threads met it at once, each with its own pair):
     ```
     [process] data abort in a program at 0x427eb0 in user mode
     [process]   user read at 0x4420f0: not mapped (the level 3 table has no entry)
     [process] 65 "threads" killed: data abort in a program
     ```
     0x4420f0 is in the program's own read-write segment (`.data`, 0x440b58 to 0x44a0f0), from its file. The instruction at 0x427eb0 is an `ldar` in a loop that reads every thread's state word. The other runs pass the same check ("threads: 64 checks, all passed"). One more run of the 100 (17) failed otherwise: round 12's stall, "the steps did not all run" - not this bug.
   - Cause: a page of a program's `.data` is its file's page, mapped read-only, until it is written (K87). The first write makes a copy (`Process::own_copy`), which takes the page's entry away, flushes it, then maps the copy. That is AArch64's break before make, and the same order on every architecture. Another thread that **reads** that page between the two finds no entry. The kernel then:
     - skips `copy_on_write`, which is for writes only, and so never waits on the lock the copy holds;
     - comes to `fill`, which asks first whether the address is in a `Reserved` mapping. An image page is not, so the answer is `NotOurs`, and the program is killed. The check "filled by another thread meanwhile" in `fill` comes after that and is never reached for such a page.

     A write in the same gap is safe: it goes to `copy_on_write`, which takes the mappings lock the copy holds, and finds the copy writable. The window is short on a real CPU. Under TCG, flushing the page stops every vCPU, so it is long enough to be hit by one run in 20 of this test.
   - Fix: `fault_in` takes both locks, then asks the page tables first. A **user** page that is mapped now (writable, for a write) is `Filled`, and the instruction runs again.
     - It must be a user page. RISC-V sends every load fault here, including `peek`'s read of the kernel's half. That half is mapped in the same tables but is never the program's, and taken as Filled it would fault for ever.
     - A write to a page mapped read-only goes on to `fill` as before (the zero page's first write).
   - Proof: the new check (below) killed `threadcheck` in 10 runs of 10 on main's kernel, and passed in 40 of 40 with the fix.

## How I checked it

- A new check in `threadcheck`, run by `aarch64-thread-test`, `thread-test` and the other architectures' thread tests: 64 pages of an initialised static (`.data`, the file's pages), each written once by the main thread while three threads read every page over and over. Each read must find its mark; at the end, each page must hold what was written and what was not.
- Control: the new check on main's kernel (acb461d4b6), `aarch64-thread-test` 10 times, 2026-12-15 04:04 to 04:11Z. All 10 failed: `[process] 69 "threadcheck" killed: data abort in a program`, no cow-race-1 line. The check meets the bug every time; the C `threads` program met it in 5 runs of 100.
- The fix (kernel f8a9cb5c9b), the same test 40 times, 04:47 to 05:24Z: the cow-race-1 line in all 40 ("64 pages of the program's own data copied on write while 3 threads read them (N rounds), all passed"), and no program killed for reading its own data. 39 runs passed whole. Run 12 failed with "the steps did not all run" after 355 s, with a `.stall` file: round 12 of J95, the same as run 17 of the first loop, which is not this bug and is still open (`~/scratch-taaj/cow/fixed/fail-12`).
- `cargo check --release` of the kernel for x86_64, AArch64 and RISC-V: no new warnings.

## Not done

- The new check on x86-64 (`thread64-test`), RISC-V and LoongArch is left to the full test.
- Round 12 of J95 (the AArch64 thread test's stall, about 1 run in 50 here) is not touched by this.

## Testing note

- `threadcheck` prints "threadcheck: 64 pages of the program's own data copied on write while 3 threads read them (N rounds), all passed (cow-race-1)". Before the fix, a read in the gap killed the program: "user read at ...: not mapped".
