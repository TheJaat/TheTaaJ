# Chapter 15's code quotes brought back to the code (docs-ch15-quotes)

*Journal entry #NNN · MaK-WSL/desktop (Track F, wave 6 of 2026-12-10): documentation only. Stacked on `text-1`, merged after it.*

## What changed

Chapter 15 quotes code with the file and line it comes from. Three of the quotes, and one number, no longer matched the code they named, after this lane's own branches changed it:

- **`Surface` and `region`** (`gfx/src/lib.rs`): the quote's lines moved from 189-231 to 225-266. The code is unchanged; text-1 put the linear-light mixing above it.
- **`Window::part`** (`gui/src/desktop.rs`): it now asks `hidden()`, not `minimised`. desktop-4's virtual desktops made a window on another desktop as untouchable as a minimised one. The quote follows, the line numbers too (288-310), and a sentence says what `hidden()` covers.
- **The window manager's pointer** (`gui/src/wm.rs`): the lines moved from 235-264 to 249-278.
- **`WINDOWS_MAX`** is 32 since desktop-3, not 8 as the chapter said.

The who-does-what row says the same.

## Bugs

1. **The chapter quoted code that was no longer there.**
   - **Evidence:** the three quotes compared with the files they name, read after text-1. One said `minimised` where the code says `hidden()`; two pointed at lines that now hold other code. The chapter also gave the old window count.
   - **Cause:** the branches that changed the code (desktop-3, desktop-4, text-1) did not update the chapter's quotes of it.
   - **Fix:** the quotes and their line numbers set to the code as it is, and the count to 32.
   - **Proof:** each quote compared again, line for line, with its file at this branch.

## Limits

- **Nothing checks a quote against its file.** The next change to these functions can leave them stale again. A tool that compares each `file:lines` quote with the file would catch it; none exists yet.

## Testing note

Documentation only: no code, no build or boot test changes. The quotes were checked by reading each against its file at this branch.
