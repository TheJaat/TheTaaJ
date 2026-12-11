# Jobs in scripts, as at the keyboard (shell-4b, J84)

*Journal entry #NNN · MaK-WSL/desktop, 2026-12-08, the user's overnight order ("complete all the smaller gaps"): J84, `&` and job control in scripts as at the keyboard.*

*Branch `shell-4b`: `shell-4`, written on top of `desktop-3`, again on main - ready-check takes one journal entry a branch. `shell-4` is left as it was, not queued.*

## What was missing

J82 (entry 339) made the keyboard's shell and libc's `sh` read one language (`libc/src/sh.rs`). At the keyboard, `&` starts a job, and `jobs`, `wait` and `kill N` are the shell's own commands. In a script - `sh FILE`, `sh -c`, `system()`, make's recipes - `&` was refused before anything ran: "running a command in the background, &, is not in this shell yet". `$!` was always empty, and `wait` and `jobs` were not commands at all.

## What was done

- **`sh` runs `&`** (`libc/src/sh_system.rs`, `background`). A pipeline is started as `pipeline` starts it, and not waited for. A list or a builtin is run by a copy of `sh`, as before at the keyboard. Its input is `/dev/null` unless it is redirected: POSIX's rule for a shell without job control, so that a job does not take the script's own input. If there is no `/dev/null`, the job keeps the script's input rather than not starting. Nothing is printed: a script's shell says no job numbers.
- **`$!`** is the last process started with `&` (`System::last_background`).
- **`wait`**, a regular builtin:
  - with no operands, it waits for every job and its status is 0;
  - with operands - a process number or `%N` - it waits for each, and its status is the last one's;
  - an operand that is not a job of this shell (never started here, or already waited for) gives 127, as POSIX says;
  - for a pipeline's job, `%N` gives its last process's status, and a process number gives that process's.
- **`jobs`**, a regular builtin: `[N] Running TEXT`, `[N] Done TEXT` or `[N] Done(STATUS) TEXT`. A finished job is shown once, then forgotten. It looks without waiting (`waitpid` with WNOHANG).
- **The keyboard's shell is unchanged.** `wait` and `jobs` are regular builtins, so its own commands of those names (`System::owns`) come first, with their job numbers and messages. A host test checks this. Its `$!` stays empty: its jobs are its own.
- **wordexp's shell** (no list of its own) still refuses `&`.

## Bugs

**pipe-test.sh still expected `&` to be refused** (the night test of
2026-12-08).
- Evidence: `pipe64-test` and `aarch64-pipe-test` failed on the first try and
  on the retry, both with "FAIL: sh did not refuse &". Their "missing" part
  typed `sh -c 'a &'` and checked for "sh: running a command in the
  background, &, is not in this shell yet" and exit code 2.
- Cause: the check was written when `sh` had no jobs. This branch made `&`
  work, so the refusal it looked for no longer comes. The queue-check before
  queueing ran only boot64-test and aarch64-test: `tools/touched-parts.py`
  did not know that the pipe tests run `sh` (fixed with it: the night-checks
  fix of the same day).
- Fix: that part is now "background" and checks that `&` works: it types
  `sh -c 'echo bg & wait $!; echo waited $?'` and expects `bg`, `waited 0`
  and exit code 0.
- Proof: boot64-test, which passed in the same night test, types the same
  kind of line on the real system (`echo a > j1 & j=$!; ... wait $j; echo
  waited $?`) and sees `waited 0`. The two pipe tests themselves run again in
  the next night test (the user's rule: test at night).

## What is left

- **No `fg`, `bg`, Ctrl+Z or process groups.** There is no stopping of processes (K45's), at the keyboard or in a script.
- **`kill %N` in a script:** `kill` is the keyboard shell's own command, and libc's `kill()` takes a process number, so a script can say `kill $!` through a program only once there is a `kill` program on the disk.
- **A job still running when the script ends** goes on running, unwaited, as in other shells.

## Testing note

- `rustc --edition 2021 --test libc/src/sh.rs -o sh-test && ./sh-test` (as `make libc-test` runs it): 49 tests, among them `wait_jobs_and_the_last_jobs_number_are_the_systems` and `background_lists_are_started_and_not_waited_for`.
- `make boot64-test` (and the AArch64 and UEFI boots, which type the same keys where the disk has `/bin/sh`) types:

      sh -c 'echo a > j1 & j=$!; false & wait $j; echo waited $?; wait $!; echo bgstatus $?; wait 99999; echo unknown $?; wait; jobs; echo jobs $(cat j1)'

  and expects `waited 0`, `bgstatus 1`, `unknown 127` and `jobs a`, each at the start of a line. `jobs` printed nothing: every job had been waited for.
