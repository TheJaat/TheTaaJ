# settings-layouts-1: every keyboard layout in the settings window (K234)

*Journal entry #NNN · MaK-WSL/desktop (Track F, 2026-12-11: development only). On Track D's `theme-1`, which changes the same rows (the coordinator: a small branch of its own). Boot tests: for a night test.*

## What was missing

The settings window's Keyboard row offered us and dvorak only. desktop-5's German and French, and layouts-1's UK, Spanish and Italian, could be chosen only with `display layout NAME` or `search`. A user who doesn't use the shell could not reach them.

The coordinator asked: if `user/src/bin/settings.rs` is a MaK-WSL desktop file, add them here. It is not named in `docs/lanes.md`. Its history is MaK-WSL's desktop work (K121, K127) and Track D's `theme-1`, done at Track F's request, so it is done here.

## What changed

- **A "More layouts" row** under "Keyboard", with de, fr, uk, es and it. Each sends `abi::display::LAYOUT` with its place in `input::Layout::ALL` (2 to 6), as the Keyboard row's buttons send 0 and 1.
- **A row of its own, not seven buttons in one:** beside the 170-pixel label, seven buttons in 440 pixels are 26 pixels each, too narrow for "dvorak" (6 characters of 12 pixels). Five two-letter buttons fit in a row.
- **The window is 40 pixels taller** (420), so every row keeps the height it had. The rows above "Keyboard" are where they were.
- **Stacked on `theme-1`:** it changes the same lines (the height, the row count and the Theme row's neighbours). On top of it, these lines merge with no conflict.

## Bugs

None found.

## Limits

- **Values the display doesn't know are refused:** a display without desktop-5 (de, fr; not yet merged) or layouts-1 (uk, es, it) drops them, and the layout stays as it was (`Layout::ALL.get`). So this branch is safe to merge in any order, and each button works once its layout is merged.
- **Which layout is chosen now is not shown,** as for the other rows: the window sends, and does not read back.

## Testing note

- `make user64` builds it. The boot tests that open the settings window (edit-test's `Enter` on "Pointer speed 0") press only the first button, which has not moved.
- **For a night test:** with layouts-1 merged, Tab to "es" and Enter. The display must log `[display] keyboard layout: es`.
