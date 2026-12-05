# termios: a C program sets the terminal's modes and asks its size (J85)

*Journal entry #341 · MaK-WSL/sched, 2026-12-04. Branch `shell-2`, after `shell-1` (J82, J83). Item J85 of `docs/items/era-20.md`.*

## Why

A program that wants each key as it is typed - an editor, a pager, a game, `less` and `vi` when they are ported (J48) - asks for it the Unix way: `tcgetattr`, `cfmakeraw`, `tcsetattr`, and `ioctl(TIOCGWINSZ)` for the screen's size. The C library had none of these: `<termios.h>` did not exist, and `ioctl` said ENOTTY to every terminal request. The terminals had what they need since K?-line-discipline (entry 203): a mode with three switches (`abi::display::MODE`) and an answer to SIZE. This step joins the two.

## What changed

### termios.h and termios.c (libc)

- `<termios.h>`: the struct, the flags and the numbers are Linux's, which ports compile against - all of POSIX's list (libc-test's `api/termios` compiles now: it was "termios.h not found").
- `tcsetattr` sends ICANON, ECHO and ISIG of `c_lflag` to the terminal as the mode's three bits (MODE_CANONICAL, MODE_ECHO, MODE_SIGNALS). Everything else in the struct is kept as it was given and `tcgetattr` gives it back, so a program that saves the terminal's state and puts it back finds it as it was - but it changes nothing: Enter is always "\n", output always goes as written, the special keys are the terminal's own. TCSADRAIN and TCSAFLUSH are TCSANOW: a write has reached the terminal when it returns, and keys typed but not read stay the terminal's.
- Before a program has set anything, `tcgetattr` gives what its shell left: canonical, echo and signals, the usual `c_cc` (VINTR 3, VEOF 4, VERASE 127, ...), 38400 baud.
- `cfmakeraw`, `cf[gs]et[io]speed`, `cfsetspeed`, `tcflush`, `tcdrain`, `tcflow`, `tcsendbreak`, `tcgetsid` - the ones with nothing to do check that the descriptor is a terminal.
- `ioctl`: TCGETS, TCSETS, TCSETSW, TCSETSF (the same as `tcgetattr`/`tcsetattr`, as musl's `tcgetattr` asks) and TIOCGWINSZ - the rows and columns, no pixels. A pipe or a file still gets ENOTTY (`clib`'s check of a pipe).

### Which descriptor reaches the terminal (libc/src/terminal.rs)

A descriptor is a terminal when `isatty` says so: standard input when it is the keyboard, standard output when it is the screen, standard error always. The messages go on the screen's channel - standard output's when that is the screen, else standard error's, which a program started at the keyboard is always given (a copy of its shell's screen). So `prog > file` still reaches its terminal, as `less` and `vi` must. The size is asked as `stty size` asks it, one second of patience.

### Ctrl+C and Ctrl+D as keys in a raw mode (input, kernel abi, shell)

The terminal sends a program's keys to its shell, which hands them on. A raw piece "\x03" reached the shell exactly as a Ctrl+C with signals does, and the shell sent SIGINT; "\x04" alone was the end of the input. So a program that had turned signals off was stopped by Ctrl+C anyway, and Ctrl+D closed its input though it asked for raw keys. Now the line discipline sends these two keys, in a raw mode, marked: `abi::stream::LITERAL` ("\0key\0", like the panel's "\0launch\0") and the key - Ctrl+C only when signals are off (on, it stays a signal). The shell takes the mark off where keys go to a program (`type_to`) and where its own line editor reads them (`next_key`: at the prompt the terminal is raw with signals, so Ctrl+D comes marked). `abi::stream::as_typed` does it; `input` uses abi's constant now (a dependency).

### ctty (libc/programs/ctty.c)

The test program: whether 0, 1 and 2 are a terminal, the size, the mode found, three keys read raw, the mode put back.

## How I checked it

On MaK-WSL, under the test lock:

| Test | Result |
|---|---|
| `input`'s host tests | 77 passed - new: `raw_sends_ctrl_c_and_ctrl_d_marked_as_keys`, `raw_with_signals_marks_only_ctrl_d` |
| `make user64`, `user-aarch64`, `unsafe-check`, `libc-test` | built for both CPUs; `terminal.rs`'s unsafe function says why; libc's host tests passed |
| `boot64-test` | passed: "ctty: a terminal: in 1 out 1 err 1", "ctty: size 31 81", "found: canonical echo signals", **"ctty: keys 61 03 09"** - the Ctrl+C read, the program not stopped - and "back: canonical echo signals"; J83's line editing (raw at the prompt, so Ctrl+D comes marked) as before |
| `conformance64-test` | passed: `api/termios api` (it was "termios.h not found") |
| `aarch64-tcc-test` | passed: `ctty.c` built by tcc on AArch64 too |
| `make test64` | **all passed** (136 parts), the first time |

## Bugs

None found: every test passed the first time.

## What is still missing

- Pseudo-terminals (K44): a program that runs another under a terminal of its own (`script`, an SSH server) has nothing to open.
- VMIN and VTIME: a raw read waits for a key and gives what one key made. A program that sets VMIN 0 to poll is answered as if it were 1.
- The special characters (`c_cc`) and the input and output flags are kept, not used.
- Job control's part of termios (TOSTOP, `tcsetpgrp`): with K45.

## Testing note

- `ctty`, on every disk with C programs: `boot64-test`'s C_KEYS type "a", Ctrl+C and Tab to it once it says it is raw (`see:ctty: raw`), and expect "ctty: keys 61 03 09" - Ctrl+C read as a key, not a signal.
- libc-test's `api/termios` is in the conformance baselines as passing.
