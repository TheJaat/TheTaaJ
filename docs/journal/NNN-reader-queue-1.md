# reader-queue-1: the display's own words first (K127)

*Journal entry #NNN · MaK-WSL/desktop (Track F, 2026-12-11: development only). Stacked on `touch-1`. Boot tests: for a night test.*

## What was missing

K127's item names what was left of the screen reader: "the display's own words queued before the windows' text; the voice's settings; AArch64 sound". The coordinator asked for the first two, since a blind user can't use the desktop without them.

Every branch, the mailbox and docs/items were searched first. **The voice's settings are done:** Track B's `voice-1` (on the `edit-*` branches, not yet merged) reads `speech.rate`, `pitch` and `volume` from settingsd as untrusted text, clamps them (volume never below 20), and watches them. So doing them again here would only duplicate it. What was left is the order.

There was no order at all. `taaj::speaker` says only the newest text: anything new cut off what was being said. The display sends its own words (the focus, the menu, notifications) and the focused window's `Request::Say` text the same way (`Event::Speak` to the terminal, which has the voice). So a program that says its line as it gets the focus cut off the display's "Window: ed" after a syllable. A blind user then hears a line of a file with no idea which window it is in.

## What changed

- **`user/src/speaker_queue.rs`** (new, the rule, host-tested from `gui/tests/speaker_queue.rs` as `settings_retry` is):
  - `Urgency::Now` is the display's words, and `After` is a window's own text.
  - `cuts_off(playing, incoming)`: everything cuts off what is being said, except a window's text during the display's words.
  - `Waiting` keeps the newest text of each kind. The display's words come first, and they drop a window's text still waiting, because that text was about what the user has just left.
- **`taaj::speaker`**:
  - `say` is as before, and the new `say_after` is for a window's text. Each message to the voice's thread starts with its kind's byte.
  - While the display's words play, a window's text that comes is kept, and the words play on. Anything else cuts them off, as before.
  - The helper is named `queue`, not `take`, so it does not clash with voice-1's `pub fn take` in the same file. Its hunks are away from voice-1's (the receive loop and `play`, not the voice's setup or the settings drain).
- **Window event 19, `SpeakAfter`** (`gui::protocol`, `idl/window.idl`): to the terminal only, a window's text, 1 to SAY_MAX bytes. It is never empty: stopping is the display's alone. 19 was free on every branch. It is claimed in the mailbox.
- **The display:** `Request::Say` from the window with the focus now goes through `say_after` (`Event::SpeakAfter`). The display's own words stay `say` (`Event::Speak`).
- **`app.rs`, `counter`, `edit`, `ime`:** their exhaustive matches on `Event` gained the new event, which they ignore as they ignore `Speak`. Each is one token on a line Track B's `edit-5` has unchanged.
- **For Track B (term.rs is theirs, not in this branch):** term's `Event::Speak` arm must also take `SpeakAfter` and call `say_after`. The exact arm went to them through the coordinator. **Until it is in, the terminal drops `SpeakAfter`, so windows' own text is not said.** The two must be merged together.

## Bugs

None found in the code; the host tests passed as written. One near-miss was caught before any build: the helper was first named `take`, and voice-1 adds a `pub fn take` to the same file, which would have broken the build at their merge. It is named `queue` now.

## Limits

- **Needs Track B's term.rs arm** (above) before windows' text is said again. Built as `reader-queue-term-1`, stacked on this branch: **merge the two together**, this one first. Both merge-test clean with Track B's `voice-1` in code (the only conflicts are `docs/who-does-what.md` and the kernel's `gui-test.sh`, between this branch's base and voice-1's).
- **The voice is the terminal's:** with no terminal window, nothing is said (as before).
- **AArch64 sound** is still K127's last part.
- **A notification that comes while a window's text plays** cuts it off. It is the display's, and urgent by this rule; the window's text is not said again.

## Testing note

- Host: `gui/tests/speaker_queue.rs` (3: the cut-off rule, the order and dropping, the kind byte); `gui::protocol`'s event test (`SpeakAfter` there and back, never empty, never past SAY_MAX); gui 181 + every test file; protocols 41; `make idl idl-check user64 unsafe-check`.
- **For a night test, with Track B's arm:** `speech64-test` with the reader on and a window that says its line on focus (`edit`). The speaker must log `said:` for the display's "Window: ..." before the window's line, with no `cut off by newer text` between them.
