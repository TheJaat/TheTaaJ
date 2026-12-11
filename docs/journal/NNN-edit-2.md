# Smart case in the editor's find and replace (edit-2)

*MaK-WSL/desktop (Track B), 2026-12-11, in the night of development only (the user: no night test). Stacked on `edit-1` (by merge, never rebased). It changes `gui::text`, `edit`'s comment, edit-test (TheKernel) and `docs/using-taaj.md`. Searched first: no case-insensitive find on any branch. It was in edit-1's "Not done".*

## Why

Searching for a word means knowing exactly how it was capitalised. Smart case, as in less and vim, needs no new key or dialog.

## What it is

- **A search typed all in lower case matches any case**: "taaj" finds TaaJ, taaj and TAAJ.
- **A search with a capital letter in it matches exactly.**
- This covers find (Ctrl+F, Ctrl+N), replace one at a time, and replace all: `same()`, used by `matches_at` and by Replace's check of the selected match.
- **Letter for letter, using core's Unicode lowercase.** Two letters are the same if they are equal or their lowercase forms are. A match is therefore always as many letters in the text as in the search, at the same places, so **a replace never cuts a letter**. This was the coordinator's condition, and it is host-tested.
  - The cost is that a letter whose lowercase is a different length never matches that lowercase. "i" or "i̇" do not find İ (its lowercase is two letters), and "ss" does not find ß. "ß" does find ẞ, whose lowercase is ß.
  - Full case folding (ß = ss) would need a map from positions in the folded text back to the original's. It is listed in Not done.
- edit-1's whole-cluster rule still holds.

## Bugs

None found in this branch. One test expectation was mine and wrong: I expected the second replace to pick σοφια first, but the cursor sat before ΣΟΦΙΑ, which is a match under smart case and so comes first. I fixed the test, not the code.

## How I checked it

- `cargo test` in `gui/`: 178 (1 new), and the toolkit lock's 4. `smart_case_lowercase_finds_any_case_a_capital_exactly`:
  - "taaj" replaces all three of TaaJ/taaj/TAAJ, and "TaaJ" replaces only itself;
  - Cyrillic and Greek in any case, through replace-all and one at a time;
  - "ß" finds ẞ;
  - "i" replaced with I over `İzmir` leaves the İ;
  - **a replace over `İ1 ẞ2 i\u{307}3 ß4`**: ß→ss (both), i+U+0307→I (not the İ), 1→- (the İ before it whole), s2→nothing. The text after each is exact, with no letter cut;
  - find in lower case finds WORD, but still not the e of an e+U+0301.
- `edit` builds for x86_64.
- Boot check added to `edit-test.sh` (TheKernel): after edit-1's replace puts in LINE, Ctrl+F `line` must log `found: cursor at line 2, column 32`. That match exists only through smart case.
- **Boot tests: for the night:** `edit64-test` (x86_64 and AArch64).

## Not done

- Full case folding (ß = ss, İ = i̇), with positions mapped back to the text.
- A switch to force exact or any case.

## For the coordinator

- Merge after `edit-1`. TheKernel's commit (edit-test) first.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 178 (1 new), and the toolkit lock's 4. `smart_case_lowercase_finds_any_case_a_capital_exactly`:
  - "taaj" replaces all three of TaaJ/taaj/TAAJ, and "TaaJ" replaces only itself;
  - Cyrillic and Greek in any case, through replace-all and one at a time;
  - "ß" finds ẞ;
  - "i" replaced with I over `İzmir` leaves the İ;
  - **a replace over `İ1 ẞ2 i\u{307}3 ß4`**: ß→ss (both), i+U+0307→I (not the İ), 1→- (the İ before it whole), s2→nothing. The text after each is exact, with no letter cut;
  - find in lower case finds WORD, but still not the e of an e+U+0301.
- `edit` builds for x86_64.
- Boot check added to `edit-test.sh` (TheKernel): after edit-1's replace puts in LINE, Ctrl+F `line` must log `found: cursor at line 2, column 32`. That match exists only through smart case.
- **Boot tests: for the night:** `edit64-test` (x86_64 and AArch64).
