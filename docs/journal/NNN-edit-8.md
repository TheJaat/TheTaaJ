# Find and replace with patterns, in linear time (edit-8)

*Journal entry #NNN · MaK-WSL/sched (Track B), 2026-12-11. On `edit-7`. Boot tests: for the night.*

## Why

edit-1's "Not done": regular expressions in the editor's find and replace. The coordinator's conditions:
- search first for an existing engine and reuse it;
- a linear-time engine (Thompson/Pike VM, no backtracking, so no back-references), with a cap on the size of compiled programs;
- one undo for a whole replace-all;
- the parser fuzzed;
- pathological patterns such as `(a*)*b` on long input host-tested to finish fast.

## What it is

### The engine: a new crate, `pattern/`

- **Searched first:** TheTaaJ's only regex engine is musl's TRE (`libc/c/musl/regcomp.c`), in libc's C part, for C programs. The editor is a Rust program that does not link libc, and TRE backtracks once a pattern has a back-reference. The shell's wildcards (`libc/src/sh.rs` `glob`) are not regular expressions. So the engine is new, `no_std` with alloc, and the module doc says why.
- **The matcher:** the pattern is parsed and compiled to a program, which a Pike VM runs: every possible match is followed at once, one step per character. A search is at most (text length) × (program length) steps.
  - Captures follow Perl's preference: the leftmost match, then the first alternative, greedy or lazy.
  - The visited set per position makes empty loops (`(a*)*`) end.
  - The empty-step walk uses an explicit stack, not recursion.
- **Syntax:** POSIX extended, with Perl's escapes:
  - `.`, classes with ranges, negation, `[:name:]` and `\d \w \s` inside them;
  - `^ $ \b \B`;
  - `( )` captured (up to 9), `(?: )` not captured, `|`;
  - `* + ? {m} {m,} {m,n}`, each lazy with a `?` after it;
  - `\` before punctuation; `\t`, `\n`.
- **Refused, with a reason** (`Error::describe`, shown in the editor):
  - back-references;
  - over `PROGRAM_MAX` (4096) instructions;
  - more than 9 captured groups;
  - nesting deeper than 64;
  - a pattern over 1024 characters, or a count over 1000;
  - syntax errors, with their place.
- **`find_at(text, from, boundary)`:** a match may start and end only where `boundary` says. The editor passes its whole-cluster rule, so "e" is never found inside "e" + a combining accent.
- **`expand`:** in a replacement, `\0`..`\9` stand for the match and its groups, and `\\` for a backslash.
- **`has_capitals`:** the editor's smart case (edit-2) for patterns. It looks past escapes (`\W`) and class names (`[:upper:]`). In any-case mode a class matches a letter's other case too.

### The editor (gui/src/text.rs)

- **Ctrl+T** in the find or replace question switches between a pattern and plain text. The question says which ("find pattern:" / "replace pattern:"), and the mode stays until it is switched back.
- **A refused pattern** is said at once ("pattern: back-references (\1) are not taken: ..."), before "with:" is asked.
- **Find** (Ctrl+F, Ctrl+N) selects the next match that is not empty. An empty match would select nothing, and Ctrl+N would find it again forever.
- **Replace one at a time:** the selection is checked to still be a match, and the groups are put into the replacement.
- **Replace all:** every match, left to right, each after the last one's end, in **one pass** over the line (`Regex::replace_all`, the coordinator's review). The new line is built while the line is scanned, and the search goes on from each match's end with the same thread lists, so nothing is allocated per match but the match. (The first version called `find_at` once per match, each call allocating two lists of (program × groups) slots.) Empty matches are passed over (`x*` with `-` turns `axxbx` into `a-b-`). As in edit-1, it is one change, so **one Ctrl+Z undoes all of it** (host-tested).
- docs/using-taaj.md has the Ctrl+T row.

### Fuzzing

- `fuzz/src/bin/pattern.rs`: a pattern, then a line after a zero byte. It compiles the pattern in both case modes, checks the cap, and walks every match as replace-all does, with an odd boundary rule, checking the ranges and `expand`.
- `tools/fuzz.sh` seeds it with nine patterns, the pathological ones among them.

## Bugs

**A failed start hid the next one** (found by this step's own tests):
- Cause: when no thread survived at a position, `find_at` went on to the next position without clearing that position's visited set. The next position's start was then taken as already visited and skipped. `\bcat` found nothing in "on cat".
- Fix: the list is cleared before moving on.
- Proof: the test `a_start_that_fails_on_an_assertion_does_not_hide_the_next`.

## How I checked it

- **`cargo test` in `pattern/`:** 11 pass, run three times in a row:
  - `replace_all_is_one_pass_over_a_long_line`: a 1 MB line with 100,000 matches, each replaced with its groups swapped, with 10 times the text taking at most 10 times the steps (counted, since edit-9: first checked as at most 12 times the time, which a loaded machine breaks). It also agrees with the one-at-a-time walk on empty matches;
  - `a_losing_lower_priority_thread_is_dropped_at_the_match`: `a|a.*b` on 1 MB of a's, a million matches; 10 times the text in at most 10 times the steps (edit-9; first timed);
  - literals, classes, anchors and edges;
  - leftmost and first-alternative preference, greedy and lazy, empty matches stepping on;
  - captures and `expand`, including the last iteration's capture and a group that took no part;
  - cluster boundaries;
  - each refusal;
  - smart case;
  - **pathological patterns** on 100,000 a's (`(a*)*b`, `(a+)+b`, `(a|a)*b`, `(.*)*x`, `(a?){30}a{30}b`, `((a*)*)*c`, ...): each ends within (text × program) steps, and `(a?){30}a{30}b` on 10k against 40k characters scales linearly (since edit-9 counted in steps, at most 4.04×; first timed: under 8×, never quadratic);
  - every pattern up to 4 characters over the 19 characters that mean something (130,000 patterns): refused or compiled and run, never a panic.
- **`cargo test` in `gui/`:** 191 + 4 pass, four of them new:
  - find and replace with groups, and one undo for a replace-all;
  - a refusal said, empty matches passed over, and a find that only matches empty saying "not found";
  - whole clusters and smart case;
  - `(a*)*b` on a 20,000-character line in the editor.
- **Fuzzed:** `tools/fuzz.sh run 120 pattern` ran 1.7 million inputs: coverage 1287, corpus 671, no crash, no timeout.
- The editor (`edit`) builds for x86_64 and AArch64, and protocols and libc resolve with the new crate (lockfiles updated).

## Not done

- **One way back over text remains**, though not the one I first wrote here.
  - The engine is leftmost-first, as Perl (not POSIX's leftmost-longest): `a|ab` means "a first", and lazy `*?` only means something under it. When a thread matches, every lower-priority thread is dropped. So `a|a.*b` never scans past its match. An earlier version of this entry named it as the slow case, which was wrong (the coordinator's review); it is now host-tested.
  - The real case is a *higher*-priority thread still running when a lower one matched (`a.*b|a` on a line of a's). It may still win, so it runs until it fails, and the next search covers that text again.
  - That cost comes with leftmost-first iteration itself; Rust's regex crate states the same worst case for its iterators. Each search is still bounded by (line × program), so nothing hangs.
- No back-references, by design. No look-around, possessive quantifiers or Unicode classes (`\p{...}`): `\w` and `[:alpha:]` are ASCII; other letters can be given in a class.
- No match across a line's end (as edit-1).

## For the coordinator

- Merge after `edit-7` (the edit-1..7 stack). TheKernel unchanged.
- A new crate, `pattern/`: added to the Makefile's host tests (after `script`), and to the fuzz targets.

## Testing note

- `cargo test` in `pattern/`: 11 pass (replace-all one pass: 1 MB, 100k matches, and `a|a.*b` on 1 MB of a's, both linear (edit-9: counted in steps); pathological patterns on 100k characters finish within seconds; linear scaling; 130,000 short patterns refused or run). `cargo test` in `gui/`: 195 pass. Fuzzed 120 s: no crash, no timeout. Boot tests: for the night.
