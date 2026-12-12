# Job control, the kernel half: a process held stopped (k45-kernel-1)

*MaK-WSL/sched (Track A), 2026-12-11. K45's kernel half, on `debug-kernel-2-j57` (it holds j57-6 and the debugger's stops), with Track B's `k45-prep-1` merged into TheTaaJ. TheKernel at `k45-kernel-1`.*

## Why

K45 is job control. Track B's `k45-prep-1` did the shell's side: job specs, `fg`, and Ctrl+Z sending SIGTSTP to the foreground job. It also said plainly that **nothing stops yet**: the kernel had no way to hold a process stopped. SIGSTOP and its kin were in `IGNORED_BY_DEFAULT`.

The coordinator asked for the kernel half:
- hold a process stopped on SIGSTOP or SIGTSTP: all its threads, safely against exec, kill and the debugger's stops, keeping j57-4's rule;
- continue it on SIGCONT;
- tell the parent's wait about the stop and the continue.

They set four conditions:
1. init and the system services can never be job-stopped;
2. SIGKILL always ends a job-stopped process, host-tested;
3. a job stop never holds a lock or IrqLock across the park;
4. the Rust side the shell will use (taaj's wait wrapper), and libc's waitpid written up for TheJat-WSL.

**Searched first:**
- `git log --all` for K45, SIGTSTP, SIGCONT and "job control";
- every branch's `docs/items`;
- `sched-23`'s signals, `debug-kernel-2-j57`'s stops and `j57-6`.

No kernel half existed on any branch. Call number 91 was free everywhere (claimed in the mailbox, post 172).

## What was done

### The decision: `Decision::Stop` (`exec.rs`, host-tested)

`exec::decide` and `exec::take` take one more mask, `stopping`: the signals whose default stops the process. The order is:

1. ignored by the program: nothing;
2. caught or blocked: pending;
3. **stopping by default: `Stop`**;
4. ignored by default: nothing;
5. otherwise: the end.

`abi::signal`:
- `SIGTSTP` (20), `SIGTTIN` (21) and `SIGTTOU` (22) are named.
- `STOPPED_BY_DEFAULT` is SIGSTOP, SIGTSTP, SIGTTIN and SIGTTOU. They left `IGNORED_BY_DEFAULT`.
- `UNBLOCKABLE` is SIGKILL, **SIGSTOP** and bit 0.

`signal_setup`'s `never` mask and the two exec carry masks now use `UNBLOCKABLE`. So SIGSTOP can never be caught, ignored or held, as POSIX says.

### The state: `kernel64::job` (new, pure, host-tested)

`Job` is one `AtomicU64`. It holds:
- *stopped*;
- the stopping signal;
- two news bits: a stop not yet told and a continue not yet told.

Every change is a compare-and-swap:
- `stop(signal)` stops a running process. A stop of a stopped process changes nothing. It drops a continue not yet told.
- `resume()` continues a stopped process and drops a stop not yet told.
- `take(options)` gives one news item to exactly one waiter.

A waiter is told the newest change, as POSIX's waitpid tells only the last one.

`job::defaults(system)` gives a process's two masks. For a system process the stop signals are ignored by default and nothing stops it (condition 1).

### The park (`process::job_checkpoint`, `signals::on_return`)

A thread is held on its way back to the program, right after the debugger's checkpoint:

```rust
debug::checkpoint(frame);
while process::job_checkpoint() {
    debug::checkpoint(frame);  // a debugger may have stopped it meanwhile
}
throttle_if_spent(); stop_if_killed(); deliver_pending(frame);
if process::job_checkpoint() { stop_if_killed(); }  // a stop taken just now
```

`job_checkpoint` waits on the queue `JOB` while `exec::stays_stopped(job.stopped(), must_stop())`.

**This is j57-4's rule, unchanged.** A thread is held while stopped, unless the process must stop: a kill, or an exec stopping its threads. The debugger's checkpoint uses the same function with its own flag. So the two stops are independent: a thread runs only when neither holds it, and a kill or an exec overrides both.

**Condition 3:**
- the wait (`WaitQueue::wait_while`) reads two atomics;
- the thread holds only its `Arc` of the process, which the return path drops;
- no lock and no IrqLock are held, and interrupts are as they came.

A thread computing with no system call reaches `on_return` at its next timer tick. A thread blocked in the kernel finishes its wait (or is cut short by a signal) and is held on its way back.

**While stopped:**
- caught signals wait. `signal_waiting` says nothing while stopped, so a held thread is not woken again and again, and they are delivered after SIGCONT, as on Unix.
- A kill is not held back: `kill_with` sets `kill_requested` and wakes every thread (`stop_other_threads`). Each leaves the park, and `stop_if_killed` ends it (condition 2).

### SIGCONT, and the order of stop and continue (`decide_signal`)

- SIGCONT continues a stopped process **whatever its handlers say**: caught, ignored or blocked, it still continues (POSIX). `continue_job` wakes `JOB` and the waiters.
- SIGCONT drops stop signals still pending, and a stop signal drops a pending SIGCONT (POSIX).
- A stop signal that is blocked (pending) and later taken with no handler entry stops the process in `take_signal`'s new arm. The thread is then held before the program runs another instruction.

### The wait: `PROCESS_WAIT_EVENTS` (call 91)

`ipc::wait_events(handles, count, out, options)`:
- It is `PROCESS_WAIT`, but also returns a stop or a continue, if `options` asks (`abi::wait_events::STOPPED`, `CONTINUED`).
- It writes two words at `out`: the event (`ENDED`, `STOPPED_EVENT`, `CONTINUED_EVENT`) and its value (the exit code, the signal, or 0).
- It returns the index.
- An end is told before any news.
- Each stop and continue is told once. Two waiters racing for one piece of news: one gets it, and the other waits on.

`abi::wait_events::Event` encodes and decodes the two words; the abi test covers the round trip. `PROCESS_WAIT` itself is unchanged, so no program that waits now sees events it never asked for.

### System processes: `abi::SPAWN_SYSTEM` (condition 1)

- `SPAWN_SYSTEM` (bit 62 of the spawn count, beside `SPAWN_STOPPED`) marks the child as a system process.
- **Only a system process may ask for it.** From anyone else the spawn fails with AccessDenied, checked before anything else.
- The kernel starts its first process (keeper) marked, with `process::spawn_system`: marked before it starts (see Bugs).
- keeper starts init with it (`taaj::spawn_system`), and init starts every service with it.
- Programs init starts on request (the shell's commands) are not marked.
- An exec keeps the mark.

**Ignored, not refused.** For a system process the stop signals do nothing, as if it ignored them. `signal_send` succeeds and nothing happens. The coordinator asked which, and why:

1. **A group signal must not fail halfway.** When the shell signals a whole job (and, with K44's process groups, a group), one member being a service must not make the send fail for the others, or leave half the group stopped.
2. **POSIX does the same thing for the same reason.** A SIGTSTP to a process in an orphaned process group, one no terminal controls, is discarded. A service is such a process.
3. **Nothing can stop it by mistake.** A program catching SIGTSTP is not affected; a service that wanted to stop itself cannot. Nothing should.

### taaj (condition 4)

- `taaj::wait_events(processes, options) -> Result<(usize, abi::wait_events::Event), Error>`. It restarts when a signal cuts it short, as `wait_any` does. Its documentation says how `fg` and `bg` use it.
- `taaj::spawn_system(launcher, name, handles, argument)`, and `taaj::spawn_with(..., flags)` underneath (`spawn_from` now calls it).
- `taaj::kill`'s documentation: a kill always ends a stopped process.

### A boot program: `jobcheck`

`user/src/bin/jobcheck.rs`, on the disk (`DISK_PROGRAMS`), both CPUs. It starts `forever` through init, as `debug` does, and runs four checks:

1. **Held until killed.**
   - `forever for 300` (3 seconds of spinning) is stopped at once by SIGSTOP.
   - Its wait gives `Stopped(19)`.
   - It is kept stopped 5 seconds, then sent SIGKILL.
   - Its end must carry SIGKILL's code. Had it run while stopped, it would have ended by itself with 0 long before. This proves the hold and condition 2 in one go.
2. **Stop, continue, stop:** `forever spin` with SIGTSTP gives `Stopped(20)`, SIGCONT gives `Continued`, SIGSTOP gives `Stopped(19)`, SIGCONT gives `Continued`. Then it is killed.
3. **Ctrl+C rescues a stopped job:** stopped by SIGTSTP, then sent SIGINT, it ends with SIGINT's code.
4. **SPAWN_SYSTEM from a non-system process** is refused (AccessDenied).

It prints `jobcheck: N passed (...)` for each check, then `jobcheck: all passed` (exit 0), or `FAILED` lines (exit 1).

## A choice that differs from POSIX: a signal that ends a program ends a stopped one at once

POSIX keeps SIGINT and SIGTERM pending for a stopped process until SIGCONT. Only SIGKILL ends it while stopped. Here, any signal whose default is the end (not caught) ends it at once.

The reason is the shell, as it is today. After Ctrl+Z, `k45-prep-1`'s shell keeps waiting for the foreground job. With POSIX's rule, a stopped job would never end, and the shell would be stuck: Ctrl+C would do nothing until someone sent SIGCONT, and nothing at the shell can. With this rule, **Ctrl+C always ends a stopped job**, and the shell never hangs.

It costs little. A program that catches SIGINT still gets it, after SIGCONT, as POSIX says. Only the default action, the end, comes early.

Revisit it when Track B's `fg`/`bg` are wired: the shell then leaves a stopped job in the background, and POSIX's rule would be safe.

## Bugs

### keeper marked as a system process after it had started (found in review, before any boot)

- **Evidence:** the first version marked keeper in `process::set_essential`, which `main.rs` calls after `process::spawn("keeper", ...)`. `spawn` starts the process's thread at once (`start`), and keeper's first act is to start init with `SPAWN_SYSTEM`. On a second CPU, keeper could ask before `set_essential` ran.
- **Cause:** the mark came after the start: a race between keeper's first system call and the kernel's next line.
- **Effect it would have had:** init refused (AccessDenied), keeper's `starting init` failing - on some boots only, more often with more CPUs and under KVM.
- **Fix:** `process::spawn_system` marks the process between loading and starting it; `main.rs` starts keeper with it, on both CPUs. `set_essential` no longer marks anything.
- **Proof:** by reading - nothing runs keeper before `start`. The night's boots (every boot starts init this way) are the test.

Two risks were found while reading, and avoided by the design:
- **A held thread woken without end.** A caught signal arriving at a stopped process would have made `signal_waiting` true. Each wake would then cut the park's wait short and loop at once: a busy loop on a CPU. `signal_waiting` is now false while stopped, and the park loop looks at `must_stop` after a cut-short wait.
- **The debugger and the job stop out of order.** A thread let go by SIGCONT while a debugger had stopped the process meanwhile would have run the program past the debugger's stop. The debugger's checkpoint is called again after each park, so it is held there.

## Goals

| Goal | How it is met |
|---|---|
| All threads held on SIGSTOP/SIGTSTP | Each at its way back (`job_checkpoint`), a computing one at its next tick |
| Safe against exec | `must_stop` includes `exec_stopping`: the park lets go, and the exec waits for the threads as before |
| Safe against kill (condition 2) | `must_stop` includes `kill_requested`; host test `sigkill_always_ends_a_stopped_process` (4 threads held, a kill lets every one go, 50 rounds); boot check 1 |
| Safe against the debugger's stops (j57-4's rule kept) | The same `stays_stopped` rule; the debugger's checkpoint again after each park |
| No lock across the park (condition 3) | `wait_while` on two atomics; only an `Arc` held |
| init and services never stopped (condition 1) | `SPAWN_SYSTEM`, `job::defaults(true)`; host test; boot check 4 |
| SIGCONT continues | `continue_job`; host test `sigcont_lets_every_held_thread_go`; boot check 2 |
| A wait tells stop/continue | `PROCESS_WAIT_EVENTS`; host tests `a_stop_and_a_continue_are_each_told_once`, `many_waiters_one_is_told`, `the_newest_change_is_what_is_told`; boot checks 1-3 |
| The shell's Rust side (condition 4) | `taaj::wait_events`, `abi::wait_events::Event` |

## Not done

- **The shell's half** (Track B's turn). A job stopped by Ctrl+Z should go to the background as stopped, and `jobs` should say `stopped`. `bg` should send SIGCONT, and `fg` should send SIGCONT and wait.
  - Wiring: in `attend`, wait with `taaj::wait_events(&handles, abi::wait_events::STOPPED)`. On `Event::Stopped(signal)`, move the job to the background, stopped, and make it current.
  - For `bg`/`fg`: `taaj::signal_send(handle, SIGCONT)`, and optionally wait with `CONTINUED` to confirm.
  - **The shell's text is now wrong.** "Ctrl+Z: nothing is stopped yet", `[shell] ctrl+z: ... nothing stops yet (K45)`, `help`'s jobs entry, the header comment and `using-taaj.md` all say nothing stops. Ctrl+Z now really stops the foreground job. Ctrl+C ends it, so the shell is not stuck.
  - The text and `EXPECT_JOBS`'s `^Ctrl\+Z: nothing is stopped yet` change together with the shell's half. This branch does not touch `shell.rs` (Track B's file).
- **libc's `waitpid`** (TheJat-WSL's libc lane): WUNTRACED/WCONTINUED and WIFSTOPPED/WSTOPSIG/WIFCONTINUED over `PROCESS_WAIT_EVENTS`; `sigaction(SIGSTOP)` failing with EINVAL. Written up in the mailbox (post 172).
- **Process groups** (K44's rest), so that one SIGTSTP reaches a whole pipeline. The shell sends to each program's handle.
- **SIGTTIN/SIGTTOU sent by a terminal** to a background job that reads or writes. They are named and stop by default, but no terminal sends them yet.
- **SIGCHLD to the parent on a stop or continue.** Waiters are told; no signal is sent.
- **Job state across an exec.** A stopped process cannot exec: its threads are held. An exec started before the stop lets them go (`must_stop`), and the new program starts running, with no news carried over. The program it replaced asked for the exec, so nothing is lost a parent could have waited for.
- **A debugger's STOP of a job-stopped process** takes effect when SIGCONT comes: its threads are held at the job's park, not at the debugger's checkpoint, so `debug` sees them stop only then. Use SIGCONT, or kill it.
- **Not booted** (development only). The boot steps are below.

## How I checked it

- `cargo test` in `kernel/abi`: 68 pass, among them `defaults` (extended), `job_controls_bits_are_their_own` and the wait events' round trip.
- `cargo test --lib` in `kernel/kernel64` on the host: **364 pass**. The new `job::tests` (8) are:
  - `a_stop_and_a_continue_are_each_told_once`;
  - `a_waiter_is_told_only_what_it_asked_for`;
  - `the_newest_change_is_what_is_told`;
  - `many_waiters_one_is_told` (8 threads, 50 rounds);
  - `stops_and_continues_racing_leave_one_state_and_its_news`;
  - `the_stop_signals_stop_unless_caught_ignored_or_the_process_is_a_systems`;
  - `sigkill_always_ends_a_stopped_process` (condition 2);
  - `sigcont_lets_every_held_thread_go`.

  `exec::tests` were updated for the new argument.
- `cargo check --release` of the kernel for x86-64 and AArch64: no warnings. `cargo clippy`: nothing new in the changed files.
- The user programs (`make user64`, `make user-aarch64`), `jobcheck`, `init` and `keeper` included: no warnings.
- `tools/lanes-check.py` passes.

## Testing note

- **Host tests:** `cargo test` in `kernel/abi` (68 pass) and `kernel/kernel64 --lib` (364 pass; `job::tests`: a stop and a continue told once, to one waiter of many, the newest change told, stops and continues racing, SIGKILL always ending a stopped process, SIGCONT letting every held thread go, system processes never stopped). The kernel checks for both CPUs.

### Boot tests for the night

- **`jobcheck`, new.** In any boot with the test disk, at the shell:
  ```
  with programs jobcheck
  ```
  Expect four `jobcheck: N passed` lines, then `jobcheck: all passed`, in about 6 seconds (check 1 holds 5 s). On both CPUs (`boot64-test`'s disk, `aarch64-test`). Also in the kernel's log, for each stop and continue: `[process] P "forever": stopped by SIGSTOP (K45)` and `continued (K45)`. Not yet in a `make` test's keys; the night adds them, or runs them by hand.
- **`boot64-test` and `aarch64-test`**, unchanged keys (`k45-prep-1`'s jobs part). `fg %%` on `forever sleep`, then Ctrl+Z, now **really stops** it. The shell still says "nothing is stopped yet" (its text, Track B's), so `EXPECT_JOBS` still matches. Ctrl+C then ends the stopped job at once (the choice above), and the test goes on as before. A hang at that point would mean the SIGINT did not end a stopped process.
- **Every boot:** init and the services start with `SPAWN_SYSTEM`. A failure there would be `starting init`/service errors (AccessDenied) at once. `smp64-test`, `boot64-uefi-test` and `gui64-test` cover it.
- **`debug-test`:** j57-4's rule is shared. A regression would show as a debugger's stop not let go, or a kill of a stopped process hanging.
