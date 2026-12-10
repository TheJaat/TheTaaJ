# desktop-14: drag and drop (K233)

*Journal entry #NNN · MaK-WSL/desktop (Track F, 2026-12-10): K233's drag and drop. Stacked on `browse-plan-1`. Boot tests: for the night (the user's rule since 2026-12-04: develop in the day, test at night).*

## What was missing

K233 (working with windows) left drag and drop (desktop-4's journal). Its note there was the design to follow: a drag started by the program on the user's own press, its text offered to the window it is let go over, as a paste. No branch had begun it: every branch, the mailbox and docs/items were searched first.

## What changed

- **Window request 14, `Drag(length)`, with a memory handle** (`idl/window.idl`, `idl/abi.lock`, `gui::protocol`; `protocols`, its C header and `docs/protocols/window.md` written by `make idl`). The length is 1 to CLIPBOARD_MAX. The next free window request is 15 (mailbox 92).
- **`Window::drag(text)`** (`user/src/window.rs`): the text goes in a new memory object, sealed (J58) so that what is dropped is what was dragged. The display gets a read-only copy of the handle.
- **`gui::drag`** (new, host-tested):
  - `far_enough`: a held press becomes a drag once it has moved 8 pixels either way, so a shaky click stays a click.
  - `label`: the text's first line, at most 28 characters ("..." if cut). What the display's built-in font can't draw becomes '?'.
  - `label_rect`: where the label goes, below and right of the arrow, moved left or up near the screen's right edge or foot.
- **The display** (`user/src/bin/display.rs`):
  - **The user's own press:** `pressed` is the window the held press's `Deliver` reports go to, from the first report with buttons to the release (buttons 0). A drag is taken only from that window, one at a time, its memory holding what it says. Anything else is closed, and the reason is logged (`[display] window N: a drag refused - ...`).
  - **The label** follows the pointer: each move damages where it was and where it goes, and it is drawn over the windows, beside the notices.
  - **The drop:** at the release, the window whose content is under the pointer is found in the display's copy of the desktop, as the wheel's is. If it isn't the window the drag came from, it is sent the text as `Event::Paste`, the memory handed on. Its focus doesn't change.
  - **Nothing dropped:** let go elsewhere (the desk, a frame, the same window), Escape pressed while dragging (which the display takes before the focused window gets it), or the dragging window closed. The log says which.
  - **Its log lines:** `[display] window N drags L bytes: "label"`, `[display] dropped L bytes from window N on window M "title"`, `[display] drag from window N: let go over ..., nothing dropped`, `... cancelled by Escape`.
  - **The screen reader** says "dragging ...", "dropped on ...", "nothing dropped", or "drag cancelled".
- **fileman:** a row pressed with the left button and moved 8 pixels drags its file's full path, never "..", and is tried once a press. While it drags, the moves are the display's. Let go over a terminal, the path is typed at the prompt (`term`'s paste); over `edit`, it goes in at the cursor.

## Bugs

1. **A drag could outlive its window.** Found reading the first draft, before any boot.
   - **Cause:** the drag ended only at a release (`Deliver` with buttons 0) for the window the press went to. If that window closes while the press is held, the window manager may never send its release. The drag would then stay, and the next unrelated click's release would drop the closed window's text wherever it was let go.
   - **Fix:** closing a window ends its press and cancels a drag it started (`close`), logged as `[display] drag from window N: its window closed, nothing dropped`.
   - **Proof:** by reading, and the build. A boot step for it is the night's (Limits).

2. **A dropped name could have run a command** (the coordinator's review, 2026-12-10).
   - **Evidence:** a drop is a paste, and `term` pastes through its line discipline, which turns each newline into an Enter (`Discipline::paste`). A file named `a` + newline + `rm -r ~`, dragged from fileman onto a shell, would have typed its first line and run its second. An escape in a name would have reached a program as a control sequence. `term` has no bracketed paste yet that could mark the text as pasted.
   - **Cause:** the drag took any text, as the clipboard does.
   - **Fix:** a drag with a control character anywhere in its text is never started, and never taken. That covers C0 (newline, carriage return, tab, escape), DELETE, C1 (U+0080 to U+009F, a one-character CSI among them), and text that isn't UTF-8. One check, `gui::drag::safe`, used three times:
     - `Window::drag` refuses to send it;
     - fileman doesn't start a drag of such a path, and logs why;
     - the display maps the whole text and refuses it, logged as `a drag refused - its text has a control character`, whoever sent it. This is the check that counts.

     The text is refused whole, not cleaned: what would arrive would not be the name the user dragged.
   - **The same path as a paste:** the drop and Ctrl+Shift+V's paste now both build their message with `gui::drag::as_paste`. A program takes them one way: through `term`'s line discipline today, and through its bracketed paste once it has one (Track B's).
   - **Proof:** `text_with_a_control_character_is_never_dragged` (names with spaces and accents taken; newline, carriage return, escape, tab, DELETE, Ctrl+C, U+009B and bytes that aren't UTF-8 refused) and `a_drop_is_the_same_message_as_a_paste` (the same bytes) pass, among `gui`'s 172.
   - **Left for Track B:** Ctrl+Shift+V's paste has the same newline-is-Enter path for text that was copied, not dragged. Bracketed paste (mode 2004) in `term` and the shell would mark both as pasted. **Done in `term-16`** (Track B, 2026-12-10): pastes and drops at the shell prompt are bracketed and inserted as text - newlines shown, Enter needed - and an ESC inside pasted text is dropped.

## Limits

- **Text only.** A file is dragged as its path, which every program that takes a paste understands. Dropping a file into another program as the file itself (a copy, a move) needs fileman to take drops and a kind with the text. That is a later step.
- **No drop on fileman itself, nor between two fileman windows.** fileman takes no paste yet.
- **The target is found by the display, not the window manager.** The display's copy of the desktop is the window manager's, applied decision by decision, and the wheel already uses it. If the manager ever placed windows the display doesn't know of, this would have to move to it.
- **No boot step yet.** A step needs the pointer on fileman's row and then on the terminal, but the drivers' steps are fixed coordinates and fileman's window is placed at run time. A step could move the pointer to the place the log gives for fileman's window if the drivers could read a coordinate from the log. That is a change to the step drivers, for the night's test work.

## Testing note

- **Host:**
  - `cd gui && cargo test`: 172 + 4 passed, including `gui::drag`'s 5 tests (two for bug 2) (a shaky click stays a click; the label is the first line, cut and drawable; the label stays on the screen; a control character is never dragged; a drop is a paste's message) and the protocol's round trips with `Drag(1)` and `Drag(CLIPBOARD_MAX)`, with 0 and past CLIPBOARD_MAX refused both ways.
  - `make idl`, `make idl-check`: passed.
  - `cd protocols && cargo test`: 41 passed, `window_requests_are_gui_s` with its 20 cases.
  - `make unsafe-check`: passed. It builds the x86_64 and AArch64 programs. The display's new `unsafe` (reading the label from the mapping) has its SAFETY comment.
  - `tools/lanes-check.py` passed. `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For the night:** by hand, or in a step once the drivers can aim at a logged place: `fileman /www`, a row dragged onto the terminal, then `[display] dropped ... on window 1` and the path at the prompt.
