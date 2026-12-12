# No conflict markers left by a merge (merge-marker-check)

*Journal entry #359 · MaK-WSL/desktop (Track F), 2026-12-11. Test-night tooling, the coordinator's ask after Track D's `boot-arch-join`.*

## What was missing

- **Nothing looked for a conflict marker after a merge.** A marker line left by a hand merge was found only by someone reading the file:
  - git stops a merge only while it still sees the conflict. Once the file is staged, git commits whatever it holds;
  - the build and the tests do not notice a stray `=======` or `>>>>>>> theirs` in a table, a document or a comment. Only a marker in code fails, and only if that code is built;
  - so the night runner would have merged such a line into `main`, and pushed it.
- **It happened** in `boot-arch-join` (Track D, 2026-12-11), its journal's "Not new: the rows driver's markers". This is bug 1 below.
- **The runner's docs did not say** how to use `git checkout --conflict=diff3`. Run on a file already resolved, it throws the resolution away. That happened in the same join, to the `Makefile`'s `.PHONY` line.
- **Searched first:** no check of the kind on any branch (`git log --all -S`, `--grep`). The only marker-handling code was `tools/merge-rows.py`, which writes markers and does not look for them.

## What changed

- **`tools/marker-check.py [DIR]`**: it finds every line of a tracked text file that is a conflict marker.
  - **What counts as a marker:** a line that is exactly `=======`, or starts with `<<<<<<< `, `>>>>>>> ` or `|||||||`. These are the lines git writes, diff3's base line included, and the lines `merge-rows.py` writes.
  - **Which files are read:**
    - the files as they are in the working tree: committed, staged or not;
    - the checked-out submodules too (TheKernel, TheBootloader), through `git grep --recurse-submodules`;
    - binary files are left out (`-I`), and so are files git does not track.
  - **What it prints:** each line as `PATH:LINE: TEXT`, at most 20, then the count. The exit status is 1 if it found any, and 2 if it could not search.
  - **How long it takes:** 0.8 s on the whole tree.
  - **Lines that look like markers but are not:** a longer rule (`========`), a marker indented in a quote, a marker word inside a line. None of them count.
  - **`tools/marker-check.allow`**: one path or glob a line, for a file that must hold such lines. It is empty: nothing on `main` has one today.
- **Where it runs:**
  - **The night runner (`tools/night-test.py`)**, after every merge step:
    - after the base is merged into a branch (`prepare_files`). A branch with markers left becomes "does not merge", with the lines found;
    - before `--merge` pushes, after main was merged in again (`merge_now`).
  - **`tools/merge-item.py`**, among its first checks, before anything is numbered or pushed.
  - **`tools/ready-check.py`**, and with it `tools/queue-check.sh`, so a session can run it by hand before queueing. It can also be run directly: `python3 tools/marker-check.py`.
- **The runner's docstring** now has two rules for whoever resolves a merge by hand:
  - run `git checkout --conflict=diff3 FILE` once, before resolving FILE, and never on a FILE already resolved;
  - a keep-both is both sides' lines with no marker line left. Then run `tools/marker-check.py`.
- **`tools/marker-check-test.sh SCRATCH`**: the check's host test, on scratch repositories it makes (below).

## Bugs

1. **Stray markers committed after a keep-both** (found by Track D in `boot-arch-join`).
   - **Evidence:**
     - after a keep-both of the MaK-WSL "Now" rows, a stray `=======` and a `>>>>>>> theirs` were left in `docs/who-does-what.md`, and one row was there twice in two versions;
     - `tools/lanes-check.py` passed with them in the file. It reads item rows, and those lines are not rows.
   - **Cause:**
     - `merge-rows.py` leaves a conflict in its own markers;
     - `git checkout --conflict=diff3` then writes the conflict again in git's form, around the driver's. The markers end up nested;
     - a keep-both that takes away only the outer markers leaves the inner ones;
     - nothing after that looked for marker lines.
   - **Fix:** `tools/marker-check.py`, run after every merge step and before every merge into `main` (above).
   - **Proof:** `marker-check-test.sh`'s case "stray markers committed after a keep-both" repeats the slip:
     1. a rows conflict made by a merge with `merge-rows.py` as the driver;
     2. `git checkout --conflict=diff3` on it;
     3. only the first and last marker lines taken away;
     4. committed.

     The check fails, naming `docs/table.md`. With the file resolved properly, it passes.
2. **The same kind of loss, seen in Track F's trial merge for `docs/merge-plans/desktop.md`.**
   - **Evidence:** at `chooser-edit-1`'s merge, `docs/items/era-19.md`'s conflict from `merge-rows.py` held three whole sections (K229 to K275) on one side and in its base. Taking a side of it deleted them. Only `lanes-check.py` noticed: "K229 (lane desktop) is not in the work list".
   - **Cause:** the same nested block. A hand merge cannot see where the driver's conflict ends and the sections begin.
   - **Fix:** the plan says how to resolve it: keep the file as it was before the merge, and change only K279's row. With this check, any marker left behind is found too.
   - **Not fixed here:** the deeper cause, the driver's conflict inside git's. It is under Limits.
3. **The runner's new helper first searched the wrong tree** (found by this branch's smoke test).
   - **Evidence:** `markers_left()`, run with `TREE` pointed at a scratch repository, failed with `FileNotFoundError: .../TheTaaJ-night`.
   - **Cause:** `run()`'s `cwd=TREE` default is taken when the function is defined, not when it is called.
   - **Fix:** `markers_left()` passes `cwd=TREE` itself.
   - **Proof:** the same smoke test answers `''` on the clean scratch repository, and the line and its count after a `=======` is added.

## Limits

- **It finds marker lines, not a wrong resolution.** A keep-both that keeps one row twice in two versions, with no marker left, passes.
  - The "Now" rows are not item rows, so `lanes-check.py` does not catch them either.
  - The only guard there is the rule in the runner's docstring.
- **`merge-rows.py`'s nesting is not changed.** Its conflict still sits inside git's when `--conflict=diff3` is asked for. Better advice for the "Now" rows: resolve from `merge-rows.py`'s own output, not from a diff3 form.
- **A real file that needs marker lines** must be added to `tools/marker-check.allow`. A document quoting a conflict needs no entry if its quote is indented.
- **Uninitialised submodules are not read.** The toolchain's sources are not checked out in a test tree.

## Testing note

- **Host:**
  - `sh tools/marker-check-test.sh ~/scratch-taaj/marker-check`: 13 cases, all ok. It makes its own scratch repositories, with a submodule. The cases:
    - a clean tree, with near-markers that are not markers;
    - a merge in conflict, in git's form and in diff3's;
    - the rows driver's conflict, kept both as `boot-arch-join` did (bug 1), and the same file resolved properly;
    - a marker not staged, and one staged;
    - a marker in a submodule;
    - an allow-list by path and by glob;
    - untracked and binary files, which are not read;
    - not a repository (status 2).
  - `markers_left()` of `night-test.py`, loaded with `TREE` set to the scratch repository: `''` when clean, the line and its count with a stray `=======`.
  - `python3 tools/marker-check.py` on this branch (TheTaaJ, TheKernel, TheBootloader): status 0, 0.8 s.
  - `python3 tools/ready-check.py`: ready.
- **No boot:** tooling only. Its first real run is the night runner's next merge step.
