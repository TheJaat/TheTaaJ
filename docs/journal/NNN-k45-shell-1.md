# Job control, the shell's half: Ctrl+Z, `fg`, `bg` (k45-shell-1)

*MaK-WSL/sched (Track B), 2026-12-11. K45's shell half, on Track A's `k45-kernel-1` (TheTaaJ 765c6f476, TheKernel d28744e). TheKernel at `k45-shell-1`: one small addition, `abi::wait::JOB` (below).*

## Why

`k45-prep-1` gave the shell job specs, `fg` and a Ctrl+Z that sent SIGTSTP. It said plainly that nothing stopped, because the kernel could not hold a process. `k45-kernel-1` now does: SIGTSTP holds every thread, SIGCONT lets them go, and `PROCESS_WAIT_EVENTS` (call 91) tells a waiter of each stop and continue once.

The coordinator's item:
- the shell notices the stop, marks the job stopped, prints `[N]+ stopped  CMD` and returns to the prompt;
- `fg` continues the job (SIGCONT) and waits again; `bg` continues it in the background;
- `jobs` shows stopped jobs;
- the "nothing is stopped yet" texts go, in the same commit as the behaviour;
- `exit` with stopped jobs warns once.

Their two details, given with the go:
1. A pipeline counts as stopped only when all its programs still running have stopped. One stopped and one exited is stopped; one stopped and one running is still running. Host-test it in `lineedit::jobs`.
2. Ends must still be collected as before, so that background jobs that end while another is stopped are still told and reaped.

**Searched first:**
- `git log --all` for `wait_events`, `PROCESS_WAIT_EVENTS`, `stopped`, `bg`, `K45`;
- every branch's `docs/items`.

Only `k45-prep-1` and `k45-kernel-1` touch K45. No shell half existed.

## What it is

### One wait for keys, channels and stops (TheKernel: `abi::wait::JOB`)

The shell has one place of waiting, `attend`. It waits on the keyboard, every job's programs and every job's channels in one `object_wait`, because a background job must be served while the shell sits at its prompt. `PROCESS_WAIT_EVENTS` waits on processes only. `object_wait` sees a process only when it ends, so a stop would never wake `attend`.

So the kernel gets one more kind for `OBJECT_WAIT_FOR` (K64's (handle, what) pairs):
- `abi::wait::JOB` (**3**): a process is ready when it has ended (as `READY`), **or** when it has a stop or continue not yet told.
- Readiness only looks; it takes nothing. `PROCESS_WAIT_EVENTS` then takes the news, so a stop is still told exactly once.
- A stop and a continue already wake `process::EXITS` (`stop_job`, `continue_job`), the queue a process's wait sleeps on. No new wake-up is needed.
- `port_bind` refuses `JOB` (InvalidArgument, as any kind it does not know): ports watch channels. Its `what` shares numbers with the wait kinds: READY 0, WRITABLE 1, `port::UNBIND` 2. So JOB is 3 (see Bugs).

This is in `kernel/kernel64/src/ipc.rs` (`Waitable::Job`) and `kernel/abi/src/lib.rs` (the constant). Both are Track A's files (see For the coordinator).

### The shell (`user/src/bin/shell.rs`)

- **`Job`** gains `stopped: Vec<Option<u64>>` (the signal that stopped each program, None while it runs) and `told_stopped`.
  - `Job::new` builds every job.
  - `state()` gives Running, Stopped or Over, by `lineedit::jobs::state`.
  - `resume()` sends SIGCONT to every stopped program and marks them running.
- **`attend`** watches each program with `abi::wait::JOB` (`taaj::object_wait_for`; the one-tick deadline while input is being fed is kept). When one is ready, `taaj::wait_events(&[it], OPTIONS)` says what happened:
  - `Ended(code)`: the code is noted, **exactly as `wait_any` did before**. `PROCESS_WAIT_EVENTS` reports an end first, before any news. So a background job that ends while another is stopped is noted, told at the next prompt and its handles closed, as ever (the coordinator's detail 2).
  - `Stopped(signal)`: that program is marked stopped.
  - `Continued`: it is marked running (a SIGCONT from elsewhere), and its next stop is news again.
- **Ctrl+Z** still sends SIGTSTP to the foreground job's running programs only. It no longer prints the "nothing is stopped yet" line. The log says `[shell] ctrl+z: SIGTSTP to N program(s)`.
- **When the foreground job is stopped** (every program still there stopped), `stop_foreground`:
  - gives it the next number, which makes it the current job;
  - keeps its line (`Redirection::text`, now set for foreground lines too, from the words: `line_text`);
  - gives it the file its output went to, if any (`sink`, as `&` does);
  - tells `[N]+ stopped  LINE`;
  - ends the wait with `Attended::Stopped`.

  `wait_for` returns `Waited::Stopped`. The two callers (`run_program`, `run_pipeline`) then neither report nor close the handles: the job holds them now. The line's status is 128 + the signal (148 for SIGTSTP), as a Unix shell's.
- **Not inside `$(...)` or before a `|`.** There the output is kept in memory for the next command, which the line has yet to run. `&` refuses that case; here the job is continued at once, and the shell says `Ctrl+Z: a command inside $(...) or before a | cannot be stopped - it goes on; Ctrl+C ends it`.
- **`fg [JOB]`** continues the job if it is stopped (SIGCONT, logged `[shell] fg: job N continued (SIGCONT)`), then waits as before. Stopped again, it goes back to the background with a new number (`[shell] fg: job N stopped again`).
- **`bg [JOB]`** (`to_background`, by `lineedit::jobs::for_background`): only a stopped job is taken.
  - It is continued and stays in the background: `[N]+ LINE &`.
  - A running job gets `bg: job N is running already`.
  - An ended job gets `bg: job N has already ended`.
  - No job gets `bg: no current job`.
- **`jobs`** says `running`, `stopped` or `ended`.
- **A background job stopped from elsewhere** (a SIGSTOP from another program) is told once at the next prompt: `[N] stopped  LINE`.
- **`wait`** no longer waits for a stopped job, which would never end. Before, it would have waited until Ctrl+C.
- **Keys go to the foreground job only.** A job stopped with the keyboard as its input (Ctrl+Z on `cat`) gets no keys typed at the prompt. `fg` gives them to it again (`type_to` only for job 0).
- **`exit`** in an extra terminal, with stopped jobs: `exit: there are stopped jobs (jobs, fg, kill) - exit again ends them`.
  - It warns once. Any other line clears the warning, as in bash.
  - `exit` again ends the stopped jobs (`end_stopped_jobs`, a kill each) and then the shell.
  - When the terminal closes (the keyboard driver gone), the stopped jobs are ended too: nobody is left to continue them, and held for ever they only take memory. Running jobs go on, as before.
- **Ended jobs** no longer say `stopped` (see Bugs): `[N] killed  LINE` after `kill`, and `[N] interrupted  LINE` after Ctrl+C.

### `lineedit::jobs` (host-tested)

- `State` and `state(codes, stopped)` implement the coordinator's rule: a job is stopped when every program still there is stopped and at least one is there; over when none is there; running otherwise.
- `Listed.stopped` is a new field.
- `for_background(words, jobs)` gives the job `bg` takes: the named or current one, only if stopped. A new problem, `Running(N)`, means "job N is running already".
- `named()` is shared by `fg` and `bg`.
- "Current" stays the highest number. A job stopped in the foreground gets the next number, so it is current, as POSIX's shell makes "the last job stopped or started in the background".

### Texts replaced (all in this commit)

- `help`'s jobs entry: `fg` and `bg` continue; `kill` ends a job stopped or not; `wait` not for stopped ones; Ctrl+Z stops and gives the prompt back.
- The shell's header comment.
- The Ctrl+Z press message: gone; the job stops, and `[N]+ stopped` is what is said.
- `bg`'s "nothing to continue": gone.
- `docs/using-taaj.md`'s `primes &` row.
- The boot test's keys and `EXPECT_JOBS` (below).

## Bugs

### Ended jobs said "stopped" (found by reading, before any boot)

- **Evidence:**
  - `Job::ending` said `stopped` for a job ended by `kill` (`abi::STOPPED`) and for one ended by Ctrl+C (SIGINT).
  - `EXPECT_JOBS` itself checked `^\[3\] stopped  forever yield` after `kill 3`.
  - With job control, `[3] stopped  forever yield` reads as "held, still there, `fg` it", the opposite of what happened.
- **Cause:** the word predates K45, when "stopped" could only mean "ended on request".
- **Fix:** `killed` and `interrupted`. `EXPECT_JOBS` was changed with it (`^\[3\] killed  forever yield`, `^\[2\] killed  forever sleep > flog`).
- **Proof:** by reading, and the build. The night's `boot64-test` checks the new lines.
- **Not changed:** the foreground report `NAME was stopped` after Ctrl+C. `EXPECT_KILL` and `EXPECT_KEYBOARD` check it, and it is said once, at once, about a program that is gone. A later step may make it `was interrupted` (see Not done).

### `abi::wait::JOB` first had `port::UNBIND`'s number (found before the mailbox note, fixed in a second commit)

- **Evidence:** checking the value against TheJat-WSL's ipc branches for the mailbox note (the coordinator's request). No branch had another wait kind. But `abi::port::UNBIND` is 2, and `port_bind`'s `what` is read from the same numbers: `what == UNBIND` comes first, then `READY`/`WRITABLE`.
- **Cause:** the first commit (TheKernel e5daa39) gave JOB the next free number of `abi::wait` alone, 2.
- **Effect it would have had:** none today, because nothing binds a process to a port. But a later "port_bind for JOB" would have unbound instead, and a reader of `abi::wait` could not see that 2 was taken.
- **Fix:** JOB is 3 (TheKernel's second commit on `k45-shell-1`). `abi::port::UNBIND`'s comment says the numbers are shared.
- **Proof:** the new abi test `wait_kinds_and_unbind_are_each_their_own` fails with JOB at 2 and passes at 3. abi now has 69 tests, all passing.

Two risks were avoided by the design, not found as failures:
- **`wait` hanging on a stopped job.** `Until::Jobs` now ends when every job is over or stopped.
- **A stopped job taking the prompt's keys.** A job with the keyboard as its input stays in the list when stopped, so its feed would have been given typed keys. Only job 0 is typed to now.

## How I checked it

- `cargo test` in `lineedit`: **27 pass**. The new tests:
  - `a_pipeline_is_stopped_only_when_all_its_programs_still_there_are`: one stopped and one ended is stopped; one stopped and one running is running; all stopped; all ended; nothing said of a program.
  - `bg_takes_only_a_stopped_job_and_fg_a_stopped_or_running_one`.
  - `every_problem_is_said` now includes `Running`.
- `cargo test` in `kernel/abi`: 69 pass (the new `wait_kinds_and_unbind_are_each_their_own`).
- `cargo check --release` of the kernel for x86-64 and AArch64: no errors, no warnings. The embedded programs were stubbed with empty files in the (ignored) `user/target`, as only the check was wanted.
- The user programs `shell`, `term` and `serial` for x86-64, and `shell` for AArch64: no warnings.
- `tools/lanes-check.py` passes.
- **Not booted** (development only). The steps are below.

## Not done

- **Process groups** (K44's rest). Ctrl+Z sends SIGTSTP to each program of the job by its handle; a program's own children are not reached.
- **SIGTTIN/SIGTTOU** from the terminal to a background job that reads or writes: the kernel names them, but no terminal sends them.
- **`NAME was stopped`** after Ctrl+C in the foreground (see Bugs): left as it is, because three boot checks read it.
- **A job stopped while feeding a file or memory to its first program** goes on being fed by `attend`. The channel fills and the feeding waits, as for any slow reader; nothing is lost.
- **Continue news is not shown.** A job continued by another program (SIGCONT) is marked running, and nothing is said.
- **The exit warning** applies to an extra terminal's shell only. The first terminal's shell never ends (`exit` says so), so there is nothing to warn about.

## For the coordinator

- **Files of another track:** `kernel/abi/src/lib.rs` (`abi::wait::JOB`) and `kernel/kernel64/src/ipc.rs` (`Waitable::Job`, two match arms) are Track A's, and the wait kinds are TheJat-WSL's ipc lane: announced in the mailbox (post 173, needs no answer). The change is additive: no existing kind changes, and `PROCESS_WAIT`, `PROCESS_WAIT_EVENTS` and `object_wait` behave as before. Track A may want to read it before the merge. TheKernel's branch is `k45-shell-1`, on `k45-kernel-1`.
- **POSIX's rule for SIGINT on a stopped job** (k45-kernel-1's "differs from POSIX", to revisit once fg/bg are wired): it is now safe for the shell. A stopped job leaves the foreground at once, and the shell never waits for one. Ctrl+C at the prompt reaches no background job. `kill %N` kills, which always ends a stopped job. Changing the kernel's choice is Track A's call; nothing in the shell depends on it either way.
- The merge plan's line (`terminal-shell.md`): `k45-shell-1` comes after `k45-kernel-1`, which holds `k45-prep-1`, `j57-6` and `debug-kernel-2`.

## Testing note

- **Host tests:**
  - `cargo test` in `lineedit`: 27 pass, among them a pipeline's state by the coordinator's rule and `bg`'s choice of job.
  - `cargo test` in `kernel/abi`: 69 pass (the wait kinds and `port::UNBIND` distinct).
  - The kernel checks for both CPUs.

### Boot tests for the night

**`boot64-test` (and `boot64-uefi-test`), the jobs keys changed.** After `forever sleep &`, `jobs`:

| Keys | Expect |
|---|---|
| `fg %%`, then Ctrl+Z | `[shell] ctrl+z: SIGTSTP to 1 program`, `[shell] job N stopped by SIGTSTP`, then on screen `[N]+ stopped  forever sleep` and the prompt (the `~` waits for `[shell] ran "fg %%"`) |
| `jobs` | `[N]+ stopped  forever sleep` |
| `bg` | `[shell] bg: job N continued (SIGCONT)`, `[N]+ forever sleep &` |
| `jobs` | `[N]+ running  forever sleep` |
| `fg`, then Ctrl+C | `[shell] fg: job N in the foreground`, `forever was stopped`, `[shell] fg: job N over, no job in the foreground` |
| `fg` | `fg: no current job` |
| `bg` | `bg: no current job` |
| `kill %?zz` | `kill: no such job` |

- The earlier `kill 3` and `kill 2` lines now end `[3] killed  forever yield` and `[2] killed  forever sleep > flog`. `EXPECT_JOBS` checks all of the above.
- In the kernel's log: `[process] P "forever": stopped by SIGTSTP (K45)` and `continued (K45)`.
- **A hang after Ctrl+Z** (the `~` never comes) would mean the stop was not seen. Look for `[shell] job N stopped` in the log: missing, the `JOB` wait did not wake; present, the prompt was not given back.

**By hand, any boot with the test disk:**
1. **A pipeline.** Type `forever sleep | wc`, then Ctrl+Z: `[N]+ stopped  forever sleep | wc` (both stopped). `kill %%` ends both: `[N] killed  ...` at the next prompt.
2. **A job ending while another is stopped** (the coordinator's detail 2). Run `forever sleep`, press Ctrl+Z, then type `write a b &`. The next prompt says `[M] done  write a b`; `jobs` shows only the stopped one.
3. **`exit` with stopped jobs.** In a second terminal (`terminal`), type `forever sleep`, Ctrl+Z, then `exit`: `exit: there are stopped jobs (jobs, fg, kill) - exit again ends them`, and the shell stays. Type `exit` again: `[shell] exit: ending stopped job N`, and the terminal closes. The kernel's log shows `forever` ended.
4. **Inside `$(...)`.** Type `echo $(forever sleep)`, then Ctrl+Z: `Ctrl+Z: a command inside $(...) or before a | cannot be stopped - it goes on; Ctrl+C ends it`. Ctrl+C ends it.
5. **`wait` with a stopped job:** after step 1's Ctrl+Z, `wait` returns at once.
6. **AArch64** (`aarch64-test`'s disk): step 1 and `fg`/`bg` as above.
