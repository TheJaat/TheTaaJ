# k274-fold-1 (M8, K274): the terminal's search matches every script's letters whatever their case, and its count keeps up with output

*Journal entry · TheJat-WSL, 2026-12-23. On k270-scrollback-1 (0ecb5b24e). TheTaaJ: console (the search's comparison, `fold`, a test), gui (`gui::terminal::found_after_output`, `TextMoved`, a test), term (the find bar's recount). No kernel change. K274's two leftovers from term-find-count-1's journal (entry 1085): "Unicode case folding" and "output that arrives while the bar is open is counted at the next key".*

## Why

The search (Ctrl+Shift+F) matched only ASCII letters regardless of case. A user who searched a Russian, Greek or German log for a word written in capitals did not find it: "ПРИВЕТ" did not find "Привет".

The bar's "3 of 12" was counted only when a key was typed. A build running while the bar was open made the count stale until the next key. Once the history is full (k270-scrollback-1 makes that 5000 rows), every row that scrolls in drops the oldest. The found match's line number, counted from the oldest, then pointed at another line.

## What changed

- **console::fold** is Unicode's simple case folding, CaseFolding.txt's C and S mappings, which map one character to one. For most letters that is the letter's lowercase, when that is a single character. A table adds the lowercase letters that fold to another lowercase letter: the Greek final sigma (ς → σ), the Greek symbol forms (ϐ ϑ ϕ ϖ ϰ ϱ ϵ), the micro sign (µ → μ), the long s (ſ), ẛ, the iota subscripts, and the old Cyrillic forms U+1C80-1C88. ASCII takes the fast path.
- **What it leaves alone, by design:**
  - full folding, such as ß against "ss", because that would change a match's length in cells;
  - İ (U+0130), whose lowercase is two characters;
  - Turkish's dotless ı, which is a language's rule, not Unicode's.
- **The search** (`match_at`, so `find`, `count`, `matches_on` and the highlighting) compares characters as `a == b || fold(a) == fold(b)`.
- **gui::terminal::found_after_output** keeps the found match on its text after output. Each row the main screen scrolled into a full history dropped the oldest row, so the match's line number falls by one for each: dropped = rows scrolled − rows the history grew by. It returns None in three cases:
  - the match's own text was dropped;
  - the history shrank (CSI 3 J, or re-wrapped);
  - the alternate screen was in use before or after, since its scrolls push nothing into the history.

  It is a pure function of the grid's counts before and after (`TextMoved`), and host-tested.
- **term:**
  - After a pane's output, with its bar open and something already counted, the found match is moved with `found_after_output` and a recount is due RECOUNT_WAIT (a tenth of a second) later.
  - The terminal's wait wakes at the earliest due recount. Each due bar is counted again and drawn with its pane.
  - A key in the bar counts at once, as before, and clears the due recount.
  - A flood of output with the bar open therefore costs at most ten counts a second (each capped at FIND_COUNT_MAX), and the last output is counted too.

## Bugs

1. **The found match could drift to another line once the history was full.** Found in review, while reading what the recount would count from. Evidence: `Search::found` is a line number from the oldest kept line. term.rs never moved it when output arrived, so after N rows scrolled into a full history it named the line N rows newer. A recount at once would have shown a wrong "n of m", and Enter would have searched on from the wrong place. The selection is cleared by new text anyway, so nothing was drawn wrong before this branch. The place only went wrong at the next Enter, and silently. Cause: line numbers in a ring that drops its oldest. Fix: `found_after_output`. Proof: `the_found_match_stays_on_its_text_as_output_arrives` covers six cases: a history not yet full, a full one, one that fills on the way, the match's own text dropped, the scroll count wrapping round u32, and the history emptied. The mutants below fail it.
2. **A test that passed whatever the alternate screen did.** Found by mutation: removing the alternate-screen check (mutant 5) passed. The test's case had the match 10 lines up and 50 rows scrolled, so the arithmetic gave None either way. Fix: the case puts the match 100 lines up, and leaving the alternate screen is checked too. Proof: mutant 5 now fails.
3. **My mutation script restored files with an old modification time** (my tooling, not the code). Python's `shutil.move` of the saved copy kept the copy's time, which was earlier than the mutant's build, so cargo did not rebuild after a restore. The first test run after the mutants then ran the last mutant's build and failed. Fix: the script now touches each restored file, and every file was touched and all tests run again after the mutants. Recorded because a mutant result that leaves a stale build behind can look like a pass or a failure of the real code.

## Tests

- `cd console && cargo test --release`: 72 pass. New: `a_search_matches_every_scripts_letters_whatever_their_case`. It covers:
  - Greek with final sigmas, Cyrillic, ẞ against ß, the Kelvin sign, the long s, a titlecase digraph, Cherokee and the micro sign, all found;
  - ß against "ss" and İ against "i", not found;
  - every character below U+30000 folding stably (`fold(fold(c)) == fold(c)`);
  - the count agreeing with the search.
- **Cross-checked against Python's Unicode 16.0 `str.casefold()`** over all of U+0000-U+10FFFF. For every character whose full folding is a single character, `fold` gives the same as folding that character, except U+00B5 (the micro sign). That character was added to the table, and the check then finds none.
- `cd gui && cargo test --release`: 293 pass. New: `the_found_match_stays_on_its_text_as_output_arrives`.
- Mutants, by hand: 10 tried, 10 caught (5 after Bugs 2):
  - in console: the comparison back to ASCII's; the final sigma's entry removed; the long s's entry removed; a two-character lowercase taken; ASCII left unfolded;
  - in gui: the alternate check removed (mutant 5); the shrink check removed; `checked_sub` as `saturating_sub`; dropped = pushed; the u32 difference saturating.
- `FUZZ_JOBS=1 nice tools/fuzz.sh run 300 terminal` (the target runs `find` and `count` on any text with any needle), on k270-scrollback-1's corpus: coverage 6886, 1263 inputs kept, no crash (about 57 inputs a second: each makes a grid of 1.5 MB).
- user/: `cargo clippy --release --bin term` shows the same 16 warnings in term.rs as main (the static `&raw` pattern, `drop` of a surface), none new. `cargo check --release --target aarch64-unknown-none --bin term` passes.
- **Not booted.**

## What is still missing

- A needle's combining marks are not compared with a cell's: "é" typed as e and U+0301 matches only by its base letter, as before.
- Full case folding (ß as ss): it changes a match's length, which the cell-by-cell match cannot express.
- On the main screen, CSI S and deleting lines at its top move the whole screen without keeping anything. `scrolls` counts them all the same, so with a full history the found match would be moved too far, onto older text. Telling them apart would need a count of the rows kept (a grid field, so a new LAYOUT). Shells and logs do not send them; full-screen programs send them on the alternate screen, where the match is dropped anyway.
- The recount is not logged, so a boot test can see it only on the screen. The `[term] found` line is still written at each key.

## The goals

No change to the microkernel's goals: this is the terminal's own search, in user space, and a flood of output costs at most ten bounded counts a second while the bar is open.

## Testing note

Not booted. Boot steps for MaK-WSL:

1. `make run64` (or `make gui64`) and open the terminal.
2. `echo Привет ΟΔΥΣΣΕΥΣ` and `echo plain text`.

| Do | You should see |
|---|---|
| Ctrl+Shift+F, type `привет` | the word selected; the bar says `1 of 1`; the log `[term] found "привет": ... match 1 of 1` |
| Escape, Ctrl+Shift+F, type `οδυσσευς` | found (the final sigma folds to σ) |
| Escape; type `sh -c 'i=0; while [ $i -lt 20000 ]; do echo line $i; i=$((i+1)); done'`, Enter, then at once Ctrl+Shift+F and `line` | while the lines come, the bar's count grows by itself without a key (`999+` once past FIND_COUNT_MAX); when they stop, the last count is within a tenth of a second of the last line |
| Type `STRASSE` against `Straße` | `(not found)`: full folding is not done, by design |

Automated: `make gui64-test` (term's find checks, `[term] found` lines unchanged).
