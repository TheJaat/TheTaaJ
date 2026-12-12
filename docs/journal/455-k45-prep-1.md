# Job control, first part: job specs, `fg`, and Ctrl+Z sent (k45-prep-1)

*MaK-WSL/sched (Track B), 2026-12-11. K45's first part, on `j57-6`, so it waits only for J57 to merge. TheKernel is unchanged (at `j57-6`).*

## Why

K45 is job control: process groups, Ctrl+Z, `fg`, `bg`, SIGTSTP and SIGCONT. It waited for J57 (exec) and J85 (terminal modes). J85's modes are merged (entry 203: `abi::display::MODE`, ISIG as `MODE_SIGNALS`), and J57 is on `j57-1` to `-6`. The coordinator asked for the parts that need no more than that, stacked on J57, before the kernel half.

Searched first (`git log --all` for K45, "job control" and SIGTSTP; every branch's `docs/items`). Nothing was built on any branch. The only earlier word is `desktop-rest`'s note (0741e7f85): what K45 waits for.

**What the kernel cannot do yet** decides what this step is:
- It cannot hold a process stopped. SIGSTOP, SIGTSTP, SIGTTIN and SIGTTOU are in `abi::signal::IGNORED_BY_DEFAULT`, with the comment "SIGSTOP and its kin would stop a process, which no process here can be".
- No wait is told that a process stopped.

So this step does everything around stopping, and leaves stopping itself to the kernel half. It also says so wherever the user meets it.

## What it is

### Job specs (`lineedit::jobs`, host-tested)

Jobs are named as POSIX's shell names them (2.12, "Job Control"):
- `%N` and `N`;
- `%%`, `%+` and `%` for the current job, `%-` for the previous;
- `%TEXT` for the job whose line starts with TEXT, `%?TEXT` for the one whose line has TEXT in it.

A name that fits two jobs is refused, as bash refuses it: guessing could end the wrong one.

The current job is the newest background job, and the previous is the one before it. A Unix shell also makes a job just stopped by Ctrl+Z current. Nothing stops yet, so here the current job is the newest.

The module has four parts:
- `parse` reads a spec.
- `find` names the job.
- `for_foreground` is `fg`'s choice: never a job that is over.
- `signal_targets` gives which of the foreground job's programs a signal key reaches: those still running, and none when there is no foreground job.

### The shell

- **`fg [JOB]`**
  - A background job becomes the foreground job again. The shell waits for it, Ctrl+C reaches it, and how it ended is said as for any command.
  - It does not hand the keyboard back. A program started with `&` was given no input, and a running program cannot be given a new one. That is J57's other half, the keyboard handed on, and it is not built.
  - When the wait ends, by the job's end or by a failed wait, no job is left in the foreground (the coordinator's condition (c)):
    - `attend` takes the job out when it is over;
    - `fg` gives it up itself when the wait fails, as `wait_for` does;
    - a job that is already over is not taken (`for_foreground`), and its end is told at the next prompt.
- **`bg`** says there is nothing to continue: every background job is running.
- **`jobs`** marks the current job `+` and the previous `-` (`[3]+ running  forever yield`).
- **`kill`** takes a job spec. A plain number that is not there still says `kill: no job 9 (see jobs)`, as before.
- **`help`** (the `& jobs fg bg kill wait` entry), the shell's header comment and `using-taaj.md` say plainly that **Ctrl+Z stops nothing yet** (the coordinator's condition (b)).

### Ctrl+Z (the line discipline and the shell)

- `input::discipline`, used by `term` and `serial`: under ISIG (`MODE_SIGNALS`), Ctrl+Z is a signal key as Ctrl+C is. It is sent alone, the line typed so far is dropped, and `^Z` is shown. That is POSIX's VSUSP. Without ISIG it is an ordinary key.
- The shell, while it waits for a foreground job, sends SIGTSTP to that job's running programs and nothing else (the coordinator's condition (a)):
  - not itself, not init, and not a background job: it sends only to the foreground job's own process handles;
  - at its prompt, Ctrl+Z is a key the line editor ignores (host-tested): no signal;
  - during `wait` there is no foreground job: nothing.

  It logs `[shell] ctrl+z: SIGTSTP to N program(s); nothing stops yet (K45)` and tells the user: "Ctrl+Z: nothing is stopped yet (that comes with K45) - it goes on; Ctrl+C ends it".
- SIGTSTP is ignored by default, so a program that does not catch it goes on. One that catches it gets it. The shell names the number (20) itself: `abi::signal` has it only in its table of names, and adding a constant there would be a kernel change for one line.

### The boot test (written, not run: the night's)

`make`'s keys for the jobs part of the boot test, after `kill 9`:

```
forever sleep &
jobs
fg %%          (see "fg: job") ctrl-z (see "nothing stops yet") ctrl-c ~
fg
bg
kill %?zz
```

`EXPECT_JOBS` now looks for these lines:
- the job's number, and `[N]+ running  forever sleep`;
- `fg`'s two log lines and the Ctrl+Z log line;
- `Ctrl+Z: nothing is stopped yet`;
- `fg: no current job`, `bg: nothing to continue` and `kill: no such job`.

The `jobs` lines already in the test now carry their marks: `[2]- running`, `[3]+ running`.

## Bugs

None found in this step. One risk was avoided: before this step, Ctrl+Z typed while a program ran was kept as a key and handed to the shell's next line. Now it is taken out (as Ctrl+C is) and never reaches a line.

## How I checked it

- `cargo test` in `lineedit/`: 25 pass. The new ones:
  - `jobs::tests`: specs read as POSIX writes them; the current and previous jobs; names that fit one job, several or none; `fg_never_takes_a_job_that_is_over`; `a_signal_key_reaches_only_running_foreground_programs`; every problem said;
  - `ctrl_z_at_the_prompt_changes_nothing`.
- `cargo test` in `input/`: 80 pass, among them `ctrl_z_is_a_signal_key_under_signals_only`.
- `shell`, `term` and `serial` build for x86-64 and AArch64 with no warnings.
- `tools/lanes-check.py` passes.
- **Not booted:** the boot test's new lines are for the night.

## Not done (K45's kernel half, the next step)

- **A process held stopped:**
  - SIGSTOP and SIGTSTP (when not caught) stop every thread of the process at its return to the program (the debugger's `checkpoint` is the model);
  - SIGCONT lets them go;
  - `process_wait` is told of a stop, so that the shell can say `[1]+ stopped` and make it the current job.
- **Then the shell's half of it:** a job stopped by Ctrl+Z goes to the background, stopped; `bg` sends SIGCONT; `fg` sends SIGCONT and waits.
- **Process groups** (K44's rest), so that one signal reaches a whole pipeline. The shell sends to each program's handle, which does the same for the programs it started. Track A's `sched-20` gives each job a scheduler group. That is a different thing (the CPU's share), but its job boundary is the same, and the two should meet.
- **The keyboard handed back by `fg`:** J57's other half.

## For the coordinator

- Merge after `j57-6` (it is on it). TheKernel: no change.
- **Touches other tracks' files:** `input/src/discipline.rs` (the terminal's and the serial console's line discipline: Ctrl+Z added beside Ctrl+C) and `Makefile`'s jobs keys and `EXPECT_JOBS`.
- **With Track A's `sched-20`:**
  - `shell.rs` is changed in the dispatch of the shell's own commands, `list_jobs`, `attend`'s key arms and new functions after `list_jobs`, not in `run_commands`, where `sched-20` gives each job its group. The two should merge without a conflict (not tried).
  - A job moved by `fg` keeps the group it was started in.

## Testing note

- `cargo test` in `lineedit/`: 25 pass (`jobs::tests`: job specs, the current and previous jobs, `fg` never taking a job that is over, signal keys reaching only the foreground job's running programs; Ctrl+Z at the prompt changing nothing). `cargo test` in `input/`: 80 pass (Ctrl+Z a signal key under ISIG only). `shell`, `term` and `serial` build for both CPUs.
- Boot tests for the night: `boot64-test` and `aarch64-test` (the jobs part: `fg %%`, Ctrl+Z said not to stop, Ctrl+C ending the job, `fg`, `bg`, `kill %?zz`; the `jobs` marks), `gui64-test` (the terminal's discipline).
