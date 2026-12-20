# The keyboard layout in use, shown in the panel (layout-shown-1: K234)

*Journal entry #1080 · MaK-WSL/desktop, 2026-12-18. On `input-1`, after bounce-mouse-keys-1. Branch `input-2`, second commit. No kernel change. Boot tests: none changed; not booted.*

## Why

layouts-2 listed this under "What is still missing": "Which layout is in use is not shown on the screen". Alt+Shift switches Russian to US and back, but only the display's log said which of the two the keys made. A person typing had to type a letter to find out. Every desktop shows the layout in its panel (GNOME's `en`/`ru` indicator, the Windows task bar's ENG/РУС) and has its screen reader say the switch.

## What changed

- **`input`:**
  - `Keyboard::shown_layout` is the layout the panel shows: the one in use whenever the chosen one is not US. So Russian shows `ru`, and `us` after Alt+Shift, which tells which of the two the keys make now;
  - with US chosen it shows nothing. Alt+Shift has nothing to switch to there, and a panel that shows nothing for US is the panel every boot test has always seen;
  - `Layout::short` gives the name as shown: at most six letters, the room the clock leaves (38 pixels at 6 a letter). It is the name itself, except Colemak's `cmk`, the Colemak project's own short form.
- **`display`, where it is drawn:**
  - **The place:** the panel's band already holds the clock (K119): the hour and minute in large letters, then "UTC" small in their lower half. The name goes small in the empty upper half above "UTC", in the clock's own colour, inside the clock's rectangle (`Desktop::clock`), so nothing else in the band moves.
  - **Drawn again when it changes:** the clock's rectangle is damaged at each Alt+Shift switch and each choice of layout (`display layout`, the settings window).
- **The screen reader** says each switch: "Keyboard layout us." It speaks only when the reader is on, as every `say` does. The log line `[display] layout: ru -> us (Alt+Shift)` is as layouts-2 made it.
- **`documentation/15-graphics-desktop-and-input.md`**: a paragraph after Alt+Shift's.

**The boot tests, looked at first** (`kernel/kernel64/scripts`):
- gui-test is the only test that changes the layout: `display layout dvorak` and back to `us`, with no screendump between and no click near the clock. Its screendumps (`panel`, `contrast`, `zoom`, `light`, `end`, `wall-*`) are all taken with US chosen, so they show nothing new;
- `check-screen.py` samples the band's amber in its middle, far from the clock;
- no matched log line changes. The only new line is spoken, and only with the reader on.

## Bugs

None found.

## Tests

- `cd input && cargo test`: 178 pass, 1 new, `keyboard::tests::the_panel_shows_the_layout_in_use_unless_us_is_chosen`:
  - US chosen, nothing is shown, and Alt+Shift switches nothing;
  - Russian shows `ru`; after Alt+Shift, `us`; after it again (Shift first this time), `ru`;
  - US chosen again shows nothing;
  - every short name is 1 to 6 letters; Colemak's is `cmk`.
- **Mutation:** `shown_layout` returning the chosen layout instead of the one in use: the test fails (it shows `ru` after the switch).
- **Builds:** `cargo check --release` of `display`, `shell`, `search` and `settings` for x86_64 and aarch64-unknown-none: no errors, no warnings.
- Not booted (no QEMU in this session), so the name's place has not been seen on a screen. The arithmetic: "12:34" at scale 2 is 60 pixels, then a 6-pixel gap, leaving 38 of the clock's 104 pixels; the longest short name, `dvorak`, is 36.

## What is still missing

- **No click on the name** to choose a layout (GNOME's indicator is a menu). The settings window does that.
- **Only the display knows the layout.** A window cannot ask which layout is in use; the settings window still sends a choice without reading it back (as before).
- **One pair:** US is the only second layout (layouts-2's limit), so the name is the chosen layout or `us`.

## The goals

| Goal | Kept, and how |
|---|---|
| The microkernel's line | Nothing in the kernel: the display draws it from its own keyboard state |
| Correctness | One host-tested rule (`shown_layout`) for what is shown; drawn inside the clock's rectangle, damaged at every change |
| Security | Nothing new: no message, no new way to set a layout |
| Speed | With US chosen nothing is drawn; otherwise a few letters when the clock's rectangle is drawn, which it already is every minute |

## Testing note

- Ordinary boots: no matched line or screendump region changes. With US chosen (every boot's default, and every screendump in gui-test) nothing is drawn, and the reader's new words are only spoken with the reader on.
- **For a night test:** gui-test's layout step could take a screendump while Dvorak is chosen and check that the clock's upper right (the 38 pixels after the time) holds navy letters, and that it is empty again after `display layout us`.
- **By hand:**
  - `display layout ru`: `ru` appears small above "UTC";
  - Alt+Shift alone: it reads `us`, and with the reader on (Ctrl+Alt+S) "Keyboard layout us" is said; Alt+Shift again: `ru`;
  - `display layout us`: the name goes.
