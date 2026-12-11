# The editor opened at a place, and Ctrl+click on `file:line` (edit-3)

*MaK-WSL/desktop (Track B), 2026-12-11, in the night of development only (the user: no night test). Stacked on `edit-2` (by merge, never rebased). It changes `gui::text`, `gui::terminal`, `edit`, the shell (`user/src/bin/shell.rs`: the terminal's OPEN, K274), edit-test (TheKernel), `docs/using-taaj.md` and `docs/terminal.md`. Searched first: edit took only `FILE`, and no branch had a place.*

## Why

Compilers, grep and test output write `file:line:column`. Going there meant opening the file, then Ctrl+L and the number. Now a Ctrl+click on the place in the terminal, or `edit file:12`, gets there at once.

## What it is

- **`edit +LINE[:COLUMN] FILE`** (as vi) and **`edit FILE:LINE[:COLUMN]`**. The second applies only when no file has that whole name and the name before the place is a file. Otherwise the whole is the name, a new file if need be.
  - `gui::text::place_argument` and `split_place` read them: digits only (no sign, no space, no other script's digits). A number too big for a usize is the most there is.
- **`Editor::go_to_place(line, column)`**, from 1. Clamping:
  - past the last line, the last;
  - past a line's end, its end;
  - 0 as 1;
  - on a combining mark, back to its letter's start.
  - It logs `[edit] opened at line L, column C`. Ctrl+L's go-to uses it too.
- **Ctrl+click on `/path:12:5`** (the coordinator's conditions):
  - `gui::terminal::link_at` already kept `:12:5`; a colon after it, as in `a.c:12:5: error`, is a sentence's and dropped.
  - `gui::terminal::open_link` decides: **the program, and its arguments one by one** (`edit`, `+12:5`, `/path`). The choice of program (`opener`) moved there from the shell, unchanged.
  - **The shell starts the program directly** (`Shell::open_clicked`: `program_image`, `start`, a job as `&` makes one). Before, it made the line `edit '/path' &` and queued it as typed, so the shell's language read it. That was safe only because abi's `opened` lets no quote through. Now the clicked text, a program's output, is never parsed: a `;` or `$(...)` in it is just letters of a name.
  - **A path not starting with '/' is refused** (`NotOpened::NotAbsolute`, the coordinator's check), so it can never be read as an option (`-x:3`) or a place (`+3`). Every argument before the path is made by open_link (`+` and digits). link_at already finds only paths starting with '/', and OPEN takes no other: this is the third wall.
  - **A path with a control character is refused** before anything is looked up ("a path with a control character in it is not opened"). abi's `opened` already refuses them; this is the second wall.
  - One change follows: the program starts at the click, even while another program runs in the foreground. Before, it waited for the prompt, as typed text does.

## Bugs

1. **A name clash, found by the compiler.** `go_to` already existed (the pages' private move to a row), so the new public one is `go_to_place`.

## How I checked it

- `cargo test` in `gui/`: 180 (2 new), and the toolkit lock's 4:
  - `places_after_names_and_going_to_them`: `/src/main.rs:12:5`, `notes:7`, `a:b:3` (a colon in the name), `a:x:3:4`. Eight non-places (`notes:`, `:12`, `a:1x`, a sign, a space, Arabic-Indic digits...). A 23-digit line is usize::MAX. `+12`, `+12:5`, and seven bad `+` forms. go_to_place clamps to the last line's end, takes 0 as 1, and moves from an accent back to its e.
  - `a_clicked_path_opens_with_its_place_as_separate_arguments`:
    - a file, a file with `:12:5` and `:12`;
    - a file whose own name ends in `:3` (itself);
    - a picture and a directory with a place (opened without it);
    - a missing one, with the lookup's error;
    - **`/x;rm -rf $(echo y)`, alone and with `:2`: one argument, exactly that text**;
    - `/a;b` missing;
    - **five control characters (a newline, before or after the place, ESC, CR, U+0085): refused, with a lookup that panics if called**;
    - **nine paths not starting with '/' (`-x:3`, `-x`, `--help`, `+3`, `+3:1`, `./a.c:3`, `a.c:3`, empty, `~/a`): refused, not looked up**; every argument before the path is `+` and digits; link_at finds no path in `-x:3` or `./a.c:3`;
    - link_at keeps `/src/a.rs:12:5` in `error at /src/a.rs:12:5: no`.
- `edit` and `shell` build for x86_64 and AArch64.
- Boot check added to `edit-test.sh` (TheKernel): after `cat utf8`, `edit +2:3 utf8` must log `opened at line 2, column 3`, and `edit utf8:9` must log `opened at line 3, column 1` (clamped). edit now ends cleanly six times, not four.
- **Boot tests: for the night:** `edit64-test` (x86_64 and AArch64). No boot test Ctrl+clicks a path yet (K274's never did); the decision is host-tested.

## Not done

- A boot test that Ctrl+clicks `file:line` in the terminal (pointer positions over text).
- Non-ASCII paths in OPEN: abi's `opened` takes printable ASCII only, as before.

## For the coordinator

- Merge after `edit-2`. TheKernel's commit (edit-test) first.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 180 (2 new), and the toolkit lock's 4:
  - `places_after_names_and_going_to_them`: `/src/main.rs:12:5`, `notes:7`, `a:b:3` (a colon in the name), `a:x:3:4`. Eight non-places (`notes:`, `:12`, `a:1x`, a sign, a space, Arabic-Indic digits...). A 23-digit line is usize::MAX. `+12`, `+12:5`, and seven bad `+` forms. go_to_place clamps to the last line's end, takes 0 as 1, and moves from an accent back to its e.
  - `a_clicked_path_opens_with_its_place_as_separate_arguments`:
    - a file, a file with `:12:5` and `:12`;
    - a file whose own name ends in `:3` (itself);
    - a picture and a directory with a place (opened without it);
    - a missing one, with the lookup's error;
    - **`/x;rm -rf $(echo y)`, alone and with `:2`: one argument, exactly that text**;
    - `/a;b` missing;
    - **five control characters (a newline, before or after the place, ESC, CR, U+0085): refused, with a lookup that panics if called**;
    - **nine paths not starting with '/' (`-x:3`, `-x`, `--help`, `+3`, `+3:1`, `./a.c:3`, `a.c:3`, empty, `~/a`): refused, not looked up**; every argument before the path is `+` and digits; link_at finds no path in `-x:3` or `./a.c:3`;
    - link_at keeps `/src/a.rs:12:5` in `error at /src/a.rs:12:5: no`.
- `edit` and `shell` build for x86_64 and AArch64.
- Boot check added to `edit-test.sh` (TheKernel): after `cat utf8`, `edit +2:3 utf8` must log `opened at line 2, column 3`, and `edit utf8:9` must log `opened at line 3, column 1` (clamped). edit now ends cleanly six times, not four.
- **Boot tests: for the night:** `edit64-test` (x86_64 and AArch64). No boot test Ctrl+clicks a path yet (K274's never did); the decision is host-tested.
