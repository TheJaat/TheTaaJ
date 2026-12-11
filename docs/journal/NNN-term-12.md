# The keypad's Enter and slash in the application's form (term-12)

*MaK-WSL/desktop (Track B), 2026-12-10. From term-6's "Not done". Stacked on `shell-11` (the stack's tip; by merge, never rebased). It changes `term`, a host test in `input` and `gui-test.sh` (TheKernel).*

## Why

A program that puts the keypad in the application's form (`ESC =`, DECKPAM) reads its keys as xterm sends them: `ESC O M` for the keypad's Enter, `ESC O o` for its `/`. vi, less and calculators tell those keys apart from the main ones that way. term-6 sent every other keypad key so, but left these two out: it believed the keyboard gave them the main keys' codes.

## What it is

- **They have codes of their own.** The input crate's decoder takes set 1's `0xE0` prefix into account (`evdev::from_scancode`): the keypad's Enter is 96 and its `/` is 98, from a PS/2 keyboard and from a virtio one alike. The display passes the code on in `Event::KeyCode`, as it does for the others. term-6's belief was wrong.
- **`term`**: `KEYPAD_APPLICATION` has `(96, 'M')` and `(98, 'o')`. With the keypad in the application's form they are sent as `ESC O M` and `ESC O o`. The byte the key also makes (`\r`, `/`) is dropped as for the other keypad keys. In the normal form they are Enter and `/` as before.

## Bugs

1. **term-6's note was wrong.** It said "the input service gives them the main keys' codes".
   - Evidence: `input`'s decoder sets `last` from `from_scancode(extended, code)`, which maps `0xE0 0x1C` to 96 and `0xE0 0x35` to 98.
   - Fix: the table and its comment.
   - Proof: `the_keypads_enter_and_slash_have_codes_of_their_own` covers both keys from PS/2 bytes, the main keys for contrast, and a virtio keypad Enter through its set-1 bytes.

## How I checked it

- `input`'s host tests: the new `the_keypads_enter_and_slash_have_codes_of_their_own` passes, and so do the 93 others.
- `term` builds for x86_64.
- `kernel64/scripts/gui-test.sh` (TheKernel), after term-6's `ESC O A` step: `printf "\033="; stty raw 1`, then `kp_enter`. The shell's raw read must log `raw: 1b 4f 4d`. Then `printf "\033>"` puts the keypad back.
- **Boot tests: for the night:** `gui64-test` and `aarch64-gui-test`.

## Not done

- `TERM` for programs, as term-6 left it: it waits for programs to get an environment.

## For the coordinator

- Merge after `shell-11`.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `input`'s host tests: the new `the_keypads_enter_and_slash_have_codes_of_their_own` passes, and so do the 93 others.
- `term` builds for x86_64.
- `kernel64/scripts/gui-test.sh` (TheKernel), after term-6's `ESC O A` step: `printf "\033="; stty raw 1`, then `kp_enter`. The shell's raw read must log `raw: 1b 4f 4d`. Then `printf "\033>"` puts the keypad back.
- **Boot tests: for the night:** `gui64-test` and `aarch64-gui-test`.
