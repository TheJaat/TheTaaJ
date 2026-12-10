# A typed line no longer lost when its program ends first (cat-stall-3, K?-cat-stall)

*Journal entry #NNN · MaK-WSL/desktop (Track B of the MaK-WSL/sched session), 2026-12-11. On `cat-stall-2`. Boot tests: for the night.*

## Why

TheJat-WSL read the exit-to-`waitpid` path end to end and found no gap (mailboxes 21-23). The coordinator pointed at the shell's `type_to` as the likely cause of K?-cat-stall:
- `type_to` took a line off `typed_ahead` before sending it;
- if the program had asked for input and then ended, the send failed;
- the line was then dropped, neither the program's nor the shell's.

## What it is

- **`lineedit::typed::hand_over`** (new, host-tested) does what `type_to` did:
  - one piece for each time the program asks;
  - Ctrl+D alone ends the input, and is used up;
  - **a piece whose send fails is put back at the front**, so it is the shell's next line, in order.
  It answers `Handed::Going`, `Ended` or `Gone`.
- **`shell.rs`'s `type_to`** is that call. Its sending is unchanged: the J85 key marker is stripped by `abi::stream::as_typed`, then the piece goes as `DATA`. It returns false for `Ended` and `Gone`, as before for Ctrl+D and a failed send.

## Bugs

### 1. A line typed while a reading program ended was lost

- **Evidence:** read from the code (`type_to`, on `main`). The new test `a_program_gone_before_its_line_leaves_the_line_for_the_shell` failed against the old order (pop, then send, then drop).
- **Cause:** a typed line taken off the queue before the send that could fail.
- **Fix:** put back on failure (`hand_over`).
- **Proof:** the three tests below.

### Is it K?-cat-stall's cause? Likely not for `cat long` itself

`cat long` never asks for input:
- `taaj::input()` asks only when read (`Input::read` sends `WANT`), and cat reads it only with no file names (`user/src/bin/cat.rs`);
- so for `cat long` the shell's feed is never `wanted`, and `type_to` never takes a line.

The stalled boots typed `cat long` and then the next line. The lost-line path needs a program that asked, so it explains a stall only if something before `cat long` asked and ended late (`read`, or a C program's stdio) and its line was the one lost. That is possible but not shown. The bug is real either way and is fixed. The evidence `cat-stall-1` and `cat-stall-2` capture ($LOG.stall) still decides K?-cat-stall: if the shell sat in its key loop with `typed_ahead` empty, a lost line was the cause.

## How I checked it

- `cargo test` in `lineedit/`: 21, 3 new in `typed::tests`:
  - one piece each time it asks, nothing when not asked;
  - Ctrl+D ends the input, and the rest is kept;
  - a failed send keeps every line, in order.
- `shell` built for x86_64 and AArch64, with no warnings.
- Boot tests: for the night (`boot64-test`, which types `cat long` and the next line).

## Not done

- No boot test of a program that asks, then ends before its line comes: the timing cannot be held in a typed boot.

## For the coordinator

- Merge after `cat-stall-2`. TheKernel is unchanged.
- `git merge-tree` with shell-16, shell-17, sh-fixes-2 and watch-sweep-1: `shell.rs` and `lineedit` merge cleanly; only `docs/who-does-what.md` and the kernel pointer conflict, as every stacked branch does.

## Testing note

- `cargo test` in `lineedit/`: 21, 3 new in `typed::tests`:
  - one piece each time it asks, nothing when not asked;
  - Ctrl+D ends the input, and the rest is kept;
  - a failed send keeps every line, in order.
- `shell` built for x86_64 and AArch64, with no warnings.
- Boot tests: for the night (`boot64-test`, which types `cat long` and the next line).
