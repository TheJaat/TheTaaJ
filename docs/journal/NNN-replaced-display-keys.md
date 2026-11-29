# Keys typed while the display is replaced

*Journal entry #NNN · a step, MaK-WSL/desktop's K?-replaced-display-keys (written on MaK-WSL, 2026-11-29). Keys typed while the display had stopped were lost when init replaced it: a new display threw away everything in its queue before its INFO, the keys among the text. Found by K115's first run (entry 175, bug 1): `echo unseen`, typed during `display stall 6`, never ran - on main before entry 175 too. Now the new display keeps them, and they reach the terminal as typed.*

## Why

The watchdog replaces a display that stops answering. Whatever the person typed meanwhile is a command they meant, and it vanished without a word - on a screen that had just come back, so it looked like the keyboard had failed. The keyboard drivers had done their part: since entry 177 they hold keys until the display's queue has room. The keys were in the queue; the new display was the one that dropped them.

## How it works

- **Where they were lost**: init keeps both ends of the display's channel, so a new display takes over the old one's queue - the keys typed while the old one stalled, then (as soon as there is room) init's INFO. The display read until INFO and dropped everything before it, which was right for text (there was nothing to draw it on yet) and wrong for keys.
- **`EarlyKeys`** (`display.rs`): before INFO, a KEY message is kept - its code and whether it went down - up to 128 of them, twice a queue's worth (the queue the old display left, and what the drivers held and send once the new one reads). Text, pointer reports and the shell's requests to the display that stopped are still dropped. Once the screen is set up the kept keys are taken in the order typed, as if they had just come: through the layout, the modifiers and the key repeat. The display says so: `[display] N key events from before the screen was set up taken, M lost`.
- **On to the terminal**: a new display has no terminal window yet (`term` opens it again when it sees the display replaced), so the keys go where they already went for that case - `Server::early_keys`, kept until the terminal's window opens. That store now keeps each key apart (bug 1).
- **The test** (`boot64-test`): `^unseen` is back - `echo unseen`, typed during `display stall 6`, runs once the display is replaced - and the display's line, with 0 lost. On AArch64's serial terminal there is no display to replace (the serial driver is stalled instead, and the port holds the bytes): `unseen` ran there before and still does; the display's line is mapped away there (`check-boot.sh`).

## Bugs

**1. The kept keys ran two commands as one line.** The first run with the fix failed at the next check: the shell's log said `[shell] line: "echo unseen\ndisplay crash terminal"` - the kept keys had arrived, and the Enter between the two commands had become a character of one line. `Server::early_keys` (entry 175) kept the bytes the keys made, with nothing between them, and sent them on to the terminal 16 bytes at a time; the shell takes a message whose first byte is a character as text, all of it - so `echo unseen` and its Enter and the start of the next command came as one "key" and went into the line together. Before this step nothing ever reached that store but the keys typed in the moment a crashed terminal was being started again, a key or two, so it never showed. Now each key is kept as its length and its bytes, whole or not at all, and sent on as the key it was. The second run passed.

## How I checked it

- `boot64-test` and `aarch64-keys-test` with the fix and `^unseen`: AArch64 passed (`unseen` ran there, as before); the PC failed (bug 1) - `[display] 25 key events from before the screen was set up taken, 0 lost` (`echo unseen` and its Enter, each key down and up, and a Shift), then the two commands run as one line.
- `boot64-test` with bug 1 fixed: passed - `[shell] line: "echo unseen"` alone, `unseen`, 0 lost.
- `make test64`, with main (entries 188-189) merged in: passed but `gdb64-test` - new on main (K198, entry 184), and gdb was not installed on this machine; with gdb installed, `make test64-again`: passed.
- Main moved again (to entry 197, the Makefile among its changes: rule 15), merged in, `make test64` again: passed but `aarch64-bigmem-test` - blk not answering for 2 s as its 60 threads start (K?-blk-stall, main's, this branch does not touch blk or AArch64); `make test64-again`: passed.

## What is still missing

- The pointer's reports from before INFO are still dropped: a click made while the display was stopped is not a click on the new one's screen, whose windows may not be where they were.
- The shell's requests to the display that stopped (`display layout`, `display keys`) are dropped with it: a new display starts with the US layout, whatever the old one had (K116).

## Testing note

```
make boot64-test
```

| Look for | You should see |
|---|---|
| `build/serial64.log` | `[display] asked to stall`, init replacing the display, `[display] N key events from before the screen was set up taken, 0 lost`, then `unseen` on a line of its own |

By hand, in `make run64`: `display stall 6`, then type `echo hello` and Enter at once. When the display comes back (about 2 s later), `hello` is printed.

Automated: `make boot64-test`, `make aarch64-keys-test`, `make test64`
