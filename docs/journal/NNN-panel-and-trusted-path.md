# The panel, notifications, and keys the system keeps

*Journal entry #NNN · a step, MaK-WSL/desktop's group C of 2026-11-29: K119 (a panel: a launcher, the windows, a clock; maximise), K126 (notifications, and a window asking for attention), and the first parts of K125 (a trusted path and a screen lock) and K127 (accessibility: keys, high contrast, zoom), written on MaK-WSL.*

## Why

The band at the top of the screen had the system's name and, since K40, a task bar - but no way to start a program without the terminal, no clock, and nothing that only the system could show. A window could be dragged over it, and draw whatever it liked there. Every key went to the window with the focus: a program could take them all, and a picture of a lock screen is as good as the real one if nothing can bring up the real one. And everything the pointer does to windows needed the pointer.

## How it works

**The panel (K119).** The band is the panel: the menu under the system's name, the task bar, the clock at the right end. No window goes above the task bar's foot (`Desktop::panel_foot`): a drag, a placement, a resize keep it below, so the panel is always there - and so what is drawn there is always the system's. A window may still lie in the band below that line (the terminal's frame does, on most screens).
- *The menu*: a click on the system's name opens it (`gui::desktop`'s `menu`, decided by the window manager: `Decision::Menu`), over the windows; an entry chosen is `Decision::Launch`. The display cannot start programs - only a shell may - so it asks the first terminal (`Event::Launch`), which passes it on to its shell on its keys (`abi::stream::LAUNCH`, a message no key's bytes make); the shell runs the program's line, `terminal` or `counter &`, as if typed: at once at the prompt, after the program running otherwise. Its entries are the display's list: a terminal, counter.
- *The clock*: hours and minutes, UTC (the realtime clock's; time zones are libc's, J103, and the display is not libc). The display wakes at each minute to draw it.
- *Maximise*: a third box between minimise and close (minimise moves left of it). The window manager moves the window to the panel's foot at the left edge and asks its program for the size of the screen below (the resize of K40); a second press puts back its corner and size (`Desktop::toggle_maximise`).

**Notifications (K126).** `NOTIFY` and a line of UTF-8 on the windows channel (`gui::protocol::Notice`) - from any program that may open windows, with one or not: the `notify` program sends its words. The display shows each for five seconds at the top right under the panel, over everything, three at most, the oldest going first; text beyond ASCII in DejaVu (`gui::glyphs`, entry NNN's). A window asks for attention with `Request::Attention`: its task bar button gets a red foot until it has the focus - it does not take it. `counter attention SECONDS` asks after that long.

**The trusted path (K125).** Ctrl+Alt+Delete is the display's, as Ctrl+Shift+C is: no window is told of it, its down or its up. It brings up the system's own screen (`gui::trusted`, tested on the host), over everything - no window shows through, every key goes to it, the pointer to nobody. L locks: the first time a passphrase is chosen, typed twice; it is kept as a SHA-256 of a salt and it (`crypto::sha2`), never as itself. Locked, only it opens the screen again; Ctrl+Alt+Delete while locked stays locked. Ctrl+Alt+L locks at once. A program can draw a picture of the lock screen, but not stop the keys that bring up the real one, and not draw over the panel.

**Accessibility (K127).** Everything the pointer does to windows has keys, the window manager's to decide as the pointer's are (`gui::wm::Shortcut`): Alt+Tab the next window by number (brought back if put away), Alt+F4 close, Alt+F9 put away, Alt+F10 maximise; Ctrl+Escape the menu, a digit its entry, Escape away. `display contrast on` draws the frames, the panel and the menu in black, white and yellow (`Theme::high_contrast`). `display zoom 2` (or 3) magnifies: the screen shows the part of the desktop round the pointer, each pixel a square, following the pointer (`Surface::copy_scaled_at`, as K124's scaling).

## Bugs

**1. Tests that knew where the minimise box was.** Putting the maximise box between minimise and close moved the minimise box 18 pixels left, so `gui`'s tests and `gui-test.sh`, which pressed (412, 162) for counter's minimise box, pressed its maximise box. Each now says where each box is, and the GUI test presses (394, 162).

**2. Builds while a full test ran.** Group B's `make test64` ran while this step was written; two of this step's builds ran during it. From the second on, at the lowest priority on two cores (`nice -n 19 cargo build -j 2`) - slower, out of the test's way.

**3. `notify` could not reach the window server.** In `aarch64-gui-test` it ran and ended with code 2: the shell gives "windows" only to the programs it knows open windows (`WINDOW_PROGRAMS`, counter), and notify was not one. It is now - a notification goes on the same channel windows are opened on.

**4. The ISO did not fit its EFI boot image** ("Disk full", `gui64-test`): group B's whole fonts, in the terminal in the kernel's image - fixed there (entry NNN's bug 3: the fonts made subsets).

## How I checked it

- **Host**: `gui` (the maximise box and toggling it, the panel's foot kept by drags, placements and resizes, the menu's entries and choosing them, the clock's and the menu button's places; the window manager's maximise, menu, launch and every shortcut, and their messages; notices and attention in the protocol; the trusted path - the screen, choosing a passphrase, a mismatch, wrong and right, Escape, lock at once; drawing the maximise box, a task asking for attention, menu entries, a notice's box, high contrast), `gfx` (a magnified part where it is asked), `abi` (a LAUNCH and what is not one).
- **`gui64-test`, `aarch64-gui-test`**: counter maximised (1022x696 at the panel's foot) and put back (240x110); the menu opened by a click and its counter entry started by the shell; Alt+Tab twice, Alt+F4; Ctrl+Escape and Escape; a notification; a counter asking for attention while the terminal has the focus; Ctrl+Alt+Delete, a passphrase chosen twice, a wrong one, the right one - and none of those keys reaching the shell; high contrast and zoom 2. Pictures: the clock's digits in the band, the notification's box, the yellow band of high contrast, and the magnified screen, every desktop pixel a 2x2 square.
- `make test64` (stacked on groups B and A): all passed.

## What is still missing

- **A window limit per program** (K125): the display cannot tell programs apart - every program has the same "windows" channel, and the kernel does not say who sent a message. A channel per program, made when the shell grants "windows", would; that is the registry's, in the `services` lane - for the user to say.
- **The lock's passphrase** is the lock's own until users and login (K108) give each user one.
- **A screen reader** (K127) needs a voice (Era 11). **Programs' own content** keeps its colours in high contrast. **Moving and resizing by keys**.
- **The clock in the local time**: the display has no time zone; libc does.

## Testing note

```
make gui64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `[display] menu: start counter, asked of the terminal's shell`, `[shell] the panel asked for counter: "counter &"` |
| | `[display] notification: hello from the panel`, `[display] window 5 "counter" asks for attention` |
| | `[display] Ctrl+Alt+Delete: the system's own screen`, `... a passphrase chosen: the screen is locked`, `... unlocked` |

By hand: `make run64`; click "TheTaaJ" in the band; Alt+Tab; `notify hello`; Ctrl+Alt+Delete, L (QEMU's own Ctrl+Alt is taken by its window: use its monitor's `sendkey ctrl-alt-delete`, or a real keyboard on a PC).

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`
