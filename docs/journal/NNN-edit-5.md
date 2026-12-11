# Home to the text, Backspace a stop (edit-5)

*MaK-WSL/desktop (Track B), 2026-12-11, in the night of development only (the user: no night test). Stacked on `edit-4` (by merge, never rebased). It changes `gui::text` and `docs/using-taaj.md`. Searched first: neither on any branch; edit-4 listed the Backspace one as not done.*

## Why

With edit-4's indentation, Home landed in the blanks, and taking a stop out took four Backspaces.

## What it is

- **Home** goes to the first character after the line's indentation (spaces and tabs); pressed there, to the line's start, and again back. A line with no indentation: the start, as before. With Shift it selects the same way.
- **Backspace** with only spaces before the cursor takes out back to the stop before (TAB, 4): 6 spaces become 4, 4 become 0, as one change and one Ctrl+Z. After any other character, or with a tab among the blanks, it takes one character, as before.

## Bugs

None found.

## How I checked it

- `cargo test` in `gui/`: 184 (1 new), and the toolkit lock's 4. `home_goes_to_the_text_then_the_start_and_backspace_takes_a_stop`:
  - Home on an indented line goes to the text, then the start, then back; Shift+Home selects to the text;
  - no indentation goes to the start; a tab counts as indentation;
  - Backspace takes 6 spaces to 4 and 4 to 0, and one undo puts a stop back;
  - after text, or after a tab, it takes one character.
- The existing tests that press Home on lines with no indentation pass unchanged. edit-test's lines have no indentation either, so its steps are unchanged.
- **Boot tests: for the night:** `edit64-test` (unchanged steps, run for the new keys' sake).

## Not done

- Delete taking a stop forward.

## For the coordinator

- Merge after `edit-4`. No TheKernel commit.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 184 (1 new), and the toolkit lock's 4. `home_goes_to_the_text_then_the_start_and_backspace_takes_a_stop`:
  - Home on an indented line goes to the text, then the start, then back; Shift+Home selects to the text;
  - no indentation goes to the start; a tab counts as indentation;
  - Backspace takes 6 spaces to 4 and 4 to 0, and one undo puts a stop back;
  - after text, or after a tab, it takes one character.
- The existing tests that press Home on lines with no indentation pass unchanged. edit-test's lines have no indentation either, so its steps are unchanged.
- **Boot tests: for the night:** `edit64-test` (unchanged steps, run for the new keys' sake).
