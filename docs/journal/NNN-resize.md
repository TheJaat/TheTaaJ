# Windows resized by their corner

*Journal entry #NNN · a step, MaK-WSL/desktop's K40, its second part (written on MaK-WSL, 2026-11-29). Entry 213 did minimise and the task bar; this is the rest of K40: a window's bottom-right corner can be dragged, and the window takes the new size - the terminals with more or fewer rows and columns, counter laid out again. A program that does not know how keeps its size.*

## Why

A window's size was fixed by its program when it opened. A terminal of 64x20 (entry 207) is small for `ls -l`, and the first terminal fills most of the screen; now each can be the size its user wants.

## How it works

- **The window protocol** (`gui::protocol`): `Event::Resize { width, height }` - the server asks the program to draw at that size - and `Request::Resized { width, height }`, the answer, with a memory object of the new pixels (READ and TRANSFER, as at OPEN). The program may answer with a size near the one asked (a terminal, whole cells). A program that does not answer keeps its size.
- **`gui::desktop`**: the grip, a 12-pixel square in the content's bottom-right corner (`Window::grip`, `Part::Grip`). A press there, and the left button let go elsewhere, says `Response::resize` - the content's size grown or shrunk by how far the pointer went, at least 64x32, at most the screen. Nothing changes yet: `set_size` gives the window its new size, its top-left corner staying where it was, when the program has answered.
- **`gui::wm`**: `Decision::Resize` (the manager's), `Report::Sized` (the server's: the program answered, at this size) - so both `Desktop`s take the size the program chose. And `Report::Reset` now says how far the cascade has gone (bug 1).
- **`display`**: carries out `Resize` by sending the program `Event::Resize` and noting it asked; takes a `Resized` only when asked, and only memory big enough for the size said, no bigger than the screen; then the old pixels go, the window takes the size (`[display] window N resized to WxH`), and the manager is told. It draws the grip over the content's corner (`toolkit::draw_grip`, three diagonals, light on dark).
- **`taaj::window::Window::resize`**: a program makes new pixels of the size it will draw at, draws, and its next `damage` hands them over first - so the server shows the old pixels until the new are whole.
- **counter**: lays itself out again at the new size (`draw_all`: the label as wide as the window, all drawn, one damage).
- **`term`**: as many whole cells as fit in the size asked, the window made exactly that (`[term] window N: now 39x15`); the grid made that size (`console::Grid::resize`: the text kept from the top left; rows lost at the bottom take the text up, so the cursor's line stays shown; cells coming into view blank); all drawn again. `stty size` answers the new size, and `term` now says what it answered, for the record (`told its size`) - on AArch64 the second shell's own answer is only on its screen.
- **edit**: not yet - its text area is laid out once; it says so and keeps its size.
- **The test** (`gui64-test`, `aarch64-gui-test`): counter's grip dragged 60 right and 40 down - asked for 300x150, drawn at it, the window that size, and its close box, moved with it, then closes it; the second terminal's grip dragged to make it 480x312 - 39x15 cells - and `stty size` there says 39x15.

## Bugs

**1. A window manager started again put new windows somewhere else.** The first run with the second terminal's resize failed: the drag at its grip landed on the first terminal. A new window opens where the cascade puts it - (200, 150), then 32 further each time - and the window manager counts. The test crashes the manager (entry 210); the new one counted from the start, and put the second terminal at (200, 150), while the server had shown it at (232, 182) and logged that, as its own `Desktop` counted on. Now the server tells a new manager how far the cascade has gone (`Report::Reset`'s `cascaded`, `Desktop::set_cascaded`), and new windows go where they would have.

**2. After a long `ls`, the serial terminal took no more keys** - entry 203's, found by this step's `make test64`. `aarch64-keys-test` failed: after `fs stall 6` and the `ls` that waits for the new file service, nothing typed reached the shell - `ls`, `disk stall 6`, `display deaf 3` with its long line, `display stall 6`, `stty size`, `stty raw 3` - until F11 hung the serial driver and init replaced it. Since entry 203 the terminal takes keys only when the shell says it waits (abi::display::READ), and the shell sent READ once and forgot it; `ls`'s listing had just filled the serial driver's queue, so the READ found it full and was dropped, and the driver went on keeping what was typed, unseen. A new driver starts as if asked, which is why F11 ended it. Now the shell waits for room a while (`READ_PATIENCE`, 20 ticks), and past that keeps the READ and sends it again each tick it waits (`read_unsent`) until it goes. On the PC the terminal reads its queue at once; on the serial line, under `make test64`'s load, the queue filled.

## How I checked it

- **Host**: `console` (a smaller grid keeping the cursor's line, a bigger one blank where nothing was, the limits); `gui` (the protocol's new messages, a resize of no size refused; the grip's place, a drag asking for a size, nothing changed until `set_size`, the limits, a window closed while its grip is held; `Resize` decided and `Sized` taken; a new manager carrying on the cascade; the grip drawn).
- `gui64-test`, `aarch64-gui-test`: counter's resize passed at once; the terminal's failed (bug 1); with it fixed, both passed.
- `make test64`: passed but `aarch64-keys-test` (bug 2). With it fixed, `aarch64-keys-test` alone: passed; and, as the fix is the shell's, `make test64` again: passed but three parts, none this step's, all under a load average near 9 - `kill64-test` (the shell got `killcheeck`: a key repeated, K?-repeat-under-load), `aarch64-test` (three boots' kernel selftest, fscheck's "a silent service: gave up after over a second" and "silent while stalled", before any window program runs), `gdb64-test` (gdb's connection to the stub timed out). `make test64-again`: all three passed.

## What is still missing

- **Feedback while dragging**: nothing moves until the button is let go - no outline of the new size.
- **edit** keeps its size.
- **Every side**: only the bottom-right corner resizes; no edges, no maximise.
- **The first terminal after a crash** comes back at its first size, not the one it was given: its text is kept for that size (`Grid::adopt`), and a terminal that crashed while smaller finds a grid of another size and starts blank.

## Testing note

```
make gui64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `[display] window 2: its program is asked to draw at 300x150`, `[display] window 2 resized to 300x150`, `[counter] resized to 300x150` |
| | `[term] window 3: now 39x15`, then `[term] window 3: told its size, 39x15` |

By hand, in `make run64`: `terminal`, then drag the new window's bottom-right corner; let go - the terminal fits as many cells as there is room for; `stty size` says how many.

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`
