# desktop-11: pointer moves for windows that ask (any-motion, hover)

*Journal entry #NNN · MaK-WSL/desktop (Track F, 2026-12-10): the coordinator's item, from Track B's term-6 ("For the coordinator" in its journal). Stacked on `desktop-10`. Boot tests: for the night (the user's rule since 2026-12-04: develop in the day, test at night).*

## What was missing

`Desktop::pointer` sent a window the pointer's reports only from a press in it until all buttons were up (the grab). A move with no button held reached nobody.

term-6 (TheTaaJ `0e50be8c`) built xterm's mouse mode 1003, any-motion, which reports every move. In TheTaaJ's terminal it could never see a move without a button held. Hover in any program (a drawing program's cursor, a button lit under the pointer) had the same gap.

## What changed

- **The protocol (`gui::protocol`, `idl/window.idl`):**
  - **The request:** `Request::Motion(on)`, request 12, one byte, 0 or 1. The program's call for it is `taaj::window::Window::motion(on)`.
  - **Generated files:** `make idl` regenerated `protocols/src/window.rs`, `protocols/include/taaj/window.h`, `docs/protocols/window.md` and `idl/abi.lock`. The lock gains one line; no released layout changed.
  - **Tests:** `protocols`' cross test now also holds `Motion` to the same bytes in both descriptions.
- **The desktop (`gui/src/desktop.rs`):**
  - `Window::motion` is the flag, off when a window opens, set with `Desktop::set_motion`.
  - When no press is under way and no button is held, a move over the content of a window with the flag gives `Response::hover = (id, x, y)` in the content's coordinates.
  - **Not sent:** over the frame, over another window, over the desktop, while the menu is open over the windows, or while a button pressed outside every window is held.
  - **Unchanged:** a press and its moves to the release are the grab's, through `deliver`.
- **The window manager (`gui/src/wm.rs`):** it decides every delivery from its own copy of the desktop, so it is told the flag (`Report::Motion`, 10) and answers a hover with `Decision::Hover` (16), apart from `Deliver`. That keeps the display able to coalesce hovers without guessing which deliveries were hovers.
- **The display (`user/src/bin/display.rs`):**
  - **It records the flag:** `Request::Motion` sets the flag in its own copy, keeps it, and tells the manager.
  - **One move a frame:** a `Hover` decision is held, and only the batch's last is sent, once the batch is read, before composing. A mouse that reports many moves a frame sends the program one.
  - **Order:** any `Deliver` (a press, a release) sends the held move first, so a program sees moves and buttons in the order they came.
  - **The event:** what is sent is the same `Event::Pointer` with `buttons` 0, as term-6's proposal asked. A program that asked needs nothing new to read it.
- **Kept across restarts:**
  - **A display started again:** the flag is in the window's kept state as byte 13's second bit, beside `minimised` in its first. The layout is unchanged; a display that kept no flag reads 0 there.
  - **A new window manager:** the display tells it after the windows' `Existing` reports. This applies both on a manager's `Hello` and when windows come back from a display's hold.

**What the terminal needs to do (Track B's, not done here):** `term` asks for `Window::motion(true)` while a pane's program has asked for 1003, and `motion(false)` when none has. term-6 already ignores moves with `buttons` 0 unless a pane asked.

## Bugs

None found in the code changed. The first draft of the new desktop test opened the menu with no entries. `set_menu` refuses that, so the test's "no hover under the open menu" check failed. The test now gives the menu entries and asserts it is open; the code was right.

## Limits

- **No "left the window" event.** A program hears nothing when the pointer leaves its content: no `buttons` 0 report from outside, no leave. xterm's 1003 reports only inside the window too. A hover highlight therefore stays lit until the pointer comes back or the program decides otherwise. A leave event would be a new event in the protocol.
- **Only the window under the pointer**, never one beneath it. The top window under the pointer gets the moves only if it asked.
- **One a frame** is one a batch of the display's loop: at most BATCH messages read before drawing. On an idle screen each move is its own batch and is sent straight away.

## Testing note

- **Host:**
  - `cd gui && cargo test`: 153 + 4 passed. New tests:
    - `moves_with_no_button_go_only_to_windows_that_asked` (the desktop): nobody asked, then asked, frame and other window and desktop, the grab's press-drag-release through `deliver`, a button held from outside, the open menu, turned off;
    - `a_window_that_asked_is_sent_moves_with_no_button` (the manager);
    - the kept state holding `motion` beside `minimised`;
    - `Motion` and `Hover` in the round trips of every report and decision;
    - `Request::Motion` encoded and decoded, 2 and an empty one refused.
  - `cd protocols && cargo test`: 41 passed, including the cross test with `Motion`.
  - `make idl-check`: passed.
  - `make user64 user-aarch64` (no warnings) and `make unsafe-check`: passed.
- **For the night:** `gui64-test` and `aarch64-gui-test` (the pointer, the grab, the wm's crash and the display's restart), and Track B's terminal tests once `term` asks for motion. No boot test yet sends `Motion`. The first one should come with term's side: `printf '\e[?1003h'` in a pane, then a mouse move with no button, checking the program reads a motion report.
