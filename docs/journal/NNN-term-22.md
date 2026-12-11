# Programs may ask the terminal's colours (term-22)

*Journal entry #NNN · MaK-WSL/desktop (Track B of the MaK-WSL/sched session), 2026-12-11. On `term-21`. Boot tests: for the night.*

## Why

From term-17's "Not done": colours (OSC 4, 10, 11). The coordinator's order: my journals' leftovers, most user-visible first. Its condition: queries are answered only in the fixed `rgb:RRRR/GGGG/BBBB` form, never echoing program-supplied text, and that is host-tested.

Programs ask whether the screen is dark or light (OSC 11 with `?`; `vim`'s `background`, `delta`, `bat`), and what a palette entry is. TheTaaJ's terminal answered nothing, so such a program waited for its timeout and then guessed.

## What it is

- **`Grid::set_default_colours(text, background)`:** the terminal tells each pane's grid its own colours: at the start, and in every turn of its loop, so a theme or high-contrast change and a new pane are covered. A grid that was never told (the kernel's console) answers nothing.
- **Answered:**
  - `OSC 10 ; ?` and `OSC 11 ; ?`: the text's and background's colours.
  - `OSC 4 ; N ; ? [; N ; ? ...]`: palette entry N's (xterm's 256, `console::palette`), at most four in one request (`COLOUR_QUERIES`: the replies' room is 128 bytes).
- **The answer is made from numbers only** (`reply_colour`): `ESC ] kind ; [N ;] rgb:RRRR/GGGG/BBBB ESC \`.
  - The index is parsed (1 to 3 digits, 0-255) and written back by the terminal (`decimal`): `001` is answered as `1`.
  - Anything but a bare `?` is not answered.
  - So no request can make the terminal "type" bytes of the program's choosing to the shell, the classic reply injection.
- **Setting colours is not done:** `OSC 10;rgb:...` and the like are ignored. The terminal's colours are the user's (theme, high contrast).
- **`LAYOUT` 0x5447_0006:** the new field.
- `docs/terminal.md`'s OSC row says it.

## Bugs

None. This item was left not done by term-17.

## How I checked it

- `cargo test` in `console/`: 46 (1 ignored). New: `colours_asked_are_told_in_a_fixed_form_only`:
  - nothing answered before the terminal says its colours;
  - OSC 11 and 10, BEL- and ST-terminated, answered exactly;
  - OSC 4 with `001` and `9` answered as 1 and 9;
  - these get no answer: a set, `?;ESC[31mrm -rf /`, `?rm -rf /`, `?x`, an index `1x`, 256, an empty index, OSC 12;
  - six palette queries: every byte answered is of the fixed form;
  - a changed theme is answered as it is now.
- `term` built for x86_64 and AArch64, with no warnings.
- Boot tests: for the night (`gui-test`; no program on the disks asks yet).

## Not done

- OSC 8 and OSC 7: the next branches, with the coordinator's conditions.
- Setting colours (OSC 4/10/11 with a colour, OSC 104/110/111 resets), by choice, as above.

## For the coordinator

- Merge after `term-21`. TheKernel is unchanged.
- `LAYOUT` goes to 6. term-19 to term-22 merged in one night cost one blank kept screen.

## Testing note

- `cargo test` in `console/`: 46 (1 ignored). New: `colours_asked_are_told_in_a_fixed_form_only`:
  - nothing answered before the terminal says its colours;
  - OSC 11 and 10, BEL- and ST-terminated, answered exactly;
  - OSC 4 with `001` and `9` answered as 1 and 9;
  - these get no answer: a set, `?;ESC[31mrm -rf /`, `?rm -rf /`, `?x`, an index `1x`, 256, an empty index, OSC 12;
  - six palette queries: every byte answered is of the fixed form;
  - a changed theme is answered as it is now.
- `term` built for x86_64 and AArch64, with no warnings.
- Boot tests: for the night (`gui-test`; no program on the disks asks yet).
