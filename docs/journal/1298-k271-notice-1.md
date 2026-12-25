# k271-notice-1 (M8, K271): a refused split says why in the pane

*Journal entry · TheJat-WSL, 2026-12-23. On k269-reports-1 (67a745616). TheTaaJ: gui (`gui::terminal::split_refused_notice`, a test), term (the notice shown, the bar not cleared by a taken key's own bytes), docs/terminal.md, K271's row. No kernel change. This is K271's leftover named in its row: "a refused split shown only in the log".*

## Why

term-28 (entry 1104) refuses a split (Ctrl+Shift+D beside, Ctrl+Shift+E below) that would leave a pane under 8 columns or 2 rows. Only the log said so. In the window, the keys seemed to do nothing, and a user had no way to know whether the terminal had seen them, or what to do instead.

## What changed

- **gui::terminal::split_refused_notice(below)** is the text: which split was refused, the least size each pane keeps (PANE_COLUMNS_MIN, PANE_ROWS_MIN), and what makes room (a larger window, or Ctrl+Shift+W to close a pane). It is one line of printable ASCII, because term draws it cell by cell.
- **term:** a refused split puts the notice in the pane with the keys. It goes over the pane's bottom rows, inverted, the same way a link's address is shown (term-24's bar, `set_link_bar`). It stays until the next key or click, as that bar does. The log line is unchanged.
- **term:** a taken key's own bytes no longer take that bar away (Bugs 1).
- **docs/terminal.md:** the split row says the notice is shown. **K271's row:** term-28 is merged (entry 1104), and the leftover is now built.

## Bugs

1. **The notice would have gone as soon as it came.** Found in review, before any test. Evidence: the display sends a key's code (`Event::KeyCode`) and then its bytes (`Event::Key`, here Ctrl+D's 0x04). term drops those bytes for a key it takes itself (`swallow`), but the check "a key: the bar goes" ran on every `Event::Key`, swallowed or not. Cause: the bar had only ever been set by a click (a link's address), never by a key, so the case did not arise. Fix: the check skips swallowed bytes (`&& !swallowed`). Proof: by reading. term's event loop is not host-testable, so the boot step below checks it. The same change also keeps a link's address shown across a zoom (Ctrl+plus), whose bytes are swallowed too. The next key typed still takes it away.

## Tests

- `cd gui && cargo test --release`: 296 pass. New: `a_refused_split_says_why_in_plain_text`. It checks that the notice is printable ASCII, names the way and the least size, names Ctrl+Shift+W, and differs between beside and below. The old `a_split_that_would_leave_a_pane_too_small_is_refused` passes unchanged.
- Mutants, by hand: 2 tried, 2 caught (beside and below swapped; columns and rows swapped).
- Warnings:
  - user/ `cargo clippy --release --bin term`: the same 16 warnings in term.rs as main, none new.
  - `cargo check --release --target aarch64-unknown-none --bin term`: passes.
  - gui's `cargo clippy --all-targets`: none in terminal.rs.
- No fuzz: no parser of outside input changed.
- **Not booted.**

## What is still missing

- The notice covers the pane's bottom rows. A pane only 2 rows high is covered whole until the next key.
- K271's other leftovers stay as its row says: the other panes' shells and programs through a crash, and links' addresses through a crash.

## The goals

No change: the terminal's own text, made of numbers it holds, never of a program's output.

## Testing note

Not booted. Boot steps for MaK-WSL:

1. `make run64` (or `make gui64`) and open the terminal.
2. Press Ctrl+Shift+D until a split is refused: each pane must keep 8 columns, so how many it takes depends on the window.

| Do | You should see |
|---|---|
| The refused Ctrl+Shift+D | the pane with the keys says `No room for a pane beside this one: each pane keeps 8 columns and 2 rows. Make the window larger, or close a pane (Ctrl+Shift+W).` over its bottom rows, inverted; the log `[term] window N: no room to split pane P beside: ...` |
| Wait a few seconds | the notice stays (it did not go with Ctrl+D's own byte) |
| Type a letter | the notice goes, the rows under it come back, and the letter reaches the shell |
| Ctrl+Shift+E until refused, then click in the pane | the same notice with `below`, gone at the click |

Automated: `make gui64-test` (no check of this yet).
