# More than one terminal

*Journal entry #NNN · a step, MaK-WSL/desktop's K?-more-terminals (written on MaK-WSL, 2026-11-29). There was one terminal, for the one shell init started. Now `terminal` opens another: a window with a shell of its own, as many as you like - a program can run in one while you work in another.*

## Why

With one terminal, a program in the foreground has the keyboard until it ends; `&` helps only for programs that need no keys. A second terminal is the ordinary answer, and the ground for K45's job control and K121's terminal application. Since entry 175 the terminal is a program, and since entry 203 it edits its own line - so another one is another `term` and another `shell`, joined by two channels.

## How it works

- **`terminal`** (the shell): two new channels - the keys, from the terminal to the shell, and the screen, from the shell and what it runs to the terminal - and two programs started through init like any other:
  - `term`, its standard input the text it shows and its standard output the keys it sends, given "windows" (`Grant::Terminal`);
  - `shell`, its standard input the keys and its standard output its screen, given every name the first shell has but "keys" and "display" (`Grant::Shell`, from the registry's list), narrowed as for any program - so it can do no more than the shell that opened it.
  - Neither is waited for, and neither is a job: their process handles are kept (`Shell::terminals`). The shell says `terminal: opened, with a shell of its own`.
- **init**: `term` and `shell` are now among what the shell may ask it to run (`RUNNABLE`). Started for the shell they get only what the shell hands down.
- **`term`, another one**: told so by its handles (standard input and output, where init's terminal has positional ones). It opens an ordinary window of 64x20 cells on "windows" (`gui::terminal::window`: the first terminal's cells, at the scale of any screen 800 wide or more - it is not told the screen's size), put where the window server puts windows, with the focus and a close box. It has no link to the display (what its shell asks of the display, `display stall`, is dropped) and no kept text. Its close box ends it - and its shell, whose keys are gone; its shell ending ends it: `[term] window N: its shell has ended - closing`. With no window server (a serial terminal) it gives up after three tries.
- **`shell`, another one**: told so by its handles too; its keys and screen are its standard input and output, and its services come as a flagged handle, not the bootstrap one. It says `[shell] ready in another terminal (process N)`. `exit` ends it (`[shell] exit: this terminal's shell ends`); in the first terminal's shell, init's, `exit` says it stays.
- **`taaj::take_standard_streams`**: both take their standard input and output, so that what they say goes to the kernel's log (bug 1).
- **Keys**: they already went to the window with the focus (K115); a click on a terminal gives it the keys.
- **The test** (`gui64-test`, `aarch64-gui-test`, at the end): `terminal`; the new window gets the focus; `echo two` is run by another process than the first shell's; `exit` ends that shell, its terminal closes, its window goes; `echo three` is run by the first shell again. The screen's picture is then checked as before - the new window gone, the first terminal's title bar amber again.

## Bugs

**1. The two programs talked into each other's channels.** The first run: the new shell ended at once, with code 0, and the new terminal was killed with -1002 (NO_READER). `taaj::write`, and so `println!`, writes to standard output when a program has one - and here each one's standard output is the other's input. The terminal's `[term] another terminal ...` went to the shell as keys; the shell's own notes went to the terminal as a stream it does not read; and when the shell ended, the terminal's next note found no reader and was killed for it. Now each takes its standard streams at the start (`take_standard_streams`): it uses them as the keys and the screen, and has no standard output of its own - its notes go to the log, as a service's do.

**2. init refused to start them.** Before bug 1 could be seen: `error: no such program, on the disk or built in` - init lets the shell run only `hello` and `peek` of the programs built in. `term` and `shell` are now runnable too: started for the shell they get only what the shell hands down.

## How I checked it

- **Host**: `gui` (an extra terminal's cells are the first one's, 64x20 of them, 780x412 pixels).
- `gui64-test`, first: bug 2. Then bug 1. Then passed: `[term] another terminal 64x20, in window 3`, `[shell] ready in another terminal (process 52)`, `echo two` run by 52 (the first shell is 47), `exit`, window 3 closed, the focus back on window 1, `echo three` run by 47.
- `make test64`, with main (to entry 203) merged in: passed whole, every part (52 min).

## What is still missing

- A terminal's size is fixed (64x20): with K40's resizing, a terminal would take the size its window is given.
- A shortcut to open one (Ctrl+Alt+T), and a menu: K121's terminal application, with K119's panel.
- The extra terminals' shells are not jobs: `jobs` does not list them, and closing the first shell (it cannot be) would not close them.
- An extra terminal is not watched: a crash in it ends it and its shell, and nothing starts them again - as for any program.

## Testing note

```
make gui64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `terminal: opened, with a shell of its own`, `[term] another terminal 64x20, in window 3`, `[shell] ready in another terminal (process N)` |
| | `[shell] line: "echo two" (process N)` - not the first shell's number |
| | `[term] window 3: its shell has ended - closing`, then `[display] focus: window 1 "terminal"` |

By hand, in `make run64`: type `terminal` - a second terminal opens; type there, click the first one and type there; `cprimes 100000000` in one while `ls` runs in the other; `exit` or the close box ends it.

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`
