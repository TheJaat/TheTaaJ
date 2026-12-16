# escape's children may write to the kernel's log, and must (escape-log-1)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-16. On `k13-s5-1`. The night's list, item 3, from TheJat-WSL's mail 190. The user's standing order for the night: develop, test each branch, push, no merges.*

## Bugs

1. **`escape`'s children could not say what got through.**
   - **Evidence (TheJat-WSL, mail 190):** `escape` asked init to start its children without `abi::init::LOG`. Since K111 the kernel drops `debug_write` from a program not given the log (`may_log` is false). A child says its escapes only there (`escape: ESCAPE seed N: ...`), so those lines never reached the log, and `escape-test.sh`'s grep for them could never see one. The parent's count still failed the test, so an escape would not have passed unseen; what it was would have been lost.
   - **Fix (`user/src/bin/escape.rs`):**
     - `start` passes `abi::init::LOG` on when `escape` itself may log, as the shell and `taaj::start` do.
     - A child given the word `logged` checks that it can write to the log, and ends with `NO_LOG` (9) before probing anything if it cannot. The parent counts that as odd ("could not write to the kernel's log"), so the test fails rather than losing an escape's description again.
     - Run without the log, `escape` says that what an escape was won't be said.
   - **Proof:**
     - **Control:** the old `start`, without LOG. `escape64-test` failed with "escape did not finish clean", every child "could not write to the kernel's log".
     - **With the fix:** `escape64-test` passed, 20 sandboxed programs, 797,695 probes, 0 escapes, 0 odd. `aarch64-escape-test` passed, 797,665 probes, 0 escapes, 0 odd.
     - So every child of both runs could write to the log: none ended with `NO_LOG`.

## Testing note

- Automated: `escape64-test` and `aarch64-escape-test` (Bugs above: the control without LOG fails, with the fix 0 escapes). Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
