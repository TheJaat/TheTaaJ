# The find bar counts its matches (term-find-count-1)

*Journal entry #1085 · MaK-WSL/desktop, 2026-12-18. On `term-27` (on `term-26`). K274 (search): the "3 of 12" count that term-26's journal named as missing.*

## Why

The terminal's search (Ctrl+Shift+F) found the next match, highlighted the ones in sight, and said "(not found)" when there was none further. It did not say how many matches there were or which one was selected. So the user could not tell whether a word came up twice or two hundred times, or how far back Enter had gone. A browser's find bar says "3 of 12"; the terminal's now does too.

## What changed

- **`console::Grid::count`** (`console/src/lib.rs`): counts the matches of a query and the place of the one found (`Count { place, total, more }`).
  - **The same matches `find` finds:** the history and the screen, a match across a wrapped line counted once (where it begins, as term-find-wrap-1 searches), overlapping ones each ("aa" in "aaa" twice, as the highlights show them), never across a line's real end, wide characters as term-26 reads them. It calls `find` from the very end and then from each match back, so the whole count is one pass over the text and cannot disagree with what Enter finds.
  - **Counted from the newest:** 1 is the newest match, the first a search finds; each Enter (back) adds one, Down takes one off. This is where the search starts, and it means the cap counts the matches nearest the end, where the selected one usually is.
  - **The cap:** at most `cap` matches are counted and `more` says there are others. A query that matches most of a long history ("e") costs no more than `cap` finds per key. A query that matches little costs one pass over the text, which is what a search that finds nothing costs already. A selected match further back than the cap has no place (None).
  - It takes no memory; the kernel uses this crate too.
- **The bar's text** (`gui/src/terminal.rs`): `find_status` writes what comes after the query, and `FIND_COUNT_MAX` is 999.
  - "3 of 12";
  - "2 of 999+" past the cap;
  - "? of 999+" for a selected match beyond the cap;
  - "(not found)" when there is none at all;
  - "12 of 12, no more" when there are matches but none further that way. Before, this case said "(not found)", which was wrong: the matches were there.
- **term** (`user/src/bin/term.rs`):
  - `Search::count` is counted again after every find: each key typed, Backspace, Enter, Up, Down and Ctrl+Shift+F again. An emptied query clears it.
  - The bar shows `find_status` after the query.
  - The log line `[term] found "...": line L of N, column C, K in sight` gains `, match P of M` at its end. The boot tests' patterns for that line (gui-test.sh lines 484 and 533) match its start and are not anchored at the end, so they still match.

## Bugs

- **"(not found)" when there were matches:** evidence: search for a word that is on the screen once and press Enter twice. The second Enter finds nothing further back, and the bar said "find: word  (not found)" while the word stayed highlighted. Cause: `bar` showed "(not found)" whenever the last find missed, whatever the matches. Fix: with the count it now says "1 of 1, no more"; "(not found)" is only for zero matches. Proof: `the_find_bar_says_which_match_of_how_many` (its "no more" case); term's own drawing is not host-tested.

## Tests

- **console:** 63 pass, 1 ignored (62 before); 1 new. `matches_are_counted_across_wraps_and_the_history` covers:
  - a match from the history into the screen across a wrap, counted once;
  - overlapping matches;
  - matches in the history and on the screen;
  - none across a real end, none at all, and an empty query;
  - the place after each Enter back, at the oldest, and after Down;
  - a place that is no match;
  - the cap: more, an unknown place past it, exactly the cap, a cap of 0;
  - a 500-line history capped at 100, and uncapped: one per line kept.
- **Mutations:** two, each failing it: the cap ignored, and the place always 1.
- **gui:** 253 + 8 + 1 + 3 + 4 pass. `the_find_bar_says_which_match_of_how_many` is new: the place, the cap, an unknown place, "(not found)", ", no more".
- **term:** `cargo check --release` for x86_64 and `aarch64-unknown-none`. clippy shows no warning on the changed lines.
- **The kernel:** `cargo check --release` of kernel64 (x86_64, which uses this crate for its font) passes.

## What is still missing

- Output that arrives while the bar is open is counted at the next key, not at once.
- Unicode case folding: only ASCII letters match whatever their case, as before.
- The count is from the newest. A user who expects "1" to be the oldest, as in a page read from the top, may find it backwards. It is the order Enter goes in.

## The goals

The search tells the user what it found and how much there is, as every find bar does elsewhere, without making a key wait on a long history.

## Testing note

Not booted yet. The boots: gui64-test and aarch64-gui-test, whose search checks match the start of the "found" line, which is unchanged. By hand in the terminal:
- `echo abc; echo abc; echo abc`, then Ctrl+Shift+F and `abc`. The bar shows "1 of 6": the three lines printed and the three in the command line, which is on the screen too. Enter shows "2 of 6", and so on.
- Down goes back one.
- At the oldest, Enter shows "6 of 6, no more".
- `zzzq` shows "(not found)".
