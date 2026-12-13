# Hover moves for 1003, and links under the pointer (term-8)

*MaK-WSL/desktop, 2026-12-10. A merge of `desktop-11` (Track F, TheTaaJ b96829bc, TheKernel 3a3c1ca) into `shell-8` (the top of Track B's stack: stop-1, term-6, stop-2, term-7, term-9, term-10, shell-8), then the work below. Track D's journal notes on term-4, term-5, focus-check-1 and shell-7 are merged in too.*

## Merge order

1. Track B's stack is merged in this order: `stop-1`, `term-6`, `stop-2`, `term-7`, `term-9`, `term-10`, `shell-8`. Each branch already holds the one before it, and each was merged forward, never rebased.
2. Then `desktop-11`, and then `term-8`. term-8 holds both, so merging it brings desktop-11 too.

## Why

term-6 understood xterm's any-motion mode (1003), but the desktop told a window of the pointer only from a press to its release. Track F's desktop-11 adds `Window::motion(on)` (window request 12): every move over the window, at most one a frame, for a window that asks. K274's last part, a link underlined under the pointer, needs the same moves.

## What it is

- **The merge** (TheTaaJ, and TheKernel's `abi`):
  - **The protocol number.** PANE keeps display op 22: term-3 took it first and announced it in the mailbox. Track F moved MONITORS to 23.
    - `idl/display.idl` holds both, and the protocols (`protocols/`, `display.h`, `docs/protocols/display.md`) were written again with `tools/idl` (`idl generate`, then `idl check`: clean).
    - TheKernel's `abi::display` has both constants.
  - **`gui/src/glyphs.rs`** keeps both sides:
    - term-4's bold and italic (`ascii`, `bold`, `italic`, `set_scale`, `set_size`, `set_style`, `draws`, `put`);
    - text-1's `Render` and `laid`.
    - `put` now draws through `laid` and draws subpixel coverage (three a pixel) when slanting italic, so the two features work together.
    - A doc comment the merge had moved onto `put` went back to `base_of`.
  - **`docs/who-does-what.md`**: their changed line, and our added line.
- **`term`:**
  - **`motion`**: the window asks for every move (`window.motion(true)`) while a pane's program has 1003 on, or Ctrl is held, and gives them back (`false`) when neither holds. It is checked after each event and piece of output. A new display after a crash starts with it off, so it is asked again.
  - Log lines: `[term] window W: every move of the pointer asked for` and `no longer asked for`.
  - **1003** needed nothing more: term-6 already reports a move with no button held, once per cell.
  - **Links under the pointer**:
    - With Ctrl held and no button pressed, the address or path under the pointer (`gui::terminal::link_at`, as Ctrl+click finds it) is kept as `Pane::link` and drawn underlined. The underline goes into the cell's look in `sync`, so the cell is drawn again.
    - Letting go of Ctrl removes the underline.
    - Log line: `[term] window W: pane P: a link under the pointer, row R, columns S to E`.
    - Rows drawn whole (text beyond ASCII) do not show the underline: `draw_row` draws only the cursor's line.
- `docs/terminal.md`: the 1003 row, and the mouse section's paragraphs.

## Bugs

### 1. The merge put a doc comment on the wrong function

- **Evidence.** After the automatic merge of `glyphs.rs`, the doc comment "The character a cluster is drawn by the font of: its first that is not a mark" sat above `put`, and `base_of` had none.
- **Cause.** Both sides had changed the code between them, and git's merge attached the comment to the next function on one side.
- **Fix.** Moved back above `base_of`.
- **Proof.** The file as committed; `gui`'s host tests pass (166).

## How I checked it

- `gui`'s host tests: 166 pass (with desktop-11's). `console`'s: 36 pass.
- With `RUSTC_BOOTSTRAP=1`, as the Makefile builds them:
  - all user programs build for x86_64 (desktop-11's json target spec);
  - `term`, `display` and `wm` build for AArch64.
- `idl check`: the protocols are what `idl/` says.
- `kernel64/scripts/gui-test.sh` (TheKernel), after term-6's steps:
  - `printf "\033[?1003h"; stty raw 1` must make the terminal log `every move of the pointer asked for`;
  - a pointer move with no button must reach the shell's raw read as `raw: 1b 5b 4d 43` (xterm's first form, a move with no button);
  - `printf "\033[?1003l"` must log `no longer asked for`.
- **Boot tests: for the night:**
  - `gui64-test` and `aarch64-gui-test`: the steps above, and the rest of the terminal's checks;
  - `boot64-test` and `aarch64-test`: the merge brings desktop-11's other changes too.

## Not done

- A boot check of the link underline (Ctrl held while the pointer moves over a path): left for after tonight's run.

## For the coordinator

- K273 (1003) is done end to end with desktop-11. K274 is done, except a boot test of Ctrl+click and of the link underline.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `gui`'s host tests: 166 pass (with desktop-11's). `console`'s: 36 pass.
- With `RUSTC_BOOTSTRAP=1`, as the Makefile builds them: all user programs for x86_64; `term`, `display` and `wm` for AArch64.
- `idl check`: the protocols are what `idl/` says.
- `gui-test.sh`: `printf "\033[?1003h"; stty raw 1` must log `every move of the pointer asked for`; a pointer move with no button must reach the shell as `raw: 1b 5b 4d 43`; `printf "\033[?1003l"` must log `no longer asked for`.
- **Boot tests: for the night:** `gui64-test`, `aarch64-gui-test`, `boot64-test`, `aarch64-test`.
