# Find and replace in the editor (edit-1)

*MaK-WSL/desktop (Track B), 2026-12-11, in the night of development only (the user: no night test). Stacked on `voice-1` (by merge, never rebased). It changes `gui::text` (the editor's engine), `edit`, edit-test (TheKernel) and `docs/using-taaj.md`. Searched first: `edit` had find (Ctrl+F, J49) and go to line, and no replace on any branch (`git log --all --grep replace` over `gui/src/text.rs` and `edit.rs`).*

## Why

An editor without replace makes the user retype every change one at a time.

## What it is

- **Ctrl+R** (and Search → Replace in the menu bar) asks what to replace, then what to put in its place, each in a dialog (K121's field). After that it selects the next match from the cursor and asks "Replace this one?" with three buttons:
  - **Replace** (Enter): the match is replaced, and the editor moves on to the next one.
  - **Stop** (Escape): nothing more is replaced.
  - **All**: every match in the text is replaced, from its start. The status line says `replaced N`.
  - Stop is the second button because the dialog answers Escape with button 1, and Escape must never mean "all".
  - In the status line (no dialog) the same choices are Enter, `a` and Escape/Ctrl+G.
- **Replace-all is one undo.** It is the whole text taken out and the new one put in, recorded as two changes undone as one. Ctrl+Z puts every match back at once.
- **Edge cases (the coordinator's list):**
  - **A replacement that holds what it replaces** ("a" with "aa") never loops. All looks for each match only after the last replacement it put in. One at a time, the next match is looked for after what was just put in. Round at the start, only the user's Enter goes on, never the editor by itself.
  - **An empty search is refused** ("nothing to replace"), since it would match everywhere, forever. An empty replacement is allowed: the matches are taken out.
  - **A match never spans a line's end**, as find's never did. `ba` is not found in `ab\nab`.
  - **Multi-byte and combining characters.** The text is chars, so 日本 and ú match like any letter. A match must be **whole clusters**: `e` is not found inside an é written as `e` + U+0301, and `e\u{301}` written whole is found. This is `matches_at`, which uses `script::extends`, the same rule the cursor's clusters use.
- **Find follows the same rule.** This is a change to Ctrl+F: before, `e` was found inside a two-character é.

## Bugs

1. **Escape would have replaced everything.** The first order of the buttons was Replace, All, Stop. `edit` answers Escape as button 1 (`answered(1)`, for OK/Cancel dialogs), which made Escape mean All. I found it by reading edit's key handling before any commit. The order is now Replace, Stop, All, and a comment says why.

## How I checked it

- `cargo test` in `gui/`: 177 (3 new) and the toolkit lock's 4:
  - `replace_asks_at_each_match_and_all_replaces_the_rest`: the dialogs' order; Enter replaces and selects the next; `a` replaces the other two ("replaced 2"); Ctrl+Z undoes all of them at once, then the first; Escape stops with nothing changed; an empty replacement takes the match out; "nothing more to replace".
  - `a_replacement_holding_what_it_replaces_ends`: "a" with "aa" over `a b a\naa` gives `aa b aa\naaaa` (4) and ends; one at a time it asks once more at most; an empty search is refused and nothing is asked.
  - `replace_matches_within_lines_and_whole_clusters`: no match across a line's end; 日本 → にほん, ú → u; `e` is not found in `cafe\u{301}` but is in `fe`; `e\u{301}` → é; find skips the e of a combining é.
- `edit` builds for x86_64 and AArch64.
- Boot check added to `edit-test.sh` (TheKernel), in window 5 after the menu's go to line (line 2): Ctrl+R, `line`, `LINE`, then Enter at the match. It checks `asked in a dialog: replace this one`, `replace: This` and `nothing more to replace`, and that utf8 on the disk has `second LINE`. The byte count is the same (65).
- **Boot tests: for the night:** `edit64-test` (x86_64 and AArch64).

## Not done

- Regular expressions, and case-insensitive matching.
- A match across a line's end (a search with a line break in it). The dialog's field takes one line.

## For the coordinator

- Merge after `voice-1`. TheKernel's commit (edit-test) first.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 177 (3 new) and the toolkit lock's 4:
  - `replace_asks_at_each_match_and_all_replaces_the_rest`: the dialogs' order; Enter replaces and selects the next; `a` replaces the other two ("replaced 2"); Ctrl+Z undoes all of them at once, then the first; Escape stops with nothing changed; an empty replacement takes the match out; "nothing more to replace".
  - `a_replacement_holding_what_it_replaces_ends`: "a" with "aa" over `a b a\naa` gives `aa b aa\naaaa` (4) and ends; one at a time it asks once more at most; an empty search is refused and nothing is asked.
  - `replace_matches_within_lines_and_whole_clusters`: no match across a line's end; 日本 → にほん, ú → u; `e` is not found in `cafe\u{301}` but is in `fe`; `e\u{301}` → é; find skips the e of a combining é.
- `edit` builds for x86_64 and AArch64.
- Boot check added to `edit-test.sh` (TheKernel), in window 5 after the menu's go to line (line 2): Ctrl+R, `line`, `LINE`, then Enter at the match. It checks `asked in a dialog: replace this one`, `replace: This` and `nothing more to replace`, and that utf8 on the disk has `second LINE`. The byte count is the same (65).
- **Boot tests: for the night:** `edit64-test` (x86_64 and AArch64).
