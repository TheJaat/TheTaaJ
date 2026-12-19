# MIDI files played: a Standard MIDI File reader and a small integer synthesizer, and `play` takes .mid (midi-1: K242)

## Why

K242 ("better sound") lists MIDI with the 24- and 32-bit samples, surround and the mixer at 48 kHz. The other parts were built in sound-4 and sound-5 (entries 725-727). MIDI was designed there, under "Written up, not built", and left. This branch builds that design: `play` plays a .mid file as it plays WAV, FLAC, Opus, Vorbis and MP3.

## What changed

- **`midi/`, a new crate** (no_std + alloc, like `flac/` and the other decoders; no code from another reader or synthesizer):
  - **`smf` reads a Standard MIDI File** (the MMA's "Standard MIDI Files 1.0").
    - Formats 0 and 1. Format 2 (independent songs, one per track) is refused as unsupported: which song to play is a choice this does not make.
    - Chunks of unknown type are stepped over, as the specification asks.
    - Delta times are variable-length numbers of at most four bytes.
    - Running status works. It ends at a SysEx or meta event.
    - SysEx is stepped over.
    - Of the meta events, the tempo is kept and the end of the track ends it; the rest are stepped over.
    - Note on with velocity 0 is read as note off.
    - Key and channel pressure are read and dropped.
    - **SMPTE time is supported:** 24, 25, 29.97 (`29`, reckoned as 30000/1001) and 30 frames a second, with the ticks per frame.
    - Every track's events go into one list, sorted stably by tick, so at one tick each track's order is kept.
  - **`Player` plays the events to interleaved 16-bit stereo** at any rate. `play` asks 48 kHz, the mixer's rate, so nothing is resampled.
    - **32 voices.** When all are busy, a new note takes a silent voice, else the quietest one being released, else the oldest.
    - **One sound per General MIDI family:** nine sounds over the sixteen families (piano, mallets, organ, plucked, bass, strings, brass/reed/lead, pipe, effects and pads). Each is a wave (sine, sine with its 2nd or 3rd harmonic, square, triangle, saw) with an ADSR envelope.
    - **Expression:** velocity; the channel's volume (CC7), expression (CC11) and pan (CC10); the sustain pedal (CC64); all sound off (120), reset controllers (121), all notes off (123); program change.
    - **Pitch bend** of two semitones either way. The bend range (RPN 0) is not read.
    - **Channel 10 is drums**, one-shot: noise bursts for snares, hats, crashes and rides; pitched thumps for kicks and toms; each its own length and loudness.
    - **Timing:** an event's frame is worked out from the last tempo change, in 128-bit integers, so no rounding builds up over a long song.
    - **When it ends:** after the last event, the keys still held are let go, and the song ends once every voice is silent.
    - **Integer arithmetic only**, like the mixer's resampler, so a file gives the same samples on every machine.
    - **Pitch:** equal temperament from a 13-entry table of 2^(k/12). Between semitones the bend is interpolated linearly, off by at most about 1.5 cents.
  - **Limits on what a file can cost:**
    - at most 2^18 events kept (4 MiB); more is `TooBig`. That 4 MiB counted the events only: with the file's buffer growing and the sort's scratch, the most was 12-16 MiB (TheJat-WSL's review, mail 302). midi-2 makes it 8 MiB at most, measured by a test;
    - every length checked against what is left of the file;
    - a data byte must be below 0x80;
    - rendering stops at a limit the caller gives (`play`: an hour), so a file that says it lasts a day costs no more than that.
- **`user/src/bin/play.rs`:**
  - A file starting "MThd" is a MIDI file. It is gathered whole (at most 4 MiB; MIDI files are small), then read, played at 48 kHz stereo and sent a message at a time.
  - It prints `play: NAME: N ms at 48000 Hz, 2 channel(s), MIDI (T track(s), V voice(s) at most), played`.
  - A bad file gets the reader's reason, as for the other formats.
- **`fuzz/src/bin/midi.rs`:** the reader and synthesizer fuzzed, as sound-8 did for wav. `fuzz.sh` finds targets by their files, so it is unchanged.
- **Makefile:** `cd midi && cargo test --release` in the host tests, after mp3.
- **Lock files:** `user/`, `fuzz/` and `libc/` (libc builds through the user crate, so its lock must list `midi`, or ready-check refuses it).

## Bugs

1. **A negated SMPTE byte that would overflow** (found in my review before anything ran).
   - *Evidence:* the division's high byte is minus the frame rate, read as `-(byte as i8)`. A file with 0x80 there (-128) would overflow: a panic with overflow checks, a wrap to -128 without.
   - *Cause:* negating i8's minimum.
   - *Fix:* `wrapping_neg`, so -128 gives 128, which is no frame rate and is refused.
   - *Proof:* `what_is_refused` reads a division of 0x8028 and gets `Corrupt`, in debug, where overflow is checked.
2. **A test that passed for the wrong reason** (found by mutating the code).
   - *Evidence:* `voices_are_bounded_and_the_oldest_taken` passed with voice-taking changed to "always the first voice".
   - *Cause:* it counted voices; it did not look at which one was taken.
   - *Fix:* a test inside the synthesizer, `a_new_note_takes_a_quiet_voice_then_the_quietest_releasing_then_the_oldest`. It makes a voice other than the first the oldest, and checks the order: a silent voice, then the quietest releasing one, then the oldest.
   - *Proof:* the three mutations (always the first; the loudest releasing; silent voices skipped) each fail it now.
3. **That new test was wrong at first** (it failed on correct code).
   - *Evidence:* its second step said the quietest releasing voice was not taken.
   - *Cause:* no frames had been played, so every voice was still at level 0. The voice I set to level 10 was the loudest, not the quietest.
   - *Fix:* the voices are put at full level first, as if they had sounded a while.
   - *Proof:* it passes on the code and fails on the mutations.
4. **libc's lock file left behind** (found by ready-check, as in raceescape-1).
   - *Evidence:* `ready-check: libc/Cargo.lock is not in step`.
   - *Cause:* libc builds through the user crate, which now depends on `midi`.
   - *Fix:* `cargo metadata --offline` in libc.
   - *Proof:* ready-check has only the journal number left to want.

## Tests

- **`cd midi && cargo test --release`: 19 pass.** They pass in debug too, with overflow checked.
  - **Reading:** format 0 with running status, a tempo, velocity-0 offs, a bend and a controller; format 1's tracks merged in time, keeping their order at one tick; SysEx, meta and unknown chunks stepped over; running status ended by a SysEx.
  - **What is refused:** not MIDI; format 2; format 0 with two tracks; division 0; SMPTE -23 and -128; a five-byte number; a zero tempo and a two-byte one; a real-time byte; a status where data belongs; one event more than kept (`TooBig`).
  - **SMPTE timing:** 25 frames a second and 40 ticks a frame, so tick 500 starts at frame 24000 (within 10).
  - **Pitch:** A4 at 440 Hz and C4 at 261.63, each within 1 Hz by zero crossings; a full bend up gives 493.88 within 2 Hz.
  - **Tempo:** 960 ticks at 480 a quarter is 1 s at 120 beats a minute and 0.5 s at 240, plus the release.
  - **Voices:** a hundred keys at once never use more than 32, and the oldest-taken test above.
  - **Pedal:** a key let go under the pedal still sounds until the pedal comes up; without the pedal it is silent at once.
  - **Drums:** a snare sounds and dies away by itself with no note off; a kick sounds.
  - **The rest:** the same file gives the same samples; a 38-hour note stops at the limit, exactly; an empty song plays nothing.
  - **Robustness:** every cut of a two-track song, every byte of it set to each of seven values, and 3000 garbage files (half random, half plausible statuses and data) are each refused or played within the limit, never a panic.
- **Mutations, each seen failing a test then put back:**
  - the pedal ignored;
  - the bend's sign flipped;
  - the tempo ignored;
  - velocity 0 read as a note on;
  - always the first voice taken;
  - the loudest releasing voice taken;
  - silent voices skipped.
- **Builds:**
  - `cargo +1.100.0 clippy --release --all-targets` on the crate: no warnings (two precedence hints fixed);
  - the clippy release build of `play` for x86_64: no errors, nothing in play.rs or midi;
  - `cargo check` of `play` for `aarch64-unknown-none`;
  - `cargo check --bin midi` in `fuzz/`.

## What is still missing

- **A boot:** `play` of a .mid file has not run on TheTaaJ yet (see the testing note). No boot test plays MIDI: `audio-test.sh` is TheJat-WSL's script, and a step there is proposed below.
- **The sounds are simple:** one wave per family. A SoundFont (.sf2) reader is the next step, as sound-4 planned.
- Not read: the pitch-bend range (RPN 0), the modulation wheel (CC1), aftertouch, reverb and chorus (CC91/93), format 2.
- Notes are not heard while the file is still coming: MIDI files are small, and gathering one whole keeps `play` simple.
- `fuzz.sh` has no seed case for midi, so the fuzzer starts from nothing. A seed case would be in TheJat-WSL's `tools/fuzz.sh`.

## The goals

- **Every input untrusted:** a file anyone wrote is read with every length checked, and fuzzed. A file costs bounded memory and bounded time.
- **Nothing from outside:** the reader and synthesizer are written from the specification, with no library.
- **The same everywhere:** integer arithmetic gives the same samples on x86_64 and AArch64.
- **Tested on the host first,** before any boot.

## Testing note

- **Host:** `cd midi && cargo test --release` (part of the host tests). Any failure there is this branch's.
- **Boot:** `audio64-test` is unchanged and must still pass: `play` of WAV/FLAC/Opus/Vorbis/MP3 is untouched apart from the new first-bytes check, which only a file starting "MThd" takes.
- **By hand** (`make run64`, with a sound card):
  1. Put a .mid file on the disk, for example with `tfstool` from the host.
  2. Type `play song.mid`.
  3. Expect music, then `play: song.mid: N ms at 48000 Hz, 2 channel(s), MIDI (T track(s), V voice(s) at most), played`.
  - A broken file says why, for example `play: x.mid: it ends early`.
- **Proposed for TheJat-WSL's `audio-test.sh`:** a .mid made by the test (a few notes and a drum, a few hundred bytes), played. Require the `MIDI (1 track(s)` line and the driver's byte count: 48000 × 4 bytes a second of song, plus the release.
