# Words for edit's keys (edit-6)

*MaK-WSL/desktop (Track B), 2026-12-11, in the night of development only (the user: no night test). Stacked on `term-18`, which it continues directly. It changes `gui::text` and `docs/using-taaj.md`. Searched first: nothing on any branch.*

## Why

The keyboard has always sent Ctrl+Left and Ctrl+Right (the shell moves by words with them), but edit read them as plain arrows. There was no way to take out a word at once. And Delete in the indentation took one space, where edit-5's Backspace takes a stop.

## What it is

- `Editor` keeps Control from `set_modifiers` (`protocol::CONTROL`), as it keeps Shift.
- **Words:** letters, digits and `_` are a word's characters. Blanks separate words. Any other character is punctuation, and a run of it is a word of its own, as in other editors: `foo(bar);` is `foo`, `(`, `bar`, `);`.
  - The helpers go cluster by cluster: a cluster is the class of its first character, so an accent never parts from its letter, decomposed (`e` + U+0301) or not.
  - The helpers are `word_class`, `word_before` and `word_after`.
- **Ctrl+Left / Ctrl+Right:** Ctrl+Left moves back over blanks and then the run before them; Ctrl+Right moves over blanks and then to the end of the run after them. At a line's start or end they go to the line before or after, as the plain arrows do. With Shift held they select.
- **Ctrl+Backspace / Ctrl+Delete:** they delete what Ctrl+Left or Ctrl+Right would move over, one change and one Ctrl+Z each. At a line's start or end, or with a selection, they do what Backspace and Delete do.
- **Delete in the indentation:** with only spaces before the cursor and a space under it, Delete takes out spaces up to the next stop, as far as the spaces go. This is what edit-5's Backspace does going back. After text, Delete takes one character.

## Bugs

None found in the code. One test expectation of mine was wrong: Delete from column 1 takes out three spaces to the stop at 4, not two. The test was fixed.

## How I checked it

- `cargo test` in `gui/`: 186 (1 new), and the toolkit lock's 4. `control_moves_and_deletes_by_words` checks:
  - **moves:** through `let x_1 = foo(bar);` stop by stop; past the end to the next line and back; a word selected with Shift;
  - **deletes:** Ctrl+Backspace twice and Ctrl+Delete once, then undone one by one;
  - **line ends:** Ctrl+Backspace at a line's start joins the lines;
  - **accents:** a decomposed `café` and a Greek word with a combining accent each move and delete as one word;
  - **Delete in spaces:** 6 → 2 → 0 spaces; from column 1, three to the stop; after text, one character.
- `edit` built for x86_64, with no warnings.
- **Boot tests: for the night:** `edit64-test`. Its steps are unchanged: they hold no Control with arrows or Backspace.

## Not done

- The shell's line editor (`lineedit`) already moves by words with its own rules (the shell's). The two are not unified.

## For the coordinator

- Merge after `term-18`. No TheKernel commit.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 186 (1 new), and the toolkit lock's 4. `control_moves_and_deletes_by_words` checks:
  - **moves:** through `let x_1 = foo(bar);` stop by stop; past the end to the next line and back; a word selected with Shift;
  - **deletes:** Ctrl+Backspace twice and Ctrl+Delete once, then undone one by one;
  - **line ends:** Ctrl+Backspace at a line's start joins the lines;
  - **accents:** a decomposed `café` and a Greek word with a combining accent each move and delete as one word;
  - **Delete in spaces:** 6 → 2 → 0 spaces; from column 1, three to the stop; after text, one character.
- `edit` built for x86_64, with no warnings.
- **Boot tests: for the night:** `edit64-test`. Its steps are unchanged: they hold no Control with arrows or Backspace.
