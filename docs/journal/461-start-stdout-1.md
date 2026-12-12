# A program started by debug or debugserver prints where it should (start-stdout-1)

*Journal entry #461 · start-stdout-1, written on TheJat-WSL, 2026-12-10: the open bug of debug-server-1's entry (bug 1). Stacked on debug-server-1, so that its test can show the fix.*

## Why

In debugserver64-test's first run, the debugged program printed `debugee: 36` with `printf`, and the line was nowhere in the log. gdb saw the program right, and it ended with the right code. A program started through `taaj::start` - as `debug` and `debugserver` start the programs they debug - seemed to print into nothing.

## The cause

A program's standard output is a channel. What the program sends on it is the same message either way: `stream::DATA` is the same byte as `display::TEXT`, so the screen shows a stream's text as it is. But whoever starts a program also says, with the startup flag `SCREEN`, whether that channel is the screen. The program's runtime (`taaj::write`; libc's descriptor 1 calls it) does two things differently for a screen:
- it copies what it shows there to the kernel's log, which the serial line shows and every boot test reads;
- it gives up on a screen that has stopped, where on a file or a pipe it waits.

The shell sets `SCREEN` for a program whose output is the screen. `taaj::start` never did. `debug` and `debugserver`, run from the shell, hand their own output - the screen - to the program they start, and the program was not told it was the screen. So what it printed went to the screen, and never to the log: not to the serial line, not to the test.

Standard error had the opposite fault. `taaj::start` handed on no standard error at all, so a started program's complaints went to the kernel's log only (as for a service), and never to the screen.

Neither is in a MaK-WSL file: `init` passes `SCREEN` and `STDERR` on as asked (`Run`'s flags), and libc's descriptors 1 and 2 are the runtime's standard output and error.

## What it is

- **`taaj::start::Given`** has two more fields:
  - `screen`: the output is the screen, so `start` sets `startup::SCREEN`;
  - `error`: a channel for standard error, handed on as `startup::STDERR`.
- **`Given::inherited()`** copies this program's own output and standard error for the program it starts, and says whether the output is the screen.
- **`debug` and `debugserver`** use it. Before, each made the copy of its output itself and left the rest out.
- **`logcheck` and `ipcbench`**, which start programs with channels of their own (not the screen), get the new fields' defaults: unchanged.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the fix is | `taaj::start` and its two debugging callers (the `user` crate) | libc - guessing from the channel whether it is a screen: a program must not have to know (`output_is_screen`'s own comment); the starter knows, and says so |
| `screen` on `Given` | A field the caller sets, with `Given::inherited` for the common case | `start` working it out from the handle: a handle does not say what is at its other end; only the one who got it from the shell knows |
| Standard error | Handed on, the starter's own | As before, the log only: a program run by `debug` is run for someone watching the screen |

## Bugs

### 1. A program started through `taaj::start` printed to the screen but not to the log (fixed)

- **Evidence.**
  - debugserver64-test's first run (debug-server-1, bug 1): `debugee: 36` missing from the log, though the program ran to its exit code 7.
  - Then, reading the code: `taaj::start` sets `STDOUT` and `STDIN`, never `SCREEN` or `STDERR` (`user/src/start.rs`); the shell sets `SCREEN` when the output is the screen (`shell.rs`, the `flags` of a run); `taaj::write` copies to the log only when `output_is_screen()`.
- **Cause.** As above: the starter's screen handed on without its `SCREEN` flag.
- **Fix.** `Given::screen` and `Given::error`, set by `Given::inherited()` in `debug` and `debugserver`.
- **Proof.** debugserver64-test now runs the program three ways - under `debug`, under `debugserver`, and from the shell - and the program prints three ways: `printf`, `write(1, ...)` and `fputs` to standard error. Every line must be in the log three times. See the testing note.

## How I checked it

- **A host test** was not possible: the `user` crate builds only for TheTaaJ (no host tests; its tests are the boot tests). What changed is which flags `start` sets.
- **debugserver64-test**, extended:
  - `debug debugee`, then `quit`: the program, started by `debug`, prints its three lines;
  - `debugserver ...` with the host's gdb, as before: main's line, step, n = 6, result = 36, the backtrace, exit code 7 - and its three lines;
  - `debugee` from the shell: the same three lines, the control.
  - `debugee: 36`, `debugee: written` and `debugee: to stderr` must each be in the log at least three times.
- **debug64-test**, since `debug` changed: its session with `forever`.
- **boot64-test and aarch64-test** (touched-parts: always).

## Not done

- **Standard input** for a program `debug` starts: still none, as before (`debug` reads its own commands from it).
- **Other callers of `taaj::start`** that hand on a screen would want `Given::inherited` too. Today there are none: `logcheck` and `ipcbench` give channels of their own.

## Testing note

- `make debugserver64-test`: "debugserver64-test passed"; the log holds the program's three lines three times.
- Run on TheJat-WSL, 2026-12-10, one at a time under `/tmp/taaj-test64.lock`: debugserver64-test passed (`debugee: 36`, `debugee: written` and `debugee: to stderr` each 3 times in the log), boot64-test passed, aarch64-test "all passed", debug64-test passed.
- On TheTaaJ: `debug PROGRAM` - what the program prints is now on the serial line as well as the screen, and its errors on the screen as well as the log.
