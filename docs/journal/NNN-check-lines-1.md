# check-lines-1: two tests find their lines when the serial log puts another one beside them

*Journal entry · TheJat-WSL, 2026-12-22. On main 3eef8ec80; TheKernel `check-lines-1` on dd10c87. A test's change only: TheKernel's kernel64/scripts/cmake-cxx-test.sh and init-hang-test.sh. Found in j115-11's test64.*

## Why

j115-11's test64 (2026-12-22) failed two tests on lines that were all there:

- **aarch64-cmake-cxx-test**, "count, built by make, did not count its words". The log says, in order:

  ```
  one: 2
  [process] 149 "mk/count" exited with code 0
  three: 1
  two: 1
  ```

  count counted right. The check joins the step's lines and looks for `one: 2 three: 1 two: 1 `, so the kernel's line about count's exit, put between count's own lines, failed it.
- **inithang64-test**, "service kill dev did not end it, once". The log says:

  ```
  dev killed[init] dev ended with code -1001 - restarting it
  ```

  The shell's "dev killed" and init's line came with no line between them. The pattern was anchored at the line's start, and so counted 0.

Both are the serial log as it is: several processes write to one serial line, and a line is not written whole. The checks must not depend on what came next to a line.

## What changed

- **cmake-cxx-test.sh:** `said NAME` is a part's lines without those that start with `[` (the system's: `[process]`, `[init]`, `[shell]`), on one line. No line of count's starts with `[`. Both checks of count's words use it, and the failure now says what was read.
- **init-hang-test.sh:** the pattern takes init's line at the line's start or right after `killed`.

## Bugs

1. **cmake-cxx-test.sh read a system line as count's.**
   - Evidence: the log above.
   - Cause: the step's lines joined as they came.
   - Fix: the system's lines left out first.
   - Proof: on that log, the old check finds nothing and the new one finds the words. With `three: 1` changed to `three: 2` in the log, the new check finds nothing (it still fails on a wrong count).
2. **init-hang-test.sh missed init's line after the shell's words.**
   - Evidence: the log above.
   - Cause: the pattern anchored at the line's start.
   - Fix: at the start, or after `killed`.
   - Proof: on that log the old pattern counts 0 and the new one 1. Every other check of the test, run on the same log, passes.

## Tests

- **On the failing logs (host):** the old checks find 0, the new ones 1; the mutant log (`three: 2`) 0; every other check of init-hang-test on that log passes.
- **Boots (TheJat-WSL, 2026-12-22, this branch on main 3eef8ec80, TheKernel dff6e5a):** `inithang64-test` passed (21:08-21:10), `cmake-cxx64-test` passed (21:10-21:13), `aarch64-cmake-cxx-test` passed (21:13-21:17).
- `bash -n` on both scripts.

## Not done

- Other tests' checks may anchor or join lines the same way. Only these two were seen to fail. A general fix would be a log with each process's lines apart (logd's, not the serial line's), which is a larger change.

## The goals

- **Reliability:** a test fails for what it tests, not for where a line came out.

## Testing note

Nothing to see by hand: the change is in two test scripts.

Automated: `make aarch64-cmake-cxx-test`, `make cmake-cxx64-test`, `make inithang64-test` (all in `make test64`).
