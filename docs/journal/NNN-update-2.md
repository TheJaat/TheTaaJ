# System updates, second step: a snapshot before each update, and its record (update-2, J102)

*Journal entry #NNN · TheJat-WSL, 2026-12-15. On `combined-m2-1`. Milestone 3. After update-1 (entry 799) and snap-3 (entry 806).*

## Why

update-1 keeps the set of packages an update replaced, and `pkg rollback` puts it back. It does not undo what the new packages wrote outside `/packages` (`/settings`, `/var`), and nothing linked a kept set to the index it came from. update-1's Not done named both: a TaajFS snapshot before the switch, once the file service could take one (snap-3 can), and an update record.

## What is new

- **`pkg::record`** (`pkg/src/record.rs`): `/packages/update.record`, a few `key value` lines:
  - `when` (seconds since 1970), `repository` and `sequence` (the index's), `source`;
  - `snapshot`, if one was taken.

  It is written as `update.record.new`, then RENAMEd, so a cut leaves it there or not. It is read strictly: a record not understood is an error, never "no record", since it may name a snapshot that nothing should delete on a guess.
- **`pkg update`** (`user/src/bin/pkg.rs`), when it is about to keep a set (none is kept yet):
  1. it takes a snapshot of the disk, `pkg-update-SEQUENCE-SECONDS`, through the file service (snap-3's request 109). A volume that takes none (NotSupported) is said, and the update goes on without one;
  2. it writes the record;
  3. then it fetches and switches, as before.

  If nothing was switched (a fetch or a check failed), the snapshot is deleted and the record removed. An update made while a set is kept leaves the first update's record and snapshot, as it leaves the first set.
- **`pkg confirm`** deletes the snapshot and removes the record: the new set has run.
- **`pkg rollback`** puts the old set back and removes the record, but leaves the snapshot. Only the snapshot undoes what the new packages wrote outside `/packages`, so it says `snap rollback NAME` for all of it and `snap delete NAME` once it is not needed.
- **`pkg list`** shows the record beside the kept set.

## Tests

- **On the host, `pkg`:** 57 tests with the audited suite, 5 new for the record:
  - it reads back as written, its keys in any order;
  - a record not understood is refused: a key missing, twice or unknown, a value empty or with a control character, not text, too long;
  - a value of two lines is never written;
  - a cut before the RENAME leaves no record, and `remove` cleans up the copy;
  - snapshot names are names the file service takes.
- **`update64-test`** (`kernel/kernel64/scripts/update-test.sh`), on x86_64 and AArch64, three boots each:
  - boot 1: the update takes `pkg-update-1-…` before it, `pkg list` shows the record, and the host finds `update.record`;
  - boot 2: `pkg rollback` says the snapshot is still kept, and the record is gone;
  - boot 3: the update again, and `pkg confirm` deletes its snapshot, and the record is gone.

  Passed.
- **`repo64-test`** (its `pkg update`): passed.

## Not done

- **init falling back by itself** when a new set fails to boot, and running `pkg confirm` when it boots well: init's (MaK-WSL's), with the kernel's A/B (K132). The pieces it needs are `pkg rollback`, `pkg confirm` and the kept set.
- **Who updated:** pkg runs with no user's number yet. users-4's sessions don't pass one to the programs they start.
- **A snapshot left by a rollback** is the user's to delete, and `pkg list` doesn't show it after.

## Testing note

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
