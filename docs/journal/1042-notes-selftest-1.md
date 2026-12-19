# notes-selftest-1: the collected testing notes say how to see every self-test, now that an ordinary boot runs the quick ones

*Journal entry #1042 · TheJat-WSL, 2026-12-18. On mak-1221 (TheTaaJ 65d7ff8ce), for boot-11. TheTaaJ: tools/testing-notes.py.*

## Why

boot-11 (MaK's) made `selftest=quick` the default for ordinary boots, as the user asked. Many older testing notes say to read `[selftest]` lines after `make run64`, and those lines no longer appear on an ordinary boot. MaK asked for a line at the head of docs/testing-notes.md (mail 397) rather than an edit to each old note, since notes are copied from their entries word for word.

## What

docs/testing-notes.md's head, written by tools/testing-notes.py, has one more paragraph: an ordinary boot runs only the quick self-tests; for a step that reads `[selftest]` lines, use `make run64 RUN_SELFTEST=full`, or press 2 as the machine starts.

## Bugs

None.

## Tests

`python3 -I tools/testing-notes.py` on mak-1221: the paragraph is the third of the head, and nothing else changed.

## Testing note

- Open docs/testing-notes.md: the third paragraph of its head says how to see every self-test.
