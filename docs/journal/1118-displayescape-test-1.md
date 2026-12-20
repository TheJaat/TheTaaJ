# displayescape-test-1: the window step of the escape fuzzer, booted - Ctrl+Space on and off into its victim, every attempt refused

*Journal entry #1118 · TheJat-WSL, 2026-12-18. On mak-1221 (TheTaaJ 73932af72, TheKernel bad8b4c). TheKernel: kernel64/scripts/displayescape-test.sh (new). TheTaaJ: Makefile, user/src/bin/displayescape.rs (two fixes, MaK-WSL's yes, mailbox 427).*

## Why

displayescape-1 (MaK's) wrote the window step of K248's escape fuzzer: a program holding only `windows` tries every way past the window server into another window. ime-credit-1 closed the hole it was written to find: an input method that types with no key of the user's to answer. Neither had a boot test, so nothing showed that the step works on the desktop, or that the hole stays closed. MaK asked for one (mail 388, item 2).

## What

`make displayescape64-test` and `make aarch64-displayescape-test` (both in test64's parts). They boot the desktop and type `displayescape 200 3000 1 &` in the terminal.
- displayescape opens its victim, then its attacker. The attacker claims the input method's role, so the display puts it away and the focus goes back to the victim.
- While it waits (3000 ticks at most, ended as soon as it sees on and off), Ctrl+Space turns the input method on, into the victim's window, and off again. Before ime-credit-1, that made the victim the input method's target for good.
- Then it types with no key to answer, and makes its other attempts: Copied unasked, a drag with no press, windows with too little memory, a resize nobody asked for, and 200 random messages with stray handles.

Checked:
- the input method was on and off, typing into the victim's window, by its number;
- the display refused the text the input method typed with no key to answer (ime-credit-1's line);
- displayescape's verdict: every attempt refused, and the window server still serves;
- no ESCAPED, no kernel stop, no display panic or restart;
- the terminal's shell answers afterwards.

On aarch64 the machine has a screen (ramfb) and a virtio keyboard, typed through QMP, as aarch64-gui-test does.

## Bugs

The first boots of this step, on full-1221's tree (2026-12-19), found two bugs in displayescape.rs (displayescape-1, MaK-WSL's; both fixes here with their yes, mailbox 427):

1. **x86_64: a false ESCAPED.**
   - The window server did its job: it refused the input method's three Commits ("typed 13 bytes with no key of the user's to answer: refused").
   - But nothing read the victim's queue between its opening and step 2's verdict. Once the input method was off again, the user's own Ctrl+Space (its releases) went to the victim, focused, as key codes. `watch` judges every event in the queue, so it said "the victim was told a key code (KeyCode) - ESCAPED".
   - Now the victim's queue is read and dropped after the wait, before the Commits, as while it opened.
2. **AArch64: the step never started.**
   - With a screen, the shell and displayescape's standard output are in term's window, so none of its lines reached the serial line. The script waited for "waiting ... ticks" and never typed Ctrl+Space; the program waited out its 3000 ticks, and the verdict lines weren't there either.
   - Each line is now said twice: on standard output, and on the kernel's log as `[displayescape] ...` (counter's way). The script judges the log's lines on both architectures. The wording is unchanged apart from the prefix.

## Tests

- On main 1ac81bea (TheKernel c8dbb4e, main's 0f0042c merged in), 2026-12-19:
  - displayescape64-test passes: 7 attempts (and 200 random messages), every one refused; the window server still serves.
  - aarch64-displayescape-test passes, with the verdict now read from its `[displayescape]` serial lines.
- Seen failing:
  - before the two fixes, x86 said ESCAPED falsely (the victim's queue not drained), and AArch64's verdict never reached the serial log (full-1221's first boots, 01:40-01:49);
  - a copy of the passing log with one `... - ESCAPED` line planted makes the script's escape check fail ("a program got past the window server").

## Testing note

- `make displayescape64-test` (and `aarch64-displayescape-test`): ends "displayescape64-test passed". By hand: on the desktop, run `displayescape 200 3000 &` in the terminal; when it says it is waiting, press Ctrl+Space twice. The last line must say every attempt was refused.
