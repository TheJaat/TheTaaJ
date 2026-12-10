# The keys move between panes by the keyboard (term-9)

*MaK-WSL/desktop, 2026-12-10. Stacked on `term-7`. The rest of K271 (moving between panes by the keyboard). term-8 (desktop-11 merged, with `Window::motion` for xterm's 1003) is to come after this. It waits for Track F to move MONITORS off display op 22, which PANE keeps. Since term-9 is pushed, term-8 will be brought in by a merge, not a rebase.*

## Why

Since term-3, the keys moved from pane to pane only by a click. Every other terminal with splits has keys for it.

## What it is

- **`gui::terminal::neighbour(panes, from, direction)`**, pure geometry on what `arrange` gives:
  - Of the panes wholly on that side of `from`'s rectangle, it picks the nearest.
  - If several are as near, it picks the one sharing the most of `from`'s edge, then the first in `arrange`'s order.
  - A pane that is only diagonally there, sharing none of the edge, counts only after every pane that shares some.
  - At the window's edge the answer is None.
- **`term`**: Ctrl+Shift with an arrow gives the keys to that pane, redraws (the pane with the keys is underlined in the tabs' bar), and logs `[term] window W: pane P has the keys (Direction)`. The key's own bytes are dropped. These keys are not the display's: its arrows are Ctrl+Alt (virtual desktops) and the key-move mode.
- `docs/terminal.md`: the row in the tabs-and-panes table.

## Bugs

None found.

## How I checked it

- `gui`'s host tests: 153 pass. The new `the_keys_move_to_the_pane_that_way` builds a tab split three ways:
  - left; on the right, top above a bottom that is split again;
  - each direction from each pane, the edges, a pane not shown, and a single pane.
- `term` builds for x86_64.
- `kernel64/scripts/gui-test.sh` (TheKernel), after pane 3's `exit`, in tab 2's two panes:
  - `ctrl-shift-right` must give pane 2 the keys;
  - `ctrl-shift-left` must give them back to pane 1;
  - a second `ctrl-shift-left` at the window's edge must log nothing more. It is checked as exactly one `pane 1 has the keys (Left)` line.
- **Boot tests: for the night:** `gui64-test` and `aarch64-gui-test`.

## For the coordinator

- K271: every part of it is now built. A boot check comes with it for the night.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `gui`'s host tests: 153 pass. The new `the_keys_move_to_the_pane_that_way` builds a tab split three ways:
  - left; on the right, top above a bottom that is split again;
  - each direction from each pane, the edges, a pane not shown, and a single pane.
- `term` builds for x86_64.
- `kernel64/scripts/gui-test.sh` (TheKernel), after pane 3's `exit`, in tab 2's two panes:
  - `ctrl-shift-right` must give pane 2 the keys;
  - `ctrl-shift-left` must give them back to pane 1;
  - a second `ctrl-shift-left` at the window's edge must log nothing more. It is checked as exactly one `pane 1 has the keys (Left)` line.
- **Boot tests: for the night:** `gui64-test` and `aarch64-gui-test`.
