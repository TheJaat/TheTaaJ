# Copy and paste

*Journal entry #NNN · a step, MaK-WSL/desktop's K120 and K41, on K?-lost-key (keys held, not dropped) and K44 (the terminal's own channel, and before it K115, the terminal a program of its own). Text selected in one window can be copied and pasted into another - and only when the user says so with the keys: Ctrl+Shift+C, Ctrl+Shift+V.*

## Why

The first thing anyone does with two windows. K120 wanted something to select text in to copy from: the terminal, a program of its own since K115, now is one.

## How it works

- **The clipboard is the window server's** (`display`): it sees every key, so it is the one place that can tell the user's Ctrl+Shift+C from a program's wish. A program cannot fill the clipboard on its own, nor read it: the display asks, and hands out.
- **Copy**: Ctrl+Shift+C - never passed to the window, neither its key codes nor its bytes (Ctrl+C's 0x03 would stop the shell's program) - sends the window with the focus `Event::Copy`. It answers `Request::Copied(length)` with a memory object of its own (READ, DUPLICATE, TRANSFER) holding the text. The display keeps it as the clipboard - if that window was the one asked, and only once; anything else is closed and said so.
- **Paste**: Ctrl+Shift+V sends the window with the focus `Event::Paste(length)` with a read-only copy of that memory object. The text never travels in messages, so it may be longer than one: up to 64 KiB (`CLIPBOARD_MAX`).
- **`taaj::window`**: `Window::copy(text)` answers a copy; after an `Event::Paste`, `Window::pasted` reads the text that came with it (the window keeps that memory until then, and closes it).
- **The terminal** (`term`): the pointer selects - from the cell the left button went down on to where it comes up, row by row as terminals do - drawn inverted; text arriving clears it. Copy takes the selected cells, each row's blanks at its end left out, rows joined by a line's end. A paste is typed to the shell, a line's end as Enter's "\r".
- **counter** copies what it shows ("clicks: 2"); **the editor** takes a paste as if typed - control bytes left out, so that a pasted Ctrl+Q does not quit - and says it has nothing to select yet (J49).

## Bugs

**1. The protocol's tests knew every event there was.** Two host tests failed at first: one that only CLOSE fits in one byte (COPY does too now), and one that used byte 9 as "no such event" (COPY is 9). Both changed to say what is true now.

## How I checked it

- **Host**: `gui` (COPY and PASTE there and back; COPIED among the requests; COPY with something after it, PASTE cut short, and 11 as no such event).
- `gui64-test`, `aarch64-gui-test`: passed - copied from counter and pasted into the terminal (`echo clicks: 2`), and "Welcome" selected in the terminal, copied and pasted back.
- `make test64`: one part failed, main's - `aarch64-test`'s `max` boot: interrupts masked for 35 ms, and 14 ticks counted when they came back on (3 to 9 allowed; the other boots of the night: 3 or 4) - the emulated machine running behind under the load, its 35 ms taking far longer; `make test64-again` then passed it - every part has passed. And whole, every part, with lost-key and K44's last commit merged in (rule 15).

## What is still missing

- The editor's own selection (J49), to copy from it.
- Selecting by keys in the terminal, and a selection that follows the text as it scrolls.
- Text other than plain bytes (a type with it, as desktops have), and the primary selection (middle-click paste).

## Testing note

```
make gui64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `[counter] copied "clicks: 2"`, `[display] copied 9 bytes from window 2 "counter"`, `[display] pasted 9 bytes into window 1`, `[shell] line: "echo clicks: 2"` |
| | `[term] copied 7 bytes`, `[shell] line: "echo Welcome"` |

By hand, in `make run64`: drag across text in the terminal, Ctrl+Shift+C; type `echo ` and Ctrl+Shift+V, Enter.

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`
