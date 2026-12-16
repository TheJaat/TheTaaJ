# M3's branches on one top (combined-m3-1)

*Journal entry #853 · MaK-WSL/sched, 2026-12-15. On `pkg-rollback-1` (dae762a4d5), itself on `combined-m2-1`. The user's yes of 2026-12-15: merge TheJat-WSL's update-2, k106-1 and users-4 with pkg-rollback-1, review users-4's login.rs commit, and decide init's half of K106, before K135.*

## Why

Four branches were waiting, each on `combined-m2-1` or under it, and each touching what another touched:
- **`pkg-rollback-1`** (mine): init's automatic package rollback.
- **`update-2`** (TheJat-WSL, J102 step 2): `pkg update` takes a TaajFS snapshot and writes `/packages/update.record`.
- **`k106-1`** (TheJat-WSL, K106): the signed list of programs, `/bin/signed`, and `taaj::signed`, the check.
- **`users-4`** (TheJat-WSL): a key ring for each user, opened by the log-in (`login.rs`, mine, in a separate commit for my review).

`update-2` and `pkg-rollback-1` both extend `update-test.sh` and change `pkg.rs`, so they would conflict in any full test. One top, tested once, is what the next full test should take.

## What was merged

| | TheTaaJ | TheKernel |
|---|---|---|
| base: `pkg-rollback-1` | dae762a4d5 | 05df59dad8 |
| `update-2` | 9e41a25094 | a271cdbc94 |
| `k106-1` | 69affaab29 | 04af4806af |
| `users-4` | 943395b6a7 (on k109-2, which `combined-m2-1` has) | 05b14e47dd |

The bootloader is 886e433d5d in all of them.

**Conflicts, both between update-2 and pkg-rollback-1:**
- `kernel64/scripts/update-test.sh`: both added to the end of each CPU's boots. Resolved as update-2's summary line for boots 1-3 (it checks the snapshot and the record), then pkg-rollback-1's six boots.
- `user/src/bin/pkg.rs`: the imports. update-2 adds `pkg::record`. pkg-rollback-1 moved the `Disk` adapter to `common/pkgdisk.rs`, so `Disk` itself is no longer used in `pkg.rs` (the warning after the merge, fixed).
- `keyring-test.sh` was changed by both `k106-1` (`/packages` made only if missing) and `users-4` (a v2 ring is 109 bytes); git merged them without a conflict.

## users-4's login.rs commit (943395b6a): kept as it is

I read it, as TheJat-WSL asked in mails 184 and 187:
- The ring is unlocked (keyd's Session) before the one `drop(password)`, and the password goes only into keyd's message.
- Every failure path in `user_names` closes the ring's handle, as `session` does for an administrator, who gets no ring (users-4's Not done).
- `passwd` without the old password (an administrator's reset) sets the ring aside rather than leaving one the new password cannot open. A logged-in user's ring is rewrapped.
- `userdel` sets the ring aside after the user list is written.
- `keyring.admin` is looked up through the shell's own registry channel, which is what the shell holds.

## K106's half in init: nothing to add

TheJat-WSL's mail 186 asked for one call in init too: "a service started from a file: refused, or started with no names". Having read init:
- **No service comes from a file.** Every `program` in `user/services/*.service` names a program built into the kernel (`$disk` and `$card` are chosen among built-in drivers). The kernel image is signed as a whole by the loader's path (K107 when it is built), not by `/bin/signed`.
- **Programs init starts from files get no manifest.** The shell's IMAGE request (`serve_request`) and `posix_spawn`'s prepared images (K216, through imaged) start a program with exactly the handles the asker handed over, cut to "send". init gives nothing of its own.
- **The manifest's names are granted in one place:** the shell's `start()` (`manifest(name)`). So the shell's call, which TheJat-WSL drafted, is the whole of K106's check. A C program's `posix_spawn` of `/ls` gives the new `/ls` only what that C program holds.

## Bugs

1. **`boot64-test` expected the root without `/packages`** (k106-1's; found here, and k106-1 alone would fail the same way).
   - Evidence: `FAIL: no output matching "^10 directories, 4 files, [0-9]+ bytes"`. The root's listing had `dir  packages/` and ended `11 directories, 4 files, 5024 bytes`.
   - Cause: k106-1 puts `/packages/trusted/build.pub` and `/bin/signed` on every test disk (`make-test-disk-from`), so the root has one directory more. The Makefile's `EXPECT_FILES` was not updated, and `boot64-test` was not in k106-1's test list.
   - Fix: `EXPECT_FILES` expects `dir  packages/` and 11 directories.
   - Proof: `boot64-test` passed (below).

2. **A start that came up was rolled back after an update made during its trial** (pkg-rollback-1's; found by TheJat-WSL's review, mail 189, with a failing host test and the fix).
   - Evidence: their test `a_came_up_cut_before_tried_is_removed_after_an_update_in_the_trial` fails on pkg-rollback-1: `left: RolledBack(base 1.0.0, hello 1.0.0)`, `right: Trying(base 1.2.0, hello 3.0.0)`.
   - Cause: set A is tried, and an update to B is made during the trial. `came_up` writes `boot.good` = A (the trial's list, not the one in use) and is cut off after its RENAME, before `boot.tried` (A) is removed. At the next start, `boot.good` does not match the set in use (B), and `boot.tried` is there, so `at_boot` takes the start as failed and rolls back past A. B is never tried.
   - Fix (theirs, 6 lines in `at_boot`): a `boot.tried` equal to `boot.good` means the trial came up. It is removed, and the set in use is tried.
   - Proof: the test passes with the fix and fails without it (control, re-run here). pkg's host tests: 69 passed. `update64-test`: below.
3. **After an automatic rollback, update-2's record still described the update** (from mail 189).
   - Fix: `pkgboot` calls `pkg::record::remove` after it rolls back, keeping the snapshot, as `pkg rollback` by hand does.
   - Proof: `pkg::record::remove` is update-2's, host-tested there. No boot checks it yet: boot 6 runs `pkg update` again after the rollback, which writes a new record.

## How I checked it

2026-12-15, under KVM (x86_64) and TCG (AArch64):

| | |
|---|---|
| `cd pkg && cargo test --features audited` | 68 passed (pkg-rollback-1's switch tests, update-2's record tests, k106-1's programs tests) |
| `update64-test` | passed, 339 s: update-2's snapshot and record checks in boots 1-3, then pkg-rollback-1's six boots, both CPUs |
| `signcheck64-test` | passed, 131 s |
| `keyring64-test` | passed, 353 s (the script k106-1 and users-4 both changed) |
| `users64-test` | passed, 144 s (users-4's rings at log-in, with the login.rs commit) |
| `crypt-root64-test` | passed, 287 s |
| `boot64-test`, first run | failed: `no output matching "^10 directories, 4 files, [0-9]+ bytes"` (bug 1) |
| `boot64-test`, bug 1 fixed | **passed**, 699 s |
| bugs 2 and 3 fixed: pkg host tests | 69 passed; the new test fails without bug 2's fix (control) |
| bugs 2 and 3 fixed: `update64-test` | **passed**, 339 s, both CPUs |

## Not done

- **The automatic rollback keeps update-2's snapshot**, as `pkg rollback` by hand does (its record is removed, bug 3). `pkgboot` does not name the snapshot in its log line.
- **A kept list that does not parse** (damage, or a hand edit) makes `at_boot` fail at every start, with `boot.tried` left behind: the updated set stays in use, never rolled back and never settled. `pkgboot` says `pkgboot: ...` each time. TheJat-WSL's mail 189, note 2.
- **A rollback goes back past a set that came up** if an update was made in that set's session: the set kept is the one before (the last confirmed). Mail 189, note 1; changing it would make `pkg rollback` by hand go back one step only.
- **The shell's half of K106** is TheJat-WSL's draft, to come as a separate commit for my review (mail 289). Until then, a program written into the root (`/ls`) still gets the real `ls`'s names.
- The test scripts that make their own disks need a `pkgtool sign-bin` line once the shell checks; TheJat-WSL's, after the shell's half.

## Testing note

- Automated: as in "How I checked it" above, on the combined tree. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.
