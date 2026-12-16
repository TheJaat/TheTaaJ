# A kept package list that can't be read: settled at every start, and said (pkgboot-kept-1)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-16. On `escape-log-1`. The night's list, item 4, from TheJat-WSL's review of pkg-rollback-1 (mail 189, note 2). The user's standing order for the night: develop, test each branch, push, no merges.*

## Bugs

1. **A kept list that doesn't parse left an update neither settled nor rolled back.**
   - **Evidence (mail 189, note 2, and the control below):** `/packages/active.previous`, the set an update replaced, can be damaged, or edited by hand (pkg always writes a whole one). With such a file, `switch::at_boot` behaved like this:
     - at the first start after the update: `Trying`, an update tried with nothing it could go back to;
     - at the next: `rollback` failed on the list, so `at_boot` returned an error, with `boot.tried` left;
     - so every later start: pkgboot ended with code 1, the updated set was tried again in silence, and it was never settled.
   - **Fix (`pkg/src/switch.rs`):**
     - `at_boot` reads the kept list first. If it can't be read, the markers are let go and it returns a new `Boot::KeptUnreadable(why)`: nothing tried, nothing rolled back, the set in use left.
     - `pkgboot` says at every start: `[pkgboot] WARNING: the set kept to go back to cannot be read (...): an update can no longer be rolled back, automatically or by pkg rollback. The set in use stays. pkg confirm lets the kept set go`.
     - `pkg confirm` already let an unreadable kept set go. After it, the next start is `Settled`.
   - **Why settle, not refuse:** the set in use is the one that is there. Refusing to start, or erroring at every start, helps nobody. Saying it at every start keeps it from being missed, and the kept file is left as it is (evidence, and `pkg confirm` is the user's way out).
   - **Proof:**
     - New host test `a_kept_list_not_understood_is_settled_and_said`: a damaged kept list, with and without a trial already under way, gives `KeptUnreadable` at three starts in a row, markers gone, the set in use left; after `pkg confirm`, `Settled`.
     - **Control:** with the new check taken out, it fails: `tried_first false: Trying(...)`, the old behaviour.
     - `pkg` host tests: 68 passed. The cut-at-every-step tests treat `KeptUnreadable` as a failure, and none of their cuts produces it.
     - `update64-test`: passed (380 s), its automatic rollback boots included.

## Testing note

- Automated: `pkg`'s host tests and `update64-test` with its automatic rollback boots (Bugs above). Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
