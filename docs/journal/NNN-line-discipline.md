# The terminal edits the line

*Journal entry #NNN · a step, MaK-WSL/desktop's K?-line-discipline (written on MaK-WSL, 2026-11-29), on K?-replaced-display-keys' branch. The line being typed was the shell's to edit: it was sent every key, showed it, and made the line itself - so no program could ever have keys as they are typed. Now the terminal does that, as a Unix terminal's line discipline does - `term` where there is a screen, the serial port's driver where there is not, with one piece of logic - and a program can ask for every key: the raw mode, termios's ground (`libc`'s J85, and this lane's K45).*

## Why

An editor in the terminal, `less`, a game, a password prompt that does not echo: each needs keys as they come, or no echo - and the shell, which edited every line, could not give them that. termios (J85) describes exactly these switches; it had nothing to switch. And the shell doing a terminal's work meant two programs knowing what Backspace means.

## How it works

- **`input::discipline::Discipline`**: pure logic, tested on the host. A mode - CANONICAL, ECHO, SIGNALS, all three at first, as a Unix terminal - and the line typed so far. `key` takes one key's bytes; `echo` is told what to show, `send` what goes to the reader:
  - canonical: whole lines, each ending in `\n`. Backspace and DEL take a character away (all its bytes), Ctrl+U the whole line; Ctrl+D alone on an empty line sends `\x04` (the end of the input), in a line sends the half line. Other control keys and escapes do nothing, as in the shell.
  - raw (not canonical): each key's bytes as they come; echoed, if ECHO, only when it is something to see.
  - SIGNALS: Ctrl+C is not a key - the line is dropped, `^C` shown, `\x03` sent alone; the shell turns it into SIGINT (as before).
  - leaving the canonical mode with half a line typed sends that half.
  - `paste` (K120): pasted text typed in a character at a time, each line's end an Enter; other control codes dropped - a pasted Ctrl+C stops nothing.
- **When it takes a key (`read`)**: only while the reader waits for a piece. The shell says so - **abi::display::READ**, on its screen - when it waits for a line, and when a program asks for input (abi::stream::WANT). Keys typed meanwhile are kept, unseen (4 KiB of them), and taken - edited, shown, sent - when someone waits; Ctrl+C is taken at once and drops what was kept. So a command typed while another runs shows up at the next prompt, after the output (bug 1). A terminal starts as if asked: the one before it may have been asked and ended. Past the 4 KiB, `term` drops keys and says so; the serial driver leaves them in the port, which holds the far end back.
- **abi::display::MODE**: one byte of flags (MODE_CANONICAL, MODE_ECHO, MODE_SIGNALS; MODE_DEFAULT all three), sent by whoever has the screen to the terminal. `term` and `serial` check at compile time that the discipline's bits are the ABI's.
- **`term`**: keys from its window go through the discipline; what it shows is drawn in its grid like the shell's text, and - where the log is not the screen - written to the log too, as the shell wrote its echo (the boot tests read what was typed there), and counted for `Request::Wrote` (`display keys` times the echo). The shell is sent pieces (lines, or keys in a raw mode), held if it lags: `Held<32, 257>`, a line being many keys. A new terminal starts in the default mode.
- **`serial`**: the same discipline between the port's decoder and the shell. What could not be sent waits in a `Held<4, 257>`, and while anything waits - or the discipline has no room to keep keys - no more is read from the port. A new driver shows the text already waiting before it reads a key (bug 2).
- **The shell**: its line editor (`Typing`) is gone. It reads pieces of up to 257 bytes: a line is run; a piece with no `\n` (Ctrl+D in a line) starts the next line; Ctrl+C gives a new prompt (the terminal has shown `^C`); Ctrl+D alone is nothing at the prompt and ends a program's input. A program asking for input is sent the next piece, whole. After every job in the foreground the shell sends MODE_DEFAULT - a program that left the terminal raw, or crashed in it, does not leave the shell's next line raw. And `stty raw N`: the terminal set raw, the next N keys' bytes said in hex (`raw: 61 | 09 | 0a`), the terminal put back - what a raw program gets, and the test of it.
- **The test** (`boot64-test`, `aarch64-keys-test`): `stty raw 3`, then `a`, Tab, Enter: `raw: 61 | 09 | 0a` - no echo, no line made, Enter a key. Every other typed line of both tests is now edited by the terminal, Backspace and Ctrl+C included.

## Bugs

**1. Type-ahead shown in the middle of a program's output.** The first version showed every key as it was typed, as a Unix terminal does. `boot64-test` failed: `rtlibrary: 156 checks, all passed` - the `rt` of the next command, typed while the C library's checks ran, in front of their line; on AArch64, `anotes: 6 bytes`. The shell had always shown a key when it read it - after the program it waited for - so the tests type ahead freely, and so do people. Unix scrambles the screen the same way; here the terminal now keeps keys unseen until the shell says it waits (READ, above), which shows the session as before. The keys are still the terminal's to edit; only when is the reader's.

**2. A new serial driver showed the typed command before the prompt.** With bug 1 fixed, `aarch64-keys-test` failed at `^unseen`: the log had `echo unseen`, then `taaj:/> unseen`. `display stall 6` there stalls the serial driver, init replaces it, and the new one found the keys typed meanwhile in the port and the shell's prompt in its queue; it read the port first, so the echo came first, and the command's output came after the prompt. Now a starting driver shows what text is waiting before it reads a key. (`term` is not replaced by a display stall; a terminal that crashes is the next one to see the shell's text - entry 175 - and the kept grid.)

## How I checked it

- **Host**: `input` (the discipline: lines whole, Backspace and DEL by the character, Ctrl+U, Ctrl+C dropping the line and sent alone, Ctrl+D at the start and in a line, controls and escapes ignored, a full line, the raw mode with and without echo and signals, leaving the canonical mode, unknown bits; keys kept while nobody waits and taken a piece at a time, Ctrl+C at once, the room counted; paste line by line, a pasted Ctrl+C, a long paste, a raw paste) - 21 tests.
- `boot64-test`, `aarch64-keys-test`, first version: the raw mode passed (`raw: 61 | 09 | 0a`), and bug 1 on both.
- With READ: `boot64-test` passed; `aarch64-keys-test` failed (bug 2).
- With bug 2 fixed: `aarch64-keys-test` passed - `unseen` on its own line after the stall, `raw: 61 | 09 | 0a`.
- `make test64`, with main (entries 188-189) merged in: passed but `gdb64-test` - new on main (K198, entry 184), and gdb was not installed on this machine; with gdb installed, `make test64-again`: passed.
- Main moved again (to entry 197, the Makefile among its changes: rule 15), merged in, `make test64` again: passed whole.

## What is still missing

- **Signals from the terminal**: Ctrl+C is still turned into SIGINT by the shell, which knows the job in the foreground; a program in a raw mode with signals off gets `\x03` as a key - but the shell still reads it as Ctrl+C while the job runs and the program has not asked for input. The terminal sending signals to a foreground process group itself is job control's (K45).
- **More of termios**: no VMIN/VTIME (a raw read waits for one key), no `ISTRIP`, `ICRNL` and their kin, no Ctrl+Z, Ctrl+W, Ctrl+R, no history, no arrows in the line. `libc`'s J85 maps `tcsetattr` to MODE, and asks for more here if it needs it.
- A new terminal starts in the default mode: a program in a raw mode when `term` crashes must ask again.

## Testing note

```
make boot64-test
```

| Look for | You should see |
|---|---|
| `build/serial64.log` | `stty: reading 3 keys, raw`, then `raw: 61 \| 09 \| 0a` |
| | every command line on its own line after a prompt, none in the middle of a program's output |

By hand, in `make run64`: type a line with mistakes and Backspace them; Ctrl+U to wipe a line; `stty raw 5` and press keys (arrows show their escape sequences); `cat` and type lines, then Ctrl+D; and while `cprimes 100000000` runs, type `echo hi` and Enter - it shows up after the program ends, at the prompt.

Automated: `make boot64-test`, `make aarch64-keys-test`, `make test64`
