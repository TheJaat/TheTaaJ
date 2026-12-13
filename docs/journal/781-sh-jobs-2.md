# A script's jobs, the rest of J84 (sh-jobs-2)

*Journal entry #781 · sh-jobs-2, on branch `sh-jobs-2` from `night-b8` (and night-b8's d9ccc79ad merged in), in both repositories. Written on TheJat-WSL, 2026-12-12. It builds on MaK-WSL's shell-4b (2026-12-09), which gave sh `&`, `$!`, `wait` and `jobs`.*

## Why

J84 asks for "`&` and job control in scripts as at the keyboard". shell-4b did the core: a script's `&`, `$!`, `wait` with no operands or with process numbers and `%N`, `jobs`, and a job's input from /dev/null. A comparison against what scripts need (the coordinator's list) found these missing:
- `kill`;
- `wait -n`;
- the other job specs;
- reaping between commands;
- a trapped signal ending a `wait`;
- `set -m`.

This branch adds them inside shell-4b's design. The jobs stay in `sh_system.rs`'s `Background` list, the language asks through `System` methods with defaults, and shell-4b's behaviour and output are unchanged (its `jobs` lines, its 127 for an unknown process, its job numbers).

(A first try, sh-jobs-1, was made without knowing of shell-4b. It was stopped, never pushed, and this branch replaces it. Its boot test was kept and adapted.)

## What it adds, with POSIX's word for each

All references are to POSIX.1-2024, XCU (Shell and Utilities).

- **`kill`** (XCU *kill*): `kill [-s SIGNAL | -SIGNAL] OPERAND...` and `kill -l [STATUS]`. An operand is a process number or a job; for a job, every process of it that has not ended. SIGTERM is the default. Status 1 if a signal could not be sent, 2 for a usage error. The options are read in `sh.rs`, which has the signal names; `System::kill_jobs` finds the operands. A process number below 1 is refused: there are no process groups.
- **Job specs** (XBD's *job ID*, as XCU 2.12 and *jobs* use them): `%%`, `%+` and `%` are the current job (the newest), `%-` is the previous one, `%TEXT` is the job whose line starts with TEXT, and `%?TEXT` the one whose line contains it. These are added beside shell-4b's `%N`, for both `wait` and `kill`. A text that fits two jobs is refused, as the keyboard's K45 refuses it. An unknown `%N` still gives 127, as before.
- **`wait -n`** (bash's, not POSIX's): waits until the next of the named jobs, or of all of them, ends. A job that has already ended counts. Returns its status, and the job is forgotten; 127 if there is none.
- **A trapped signal ends `wait`** (XCU 2.11, *Signals and Error Handling*: "the reception of a signal for which a trap has been set shall cause the wait utility to return immediately with an exit status >128, immediately after which the trap associated with that signal shall be taken"). `wait` returns 128 + N, the trap runs before the next command, and the job is kept, to be waited for again. shell-4b's `wait` waited in `reap`, a waitpid that restarts after a signal, so a trap waited for the job to end.
- **Reaped between commands** (XCU 2.9.3, *Asynchronous Lists*, and *wait*'s "known process IDs"). Before each command, every job's processes that have ended are reaped without waiting (WNOHANG), and their statuses are kept for `wait` and `jobs`. Before this, an ended job stayed a process nobody had waited for until the script's `wait` or `jobs`.
- **`set -m`** (XCU *set*, `-m`): accepted by a script's shell, and `$-` then shows `m`. Here it means only that a job keeps the script's standard input rather than /dev/null (XCU 2.9.3: /dev/null "if job control is disabled"). There are no process groups or terminal control in a script's shell. The keyboard's shell does not take it (`System::job_control`'s default), as before. `set -o` does not list it, so its output is as it was.

## Design decisions

- **Inside shell-4b's design.** The job list, its numbers and its `jobs` lines stay in `sh_system.rs`. The language gains three `System` methods with defaults (`reap_jobs`, `kill_jobs`, `job_control`); `wait -n` and the job specs go into `wait_jobs`' operands, which it already received.
- **How `wait` notices a trap.** A script's traps are already caught by sh_system's own handler, which sets a bit in `CAUGHT`. The run of traps after each command clears those bits. `wait` waits on its jobs' process handles with `object_wait_for_or_signal_ns`, which a signal ends, and looks at `CAUGHT` before each wait. A bit set means it returns 128 + N, and the trap then runs.
- **No lost wake-up.**
  - **A job that ends just before the wait:** a process's handle stays ready once it has ended, so the wait returns at once.
  - **A signal between the look at `CAUGHT` and the wait:** the kernel ends a wait only for a signal that comes during it, so this window would otherwise last until the 1 s step (`WAIT_STEP_NS`). The fix is a self-pipe made of a kernel channel. The first `trap` makes a channel, and the handler sends one byte on it as well as setting its bit; a full channel (QueueFull) is already ready. `wait` takes every byte and only then reads `CAUGHT`, and it puts the channel's other end in its wait beside the jobs' handles. A signal after the read leaves its byte, so the wait returns at once. The handler uses the raw channel, not a pipe descriptor, because libc's descriptor table takes a lock a handler must not take (wake-lost-1, entry 465, fixed one such deadlock).
  - **The 1 s step stays as a safety net only:** for a channel that could not be made, or the end of a process past the most one wait takes (`WAIT_HANDLES_MAX`, 256, less the channel).
- **`$!` is libc's number.** libc numbers its children itself (`spawn::adopt`), so `$!` is not the number /proc uses. The boot test counts processes in /proc by name and state instead.

## Bugs

1. **The boot test's `%1`.** shell-4b does not count job numbers from 1 again after a job is forgotten, so the 26th job was `[26]`. My script's `kill %1` named no job, and the `wait` after it waited for ever for a job nobody had killed. The script now reads the number from `jobs`' own line, and uses `%%`.
2. **The pretend system** logged its reaps where shell-4b's test compares what was asked, which broke that test. They are counted separately now.
3. **My own unsafe-check fix did not compile.** `make unsafe-check` (the coordinator asked for it before the push) found two SAFETY comments of libc's not on the line above their unsafe block: descriptors.rs's `handler_ran` and quota.rs's Q_GETQUOTA write. Both were already on night-b8 and night-b19. In fixing descriptors.rs I made the closure a block that began a statement with `unsafe { ... } != before`, which Rust reads as a statement of its own. My check of unsafe-check's output looked only for its "missing a safety comment" lines, so the compile error went by until the boot tests' build stopped on it. Fixed with a binding, and unsafe-check's whole output read since: libc and user are clean. (The kernel's part stops on RISC-V programs not built in this tree.)
4. **The first gap test could not send its signal.** It had a subshell send the INT to its parent sh while the parent's `wait` slept in a test gap. TheTaaJ refuses that ("sh: kill: 110: not permitted": a child may not signal its parent), so the parent waited for ever and the test timed out. Now sh sends the signal to itself, from inside the gap (`TAAJ_SH_WAIT_GAP_SIGNAL`). That is also the exact window, with no timing involved.

## How I checked it

- **`make libc-test`:** sh.rs's host tests, 63, 2 new. One covers `kill`'s options and errors (each signal and operand handed to the system, usage errors sending nothing, a system with no jobs). The other covers reaping before each list and `set -m` taken or refused. All of shell-4b's pass unchanged.
- **jobs64-test and aarch64-jobs-test**, new (`tools/jobs-test.sh`, `tools/jobs-script.sh`, in TEST64_PARTS). sh runs a script typed at the keyboard. It checks:
  - 20 background jobs, `( exit N ) &`, each waited for by its `$!`, newest first, each with its own status; waiting for one again gives 127;
  - `wait` with no operands gives 0, and nothing is listed after;
  - a background pipeline (`echo one two | cat > piped.txt &`);
  - a job's input is empty: `cat > input.txt &` gets nothing (from the terminal, it would wait for keys);
  - `jobs` lists the running job as `[N] Running forever sleep`;
  - `kill %N` gives 143 and `kill -s KILL` 137;
  - `kill -INT $$` runs the INT trap, and the job runs on;
  - **a trapped signal ending `wait`:** the test types Ctrl+C at the keyboard while sh is in `wait` for a job that never ends. The keyboard's shell sends sh SIGINT, `wait` returns 130, the trap runs, and the job is still running;
  - **jobs ending during their wait:** 10 times `forever for 20 &` (200 ms), then `wait $!`, timed by /proc/uptime. Each wait ended within 0.9 s ("0 woken late"); a lost wake-up would have shown as a wait lasting until the 1 s step;
  - **a signal between `wait`'s look and its wait** (`tools/jobs-gap.sh`, run as `TAAJ_SH_WAIT_GAP_SIGNAL=2 sh gap.sh`): with that variable set, sh's first wait step sends sh the INT itself, once, after reading `CAUGHT` and before waiting. With the variable unset, nothing changes. `wait` for a job that never ends must return 130 in under 0.1 s, timed by /proc/uptime, and the trap must run. A negative check was run: with the channel left out of the wait, the same test failed, the wait taking 100 hundredths (the whole step);
  - nothing is left behind: as many sh, cat and forever processes in /proc as "ended" as before the first job (0 and 0). First, /proc is seen to list the running sh and its job, so the count has something to find. A negative check (a job deliberately left unreaped) was not run;
  - the EXIT trap runs, and sh exits with 0.
- **pipe64-test and aarch64-pipe-test**, with TheKernel's sh-jobs-2: shell-4b's background step unchanged, plus a step beside it, `false & wait $!; echo waited $?`, which must say `waited 1`.
- **boot64-test and aarch64-test**, which every branch runs.

The results on a6aa53fe1, which has night-b8's d9ccc79ad merged in:

- **Passed:** libc-test (63 sh host tests), jobs64-test, aarch64-jobs-test, pipe64-test, aarch64-pipe-test, smp64-test and aarch64-test.
- **The jobs tests, on both CPUs**, said every line above, including "a trapped INT ended wait: 130", "10 jobs ended during their wait, 0 woken late" and "0 ended processes left behind (0, 0 before)".
- **`make unsafe-check`** is clean for libc and the user programs. Its kernel part stops here only because the RISC-V programs are not built in this tree.
- **boot64-test** ran normally once d9ccc79ad was merged; an earlier check by hand from its serial log was not needed in the end. It passed everything (464 library checks) but one line of EXPECT_SH1, `^-c  bytes\s*$`: the note beside wc's `-c` in a Tab listing. The log has "[shell] Tab listed 3 names, 3 with what they do: -c -l -w", but the notes themselves are drawn on the screen only. The check is shell-9's, and plain origin/night-b8 (d9ccc79ad, the kernel at 79a97b2) fails it the same way, so it is not this branch's. It is reported to MaK-WSL.

After the wake-up channel (65a304b54), all of these were run again:

- **Passed:** libc-test, jobs64-test, aarch64-jobs-test, pipe64-test, aarch64-pipe-test, smp64-test and aarch64-test.
- **The gap case:** the wait returned 130 after 0 hundredths on the PC and 1 on AArch64, with the trap run.
- **`make unsafe-check`:** libc and user clean, as before.
- **boot64-test:** the first run stalled in the keyboard's shell after `cat long` (the next typed line never ran). That is the keyboard's shell and terminal, which this change does not touch. The rerun failed only night-b8's `-c  bytes` line, as above.

## Not done

- **The keyboard's `wait`, `jobs` and `kill`** are K45's (MaK-WSL's `shell.rs`) and differ from a script's:
  - its `wait` waits for every job and has no operands or status;
  - its `kill N` means job N, where a script's means process N;
  - its `jobs` lines are `[N]+ running  TEXT`.

  The language's builtins come after the keyboard's own commands, so nothing changed there. Making them one is MaK-WSL's to decide.
- **`jobs -l` and `jobs -p`** are not added: shell-4b's `list_jobs` takes no options.
- **Real job control in scripts** (process groups, `fg`, `bg`, stopping) is not there: `set -m` only keeps a job's input.
- **A `wait` on more than 255 processes** waits on the first 255 and the channel. A later process's end is seen at the next 1 s step, not at once.

## Testing note

On night-b8, boot64-test's `cexec` check passes. On a base without cexec-path-1 it would fail (MaK-WSL's j57-5, fixed by cexec-path-1). boot64's `-c  bytes` line fails on night-b8 itself (see How I checked it).
