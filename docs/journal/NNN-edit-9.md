# Patterns: a work budget, and Unicode (edit-9)

*Journal entry #NNN · MaK-WSL/sched (Track B), 2026-12-11. On `edit-8`. Boot tests: for the night.*

## Why

- **A work budget** (the coordinator's review of edit-8). Each search is linear, (text × program). A whole replace-all is not always: under leftmost-first iteration, a higher-priority thread that is still running when a lower one matches (`a.*b|a` on a line of a's) runs to the line's end before every match. So 100,000 a's cost 5 billion steps, and the editor would freeze for minutes. Find over every line has the same shape.
- **Unicode in patterns** (my pick from the desktop lane). TheTaaJ's text is Unicode, but edit-8's `\w`, `\d`, `\s` and `[:alpha:]` were ASCII only, so "é" was not a word character and Devanagari could not be searched for by class.

## What it is

### The work budget (first commit)

- `pattern::STEPS_DEFAULT` = 30 million thread steps. A step is each running thread at each position, plus the position itself.
- `Regex::replace_all(text, boundary, replacement, &mut budget)` and the new `Regex::find_within(text, from, boundary, &mut budget)` return `Err(Error::TooSlow)` when the budget runs out. Whatever is left of the budget is written back, so one budget covers a whole file. `find_at` stays unbounded; it is used where a single search is all that is asked.
- The editor (gui/src/text.rs) gives each Find and each Replace All one budget of `steps` (`STEPS_DEFAULT`, smaller in the unoptimised tests). When it runs out, the message is "pattern too slow on this text: nothing changed" (action "too slow"). Replace All builds every new line before touching the text, so nothing has changed when it stops, and there is nothing to undo.
- **Calibration** (measured on MaK-WSL, KVM): 100 million steps took 1.5 s optimised and 52 s unoptimised, so 30 million is about half a second in a built editor. Ordinary patterns use about 10 steps a character: about 10 million on a 1 MB line, within the budget.

## Bugs

- **The first budget was too big.** 100 million steps took 52 s in the unoptimised test, and its slowness pushed the parallel pathological-pattern test over its own 5 s limit (7.2 s). Fixed: the budget was measured optimised and cut to 30 million, and the tests use a 2 million budget of their own (the editor's `steps` field).

## How I checked it

- **`cargo test` in `pattern/`:** 12 pass, run twice. The new `a_replace_all_over_its_budget_stops_with_too_slow` covers:
  - `a.*b|a` on 100,000 a's with a 2 million budget: `TooSlow` within seconds, the budget spent;
  - `a|a.*b` on the same line: done, 100,000 replaced, using about a million steps;
  - `find_within`: refuses when out of budget, and finds within it;
  - the message.
- **`cargo test` in `gui/`:** 196 pass (192 in the library, 4 in its other test target; edit-8 had 191 + 4 = 195: one test added, none lost). The new `a_replace_all_too_slow_changes_nothing` covers the editor: the action "too slow", the message, the text unchanged, and Ctrl+Z with nothing to undo. Then `a|a.*b` replaces all 100,000.
- The editor (`edit`) builds; the fuzz target compiles.

## Not done

- No Find All or count in the editor: only Find (one match) and Replace All exist, and both have the budget.

## For the coordinator

- Merge after `edit-8`. TheKernel unchanged.

## Testing note

- `cargo test` in `pattern/`: 12 pass (the work budget: `a.*b|a` on 100k a's stops TooSlow). `cargo test` in `gui/`: 196 pass, 192 + 4 (Replace All too slow leaves the text and undo untouched). Boot tests: for the night.
