# The main screen wrapped again after a full-screen program (term-21)

*Journal entry #NNN · MaK-WSL/desktop (Track B of the MaK-WSL/sched session), 2026-12-11. On `term-20`. Boot tests: for the night.*

## Why

From term-19's "Not done", the next most visible leftover (the coordinator's order: my journals' leftovers, most user-visible first).

term-19 wraps the text again when the window's width changes, but not while a full-screen program has the alternate screen. No program of TheTaaJ's own uses it yet (`edit` is a window of its own), but ported ones will (`vi`, `less`: J48). The main screen set aside was left as it was. When the program ended, it came back cut at the new width, its long lines' ends hidden: what term-19 fixed for every other resize.

## What it is

- **`Grid::main_size`:** the main screen's columns and rows when it is set aside (`enter_alternate`). Every row of it was already kept.
- **`leave_alternate`:** the main screen comes back at that size, its cursor placed as there. If the window's size is different now, it is resized as any main screen is (`resize`): wrapped again by `reflow` (history and screen), the cursor on its character.
- **Why not while it is aside:** its space is the scratch that `reflow` uses. It could not be wrapped then without more memory, and the console takes none (the kernel's console uses the crate too).
- **`adopt`:** after a crash, the main screen's wrap marks are held to the widest row there can be, not to the current width. It keeps its own size.
- **`LAYOUT` 0x5447_0005:** the grid has a new field. The comment now also says what 4 (term-19) was.
- `docs/terminal.md` says it.

## Bugs

None in the code that was there. This item was left not done by term-19.

## How I checked it

- `cargo test` in `console/`: 45 (1 ignored, the cost measurement). New: `the_main_screen_is_wrapped_again_when_it_comes_back`:
  - the main screen at 20 columns with a 26-character line and a prompt;
  - the alternate screen shown, resized to 8x4 and to 11x6, written on;
  - back: every logical line whole, the long line wrapped at 11, the cursor after `$ `, and typing goes on there;
  - set aside again and widened to 40: joined again.
  - The test fails if `leave_alternate` only takes the new size (checked).
- `term` built for x86_64 and AArch64, with no warnings.
- **No boot test exercises it:** no program on the test disks uses the alternate screen. The host test is the proof. Boot tests: for the night (`gui-test`, unchanged behaviour otherwise).

## Not done

Nothing of this item.

## For the coordinator

- Merge after `term-20`. TheKernel is unchanged; the kernel stays at term-20's.
- `LAYOUT` changes again (4 to 5). If term-19, term-20 and term-21 merge in one night, a crashed terminal's kept text comes back blank only once.

## Testing note

- `cargo test` in `console/`: 45 (1 ignored, the cost measurement). New: `the_main_screen_is_wrapped_again_when_it_comes_back`:
  - the main screen at 20 columns with a 26-character line and a prompt;
  - the alternate screen shown, resized to 8x4 and to 11x6, written on;
  - back: every logical line whole, the long line wrapped at 11, the cursor after `$ `, and typing goes on there;
  - set aside again and widened to 40: joined again.
  - The test fails if `leave_alternate` only takes the new size (checked).
- `term` built for x86_64 and AArch64, with no warnings.
- **No boot test exercises it:** no program on the test disks uses the alternate screen. The host test is the proof. Boot tests: for the night (`gui-test`, unchanged behaviour otherwise).
