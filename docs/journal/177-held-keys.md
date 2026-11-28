# Keys held, not dropped

*Journal entry #177 · a step, MaK-WSL/sched's K?-lost-key (moved ahead of K81 by the user, 2026-11-28), on K44's branch. Twice in a row a `make test64` lost an Enter that `boot64-uefi-test` typed: `rm notes` and `cat notes` ran as one line, `rm notescat notes` (the ps-handles entry, bug 1). The keyboard drivers dropped a key whenever its reader's queue was full - "a reader that lags loses keys, not the driver" - and said nothing. Now they hold it and send it when there is room.*

## Why

Typing is how most boot tests drive the system, so a key lost anywhere fails almost any of them, and looks like a bug in whatever was being typed to. And a person typing on a busy machine loses keys the same way.

## How it works

- **Where keys were lost**: every keyboard driver - `kbd` (PS/2), `hid` (virtio), `usb` - sends each key twice: its code to the display (abi::display::KEY, K42), and the bytes it makes to the shell (or to the display, which drops them and makes its own, K116). A channel holds 32 messages. All three did `let _ = taaj::send(...)` for both: a full queue, and the key was gone.
- **`input::held::Held`**: up to N messages, oldest first. `send` sends what is held first, then the new message, and holds whatever finds no room; `flush` tries again. Only when it is full too - the reader has stopped, not lagged - is a key dropped, and counted. Pure logic, tested on the host against a simulated reader with room for so many.
- **`taaj::keys::Out`**: a driver's two outputs, each with its `Held` (64 keys): `code`, `bytes`, `flush` (first thing on each turn of the driver's loop, so older keys go first), `waiting` (keys held: look again at the next tick, not at the next key), `gone` (the shell's end closed: kbd ends, as before). A driver that drops keys says so: "`[kbd] N keys dropped: their reader has taken nothing for a while`".
- **The test** (`boot64-test`, `aarch64-keys-test`): `display deaf 3` - a new test request, `abi::display::DEAF`: the display reads nothing for 3 s, keys included, but answers init's pings, so it is not replaced (a new display throws its queue away, K?-replaced-display-keys). Meanwhile a line of 36 keys is typed - 72 key messages for a queue of 32 - and it must run whole: `abcdefghijklmnopqrstuvwxyzabcd`. On AArch64's serial terminal there is no display to make deaf; the keys go straight to the shell, and the same line runs.

## Bugs

**1. The lost Enter, made again on purpose.** With the new test and the old `kbd`, the line typed while the display was deaf came out as `echo abcdefghijkkkkkkkk...kkkdisplay stall` - one line, run as one command. What happened: the display's queue filled at `k`; `k`'s down got in, its up was dropped - so the display took `k` as still held and repeated it (K116 repeats held keys itself); the keys after it were dropped, the Enter among them; and the next line typed, `display stall 6`, ran on into this one - just as `rm notes` ran into `cat notes` under `make test64`'s load. So that Enter was most likely lost this way; nothing at the time said where it went, so it is not proven - but if one is lost again, the drivers now say whether they dropped it. A dropped key-up is worse than a dropped key: it leaves a key held, repeating, until another of its downs and ups comes.

**2. Under `make test64`'s load, keys were lost one hop further on.** The first full run failed the new check in `boot64-test` and `boot64-uefi-test` (alone it had passed): the line came as `echo abcdeglmnopqrstuvwbcd`, letters missing, and no driver said it dropped any. The display had them all: after its 3 s of deafness it took the keys in one batch and sent each to the terminal's window as three events (the key's code down, its bytes, its code up) - some 100 events for a queue of 32 - and `Client::send` drops an event a program has no room for ("a program that does not read its events loses them"). Alone the terminal kept up; loaded, it did not. And the terminal passes keys on to the shell the same way. Now both hold keys too: the display, per window, the key events (`Event::Key`, `Event::KeyCode`; other events are still dropped), sent first on its next turn and looked at again each tick while any wait; the terminal, the shell's. The keys a display keeps for a terminal not yet there go through the same, 16 bytes at a time.

The same run's `aarch64-keys-test` failed on K?-ps-channels again - two channels more at the last `ps`, and the tables showed logd, fs and blk each holding two handles more there: a log write on its way through them, as in K115's run (the other way round there). Main's; in its row.

## How I checked it

- **Host**: `input` (held keys: sent at once with room, later and in order without, behind older ones, the newest dropped and counted when full, a gone reader not waited for, lengths kept).
- `boot64-test` with the old `kbd` and the new test: failed - the line ran as `echo abcdefghijkkkk...kdisplay stall` (bug 1).
- `boot64-test` with the held keys: passed; `abcdefghijklmnopqrstuvwxyzabcd` whole, and no keys dropped.
- `make test64`, first run: `boot64-test` and `boot64-uefi-test` (bug 2), `aarch64-keys-test` (K?-ps-channels). After the fix: passed whole, every part. And again, whole, with K44's last commit merged in (both change the Makefile: rule 15).

## What is still missing

- The pointer's movements are still dropped when the display lags (they are many, and the next one says where the pointer is); a button's press or release among them is lost with them.
- A channel that can be waited on for room (`ipc`'s K64): the drivers look again every tick while they hold keys, instead of being woken.

## Testing note

```
make boot64-test
```

| Look for | You should see |
|---|---|
| `build/serial64.log` | `[display] asked not to listen: reading nothing for 300 ticks`, `[display] listening again`, then `abcdefghijklmnopqrstuvwxyzabcd` on a line of its own |
| | no `keys dropped` |

By hand, in `make run64`: `display deaf 5`, and type a long line at once - it shows up whole when the 5 s are over.

Automated: `make boot64-test`, `make aarch64-keys-test`, `make test64`
