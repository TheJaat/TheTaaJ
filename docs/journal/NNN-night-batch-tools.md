# Night batches: merge-item.py --batch, journal-check, the runner (night-batch-tools)

*MaK-WSL/sched (Track A), 2026-12-11. Tooling for tonight's test night, on `main` with `merge-marker-check` merged in. TheKernel unchanged.*

## Why

The user said yes to a test night: about 140 plan lines wait, in 7 plans (`docs/merge-plans/` on the `*-merge-plan` branches). One full `make test64` takes 40 to 100 minutes, so one per line is far too many. So tonight's lines are tested in **batches**:
- an integration branch is main with several plan lines merged in, in order;
- one full `make test64` runs on it;
- if it passes, the batch is merged;
- if it fails, `make test64-again` runs; if the failure is real, the bad line is found and dropped or fixed.

The tools took one journal entry per branch:
- `merge-item.py` stopped with "want one docs/journal/NNN-*.md";
- `ready-check.py` reported the same as a problem;
- the night runner left such a branch "for its session".

The coordinator's item asked for three things:
1. a batch path for `merge-item.py` and `ready-check.py`, with the single path kept identical;
2. the runner handling a batch as any branch, its report line naming the entries;
3. a check that a batch's merges brought no stray marker lines and no two journal entries of one name.

`tools/marker-check.py` (branch `merge-marker-check`, one commit on main) was not on main, so it is merged in here. Its entry is in this branch too, so **this branch is itself a batch of two**: merge it with `merge-item.py --batch`. That makes it the tool's first real use.

Searched first: no batch or integration tooling on any branch (`git log --all` for "batch", "--batch" and "integration"; the `*-merge-plan` branches hold plans, not tools).

## What was done

### `merge-item.py --batch [--row-file FILE]`

The single-entry form, `merge-item.py "ROW"`, is unchanged. It only says "several: merge-item.py --batch" when it finds more than one entry.

**Numbers.** The entries get N, N+1, ... in the order of each entry's **first commit**: the commit that added its file, by its place in `git rev-list --topo-order --reverse origin/main..HEAD`. That is the order the plan lines were merged in, not the names' order. The test names them so that the two differ.

**Which entry a line belongs to.** Each `NNN` on a line the batch brought takes the number of its own entry:
- **The line's commit comes from `git blame` on HEAD.** This is per line, not per text: two entries' identical lines get each their own number.
- **That commit belongs to the first entry whose first commit has it in its history.** An item's work comes before or with its entry. In a stack, the earliest entry that has it is its own.
- **Otherwise, to the last entry it has in its own history:** a fix made after the entry.
- **A TheKernel commit belongs to the first TheTaaJ commit whose `kernel` pointer has it**, and through that commit to its entry.
- **A line that belongs to no entry stops the run, before anything is pushed.**

**Links.** A link `NNN-slug.md` to a batch entry, on an added line, becomes `N-slug.md`. In a batch, the entries name each other.

**README rows.** One row per entry, in order:
- the text is the entry's title (its `# ` line), or the line `slug: ROW` of `--row-file`;
- the commit is the entry's own last commit, the newest that belongs to it.

**K?/J? items** are numbered as for one entry.

**One commit and one push.** TheKernel goes first, then TheTaaJ, as for one entry. A refused push is undone the same way:
- TheKernel refused: nothing of TheTaaJ's changed;
- TheTaaJ refused: the numbering is undone, and the branch points at TheKernel's main.

**Before anything changes:** `tools/marker-check.py` and the new `tools/journal-check.py` must pass.

**Speed.** Only files with something to change on an added line are blamed. `git blame` is slow on long files, and a batch changes hundreds.

### `tools/journal-check.py` (new)

For every unnumbered entry:
- **its name is no numbered entry's** (`NNN-attrs-1.md` beside `358-attrs-1.md`): the same item merged twice, or a name taken again;
- **it has one title line** (`# `, outside ``` blocks). Two lines bringing entries of the same name make git merge the two files into one: silently if they are alike, or with conflict markers that a keep-both resolution leaves as one file holding two entries.

`merge-item.py --batch` runs it, and so does `ready-check.py`, and with it the runner before each `make test64`.

### `ready-check.py`

- It accepts several entries, says "a batch of N entries: ...", and checks each for its `## Bugs` and `## Testing note`.
- It runs `journal-check.py`.
- It still finds no entry at all a problem.

### `night-test.py`

- A queued batch branch is tested as any branch: stacking (`after`) and `--wait` are unchanged.
- Its report line names its entries: `| batch-1 (batch of 3: aa, mm, mt) | ...`.
- With `--merge`, a branch with several entries is merged by `merge-item.py --batch`. Each entry's row is its title plus "(SESSION, merged after its night test)", from a row file written beside the night tree, not in it (the tree must stay clean).
- Nothing else changes.

### `tools/merge-item-test.sh`

Three new cases, each check printing yes or NO:
- **E, a batch of three, stacked** (`mt`, `aa`, `mm`), each with `NNN` lines in TheKernel and TheTaaJ:
  - numbered in commit order (359 mt, 360 aa, 361 mm), not by name;
  - TheKernel's and TheTaaJ's lines each take their own entry's number;
  - `mm`'s link to `NNN-mt.md` becomes `359-mt.md`;
  - three rows, two from titles and one from the row file;
  - the new item numbered; the pointer is TheKernel's main; one numbering commit; the tree clean after.
- **F, the same batch with TheTaaJ's push refused:**
  - main is the rival's;
  - TheKernel's main has the batch;
  - the branch is back, one commit more (the pointer);
  - the three entries are still unnumbered;
  - after main is merged in, it runs again and merges.
- **G, an entry named as one already numbered:** refused before anything changes, and the single form points to `--batch`.

## Bugs

### The test's TheTaaJ-refused case tested nothing (case C, older than this step)

- **Evidence:** on today's main, C printed `exit 0` and "TheTaaJ main is the rival's: mt-test, entry 359 ...". The push it meant to see refused went through.
- **Cause:** the rival hook cloned the test's bare copy without `-b main`. The bare copy's HEAD is whatever branch the session's tree has checked out, and none when detached, as these trees are (the rule since 2026-12-08). The rival commit went to another branch, main did not move, and the push was not refused.
- **Fix:** `git clone -b main` in the hook.
- **Proof:** C now prints "TheTaaJ main is the rival's: a rival merge" and `exit 1`, and D (the run after) merges. F, the batch's refused case, uses the same hook and passes.

### The test did not set up on today's main (older than this step)

- **Evidence:** every case printed a Python `AssertionError`, then merge-item stopped at lanes-check ("K212 is open and in no lane").
- **Cause:** the setup put its test item in `docs/lanes.md`'s "Not in a lane" list after one exact line. That line's text changed when J50 left it.
- **Fix:** the item goes after the line that *starts* with `- E6-E8`.
- **Proof:** A to G all set up.

### A case's cleanup failed, and the next case ran in the old copy (older than this step)

- **Evidence:** "rm: cannot remove .../mt/work: Directory not empty", then G ran with no tree.
- **Cause:** an automatic `git gc` left running in the background by the merge before. And `set -e` does not stop a function that is run inside an `&&` list, so the setup went on.
- **Fix:** `gc.auto=0` for every git command of the test (`GIT_CONFIG_COUNT`), and the cleanup checked by hand.
- **Proof:** the full run, A to G, passes.

### Case C's "branch back as it was" check was out of date

- **Evidence:** after a refused TheTaaJ push, HEAD was not the commit from before the run.
- **Cause:** not a bug in `merge-item.py`. Since entry 141 it commits the pointer to TheKernel's main on the branch after such a refusal, on purpose. The check was older than that.
- **Fix:** the check compares `HEAD~1`, as F does.

## Goals

| Goal | How it is met |
|---|---|
| A batch's entries numbered in first-commit order | `entry_order`; case E (names in another order) |
| TheKernel's `NNN` lines likewise | `kernel_owners`; case E (two entries' lines in one TheKernel file) |
| One README row per entry, from its title, or `--row-file` | case E (titles and the row file) |
| K?/J? numbered as now | case E |
| The single-entry path identical | cases A to D unchanged and passing (two old test bugs fixed, above) |
| The runner: a batch as any branch, its entries in the report | `batch_note`, `merge_now` with `--batch` |
| No stray markers, no two entries of one name | `marker-check.py` and `journal-check.py`, before anything changes; case G |
| A refused push undone | case F |

## Not done

- **A TheKernel-refused push for a batch** has no case of its own. It is the same code as for one entry, which case B tests.
- **An entry's own text that names another batch entry by bare `NNN`** (not a link) takes its own entry's number: nothing can tell which entry it meant. Write a link, `NNN-slug.md`, which is numbered right.
- **`night-test.py`'s batch path** was not run end to end: that needs a real night. Its new code is small (`batch_note`, the row file, the `--batch` command), and it parses. The first batch tonight is its test.
- **Building the integration branches themselves** (which lines go in which batch, in plan order) is the coordinator's step. This item is the tooling.

## Testing note

- **Host only.** `sh tools/merge-item-test.sh SCRATCH` (scratch repositories under `~/scratch-taaj`):
  - A to D, one entry: clean, TheKernel refused, TheTaaJ refused, run again;
  - E to G, a batch: three stacked entries with TheKernel and TheTaaJ lines; TheTaaJ refused then run again; an entry named as a numbered one refused.

  Every check yes; about a minute.
- `python3 tools/journal-check.py`, `python3 tools/ready-check.py` (this branch: a batch of 2), and `python3 tools/lanes-check.py` pass.
- `tools/queue-check.sh` under the test64 lock, as the coordinator asked.
- Boot tests for the night: none of their own (tools only). Tonight's first batch exercises `night-test.py`'s batch path and `merge-item.py --batch`. This branch itself is merged with `merge-item.py --batch`: two entries, `merge-marker-check` and this one.
