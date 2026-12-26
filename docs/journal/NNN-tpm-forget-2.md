# `keyring tpm forget` says whether the TPM's counter moved (tpm-forget-2)

*Journal entry · TheJat-WSL, 2026-12-26. J102 / K182, a bug in j102-kernel-1's TpmForget found by MaK-WSL. On `j102-kernel-1` (TheTaaJ 389de0466, TheKernel 439f6cb9, pushed, unmerged). TheTaaJ: keyring (`Forgot`, `CounterEnd`, `NOT_MOVED`), idl/keyring.idl (protocol 13, the generated files), user/src/bin/keyd.rs, user/src/keyring.rs, user/src/bin/keyring.rs, the Makefile's comment. TheKernel: kernel64/scripts/keyring-tpm-test.sh, and ecdsa-keyd-1's fix to kernel64/scripts/keyring-test.sh taken in (TheKernel 6dc35411, cherry-picked).*

## Step 0: what was there

- **The rows.** K182 (the key service, the TPM copy) and J102 (the kernel's part: every copy sealed to the TPM's epoch counter since j102-kernel-1). Neither row names this bug: MaK-WSL found it reviewing j102-kernel-1.
- **The code.** j102-kernel-1's ninth review made TpmForget move the TPM's epoch counter two on (`keyring::forget_target`, `Keyd::end_every_copy`), so that a copy of `/var/keys/ring.tpm` kept elsewhere stops unsealing too. `end_every_copy` returns Moved, NoCounter or Failed(why). But the answer was still k182-3's: OK if a copy was removed, NO_SUCH if none. Failed showed only in keyd's log.
- **The bug, as MaK-WSL put it:**
  - `keyring tpm forget` printed "the TPM's copy forgotten" and exited 0 when the counter could not be moved. The user is told the TPM state is gone, but a copy kept elsewhere still unseals.
  - With no copy in /var/keys it printed "no TPM copy" and exited 1, even when the counter had moved. That forget had worked: it ended any copy kept elsewhere.
- **Branches.** `git branch -r | grep -i forget`: none. Nothing to build on but j102-kernel-1.
- **The protocol's rule.** Keyring protocol 13 is j102-kernel-1's and is not on main (`git show origin/main:idl/abi.lock` has no `keyring 13`). An unreleased version is changed in place: `docs/shared-libraries.md` says so for imaged's, and j102-kernel-1 did it for TpmNext's answer and status 14 NOT_YET. abi.lock records requests' layouts, not statuses or answers' data, and TpmForget's layout does not change. So: status 15 NOT_MOVED, version 13's, and `make idl-check` passes with abi.lock unchanged.

## What changed

**TpmForget's answer** (`keyring::Forgot::answer`; keyd sends it, `Forgot::read` reads it):

| What happened | Status | Data | `keyring tpm forget` | Exit |
|---|---|---|---|---|
| A copy removed, the counter moved two on | OK | `moved` | the TPM's copy forgotten ... (the TPM's counter moved on: no copy of it kept elsewhere unseals) | 0 |
| A copy removed, no TPM or no counter | OK | `uncounted` | the TPM's copy forgotten: the passphrase alone unlocks the ring | 0 |
| No copy, the counter moved two on | NO_SUCH | `moved` | no TPM copy here; the TPM's counter moved on: no copy kept elsewhere unseals | 0 |
| No copy, no TPM or no counter | NO_SUCH | `uncounted` | no TPM copy (keyring tpm seal makes one) | 1 |
| A copy removed, the counter NOT moved | NOT_MOVED (15) | `removed ` + why | the TPM's copy removed from /var/keys, but the TPM's counter could not be moved on (why): a copy kept elsewhere may still unseal - ask again | 1 |
| No copy, the counter NOT moved | NOT_MOVED (15) | `none ` + why | no TPM copy here, but the TPM's counter could not be moved on (why): ... | 1 |

- **NOT_MOVED is never OK.** A client that checks only the status does not take a counter that did not move for success. A data byte under OK would have let it.
- **NO_SUCH with no data** is still a ring's error, as from any request: `Forgot::read` refuses it, and `Keyring::tpm_forget` passes it on as an error. So "no copy" is told apart from a ring error.
- **The exit status** is `Forgot::done`: the counter moved, or a copy was removed where there is no counter. Never with NOT_MOVED.
- **keyd** sends `Forgot::answer()`. `end_every_copy` returns `keyring::CounterEnd`, which replaces keyd's private `Ended`. Its log line now carries the why in the same line.
- **`Keyring::tpm_forget`** returns `Result<Forgot, KeyError>`. Its only caller is `keyring` the program.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How "not moved" is told | A status of its own, 15 NOT_MOVED | A byte in OK's data: a client reading only the status would still say "forgotten" - the bug itself |
| Its version | Protocol 13, changed in place | Version 14: 13 is unreleased (j102-kernel-1 changed TpmNext's answer and added NOT_YET in it the same way) |
| No copy, the counter moved | Exit 0, said as it is | Exit 1 as before: that forget did what it was asked, ending every copy kept elsewhere |
| No copy, no counter | Exit 1, the message as before | Exit 0: nothing was there to forget and nothing was done |
| Where the logic lives | `keyring::Forgot` (no_std, host-tested), shared by keyd and the client | In keyd.rs and keyring.rs (the programs): neither has host tests |

## Bugs

1. **`keyring tpm forget` said the TPM's copy was forgotten when the counter had not moved** (MaK-WSL, reviewing j102-kernel-1).
   - **Evidence:** keyd.rs answered `OK` whenever `forget_tpm_copy` removed a file, whatever `end_every_copy` returned. `Ended::Failed` went only to keyd's log. `keyring.rs` printed "forgotten" on OK.
   - **Cause:** the counter was added to TpmForget in the ninth review, but the answer stayed k182-3's, which only knew about the file.
   - **Fix:** NOT_MOVED (15), with whether a copy was removed and why. The program says so and exits 1.
   - **Proof:** the host test `tpm_forget_answers_whether_the_counter_moved` (keyring), and hand mutants 1, 9 and 10 below.
2. **With no copy, a forget that moved the counter was reported as a failure.**
   - **Evidence:** keyd answered NO_SUCH either way; keyring.rs printed "no TPM copy" and returned 1.
   - **Cause:** the same as bug 1.
   - **Fix:** NO_SUCH's data says `moved`. The program says the counter moved on and exits 0.
   - **Proof:** keyringtpm64-test's new sixth boot (`again 0`, with keyd's `no TPM copy to forget (the TPM's counter moved on ...)`), and the host test.

3. **tpmd's silence was taken for "no TPM"** (the review of the first commit).
   - **Evidence:** `end_every_copy` mapped every `no_tpm` error - tpmd not answering within TPM_WAIT (8 s), `NO_ANSWER` - to Uncounted. With a real TPM and a counter, tpmd slow or being started again at that moment gave OK "uncounted" and exit 0, while the counter never moved: bug 1 again by another way.
   - **Cause:** with no TPM nothing reads tpmd's channel (init makes it either way), so silence is how keyd sees no TPM - and how it sees a tpmd that is busy or restarting.
   - **Fix:** Uncounted only for no `tpm` handle, a counter not defined (`epoch()` Ok(None)), or silence when tpmd never answered keyd at all: the start's probe was sent (there was a copy, or the disk could not be read) and is still unanswered (`probing_until` not 0 - it is cleared only by the probe's answer). Any other silence is NOT_MOVED, "no answer from tpmd" (`CounterEnd::on_silence`). With a copy kept, a TPM there answered the probe, so only a machine with no TPM stays Uncounted. A machine with no TPM and no copy now gets NOT_MOVED for a forget, exit 1 as before ("no TPM copy here, but the TPM's counter could not be moved on (no answer from tpmd)").
   - **Proof:** the host test's new `on_silence` cases, and 3 hand mutants on it (the condition negated, always true, always false), all caught. keyringtpm64-test's fourth boot (no TPM, a copy kept, so a probe sent and never answered) still says forgotten, exit 0, then none, exit 1.

**The behaviour change, in short:** `keyring tpm forget` with no copy now exits 0 when the TPM's counter moved (before: "no TPM copy", exit 1). It exits 1 whenever the counter could not be moved, including when tpmd does not answer after it once did.

## Not done

- **NOT_MOVED in a boot.** swtpm cannot be made to refuse an NV increment, and its counter cannot be set near its end. NOT_MOVED is covered by the host test and mutants, not a boot.
- **A storage error part way through `forget_tpm_copy`** (the next start's copy removed, then `ring.tpm`'s removal refused) answers the ring's error (STORAGE) and does not move the counter, as before. The user is told it failed, which is true. Moving the counter anyway would be stronger, but that is another change.

## Testing note

- `cd keyring && cargo test --release`: 57 passed. New: `tpm_forget_answers_whether_the_counter_moved` checks each of the six answers, status and data, read back. It also checks `ended()` and `done()` for each, and refuses answers that are not TpmForget's (NO_SUCH with no data, other statuses, other words, non-UTF-8).
- `cd protocols && cargo test --release`: 54 passed. `make idl` and `make idl-check`: passed, abi.lock unchanged.
- **Hand mutants** in `keyring::Forgot`, each applied alone, then the file put back and touched. 12 of 12 caught:
  1. NOT_MOVED answered OK;
  2. `removed`/`none` swapped;
  3. Moved's data `uncounted`;
  4. OK and NO_SUCH swapped;
  5. Uncounted always "removed";
  6. read taking NO_SUCH for removed;
  7. read taking any data for `moved`;
  8. read without `none `'s prefix;
  9. `done` with no copy and no counter;
  10. `done` with the counter not moved;
  11. `ended` always true;
  12. NOT_MOVED as 14.
- `make keyringtpm64-test`: passed, six boots. The fourth (no TPM) now also checks the exit statuses: `forget 0`, `again 1`. The new sixth boot runs with the TPM after it, the passphrase's file put back: unlock, `keyring tpm seal`, then `keyring tpm forget` prints "the TPM's copy forgotten ... (the TPM's counter moved on ...)", `forget 0`, and keyd's line says the same. A second forget prints "no TPM copy here; the TPM's counter moved on ...", `again 0`. Then: no "could not be moved on" anywhere, `ring.tpm` and the passphrase's file gone, and the passphrase in no log.
- `make tpmupdate64-test` (tpm-tis and tpm-crb, the 64 MiB EFI partition): passed, both runs, on the second run. The first run's tpm-tis half passed, but its tpm-crb half failed in the fourth boot (`back`): `[init] efi has not answered for 4 s - stopping it` while `kernels try boot/kernel.elf` copied the 16 MB kernel to the EFI system partition. Each restarted efi service then stalled again. The host's load average was 18 at the time. Nothing this branch changes is on that path (kernels, mnt's FAT, init's watchdog), and the same boot passed in the tpm-tis half and in the rerun. Kept in build/tpmupdate-fail1/ for whoever looks at efi's watchdog under load.
- `make quickboot64-test`: passed (the shell in 2.030 s).
- `make keyring64-test`: passed (the ring 182 + 81 bytes). j102-kernel-1 alone fails it: its rings are version 3 (182 bytes), and keyring-test.sh still expected version 2's 109. Another lane found this, and ecdsa-keyd-1's TheKernel 6dc35411 fixes it. It is cherry-picked here as its own commit, since this branch merges right after j102-kernel-1.
- Second commit (the review's bug 3): `cd keyring && cargo test --release` 57 passed; 3 hand mutants of `on_silence` caught; keyringtpm64-test (the fourth boot: forgotten, `forget 0`; none, `again 1`; the sixth as before), keyring64-test and quickboot64-test (1.620 s): all passed. Built and booted in a fresh worktree of the branch (the first one was taken over by another lane between the commits).
- Reviewed (before committing: the whole `git diff --cached` of both repositories, read as a reviewer). Checked:
  - every path of the TpmForget arm: a ring error still answers the ring's status before the counter is touched, as before;
  - `first_unseals` is still cleared before the counter is asked;
  - the `status` local in that arm does not shadow the `status()` used in its `Err` arm;
  - `Forgot::read`'s prefixes cannot be confused: `removed ` and `none ` are distinct, and `moved`/`uncounted` are exact matches;
  - the client's DAMAGED path is taken only for an OK it cannot read;
  - NO_SUCH or NOT_MOVED with data that is not UTF-8 becomes empty in `ask` and is passed on as the error, still exit 1;
  - no new authority: TpmForget is still keyring.admin's alone;
  - no debug output left.
  Found: nothing to fix.
