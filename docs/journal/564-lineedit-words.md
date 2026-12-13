# One rule for words, in edit and at the shell's prompt (lineedit-words)

*MaK-WSL/desktop (Track B), 2026-12-11, in the night of development only (the user: no night test). Stacked on `edit-6`, which it continues directly. The coordinator asked for it: "the same word rules as edit, one shared, host-tested word helper rather than two rule sets". It changes:*
- *`script` (a new `words` module);*
- *`gui::text`, `lineedit`, `input` (`terminal_bytes` and the line discipline);*
- *the Makefile's `EDIT_KEYS`, and TheKernel's `typed_line.py`;*
- *`docs/using-taaj.md`.*

*Searched first: the shell's word moves were word-move's (entry 356), readline's rule; edit-6 had its own.*

## Why

edit-6 gave edit word keys with one rule, and the shell's line editor had readline's: letters and digits only, punctuation skipped. Ctrl+Right over `foo(bar)` stopped at different places in the two. And Ctrl+Backspace and Ctrl+Delete reached no program as anything but Backspace and Delete.

## What it is

- **`script::words`**, the one rule, host-tested once: `class`, `before`, `after`.
  - A character is a blank, a word's (a letter, a digit, `_`), or anything else; a run of punctuation is a word of its own.
  - The steps go cluster by cluster, a cluster taking the class of its first character, so an accent or a vowel sign never parts from its letter. The cluster before a place is found by walking back with `cluster::continues`.
- **`gui::text`** (edit) uses it; edit-6's own copy is removed.
- **`lineedit`** (the shell's prompt) uses it for Ctrl+Left and Ctrl+Right and Alt+B and Alt+F. `in_word` (readline's rule) is removed. Two new keys use it:
  - **Alt+Backspace and Ctrl+Backspace** (ESC BS or ESC DEL): the word before the cursor;
  - **Ctrl+Delete and Alt+D** (ESC [ 3 ; 5 ~, ESC d): the word after it.
  - **Ctrl+W** stays bash's: back to the blank before the word.
- **`input::terminal_bytes`:** Ctrl or Alt with Backspace now sends ESC BS, and with Delete, xterm's ESC [ 3 ; m ~. Until now the modifiers were dropped there. A program that knows neither reads ESC and the key, and takes it as the key.
- **`input::discipline`** (programs reading whole lines, such as `cat`): Ctrl+W (POSIX's WERASE) and ESC BS take back over blanks and then to the blank before the word. Both did nothing there before. Rubbing out goes character by character, as Backspace does, so a wide character or an accent is rubbed out whole. These lines keep POSIX's rule, not the editors': a line being read is not one being edited.
- **Behaviour change at the prompt:** Ctrl+Left and Ctrl+Right now stop at each part of a path (`/`, `bin`, `/`, `old`, `.`, `txt`), as in edit, where readline stopped only at the letters. That is what the coordinator asked for: the same stops in both.

## Bugs

- **edit's key decoder read Ctrl+Delete as Page Up.**
  - **Cause:** `gui::text::Keys` dropped the number before a CSI's `;` (it kept only what came after). ESC [ 3 ; 5 ~ became 5 ~, Page Up. Nothing sent it until now, so it never showed.
  - **Fix:** a `Modifier` state keeps the key's number and passes over the modifier's digits.
  - **Proof:** `gui`'s decoder test now reads ESC [ 3 ; 5 ~ and ESC [ 3 ; 3 ~ as Delete, ESC [ 5 ; 5 ~ as Page Up, and ESC BS as Backspace.
- **Wrong test expectations of mine, fixed in the tests:**
  - in `script::words`: a combining mark alone at a line's start is punctuation's class, so it is a stop of its own;
  - in `lineedit`: the old word-move test's stops, rewritten for the shared rule.

## How I checked it

- **`script`:** `cargo test` 16 (2 new).
  - `words_are_runs_of_one_class_between_blanks`: every stop forward and back in `let x_1 = foo(bar);` and `cp /bin/old.txt  new`; blanks only; an empty line; places past the end.
  - `a_cluster_is_never_cut`: a decomposed `café`, a Greek word with an accent, a Devanagari conjunct with a vowel sign, a lone mark.
- **`lineedit`:** `cargo test` 49 (1 new, 1 rewritten), and `with_sh`'s 62.
  - `ctrl_and_alt_with_the_arrows_move_by_words`: the shared rule's stops through a path, with Ctrl and Alt.
  - `words_are_deleted_by_the_same_rule_as_edit`:
    - ESC DEL and ESC BS take `txt`, `.`, `my_file`;
    - Ctrl+W takes back to the blank;
    - Ctrl+Delete and Alt+D take forward;
    - an accent goes with its letter;
    - nothing happens at the ends.
- **`input`:** `cargo test` 97 (1 new). `terminal_bytes` sends ESC BS and ESC [ 3 ; 5 ~ / 3 ; 3 ~ with Ctrl or Alt, and the plain keys as before. `ctrl_w_and_ctrl_backspace_rub_out_a_word` checks the discipline; `é` is rubbed out whole and an empty line is left alone.
- **`gui`:** `cargo test` 186, edit-6's tests unchanged against the shared helper, and the decoder's new case.
- `shell`, `edit`, `term`, `kbd`, `hid`, `usbhid` built for x86_64, and `shell`, `edit`, `term` for AArch64, with no warnings.
- **Boot check, written now and run on the next test night:**
  - the Makefile's `EDIT_KEYS` types `echo wd xyz`, then Ctrl+Backspace, `k xyz q`, Ctrl+Left twice and Ctrl+Delete;
  - `EXPECT_EDIT` wants `wd k q`;
  - `typed_line.py` knows `ctrl-backspace` and `ctrl-delete`.
- **Boot tests: for the night:** the shell's edit-keys test (`EDIT_KEYS`), `edit64-test`, `gui-test`.

## Not done

- Ctrl+Backspace in a program reading whole lines keeps POSIX's rule (back to a blank), not the editors' (above).

## For the coordinator

- Merge after `edit-6`. TheKernel: `lineedit-words` (16de2f5, typed_line.py), on `term-18`'s 7d6c294.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- **`script`:** `cargo test` 16 (2 new).
  - `words_are_runs_of_one_class_between_blanks`: every stop forward and back in `let x_1 = foo(bar);` and `cp /bin/old.txt  new`; blanks only; an empty line; places past the end.
  - `a_cluster_is_never_cut`: a decomposed `café`, a Greek word with an accent, a Devanagari conjunct with a vowel sign, a lone mark.
- **`lineedit`:** `cargo test` 49 (1 new, 1 rewritten), and `with_sh`'s 62.
  - `ctrl_and_alt_with_the_arrows_move_by_words`: the shared rule's stops through a path, with Ctrl and Alt.
  - `words_are_deleted_by_the_same_rule_as_edit`:
    - ESC DEL and ESC BS take `txt`, `.`, `my_file`;
    - Ctrl+W takes back to the blank;
    - Ctrl+Delete and Alt+D take forward;
    - an accent goes with its letter;
    - nothing happens at the ends.
- **`input`:** `cargo test` 97 (1 new). `terminal_bytes` sends ESC BS and ESC [ 3 ; 5 ~ / 3 ; 3 ~ with Ctrl or Alt, and the plain keys as before. `ctrl_w_and_ctrl_backspace_rub_out_a_word` checks the discipline; `é` is rubbed out whole and an empty line is left alone.
- **`gui`:** `cargo test` 186, edit-6's tests unchanged against the shared helper, and the decoder's new case.
- `shell`, `edit`, `term`, `kbd`, `hid`, `usbhid` built for x86_64, and `shell`, `edit`, `term` for AArch64, with no warnings.
- **Boot check, written now and run on the next test night:**
  - the Makefile's `EDIT_KEYS` types `echo wd xyz`, then Ctrl+Backspace, `k xyz q`, Ctrl+Left twice and Ctrl+Delete;
  - `EXPECT_EDIT` wants `wd k q`;
  - `typed_line.py` knows `ctrl-backspace` and `ctrl-delete`.
- **Boot tests: for the night:** the shell's edit-keys test (`EDIT_KEYS`), `edit64-test`, `gui-test`.
