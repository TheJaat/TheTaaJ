# changes-cover-1: fileserver's host tests cover `changes.rs` - `make coverage` passes fileserver's floor of 88% again (90.4%)

## Why

The full test64 of stack-night-4 failed its coverage check (V2): **fileserver at 87.5% of its lines against a floor of 88%** (tools/coverage-floor). `fileserver/src/changes.rs` (J115, j115-rest-1: the table of what changed where, and `Marked`, the store wrapper that marks it) had 248 lines no test ran - nearly all of them `Marked`'s methods of `Store`, which the tests reached only through the few a real store's changes call. This step adds tests of what those methods must do; it does not lower the floor, and changes no code outside `#[cfg(test)]`.

## Bugs

### 1. j115-rest-1 left fileserver under its coverage floor

- **Evidence**: on stack-night-4 (fc4307bb2), `python3 tools/coverage.py fileserver`:
  ```
  crate              lines   funcs of lines  floor  seconds
  fileserver         87.5%   56.9%     7621     88       37  BELOW ITS FLOOR
  coverage: FAILED - a crate's tests failed or were skipped, or it fell below its floor
  ```
- **Cause**: `Marked` implements every method of `Store` - the ones that change a path mark it first, the ones that may change anything mark `all`, the ones that commit what is held mark `all` when they fail, and the rest pass through - and its tests (all against a real `DiskStore`) called a dozen of them. No test said what the other fifty mark, so a method that forgot its mark, or marked one too many, would have passed.
- **Fix**: twelve tests in `changes::tests`, each asserting behaviour:
  - `Probe`, a store that logs each call and answers a set status (or a made-up value), holding changes or not. `each_method_marks_what_it_may_change_and_nothing_else` runs every changing or asking method of `Marked` (62) four ways - held or not, failing or not - and checks: the store was asked exactly once, its answer came back as it was, and the table moved as the method's kind says: nothing (lookups, reads, lists, `scrub_step`, `trim_step`, quotas, key volume...); its paths marked, `all` only if it failed while changes were held (writes, renames and links both names, attributes, `remove_wiped`...); nothing but `all` on a held failure (`make_index`, `trim_start`, `set_quota`, `grow`, `shrink`...); `all` always (snapshots, clones, roll back, user keys); `all` on any failure (`commit_held`, `sync`). The number of `seq` steps is checked too, for every kind, so an extra mark shows; and the probe records `seq` at the moment the store is asked, so each mark the method's comments put before the call (its paths, or `all`) is checked to be there before it, not after.
  - `what_only_asks_passes_through_unmarked`: the `&self` and counter methods (`read_only`, cache counts, `discard_step`, `hold`, `release_hold`...) pass their answers through and take no number; `changes()` is Marked's object, not the store's.
  - `an_owed_wipe_or_a_reseal_marks_all_only_when_it_may_have_changed_files`: a reseal step that came marks `all`, none marks nothing; an owed wipe step marks `all` (one number) only when it fails, with changes held or not.
  - `without_a_table_every_method_is_the_stores_alone`: with no table every method still reaches the store, `changed_all`, `mark_ahead` and `pin_changes` are no-ops, and `changes()` is None.
  - `a_refusal_with_nothing_held_marks_only_its_path` (real store): removing a missing name with nothing held marks that name only; with a write held, the same refusal marks `all`.
  - `changed_all_reaches_every_path`: a change through `inner_mut` is marked by nobody until `changed_all`.
  - `pinning_the_same_paths_again_takes_no_number_and_a_changed_set_marks_what_left`: the same set takes no number; a path let go is marked afresh (one number), the kept ones stay pinned, and another spelling of a pinned path ("/a/") is that path.
  - `marking_ahead_moves_to_the_latest_path`: a second `mark_ahead` replaces the first; the old path is marked again on its next change.
  - `a_fresh_table_on_known_zeros_writes_only_its_magic_and_refuses_null`: `fresh(.., true)` writes only the magic; `fresh(.., false)` over an old table puts every number back to 0; null is refused by `fresh`, `adopt` and `reader`, and `reader` refuses memory not 8-byte aligned.
  - `a_pin_holds_only_its_own_answer_and_a_mark_takes_it_back`: a pin takes no number and holds the path's own answer, not what is under it or its parent's; a mark of it is kept again.
  - `each_prefix_is_hashed_root_first`: the root's hash first, one per name however the path is written; the root is its own parent; "ab" and "a/b" differ.
  - `a_client_keeps_nothing_until_asked_and_keeps_payloads_only_for_ok`: a refusal with nothing kept makes no slots; a refusal for another path asked by the same STAT number in the same slot leaves the kept answer; a newer answer for it takes the slot; a file with no name left is kept; a version 2 payload (metadata, no file number) is kept, one byte shorter is not.
- **Proof**: `python3 tools/coverage.py fileserver` after: **90.4% of 7621 lines** (functions 59.2%), `coverage: every crate at or above its floor`. The one line of changes.rs outside its tests still not run is `Answers::keep`'s `None => false` for a payload `protocol::stat` cannot read: unreachable once the length is checked (a defence, kept).

No bug was found in changes.rs itself: every method marks as its comments say.

## Tests

Only what was run, on TheJat-WSL, 2026-12-28; builds under `systemd-run ... MemoryMax=3G ... nice`, `-j2`, no boots (host tests only: nothing outside `#[cfg(test)]` changed):

- **`cd fileserver && cargo test --lib changes::`: 26 passed** (14 before, 12 new; the first commit's message says 13 and 13, wrongly); the whole crate's tests pass (coverage.py runs them all).
- **`python3 tools/coverage.py fileserver`**: 87.5% before, 90.4% after (Bugs, 1).
- `cargo clippy --all-targets`: no warning in the new lines (four older ones in changes.rs, not touched here).
- Twenty-two hand mutations of changes.rs, run with the tests, each put back after:
  - caught (20): `write`'s mark moved after the store's write; `rename`'s mark of its new name moved after the rename; `user_key_add`'s `all` moved after the store's call (these three only by the new before-the-call check); `commit_held` marking `all` even when it went; `write` without its mark; `all_if_failed` ignoring `held`; `reseal_step` marking on None; `owed_wipe_step` marking on Ok; `pin_changes` marking the paths kept instead of those let go; `Table::mark` not marking the parent; `valid` with `>=` against `all`; `Marked::mark` not pinning again; `reader` taking a table a word short; `keep` keeping files with two names; `rename` not marking its new name; `user_key_set` without its `all`; `sync` not marking on failure; `make_index` marking `all`; `fresh` skipping the zeroing when not zeroed; `prefixes` without the separator.
  - caught after a test was tightened (1): `keep`'s refusal letting go another path's answer in the slot - the test first chose a path with another STAT number, which the number check already refused; it now chooses one with the same number.
  - not caught (1), and equivalent: `changes()` returning the handle without checking the table - `Marked::new` sets both from one `Option`, so one is never there without the other.
- `tools/ready-check.py`.

## The goals

- Reliable: what a kept answer depends on - every change marked before it is made, nothing marked that need not be - is now checked method by method, not only for the dozen a real store's changes reach.

## Testing note

```
cd fileserver && cargo test --lib changes::
python3 tools/coverage.py fileserver
```

`cargo test` ends `26 passed`; coverage prints `fileserver 90.4%` and `every crate at or above its floor`.
