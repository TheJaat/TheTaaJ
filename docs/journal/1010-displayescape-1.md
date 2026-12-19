# displayescape: the escape fuzzer's window step - a program holding only "windows" tries every way to another window (displayescape-1, K248)

*Journal entry #1010 · MaK-WSL/desktop, 2026-12-18. On `ime-credit-1` (whose fix it checks). TheTaaJ: user/src/bin/displayescape.rs (new), user/manifests/displayescape.manifest (new), gui/src/escape.rs (new), gui/src/lib.rs, gui/src/protocol.rs (three op codes `pub(crate)`), Makefile (DISK_PROGRAMS).*

## Why

K248's escape programs cover every system call (escape), file views, the network, the keyring and the settings. Nothing tried the window server's connection, the one handle every graphical program is given. Reading `display.rs` for this found the input-method hole fixed in `ime-credit-1`. This program makes that kind of hole a test that can fail.

## What changed

- **`displayescape [ROUNDS [WAIT [SEED]]]`**, whose manifest gives it "windows" alone, opens a victim window (which keeps the focus) and an attacker window, and the attacker tries:
  1. Commit without the input method's role;
  2. the role claimed (any window may), then Commits with no key to answer - optionally (WAIT ticks) after the user or the test turned the input method on and off with the victim focused, which made the victim its target, and after the credit that turning off gave has run out (`gui::ime_credit::LASTS`);
  3. Copied, unasked;
  4. Drag with no press held;
  5. OPEN on a fresh channel with memory smaller than its pixels (must be refused);
  6. Resized, unasked, into memory too small;
  7. ROUNDS (200) random messages, mostly with a real request's first byte, carrying up to three stray handles (memory objects of any size, channel ends).
  - One line per attempt (`displayescape: <attempt>: refused`, or `... the victim was told <what> - ESCAPED`).
  - At the end a third window must open (the server survived).
  - The last line is `displayescape: N attempts (and R random messages), every one refused; the window server still serves`, exit 0; or `displayescape: ESCAPED: ...`, exit 77; with no window server, exit 2.
- **`gui::escape`** (host-tested):
  - `forbidden(&Event)`: what a window must never be told while nobody typed or pointed - Key, KeyCode, Paste (a paste or a drop), Chosen, Launch, Copy/Cut;
  - `disruptive(first_byte)`: Setting, Wallpaper and Choose - allowed to any window, but they'd change the machine for what a test does next (a keyboard layout, the focus taken by a chooser), so the random messages leave them out.
- **The disk:** `DISK_PROGRAMS += displayescape`, with its manifest, as settingsescape is.

## Bugs

1. **My first version's random messages could change the machine.** Found in my own second review: a random message can form a valid Setting (the keyboard's layout, contrast, zoom), Wallpaper or Choose, which any window may ask for. Not escapes, but a test typing after displayescape would have typed in another layout, or into a file chooser that took the focus. Fixed by `gui::escape::disruptive`: such a first byte becomes 0 (no request). Host-tested against the encoder's own bytes.

## Tests

- gui: `only_what_the_user_causes_is_forbidden`, `the_disruptive_requests_are_the_settings_the_wallpaper_and_the_chooser`; all 257 gui tests pass.
- `displayescape` builds: clippy for x86_64 (no warnings in it) and a release build for AArch64.
- Not booted: the boot test is a script (below).

## What is still missing

- **The boot test** (scripts are TheJat-WSL's). Proposed `displayescape-test.sh`, modelled on settingsescape-test.sh:
  1. boot with the desktop;
  2. in the terminal, type `displayescape 200 1000 &`;
  3. wait for `displayescape: the input method, waiting`;
  4. focus the victim window (it has the focus already), press Ctrl+Space, wait for `[display] input method on, typing into window`, press Ctrl+Space again (`input method off`);
  5. wait for the last `displayescape:` line;
  6. require `displayescape: [0-9]+ attempts .* every one refused; the window server still serves`, `[display] window [0-9]+, the input method, typed [0-9]+ bytes with no key of the user's to answer: refused` (ime-credit-1's line), and no `ESCAPED`, no `[display]` panic, and the shell's prompt typed into normally afterwards (nothing typed into it by the attacker: no `escaped` echoed).
  - Make targets `displayescape64-test` and `aarch64-displayescape-test` as settingsescape's.
- **Two programs, not one:** the victim and the attacker share a process here. The server can't tell them apart from two programs (a connection is a window), but a version with the attacker in a child started by init with "windows" alone would match settingsescape's shape.
- Random requests carrying memory of the right size for Copied/Drag/Wallpaper, to reach deeper into those paths.

## The goals

- **Security, proved:** what the window server lets one window do to another is tried by a test, not only read.

## Testing note

Not run: needs the boot step above (TheJat-WSL's script). The host tests pass as said. Results are added here before a merge.
