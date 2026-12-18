# A merge refuses an entry without its testing note before anything changes (merge-stop-1)

*Journal entry #957 · MaK-WSL/sched, 2026-12-17. The user's yes, the same day: "yes, do the journal-check fix". full-1217-fix-1's merge stopped half-way, with TheKernel's main pushed and TheTaaJ's not. This entry makes the merge tools refuse that case at the start, and fixes the merge tool's own test, which the half-way state broke.*

## Bugs

### 1. `merge-item.py` found a missing testing note only after pushing TheKernel

- **Evidence:** `merge-item.py --batch` on full-1217-fix-1 (2026-12-17, about 18:00 UTC) said `entries 889-936: ...` and `TheKernel's main is de6d596`. Then `tools/testing-notes.py` failed with "docs/journal/897-j116-mend-1.md has no '## Testing note' section", and the tool died with a traceback.
  - TheKernel's main was de6d596.
  - TheTaaJ's main was still e5643edf5.
  - The merge worktree held the numbering, uncommitted.

  26 of the batch's entries had no exact `## Testing note` line. 21 said `## Tests`, one `## Tested by hand`, one `## Test: ...`, and three had no test section.
- **Cause:** the numbering step (4) runs `testing-notes.py`, and that only reads numbered entries. So nothing looked at an unnumbered entry's note before TheKernel's push in step 3. `journal-check.py`, which `--batch` runs first, checked names and title lines only. The one-entry form didn't run it at all. `ready-check.py` (so `queue-check.sh`) did check the note, but a batch merged without it never met that check.
- **Fix:**
  - `journal-check.py` also requires the exact line `## Testing note` in every unnumbered entry: the text `testing-notes.py` takes.
  - The one-entry form of `merge-item.py` now runs `journal-check.py` after `marker-check.py`, before anything changes, as `--batch` already did.
  - `ready-check.py` drops its own copy of the check, since `journal-check.py` (which it runs) makes it, so each missing note is reported once. It keeps its `## Bugs` check.
- **Proof:** `merge-item-test.sh`'s new cases H (a batch, one entry with `## Tests`) and I (one entry so).
  - With the new tools, each exits 1 naming the entry, and neither main moves, though both branches have TheKernel commits to push.
  - With main's old tools and the same test, both reproduce the failure: TheKernel's main moved (`03c7aff…`, `369699e…` against `04e8d85…`), nothing left unnumbered, and the tree left changed (9 and 6 files).
  - Run on full-1217-fix-1's tree, the new `journal-check.py` names all 26 entries and exits 1. The new `ready-check.py` names each of the 26 once.

### 2. `merge-item-test.sh` failed whenever TheKernel's main was ahead of TheTaaJ's pointer

- **Evidence:** the first run of the test after bug 1's fix stopped in case A: `CONFLICT (content): Merge conflict in kernel64/scripts/fuzz-test.sh`.
- **Cause:** the test made its TheKernel copy at TheKernel's own `origin/main`, by then de6d596, from bug 1's half-way merge. Its items start from TheTaaJ's main's pointer (04e8d85), so they met de6d596's own change to `fuzz-test.sh` (fuzz-stops-1) where the test's sample edit goes. Any merge that pushed TheKernel and not yet TheTaaJ broke the test this way.
- **Fix:** the TheKernel copy's main is now TheTaaJ's main's pointer, always a pair that belongs together.
- **Proof:** all nine cases (A-I) pass, with no "NO" among the checks.

## Testing note

- `sh tools/merge-item-test.sh SCRATCH`: cases A-I all as wanted. It's git only, on local bare copies, so the server isn't touched.
- The same test with main's `merge-item.py` and `journal-check.py`: H and I fail as in bug 1's evidence. That proves the cases test the fix.
- `python3 tools/journal-check.py` on main: 0 unnumbered entries, exit 0. On full-1217-fix-1's tree: the 26, exit 1. `ready-check.py` on full-1217-fix-1's tree: each of the 26 once.
