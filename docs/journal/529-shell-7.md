# `trap` at the keyboard on the kernel's signals (shell-7)

*Journal entry #529 · shell-7, written on MaK-WSL (Track B), 2026-12-09, in the night of heavy development the user asked for. The next step after shell-6 (J120 at the keyboard). Stacked on `shell-6` (and so on `sh-1`). libc's `sh.rs`, `sh_system.rs` and `signal.c` are not changed.*

## Why

shell-6 gave the keyboard's shell `trap` on INT only, from the Ctrl+C key, and refused every other signal: the shell had no way to be told of one. TheTaaJ does deliver signals - libc's `signal.c` catches them for C programs - but the keyboard's shell is a Rust program without libc, so a signal sent to it ended it.

## What delivery TheTaaJ has, and what the shell uses

- **The kernel** (abi `SIGNAL_SETUP`, kernel64 `signals.rs`): a program names an entry and the signals it catches and ignores. A caught signal starts a thread at the entry with the signal number and a context of every register, and `SIGNAL_RETURN` puts them back. A wait the signal cut short ends with `Interrupted`, which `taaj` makes again (`restarting`).
- **Sources of signals:**
  - `SIGNAL_SEND` to a process whose handle has the KILL right, or to the caller itself (`signal::SELF`);
  - `PROCESS_NOTIFY`: a signal when a process ends, which is how libc gets SIGCHLD;
  - `ALARM`: SIGALRM.
- **Not delivered to the keyboard's shell by anything else:**
  - SIGHUP: neither the terminal nor init sends it when a terminal's window closes. The shell sees its keys channel close, and ends, running its EXIT trap (shell-6).
  - SIGTERM: init stops programs with `process_kill` (SIGKILL), not TERM.
  - A `trap ... HUP` therefore runs only when the signal is sent with `kill`. To make the terminal's closing send HUP would need init (or the terminal, which has no handle to its shells with KILL) to send it. That is the step after this, not done here.

## What it is

- **`signals`, a module of `shell.rs`:**
  - Its entry is a few instructions, one form for x86_64 and one for AArch64, in `global_asm!`. They set the signal's bit in an atomic, `CAUGHT` (`lock bts`, or an `ldxr`/`stxr` loop), and call `SIGNAL_RETURN` with the context.
  - It touches no vector register and no stack. That is why it does not need libc's entry, which saves the vector registers in order to call C.
  - `set(signal, how)` tells the kernel the new caught and ignored masks. KILL and STOP are refused.
  - `take()` gives the lowest signal that came. `System::caught` asks it after Ctrl+C's own flag, and sh.rs runs the trap between commands.
- **`trap_signal`** now goes through `signals::set` for every signal; INT also keeps the Ctrl+C key's handling from shell-6.
- **SIGCHLD:** every program the shell starts is asked for with `process_notify(process, SIGCHLD)`, as libc asks for its children. Not caught, it is ignored by default and the kernel drops it.
- **`kill -SIGNAL TARGET`:**
  - forms: `kill -TERM %1`, `kill -s HUP $$`, `kill -15 2`;
  - a signal by name (with or without SIG, either case) or number;
  - to each running program of a job, or to the shell itself when the target is its own process number (`$$`).
  - Before, the keyboard's `kill` could only end a job.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How the shell catches | Its own entry that only sets a bit | Linking libc's `signal.c` into a no_std Rust program; or Rust code as the handler, which would need the vector registers saved (the compiler may use them) |
| CHLD for which programs | Every one started | Only background jobs: bash runs a CHLD trap for every child, and the cost is one call |
| HUP on a terminal's close | Not sent (written down above) | Sending it from the terminal: it has no handle with the KILL right to its shells. From init: a change to init's terminal handling, for the next step |

## Bugs

None found yet; the boot tests are the check (below).

## How I checked it

- `cargo build --release` of the shell for x86_64 and for AArch64 (`aarch64-unknown-none-softfloat`): the entry assembles for both.
- **Boot tests: for the night** (the user's rule, 2026-12-10: develop by day, test at night): **boot64-test and aarch64-test**, with new lines in `SH1_KEYS` and `EXPECT_SH1`:
  - `trap 'echo got term' TERM; kill -TERM $$; true` prints `got term`;
  - `trap 'echo got hup' HUP; kill -s HUP $$; true` prints `got hup`;
  - `trap 'echo got chld' CHLD; wc welcome &`, then `wait; true`, prints `got chld`;
  - `trap - TERM HUP CHLD` puts them back.

## Not done

- SIGHUP when a terminal closes, and SIGTERM from init when it stops a program (see above).
- `kill` to any process by its number: the shell holds handles only to its own jobs.

## For the coordinator

J120's keyboard part: "Built on branch shell-7 (step 2: TERM, HUP, CHLD and every catchable signal; HUP on a terminal's close needs init)".

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo build --release` of the shell for x86_64 and for AArch64 (`aarch64-unknown-none-softfloat`): the entry assembles for both.
- **Boot tests: for the night** (the user's rule, 2026-12-10: develop by day, test at night): **boot64-test and aarch64-test**, with new lines in `SH1_KEYS` and `EXPECT_SH1`:
  - `trap 'echo got term' TERM; kill -TERM $$; true` prints `got term`;
  - `trap 'echo got hup' HUP; kill -s HUP $$; true` prints `got hup`;
  - `trap 'echo got chld' CHLD; wc welcome &`, then `wait; true`, prints `got chld`;
  - `trap - TERM HUP CHLD` puts them back.
