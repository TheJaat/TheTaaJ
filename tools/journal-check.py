#!/usr/bin/env python3
"""tools/journal-check.py [DIR] - the journal entries a batch's merges
brought are each whole and each their own.

A night batch is main with several plan lines merged in order, each
bringing its unnumbered entry docs/journal/NNN-slug.md (the three letters
as merge-item.py numbers them). Two merges can spoil that without any
build or test noticing:

  - two lines bringing entries of the same name: git merges the two files
    into one (add/add) - silently if they are alike, else with conflict
    markers that a "keep both" resolution leaves as one file holding two
    entries;
  - an entry named as one already numbered (`358-attrs-1.md`): the same
    item merged twice, or a name taken again - merge-item.py would then
    number a second entry for it.

So, for every unnumbered entry:
  - its name (slug) is no numbered entry's;
  - it has one title line (`# ...`, outside ``` blocks): not two entries
    in one file;
  - it has the line `## Testing note`, exactly: tools/testing-notes.py
    stops on a numbered entry without it, and merge-item.py runs that
    only after numbering - after TheKernel's main is pushed. full-1217's
    merge (2026-12-17) stopped there with TheKernel's main moved and
    TheTaaJ's not: 26 entries said `## Tests` (merge-stop-1). Asked
    here, the merge refuses before anything changes.
And a warning, not a refusal (merge-stop-2): a heading after the
testing note. testing-notes.py takes everything after that line into
docs/testing-notes.md, so a `## Not done` or `## Merged forward` placed
after it is copied there as testing. 20 numbered entries do so
(2026-12-17); they stay as written.
tools/marker-check.py finds the marker lines themselves. merge-item.py
--batch runs both before it numbers anything, and tools/ready-check.py
(so the night runner, before make test64) runs this.

Prints each problem; exit status 1 if there is any.
"""
import os
import re
import sys

ROOT = os.path.abspath(sys.argv[1]) if len(sys.argv) > 1 else os.getcwd()
MARK = "NN" + "N"  # in two pieces: merge-item.py numbers the word on added lines
JOURNAL = os.path.join(ROOT, "docs", "journal")


def titles(path):
    count, fenced = 0, False
    for line in open(path, errors="replace"):
        if line.startswith("```"):
            fenced = not fenced
        elif not fenced and line.startswith("# "):
            count += 1
    return count


def headings_after_note(text):
    """The `# ` and `## ` headings after the testing note, outside ```
    blocks: what testing-notes.py would copy as the entry's testing."""
    found, fenced = [], False
    for line in text.split("\n## Testing note\n", 1)[1].split("\n"):
        if line.startswith("```"):
            fenced = not fenced
        elif not fenced and re.match(r"^#{1,2} ", line):
            found.append(line)
    return found


def main():
    names = sorted(os.listdir(JOURNAL))
    numbered = {}
    for name in names:
        found = re.match(r"^(\d+)-(.+)\.md$", name)
        if found:
            numbered.setdefault(found.group(2), []).append(name)
    problems, warnings = [], []
    for name in names:
        if not (name.startswith(MARK + "-") and name.endswith(".md")):
            continue
        slug = name[len(MARK) + 1:-len(".md")]
        if slug in numbered:
            problems.append(f"{name}: the name of {', '.join(numbered[slug])} - merged already, or a name taken again: rename it")
        path = os.path.join(JOURNAL, name)
        count = titles(path)
        if count != 1:
            problems.append(f"{name}: {count} title lines (`# `), want 1 - two entries merged into one file?")
        # What testing-notes.py takes: the text after this exact line.
        text = open(path, errors="replace").read()
        if "\n## Testing note\n" not in text:
            problems.append(f"{name}: no '## Testing note' line (exactly so) - testing-notes.py stops on it once numbered, mid-merge")
        else:
            after = headings_after_note(text)
            if after:
                warnings.append(f"{name}: '{after[0]}' after the testing note - testing-notes.py copies it as testing; "
                                "the testing note goes last")
    for warning in warnings:
        print(f"journal-check: warning: docs/journal/{warning}")
    for problem in problems:
        print(f"journal-check: docs/journal/{problem}")
    if problems:
        sys.exit(1)
    print(f"journal-check: {sum(n.startswith(MARK + '-') for n in names)} unnumbered entries, each its own, each with its testing note")


main()
