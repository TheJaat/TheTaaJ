# The terminal, a program of its own

*Journal entry #NNN · a step, MaK-WSL/desktop's K115 (its first part). Until now the window server, `display`, drew the text console itself: the shell's terminal was a window the server owned, its grid of characters and its pixels inside the server's process. A bug in the console's drawing - or anything else in that process - took the whole screen down. Now the console is `term`, a program with a window like any other program's: a crash in it closes one window, the screen and the other windows stay, and init starts a new terminal that shows the text again.*

## Why

Era 19 builds the desktop on this split: pseudo-terminals (K44) give each terminal its own shell, job control (K45) follows, and a terminal window a program opens (K121) is the same program again. And the item's own aim: a crash in the terminal must leave the screen.

## How it works

```
 shell ──TEXT──▶ display ──TEXT (in order)──▶ term ──draws──▶ its window's pixels
   ▲                │  ▲                         │
   │                │  └── OPEN, DAMAGE ─────────┘   (on the link, then the window's channel)
   └──── keys ──────┼──────────── Event::Key ────┘
                    └── composes every window, the terminal's too
```

- **`term`** (`user/src/bin/term.rs`): the grid (`console`), the cells drawn into its window's memory, the cursor; what `display` did for the terminal, moved. It gets the screen's description (INFO) from init, works out its window's size and cells (`gui::terminal::place`), opens its window, and then: TEXT into the grid, the changed cells drawn and reported as damage; `Event::Key` bytes on to the shell.
- **The link** (init's grants 17 and 33, unused since K75): one channel between the display and the terminal. The terminal opens its window on it, so the display knows the window is the terminal's - put where the terminal goes, below the band, with no close box. The display passes the shell's TEXT on along it. init sends each new terminal its INFO on it. init keeps both ends: a new display or terminal takes over the same queue.
- **The same place**: `gui::terminal::place` works out the cells and the window from the screen's size; the display uses it to put the window, the terminal to size it. On 1024x768 it is 81x31 cells, 984x632 at (19, 80), as before - the gui tests click and drag the terminal there (host tests check both screens the boot logs show).
- **The text kept**: the memory init lends for the text (grant 24) goes to the terminal now. A new terminal finds the grid as it was: "`[term] the text on the screen was kept: 30 lines shown again`". A display that is replaced closes the terminal's window with it; the terminal opens a new one and draws it all again: "`[term] the display was replaced: 31 lines shown again in window 1`".
- **Text not lost on the way**: when the terminal's queue is full, the display keeps the message and takes nothing more from the shell's channel until it has gone - the shell waits, as it waited for a busy display before. A terminal that takes nothing for a second (gone, not yet back) loses text instead, as `taaj::write_to_display` does for a display that has stopped. Text that comes while a terminal is being started waits in the link, and the new one keeps up to 4 KiB of what came before its INFO.
- **Keys**: the display sends the terminal's window its keys like any window's; `term` passes them on to the shell. Keys typed while there is no window at all - the terminal being started again - are kept (256 bytes) and given to the new terminal's window.
- **The test**: `display crash terminal` - the shell asks the display, which passes it on in order, and `term` panics. `boot64-test` checks the crash, init's restart, the text shown again, and a command typed afterwards running.
- **The key-to-screen benchmark** (K114, `display keys N`): the echo is drawn in another process now, so a key counts as shown at the end of the first composition holding damage the terminal reported in a batch after the one that passed its echo on - at most one batch later than the truth, never earlier.
- **Shutting down**: init stops the terminal first (without the display it would wait for a window).
- `term` runs at the interactive priority, with the display and the shell (K20).

Kept clear of TheJat-WSL's branches: J66 (/proc), carried by all of them, takes grant slots 60 and 61 and changes init's services list and shutdown order, and programs.rs; this step uses slots 17 and 33, and adds its lines where those branches change none (checked with each one's diff).

## Bugs

**1. My own wrong check, caught by the first run.** I added `^unseen` to the watchdog test: `echo unseen`, typed while the display is stalled, should run once it is replaced. It did not - and it never did on main either (no `unseen` in main's `boot64-test` logs at entries 165 and 172): a new display throws away everything that came before its INFO, the keys typed while the old one stalled among them. Not this step's doing; the check removed, and the loss written down as K?-replaced-display-keys.

## How I checked it

- **Host**: `gui` (the terminal's place on 1024x768 and 1280x800 as the boot logs say, a small screen, the grid's limits, a screen too small).
- `boot64-test`: passed, with the terminal's crash and restart, its text shown again, and `echo after` run afterwards; the display's stall and restart showing the terminal's 31 lines again.
- `gui64-test`, `screen64-test`, `deskbench64-test`, `usb64-test`, `boot64-uefi-test`, `aarch64-screen-test`, `aarch64-gui-test`: RESULT.
- `make test64`: RESULT.

## What is still missing

- The window manager and the boot console as programs of their own (K?-window-manager): `gui::desktop` already makes every decision, inside the display's process.
- The shell's text straight to the terminal (K44's pseudo-terminals): it goes through the display, one hop more.
- A watchdog for the terminal: it is restarted when it ends, not when it hangs - it answers no requests, and pings on its link would wait behind the text.
- Keys typed while the display is replaced (K?-replaced-display-keys).

## Testing note

```
make boot64-test
```

| Look for | You should see |
|---|---|
| `build/serial64.log` | `[term] console 81x31, in window 1` |
| | after `display stall 6`: `[term] the display was replaced: 31 lines shown again in window 1` |
| | after `display crash terminal`: `[term] asked to crash`, `[init] term ended with code -2 - restarting it`, `[term] the text on the screen was kept: 30 lines shown again` |

By hand, in `make run64`: type `display crash terminal` - the terminal's window goes for a moment and comes back with the same text, and the prompt takes keys again.

Automated: `make boot64-test`, `make gui64-test`, `make test64`
