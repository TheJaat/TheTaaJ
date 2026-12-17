# A merge that stops pushes nothing: both commits made and checked first (merge-stop-2)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-17. Item 5 of the night's list (the user's yes). On `full-1218` (939df9ff0). It follows merge-stop-1, which made merge-item.py refuse an entry without its testing note before anything changed.*

## Why

full-1217's merge (2026-12-17) stopped half-way. TheKernel's main was pushed, then `testing-notes.py` failed on TheTaaJ's numbered tree, and TheTaaJ's main was not pushed. merge-stop-1 moved that one check before the numbering. But the order that let it happen stayed: TheKernel's main was pushed in step 3, and TheTaaJ's commit was made and checked only in step 4. So any check that can only run on the numbered tree (`lanes-check.py`, `testing-notes.py` on what the numbering wrote, the "main moved" check) could still leave the two mains apart.

## The change

**1. merge-item.py, both forms (one entry and `--batch`):**
- **The new order:**
  - step 3 makes TheKernel's numbering commit and fast-forwards its local main, without pushing;
  - step 4 makes and checks TheTaaJ's commit;
  - step 5 pushes TheKernel's main, then TheTaaJ's.
- **When step 4 fails** (a check, or TheTaaJ's main moved), `undo_local` puts both back as they were and the run stops with "Nothing was pushed": TheTaaJ's branch at its start, TheKernel's local main at origin/main, TheKernel's branch without the numbering commit.
- **A refused push of TheKernel** undoes the same way, also with nothing pushed.
- **A refused push of TheTaaJ** (after TheKernel's went through) is handled as before (entry 141).
- New helpers: `checks_after_numbering` and `push_kernel`. The docstring's steps are rewritten.

**2. journal-check.py:** a **warning**, not a refusal, for an unnumbered entry with a `# ` or `## ` heading after its testing note (outside ``` blocks). `testing-notes.py` copies everything after that line into `docs/testing-notes.md`, so a `## Not done` there is copied as testing. **20 numbered entries do so** (135, 187, 387, 414, 465, 485, 502, 512, 520, 602, 610, 673, ...). They are history and stay as written.

**3. The Makefile:** `stick64`, `llvm-put` and `llvm-put-aarch64` run `run-disk` or `run-aarch64-disk` as a second make. They now name the disk rule's prerequisites themselves, through one list each (`RUN_DISK_PREREQS`, `RUN_A64_DISK_PREREQS`), so the first make builds them all before the second starts. This was TheJat-WSL's suggestion (mail 264), after the git build race that kept full-1217's four git parts from running.
- **What it covers and what it doesn't:** no test64 part reaches these rules. I walked make's whole prerequisite tree (`make -pnq`) from all 237 parts: none reaches `stick64`, `llvm-put`, `llvm-put-aarch64`, `run-disk` or `run-aarch64-disk`. So the change protects `make -j` runs of `stick64`, `pc64`, `run64-stick` or `llvm-put` beside other targets. **The race in full-1217's test64 is covered by TheJat-WSL's `build-lock-1`, not by this.**

## Bugs

### 1. A check after the numbering left TheKernel's main pushed and TheTaaJ's not

- **Evidence:** full-1217's merge (above). New cases in `tools/merge-item-test.sh`: **J** (one entry) and **K** (a batch), where the item is left out of every lane, so `lanes-check.py` fails only on the numbered tree. With the old merge-item.py, both say:
  - `TheKernel main unchanged: NO (b831d12..., want de6d596...)`;
  - `kernel branch back: NO ... on main`;
  - `still unnumbered: NO`, `clean: NO (6, want 0)`.

  That is TheKernel's main pushed and TheTaaJ's not, with the tree left half-numbered.
- **Cause:** TheKernel's push came before TheTaaJ's commit was made and checked.
- **Fix:** the order above.
- **Proof:** with the new merge-item.py, all of J's and K's checks say yes: both mains unchanged, both branches back, nothing numbered, the tree clean, "Nothing was pushed" said. Cases A-I still pass. B's message is now "Nothing was pushed, and the numbering is undone in both".

### 2. merge-item-test.sh left a 554 MB copy of TheTaaJ in /tmp at every refused push

- **Evidence:** while J and K were being written, the old-tool run stopped with `error: unable to write file ports/llvm/...`: /tmp (a tmpfs, 5.8 GB) was 95% full. In it were twelve `/tmp/tmp.*` directories made at 18:14, 18:15 and 20:19-20:20, each holding `r`, a clone of the test's `taaj.git` (554 MB) or `kernel.git` (13 MB): about 3.9 GB. A test64 or night run beside it could have failed on a full /tmp.
- **Cause:** the rival hook (cases B, C, F) cloned into `mktemp -d` and never removed it.
- **Fix:** the clone goes in SCRATCH (`$S/mt/rival.XXXXXX`) and is removed after its push. A new last check: `no rival clone left behind`.
- **Proof:** a full run says `no rival clone left behind: yes`, and `/tmp/tmp.*` didn't grow. The leaked directories were removed after checking that each one's origin was the test's own copy (/tmp back to 4.2 GB free).

### 3. Sections after the testing note copied into testing-notes.md

- **Evidence:** the 20 entries above. For example, 414-toolkit-1's `## How I checked it` and `## Not done` sit in testing-notes.md as if they were testing.
- **Cause:** testing-notes.py takes everything after the line, and nothing told a writer that the note goes last.
- **Fix:** the warning in journal-check.py, for new entries.
- **Proof:** an entry with `## Not done` after its note gives `journal-check: warning: docs/journal/NNN-boot-9.md: '## Not done' after the testing note ...`, with exit status 0. The same heading inside a ``` block gives no warning.

## Testing note

- `sh tools/merge-item-test.sh SCRATCH`: every check of cases A-K says yes, with `no rival clone left behind: yes`. Run again with the old merge-item.py: J's and K's checks say NO as above (bug 1's evidence).
- `python3 -I tools/journal-check.py` on this tree: no warnings (the 25 unnumbered entries, this one too, end with their notes). On a copy with `## Not done` after the note: the warning, exit status 0. Inside a ``` block: none.
- `make -pn` for `stick64`, `llvm-put`, `llvm-put-aarch64`, `run-disk` and `run-aarch64-disk`: each lists the disk rule's prerequisites. A walk of make's database from test64's 237 parts reaches none of them.
- No boot: nothing a boot runs was changed.
