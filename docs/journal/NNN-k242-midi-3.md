# k242-midi-3 (M7, K242): MIDI's other controls - RPN 0 (the bend's range), tuning, vibrato from the wheel and aftertouch, a reverb

*Journal entry · TheJat-WSL, 2026-12-24. On k238-fmp4-1 (7a67e2f56); TheKernel k242-midi-3 is TheKernel's k239-lead-1 (216d002), unchanged. TheTaaJ: the `midi` crate (src/smf.rs, src/synth.rs, src/lib.rs, src/tests.rs), the fuzz target's seed (tools/fuzz.sh). No new crate, no lock file change, no .service or .manifest change.*

## Why

K242's row lists among what is left: "SoundFonts and MIDI's other controls (RPN 0, CC1, aftertouch, reverb)". midi-1 and midi-2 (entries 1089, 1099) played a song's notes, volume, expression, pan, pedal and pitch bend. Everything else was dropped:
- The bend was fixed at two semitones, so a song that sets a range of 12 for a guitar slide bent a sixth of what it meant.
- The modulation wheel was ignored, so a lead's vibrato was missing.
- Channel and key pressure were not even read.
- There was no reverb, so General MIDI songs, which nearly all set CC91, played dry.

## What changed

**The reader** (`midi::smf`) now keeps the two pressure messages, as new `Kind`s:
- `Pressure(channel, value)` (0xDn);
- `KeyPressure(channel, key, value)` (0xAn).

midi-1 read and dropped them. A file of N bytes still keeps at most N/2 events, since a pressure event takes at least two bytes.

**The synthesizer** (`Player`), described against the MIDI 1.0 specification and General MIDI's recommended practice (RP-015, for what reset-all-controllers resets):

- **RPNs.**
  - The RPN chosen: CC101 and CC100 (7 bits each). Choosing an NRPN (CC99, CC98) deselects the RPN, as does RPN 127/127.
  - Data entry: CC6 (high 7 bits) and CC38 (low) set the chosen RPN:
    - RPN 0, the bend's range: semitones and cents, two semitones until set. Either part can come first.
    - RPN 1, fine tuning: 14 bits about 8192, ±100 cents.
    - RPN 2, coarse tuning: semitones about 64.
  - Sounding notes move at once.
  - Drums are not tuned.
  - Reset-all-controllers (CC121) forgets the RPN chosen and keeps the range, as RP-015 says.
- **Vibrato.** The modulation wheel (CC1), the channel's pressure or a key's own pressure, whichever is largest, wobbles the pitch.
  - Depth: up to 50 cents either way at 127.
  - Rate: 5.5 Hz.
  - How: one sine LFO for the player. Each voice's phase step is moved by a fraction of itself each frame, so there is no new division per frame.
  - Drums are not wobbled.
  - CC121 zeroes the wheel and both pressures.
- **Reverb.** CC91 is each channel's send.
  - Design: Schroeder's, in Freeverb's shape. Four combs (1557, 1617, 1491 and 1422 frames at 44.1 kHz, scaled to the rate) have feedback 0.84 and a 0.2 one-pole damping in the loop. Two all-passes follow (556, 441), with feedback 0.5. The right side's all-passes are 23 frames longer, so the sides differ.
  - Integer arithmetic only, so the same file gives the same samples everywhere.
  - Made only when a song first sends to it. A song that never sets CC91, or sets 0, plays exactly as before, with no allocation; a test checks the samples are the same.
  - The default send is 0, not GM2's 40. Songs with no CC91 sound as they did.
  - After the song's last voice goes quiet, the tail rings until it has been silent for 50 ms, and for at most 4 s. A short note's tail at full send is about 1.6 s.

**Fuzzing:** `tools/fuzz.sh` gains a `midi` seed: a small song that uses a program, RPN 0, the wheel, the reverb send, the pedal, both pressures, a bend, a drum and running status. The midi corpus had started empty.

## How I checked it

| Check | Result |
|---|---|
| `cd midi && cargo test --release` (3 GB memory cap) | 30 passed (26 before, 4 new) |
| `make user64`, `make user-aarch64` | built, no warnings |
| `cargo clippy --release --all-targets` in midi | no warnings |
| `tools/fuzz.sh run 180 midi` and `run 90` after the fix below (3 jobs, 4 GB cap) | coverage 2194, corpus 1082, no crash |
| Mutants (24, by hand, each with a 3 GB cap and a 600 s timeout) | 24 caught, after the fixes under Bugs |

The new tests:
- **rpn_0_sets_the_bends_range_and_rpns_1_and_2_tune** checks:
  - a 12-semitone range bent to 880 Hz;
  - 150 cents down, in either order;
  - a fifth up by coarse tuning, and 50 cents up by fine tuning;
  - no change from data entry with no RPN chosen, after the null RPN, after an NRPN, or to an RPN not kept;
  - CC121 keeping the range;
  - a range set mid-note moving the note.
- **the_modulation_wheel_and_pressure_bring_vibrato** measures the shortest and longest periods between zero crossings:
  - steady without vibrato;
  - 106-113 frames with the wheel, channel pressure, or the key's pressure;
  - not when another key is pressed;
  - not after a reset;
  - drums the same with the wheel.
- **the_reverb_send_rings_after_the_note_and_then_ends** checks:
  - a send of 0 gives the dry samples;
  - the full send rings past the dry end, is heard there, and ends by itself well inside the bound;
  - a smaller send gives a quieter tail;
  - the sides differ;
  - the output is deterministic.
- **pressure_events_are_read** checks both pressures, including by running status.

## Bugs

1. **The reverb never died out.** Its feedback rounded with a right shift, which rounds toward minus infinity. A loop holding -1 stays at -1 forever (-1 × 0.84, shifted, is -1 again), so every tail rang to the 4 s bound in a low hum of ±1s. The mutant that ignored the silence check survived, which showed it. Now gains round toward 0 (`scale`), and tails end on their own (about 1.6 s). The test bounds the tail at 3 s, so the bug would be caught, and a mutant restoring the shift is caught.
2. **Five other first-run survivors**, now tested:
   - an NRPN not deselecting a chosen RPN;
   - CC100 clearing CC101's bits;
   - the range's semitones clearing its cents when sent second;
   - reset keeping a key's pressure;
   - the send level ignored.

## What is still missing

- **SoundFonts** (`.sf2`: sampled instruments in place of the sixteen synthesized families). This is a reader of RIFF/sfbk with its preset, instrument and sample layers, and sample playback with loops. It is the larger part of K242's MIDI leftovers; it is not built.
- **Chorus** (CC93), GM2's other controllers (portamento, sostenuto, soft pedal), and SysEx resets (GM on, GS/XG) are not read.
- **A boot playing MIDI** (K242's row): `play` has taken `.mid` since midi-1, but no boot test plays one.
- The microphone's echo and noise cancelling, and a setting for noise shaping: K242's other leftovers.

## Testing note

Not booted. These are the boot steps for MaK.

| Type / do | You should see |
|---|---|
| Put a General MIDI file on the disk (any `.mid` that sets reverb and bends, e.g. a guitar or lead part), boot, `play song.mid` | it plays as before, now with room (reverb) and vibrato on held leads; bends reach their intended notes; the song ends a second or two after its last note, as the reverb dies away |
| `play` a `.mid` without CC91 | exactly as with midi-2 (dry) |

Automated: `cd midi && cargo test --release`; `tools/fuzz.sh run 60 midi`.
