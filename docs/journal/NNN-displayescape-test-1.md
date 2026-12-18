# displayescape-test-1: the window step of the escape fuzzer, booted - Ctrl+Space on and off into its victim, every attempt refused

*Journal entry #NNN · TheJat-WSL, 2026-12-18. On mak-1221 (TheTaaJ 73932af72, TheKernel bad8b4c). TheKernel: kernel64/scripts/displayescape-test.sh (new). TheTaaJ: Makefile.*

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

None found.

## Tests

- RESULTS.
- Seen failing: MUTATION.

## Testing note

- `make displayescape64-test` (and `aarch64-displayescape-test`): ends "displayescape64-test passed". By hand: on the desktop, run `displayescape 200 3000 &` in the terminal; when it says it is waiting, press Ctrl+Space twice. The last line must say every attempt was refused.
