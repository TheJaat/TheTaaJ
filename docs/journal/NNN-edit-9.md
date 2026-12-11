# Patterns: a work budget, and Unicode (edit-9)

*Journal entry #NNN · MaK-WSL/sched (Track B), 2026-12-11. On `edit-8`. Boot tests: for the night.*

## Why

- **A work budget** (the coordinator's review of edit-8). Each search is linear, (text × program). A whole replace-all is not always: under leftmost-first iteration, a higher-priority thread that is still running when a lower one matches (`a.*b|a` on a line of a's) runs to the line's end before every match. So 100,000 a's cost 5 billion steps, and the editor would freeze for minutes. Find over every line has the same shape.
- **Unicode in patterns** (my pick from the desktop lane; K45 waits for J57's merge). TheTaaJ's text is Unicode, but edit-8's `\w`, `\d`, `\s` and `[:alpha:]` were ASCII only, so "é" was not a word character and Devanagari could not be searched for by class.

## What it is

### The work budget (first commit)

- `pattern::STEPS_DEFAULT` = 30 million thread steps. A step is each running thread at each position, plus the position itself.
- `Regex::replace_all(text, boundary, replacement, &mut budget)` and the new `Regex::find_within(text, from, boundary, &mut budget)` return `Err(Error::TooSlow)` when the budget runs out. Whatever is left of the budget is written back, so one budget covers a whole file. `find_at` stays unbounded; it is used where a single search is all that is asked.
- The editor (gui/src/text.rs) gives each Find and each Replace All one budget of `steps` (`STEPS_DEFAULT`, smaller in the unoptimised tests). When it runs out, the message is "pattern too slow on this text: nothing changed" (action "too slow"). Replace All builds every new line before touching the text, so nothing has changed when it stops, and there is nothing to undo.
- **Calibration** (measured on MaK-WSL, KVM): 100 million steps took 1.5 s optimised and 52 s unoptimised, so 30 million is about half a second in a built editor. Ordinary patterns use about 10 steps a character: about 10 million on a 1 MB line, within the budget.

### Unicode in patterns

- **The data: one copy, generated.** tools/make-script-tables.py, which already wrote the script crate's tables from Unicode 16.0's own files, now also reads Scripts.txt and PropList.txt. It writes four more tables into script/src/tables.rs:
  - CATEGORY, every character's general category (3,368 ranges);
  - SCRIPT, its script (979 ranges, 171 names);
  - WHITE_SPACE (10 ranges);
  - ALPHABETIC (757 ranges), by DerivedCoreProperties' rule: Lu Ll Lt Lm Lo Nl and Other_Alphabetic.

  Re-running the script on the same files reproduces the earlier tables unchanged (checked with `diff` before adding to it). Nothing comes from the host: Python's `unicodedata` is whatever Unicode version that Python has.
- **`script::properties`** (new): `category`, `categories_named` (`Lu`, `L`, `Letter`, `LC`), `script`, `script_named` (UAX #44 loose matching: any case, `_ - space` ignored), `is_white_space`, `is_alphabetic`, `is_digit` (Nd), `is_word` (UTS #18 annex C: Alphabetic, marks, Nd, Pc, the joiners; ASCII answered without a table). Lookups are binary searches.
- **The pattern crate** depends on `script`. A class now holds `properties`, each a `(Property, negated)`, beside its ranges.
  - A property is looked up, never expanded into ranges. A class stays a few bytes whatever it names, and the program caps bound everything as before.
  - `\d \w \s` (and `\D \W \S`) are now the Unicode properties, in a class or out. `\b` uses `\w`'s definition. In edit-8, `\b` used core's `is_alphanumeric`, which leaves out marks, so a Devanagari word "ended" at its vowel signs; `\w` was ASCII.
  - `\p{..}`, `\P{..}`, `\pL`: a category, a group of categories, a script, or `Alphabetic`, `White_Space`, `Any`. An unknown name is refused with its reason, and a name is read up to 40 characters.
  - POSIX's `[[:alpha:]]` and the rest stay ASCII, as in Rust's regex crate and RE2. With Unicode spelled `\p{..}`, a person can choose either.
  - Smart case: `has_capitals` skips a property's name (`\p{Greek}` is not a capital). With no capital, letters match in any case, in a property class too (as `[[:upper:]]` already did in edit-8).
  - edit-8's `complement` (ranges negated, for `\D` inside a class) is gone: a negated property is a flag.
- **Fuzzing with non-ASCII** (fuzz/src/bin/pattern.rs):
  - Input that is UTF-8 is used as it is. Any other byte from 0x80 up stands for one of 16 odd characters: é, ß, ẞ, Ω, ω, Devanagari KA, its vowel sign I, the virama, Devanagari 1, 日, no-break space, ideographic space, combining acute, ZWJ, 😀, U+10FFFF. So mutated bytes reach other scripts at once.
  - Every match is walked with `find_within` under the editor's budget. When the budget holds, the walk's count of non-empty matches must equal `replace_all`'s.
  - Ten new seeds in tools/fuzz.sh: properties, scripts, a mixed-script line, raw bytes.

## Bugs

- **The first budget was too big.** 100 million steps took 52 s in the unoptimised test, and its slowness pushed the parallel pathological-pattern test over its own 5 s limit (7.2 s). Fixed: the budget was measured optimised and cut to 30 million, and the tests use a 2 million budget of their own (the editor's `steps` field).

- **edit-8's `\b` cut words of other scripts** at their marks (core's `is_alphanumeric` leaves out Mn and Mc, so "नमस्ते" had word edges inside it). Found while writing the Unicode tests. Fixed by giving `\b` `\w`'s definition; tested with `\b\w` on "नमस्ते दुनिया", which finds only the two first letters.

## How I checked it

- **`cargo test` in `pattern/`:** 12 pass, run twice. The new `a_replace_all_over_its_budget_stops_with_too_slow` covers:
  - `a.*b|a` on 100,000 a's with a 2 million budget: `TooSlow`, the budget spent;
  - `a|a.*b` on the same line: done, 100,000 replaced, using about a million steps;
  - `find_within`: refuses when out of budget, and finds within it;
  - the message.
- **`cargo test` in `gui/`:** 196 pass (192 in the library, 4 in its other test target; edit-8 had 191 + 4 = 195: one test added, none lost). The new `a_replace_all_too_slow_changes_nothing` covers the editor: the action "too slow", the message, the text unchanged, and Ctrl+Z with nothing to undo. Then `a|a.*b` replaces all 100,000.
- **Unicode:**
  - `cargo test` in `script/`: 19 pass, 3 of them new. They cover categories (also inside UnicodeData's First/Last ranges, and Cn), scripts (Common, Inherited, Unknown), loose names, the properties, and that every table is sorted and disjoint (what the binary searches need).
  - `cargo test` in `pattern/`: 14 pass, run three times in a row. New: `unicode_classes_and_properties` (`\w`, `\b`, `\d`, `\s` across scripts; `\p` and `\P` by category, group, long name and script; POSIX classes ASCII; smart case; five refusals) and `property_classes_stay_small` (a 900-character pattern of property classes compiles to at most 200 instructions and runs).
  - `cargo test` in `gui/`: 197 pass, 193 + 4. New: `a_pattern_finds_other_scripts_by_property`, covering Replace All with `\p{Devanagari}+`, group swaps under Unicode `\b\w`, and Find of `\p{Greek}+`.
- **Fuzzed 180 s** (`FUZZ_JOBS=2`): 3.48 million runs, coverage 3,598, no crash, no timeout, no out-of-memory.
- **Size:** the `edit` program (x86_64, release) grew from 579,896 to 652,960 bytes (+71 KB): the four new tables.
- **The timing tests made load-proof** (step 3; the coordinator's review). In one full run, `pathological_patterns_finish_fast` took 7.1 s against its 5 s limit while the machine was busy (2.1 s alone). A night run would flake the same way.
  - So pattern/'s tests count work instead of timing it. `steps(run)` returns the thread steps a search or replace used: the budget's unit, the same count on a busy machine as on an idle one.
    - Each pathological pattern on 100,000 a's must stay within (text + 1) × (program + 1) steps: the linear bound itself.
    - `(a?){30}a{30}b` on 4 times the text takes at most 4.04 times the steps.
    - Both 1 MB replace-alls (`(k\d)=(v)`, and `a|a.*b`) take at most 10 times the steps (+10) for 10 times the text; the first also at most 4 steps a character.
  - The time ratios (best of three) came out too. With 32 busy loops on the 16 CPUs, `a|a.*b` measured 533 ms for 100k and 12.5 s for 1M (23×) and failed: a ratio of two timings is not load-proof either. Steps show linearity and the single pass. Past the steps, a match costs only its own captures and replacement.
  - The editor's two tests lost their wall-clock limits. Ending is guaranteed by the budget, and pattern/ counts the steps.
  - Checked: `pattern/`'s 14 tests pass idle (2.2 s, down from about 6) and twice under 32 busy loops (load average 27; 21 s and 22 s, all passing). gui: 197 pass.
- The editor (`edit`) builds; the fuzz target compiles.

## Not done

- No Find All or count in the editor: only Find (one match) and Replace All exist, and both have the budget.
- **The tables could be smaller.** CATEGORY as (first, last, value) takes 12 bytes a range. Storing only each range's first character, with every range listed including Cn, would about halve it.
- Not taken: `\p{Script_Extensions=..}`, `\p{Name=value}` forms, other binary properties, Unicode case folding beyond core's lowercase (edit-2's smart case), and `\X` (a cluster: the editor already matches whole clusters only).

## For the coordinator

- Merge after `edit-8`. TheKernel unchanged.
- `script/` gains `properties` and four generated tables (tools/make-script-tables.py now also reads Scripts.txt and PropList.txt; the earlier tables are unchanged). `pattern/` now depends on `script`. Lockfiles updated: fuzz, gui, libc, pattern, protocols, user.

## Testing note

- `cargo test` in `script/`: 19 pass (properties, sorted tables). `cargo test` in `pattern/`: 14 pass, with no wall-clock limits: work is counted in steps, so a loaded night machine cannot flake them (the work budget: `a.*b|a` on 100k a's stops TooSlow; Unicode classes and `\p{..}`). `cargo test` in `gui/`: 197 pass, 193 + 4 (Replace All too slow leaves the text and undo untouched; scripts by property). Fuzzed 180 s with non-ASCII input: no crash, no timeout. Boot tests: for the night.
