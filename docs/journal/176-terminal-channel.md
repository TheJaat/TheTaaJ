# The terminal's own channel, and its size

*Journal entry #176 · a step, MaK-WSL/desktop's K44 (its first part), on K115 (the display-split entry just before it: the terminal a program of its own). The shell's screen - the channel the shell, and every program it gives the screen to, writes to - was the display's, and since K115 the display passed the text on to the terminal. Now the screen is the terminal's own channel: the text goes straight there, and the terminal answers what a Unix terminal answers first, how big it is (`stty size`; TIOCGWINSZ for J85's termios).*

## Why

A pseudo-terminal is a channel pair between a terminal and the programs that run on it, and the terminal's end answers for it. K115 left the text taking a detour through the display - one more process on every character's way, and a queue the display had to hold for the terminal. The terminal's own channel is the end a pseudo-terminal grows from: the size now, raw and cooked modes next (K?-line-discipline), more than one later (K?-more-terminals).

## How it works

- **The terminal's channel** (init's grant 50, unused since K75): where `term` runs, the shell's screen (grant 7, "display" in the registry) is this channel; `term` reads it. Where it does not - AArch64's serial terminal - the screen stays the display channel, which the serial port's driver reads, as before. init sends each new terminal INFO on it first, and keeps both ends: text sent while a terminal is being replaced waits for the new one.
- **The display's own requests still reach it**: what the shell asks the display (`display stall`, `bench`, `keys`, `layout`) now arrives at the terminal, which passes it on along the link (K115's), in order; the display takes a message on the link with no handles as one of those. K115's relay - the display passing text on, and holding what did not fit - is gone.
- **The size** (`abi::display::SIZE`): a message with the sending end of a channel for the answer; the terminal answers SIZE, its columns and rows. `term` says what its grid is (81 by 31 on the PC's 1024x768). The serial port's driver says 80 by 24: the line does not tell it the far end's size, and that is what Unix assumes of a serial terminal it knows nothing of. `stty size` in the shell prints the rows, then the columns, as Unix's does.
- **The serial driver takes handles now**: a message whose handles find no room stays at the head of the queue, refused for ever - a SIZE sent to it before would have stopped its screen. It keeps the one a SIZE brings and closes any others.
- **Key to screen** (K114's benchmark): the echo no longer passes through the display, so the display cannot count it on the way. The terminal says, before the damage that draws new text, how many characters it wrote (`Request::Wrote`, new in the window protocol); the keys waiting for their echo are on the screen at the end of the composition that holds that damage. Exact again, where K115's count could be a batch late.

## Bugs

None of this step's. The first `make test64` failed two parts, both main's:

- `aarch64-test`, the disk-level boot: the kernel's disk self-test panicked, "the disk interrupted 9 and 101 times" (at least 20 each wanted) - K75's bug 8, a third time (K82's run had 34 and 10). Now a row: K?-disk-interrupts.
- `llvm64-test`: one of llvm-tblgen's four jobs never ran - the shell got `time withh files llvm-tblgen ...`, one `h` too many. The display repeats a key held half a second (K116); under `make test64`'s load the key's up reached the machine more than half a second after its down, and the display, rightly from what it saw, repeated it. A test that types under load can see this anywhere. Now a row: K?-repeat-under-load.

## How I checked it

- **Host**: `kernel/abi` (a size answer there and back; short or wrong answers refused), `gui` (`Request::Wrote` there and back).
- `boot64-test`: passed, `stty size` answered `31 81`. `deskbench64-test`: passed - key to screen timed through `Request::Wrote`.
- `make test64`: `aarch64-test` and `llvm64-test` failed (above, both main's); `make test64-again` then passed both - every part has passed.

## What is still missing

- The line discipline in the terminal (K?-line-discipline): the shell edits and echoes the line being typed, so a program cannot ask for its keys raw, one at a time and unechoed - what termios (J85), `vi` and `less` need.
- More than one terminal, each with its own shell (K?-more-terminals).
- The size when it changes: a terminal's window cannot be resized yet (K40), so it never does.
- The serial terminal's real size: the far end could be asked (an escape sequence and its answer), not assumed.

## Testing note

```
make boot64-test
```

| Look for | You should see |
|---|---|
| `build/serial64.log` | after `stty size`: `31 81` (1024x768) |
| `build/aarch64/keys.log` | after `stty size`: `24 80` |

By hand, in `make run64`: `stty size`.

Automated: `make boot64-test`, `make aarch64-keys-test`, `make test64`
