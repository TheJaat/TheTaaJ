# SIGCHLD at a child's stop and continue: job control's last kernel part (k45-chld-1)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-17. K45, item 3 of the night's list (the user's yes). On `full-1218` (939df9ff0, TheKernel c7a82d2). K45's row said "Left: SIGCHLD on a stop". The kernel's half is here. libc's half (sigaction's SA_NOCLDSTOP) is TheJat-WSL's (mails 265, 358).*

## What POSIX asks, and what was missing

A parent is sent SIGCHLD when a child stops or continues, not only when it ends, unless the parent set SA_NOCLDSTOP on SIGCHLD. A shell needs it to notice a job stopped by Ctrl+Z while it waits for something else.

TheTaaJ already told stops and continues to a waiter: `process_wait_events` with `wait_events::STOPPED` and `CONTINUED` (call 91, k45-kernel-1 and -2). But a parent that was not waiting got no signal. SIGCHLD came only from a child's end, through PROCESS_NOTIFY (libc asks for it for every child it starts, `spawn.rs`).

## The change

- **`stop_job` and `continue_job`** (process.rs), once the job state has changed and its waiters are woken, call `tell_watchers_of_job`. It sends SIGCHLD to each process on the child's PROCESS_NOTIFY list that asked for SIGCHLD and has not said SIGNAL_NOCLDSTOP.
  - **Watchers of another signal** still hear only the end, as PROCESS_NOTIFY's text always said. Its text now says both.
  - **The order:** the news first, then the signal. A SIGCHLD handler's `process_wait_events(... | NOHANG)` finds the stop, as one finds an end's code (kernel64::ends' rule, wake-lost-1).
  - **Locks:** the list is copied under its lock (as the end does), and the signals are sent after. Neither `deliver` nor `decide_signal` holds a lock when it calls `stop_job`, so two processes watching each other cannot deadlock here.
  - **A list already gone** means the process is ending: its end tells the watchers.
- **Call 98, `SIGNAL_NOCLDSTOP(on)`:** 1 means no SIGCHLD for a watched child's stops and continues; 0 is the default again; anything else is InvalidArgument.
  - A per-process flag, `no_child_stops`, off in every new record. An exec makes a new record, so an exec puts the default back, as Linux clears `sa_flags` at exec.
  - `abi::call::LAST` is 98, so `fuzz` draws it (its check is tied to LAST: fuzz-stops-1).
  - **Process-wide, and unchanged by a refusal** (what libc counts on, TheJat-WSL's mail 267): the flag is the process record's, read for every thread's process; a value other than 0 or 1 returns InvalidArgument before anything is stored.

## A gap found: `jobcheck` had never been run by a test

Entries 456 and 457 left `jobcheck` (K45's kernel checks: a stop held until a kill, stop and continue told once, Ctrl+C ending a stopped job, `spawn_system` refused, NOHANG) as "boot tests for the night", run by hand. No make target, script or keys file in either repository ever named it (`git log --all -S jobcheck`). The documentation said "the boot test runs `jobcheck`". So K45's kernel half had no automatic test for three weeks.

New: `jobcheck64-test` and `aarch64-jobcheck-test` (`kernel/kernel64/scripts/jobcheck-test.sh`), both in test64's list. Each runs `with programs jobcheck` and `with programs chldstop` in one 2-CPU boot.

## The new check: `chldstop`

`kernel/kernel64/scripts/chldstop.c`, x86_64 and AArch64. It starts `forever spin` (posix_spawnp, so libc asks for SIGCHLD) and counts SIGCHLDs with a handler:
1. SIGSTOP: one;
2. SIGCONT: one more;
3. call 98 with 1, then a stop and a continue: none;
4. call 98 with 0, then a stop: one;
5. call 98 with 7: -2 (InvalidArgument);
6. SIGKILL ends the stopped child: `waitpid` says SIGKILL ended it, and its end sends one, as always.

Until libc's sigaction passes SA_NOCLDSTOP on, the program makes call 98 itself, with each CPU's system call in inline assembly (abi's convention, as `user/src/lib.rs`).

## Bugs

### 1. jobcheck ran in no test

- **Evidence:** above. Nothing ran it, and the documentation said a boot test did.
- **Cause:** entries 456 and 457 asked for it to be run by hand at night; nobody turned that into a target.
- **Fix:** the two targets above, in test64.
- **Proof:** the boots in the testing note.

No bug found in the new kernel code by review, or by the host and boot tests below.

## Testing note

- Host: `kernel/abi` 90 tests; the kernel's 657 (`--lib`). The kernel builds for x86_64 and AArch64 with no warning.
- **The test tests the change:** with `tell_watchers_of_job` taken out of `stop_job` and `continue_job`, `jobcheck64-test` fails. chldstop's checks 1-4 and 6 fail, its SIGCHLD count stays 0 through the stops and continues and reaches 1 only at the end; check 5 (the refused value) passes either way.
- `jobcheck64-test` and `aarch64-jobcheck-test`: passed (104 s, 103 s), jobcheck's 5 checks and chldstop's 6 each.
- Boots (KVM, under the test lock): all 11 passed - `kernel64-test` (221s), `jobs64-test` (37s), `aarch64-jobs-test` (37s), `kill64-test` (53s), `fuzz64-test` (17s), `aarch64-fuzz-test` (18s), `escape64-test` (14s), `boot64-test` (608s), `aarch64-test` (129s), `riscv64-test` (236s), `loongarch64-test` (65s).
