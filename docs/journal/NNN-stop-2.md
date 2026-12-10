# At the session's end, SIGTERM reaches what the shell started (stop-2)

*MaK-WSL/desktop, 2026-12-10. Stacked on `term-6` (which is on `stop-1`). Closes stop-1's gap; the coordinator asked for it.*

## Why

stop-1 made init stop the services with SIGTERM, then SIGKILL after a grace (3 s each, 10 s in all at shutdown). The shell is a service, but the programs it starts are not. Before this branch:

- A shell with no TERM trap was killed by the kernel at once (an uncaught TERM). Its jobs, and the terminals, tabs and panes it had opened with their shells, never heard of the shutdown. They were simply gone when the machine switched off.
- With `trap '...; exit' TERM`, the trap ran, but its `exit` did not end the first terminal's shell. `run_typed` said "exit: this is the first terminal's shell - it stays", because init would only start it again. So init's grace ran out and the shell was killed (bug 1).
- A shell idle at its prompt never ran a TERM trap at all: its wait went on through the signal (bug 2).

## What it is

The microkernel way: init holds no handle to the programs the shell started, and gets no new power to signal them. Each parent ends its own children, whose handles only it holds: init the shell, the shell its jobs and the shells it opened, those shells theirs.

- **The shell always catches SIGTERM** (`signals::ALWAYS`, `signals::start` at the shell's start). `trap` still decides what the user sees:
  - `trapped(TERM)` is true only after `trap CMD TERM`;
  - `take` leaves an untrapped TERM for `signals::ending()`;
  - `trap '' TERM` still ignores it, and the kernel is told so.
- **`end_children`**, the session's end:
  - SIGTERM to every running program of every job, and to every extra terminal and pane shell this shell opened (`terminals`);
  - then up to `CHILD_GRACE` (2 s, under init's 3) for them to end, the jobs' output still taken so that none is stuck on a full channel;
  - then SIGKILL for the rest, and one log line: `[shell] the session ends: SIGTERM to N programs it started, M still running after T ms and killed`.
  - A pane's or terminal's shell gets the SIGTERM at the same time and does the same for its own children, so the tree ends together, within the parent's 2 s.
- **Where the session ends on TERM:**
  - **At the prompt, no trap:** `[shell] SIGTERM: the session ends`, then `end_children`, the history saved, the EXIT trap, exit code 143.
  - **At the prompt, a trap:** it runs now. If it exits, `end_children` and the end follow.
  - **After a command** (`poweroff` among them), a trap that exits: `run_typed` now ends the first terminal's shell too once TERM has come (`signals::term_came`), with `end_children` first.
  - **While a foreground job runs, no trap:** that job gets SIGTERM at once (`[shell] SIGTERM: to the foreground job too`), and SIGKILL `CHILD_GRACE` later if it still runs. Then the prompt path above.
  - **`wait`** ends, and the prompt path above follows.
- **`attend`, the shell's one wait,** now uses `object_wait_or_signal`, so a caught signal ends the wait (bug 2). At the prompt, a pending trap or an untrapped TERM returns `Err(Interrupted)` to the main loop. `stty raw` and `read` at the keyboard stop on it too, as a POSIX `read` builtin does when a trapped signal comes.
- `hang_up_jobs` (stop-1) is now `signal_jobs` with SIGHUP.
- `docs/using-taaj.md`: the shell paragraph says what a program of the user's gets at shutdown.

**Not changed:** init.rs; libc's sh files (TheJat-WSL's); servicefile; the kernel.

## Bugs

### 1. A TERM trap's `exit` did not end the first terminal's shell (stop-1's pc-off check would have failed)

- **Evidence.** In `run_typed`, `language.take_exit()` on a shell that is not `extra` only says "exit: this is the first terminal's shell - it stays". power-test's pc-off types `trap 'write termsaved on-term; exit' TERM`, then `poweroff`, and checks `[init] shell ended on SIGTERM`. That run was left for the night under the day rule and has not run yet: found by reading the code, before any boot.
- **Cause.** The rule "the first terminal's shell stays" is right for an `exit` typed at the keyboard (init would only start it again). It is wrong after SIGTERM, when init is stopping the shell for good.
- **Fix.** `if shell.extra || signals::term_came()` ends the shell, after `end_children`.
- **Proof (for the night).** power-test's pc-off: `[init] shell ended on SIGTERM` (stop-1's check), and the new `the session ends: SIGTERM to 1 programs ...`.

### 2. SIGTERM at an idle prompt did not wake the shell

- **Evidence.** `attend` waited with `taaj::object_wait`, which goes through `restarting`: a wait ended by a caught signal (`Interrupted`) is simply made again. A trap set for TERM would run only after the next key. With TERM now always caught, an idle shell would not have reacted at all, and init would have killed it after 3 s.
- **Cause.** `restarting` is right for most waits (SA_RESTART). The shell's main wait has to see signals.
- **Fix.** `taaj::object_wait_or_signal` in `attend`, and checks at the top of its loop.
- **Proof (for the night).** power-test's pc-button: the shell, idle with no trap, logs `[shell] SIGTERM: the session ends`, and init logs `shell ended on SIGTERM`.

## How I checked it

- `shell` builds for x86_64 and AArch64 (`cargo build --release`).
- **Boot tests: for the night** (the user's rule: no boot tests by day):
  - `power-test` (x86_64):
    - pc-off now also starts `forever sleep &`, and checks `the session ends: SIGTERM to 1 programs it started, 0 still running ...` and `"forever" ended by signal 15 (SIGTERM)`;
    - pc-button checks the untrapped idle path (two lines above);
  - `gui64-test` and `aarch64-gui-test`: stop-1's hang-up checks and the panes' `exit`, on the changed `attend`;
  - `boot64-test`: jobs, `wait`, Ctrl+C, `read`;
  - `aarch64-test`.

## Not done

- **A deep tree's last level.** Each shell's 2 s start when it gets SIGTERM, which is about the same moment for every level. A shell that ends just after its parent's 2 s is killed by the parent before it has killed its own stragglers. Those stragglers have had SIGTERM, but no SIGKILL, and the machine switches off over them. This is only reached with programs that ignore TERM, at the second level of panes.
- **A grace per program** (as `stop after SECONDS` would give services): not asked for.

## For the coordinator

- The shutdown gap is closed without new kernel calls or init changes: each parent signals its own children.
- Track D (init.rs) and Track E: untouched. TheJat-WSL's files: untouched.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `shell` builds for x86_64 and AArch64 (`cargo build --release`).
- **Boot tests: for the night** (the user's rule: no boot tests by day):
  - `power-test` (x86_64):
    - pc-off now also starts `forever sleep &`, and checks `the session ends: SIGTERM to 1 programs it started, 0 still running ...` and `"forever" ended by signal 15 (SIGTERM)`;
    - pc-button checks the untrapped idle path (two lines above);
  - `gui64-test` and `aarch64-gui-test`: stop-1's hang-up checks and the panes' `exit`, on the changed `attend`;
  - `boot64-test`: jobs, `wait`, Ctrl+C, `read`;
  - `aarch64-test`.
