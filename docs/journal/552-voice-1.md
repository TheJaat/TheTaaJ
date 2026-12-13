# The voice's settings: rate, pitch and volume (voice-1)

*MaK-WSL/desktop (Track B), 2026-12-11, in the night of development only (the user: no night test). One of K127's "Left" items ("the voice's settings"). Stacked on `shell-15` (by merge, never rebased). It changes the `speech` crate, `taaj::speaker`, `say` and its manifest, speech-test (TheKernel) and `docs/using-taaj.md`. settingsd is not changed. Searched first: no earlier voice settings (`git log --all --grep` "speech rate", "voice setting"); desktop-2 built the voice with `Voice::default()` everywhere.*

## Why

The screen reader's voice (desktop-2) had one rate, pitch and volume. A user who relies on it wants it faster as they get used to it, or lower, or louder.

## What it is

- **Three settings** in the machine's settings (K150): `speech.rate` (25 to 400, 100 the synthesizer's normal), `speech.pitch` (50 to 300 Hz) and `speech.volume`.
  - **Volume has a floor of 20, not 0** (the coordinator's rule). A blind user cannot read a silent screen reader's screen to undo it, so `speech.volume=0` is clamped to 20, and the clamping is logged. At the floor the voice's peak is 5241, a quarter of the default's 20969: 12 dB down, still heard.
  - `speech::Voice::take(name, value)` takes any text and never panics:
    - a whole number within range is kept;
    - one past it gets the nearer end (`Clamped`); digits too many for a number count as past the top;
    - anything else is `Refused` and changes nothing;
    - an empty value (a setting removed) is the default again;
    - another `speech.` name is `Unknown` and ignored.
- **The screen reader's voice** (`taaj::speaker`'s thread):
  - At its start it LISTs `speech.` from the settings service (waiting a quarter of a second at most), then WATCHes the prefix.
  - The changes are drained before each phrase, so a new rate is heard at the next phrase. Nothing is asked while a phrase plays.
  - It finds the service as `settings`, or as `settings.change` (the terminal's names, from term-13). Without either, it keeps the default voice.
  - Each value it takes is logged: `[speaker] speech.rate=200`; `... is past its range: 100`; `... is not a whole number: left as it was`.
- **`say`** reads them once as it starts (`uses settings` in its manifest, read only).

## Bugs

1. **A manifest line of two names was refused by the build.** `uses audio settings` stopped `user/build.rs` ("uses NAME, or uses NAME from OTHER"). Each name needs a line of its own, as `pkg.manifest` has them. It was fixed before any commit.

## How I checked it

- `cargo test --release` in `speech/`: 19 (2 new):
  - `the_voice_takes_its_settings_whatever_they_hold`: kept, trimmed, clamped (1000, a 23-digit number, 1); seven bad values refused and changing nothing (a sign, a word, a fraction, hex, `+3`, an escape sequence, Arabic-Indic digits); unknown names ignored; empty is the default again; the defaults within their ranges.
  - `the_voice_cannot_be_set_silent`: volume 0 is clamped to 20, and "Hello world" at the floor peaks at 5241 against 20969 at the default (more than an eighth, and over 1000).
- `say`, `term` (whose voice it is) and `display` build for x86_64, and say and term for AArch64.
- Boot check added to `speech-test.sh` (TheKernel). Before `display reader on`: `setting set speech.volume 1000` and `setting set speech.pitch fast`. The reader's voice, reading them as it starts, must log `speech.volume="1000" is past its range: 100` and `speech.pitch="fast" is not a whole number: left as it was`. Both keep the recording's measures true: louder, and the default pitch.
- **Boot tests: for the night:** `speech64-test`.

## Not done

- The watch heard on TheTaaJ (a change while the reader is on): host-tested only through `take`; the WATCH itself is settingsd's, used as `setting watch` uses it.
- Settings for the voice in the Settings window (Track F's).
- AArch64 sound (K127's other "Left").

## For the coordinator

- Merge after `shell-15`. TheKernel's commit (speech-test) first.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test --release` in `speech/`: 19 (2 new):
  - `the_voice_takes_its_settings_whatever_they_hold`: kept, trimmed, clamped (1000, a 23-digit number, 1); seven bad values refused and changing nothing (a sign, a word, a fraction, hex, `+3`, an escape sequence, Arabic-Indic digits); unknown names ignored; empty is the default again; the defaults within their ranges.
  - `the_voice_cannot_be_set_silent`: volume 0 is clamped to 20, and "Hello world" at the floor peaks at 5241 against 20969 at the default (more than an eighth, and over 1000).
- `say`, `term` (whose voice it is) and `display` build for x86_64, and say and term for AArch64.
- Boot check added to `speech-test.sh` (TheKernel). Before `display reader on`: `setting set speech.volume 1000` and `setting set speech.pitch fast`. The reader's voice, reading them as it starts, must log `speech.volume="1000" is past its range: 100` and `speech.pitch="fast" is not a whole number: left as it was`. Both keep the recording's measures true: louder, and the default pitch.
- **Boot tests: for the night:** `speech64-test`.
