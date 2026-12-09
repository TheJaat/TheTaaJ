# Volume and mute; FLAC files played (sound-2: K237, K238's first part)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09. The user's day of development ("no night test, develop everything today"): Track C's first branch. K237 and K238 are the first two of the sound items added that day (docs/items/era-15.md on `spawn-1`).*

## Why

- **K237: no volume.** Every program's sound went to the card at the level it was made. Nothing could make the whole quieter, or one program quieter than another, or silence it without stopping it. K47's row said so ("Left: a volume per stream").
- **K238: only WAV.** `play` took 16-bit PCM WAV files alone. Music is mostly kept compressed. FLAC is lossless, open (RFC 9639) and simple enough to write ourselves: first of the formats asked for.

## What changed

**The mix** (`hda/src/mix.rs`):
- **A gain per stream and one for the whole**, applied in `mix` before the clipping, in 64 bits. Sixteen full streams times a gain cannot overflow on the way, and the sum is scaled before it is clipped, so a loud mix made quieter is not first flattened at full scale.
- **`gain(level, muted)`: a level 0 to 100 is a gain by its square.** 50 is a quarter of the power of 100, 10 a hundredth. Hearing is roughly logarithmic: on a straight line, almost all of the change would be heard in the bottom fifth. The square is what simple mixers use (ALSA's own curve is a cube).
- **A muted stream is still mixed**, at gain 0: its frames are taken off its queue as before. It keeps its place in time, and a program waiting for its `drain` is answered when the sound would have ended.

**The protocol** (`kernel/abi/src/lib.rs`, `abi::audio`): two requests, the audio service's alone (the driver answers them BAD_REQUEST, as anything it does not know):
- `VOLUME` (10): `[VOLUME, which, level, muted]` - `which` is `VOLUME_ALL` (0) or `VOLUME_STREAM` (1, this session's own).
- `VOLUME_GET` (11): the answer is `[OK, all's level, all muted, stream's level, stream muted]`.

The audio protocol has no IDL file (`idl/` describes 15 others; `abi::audio` is not in `idl/abi.lock`), so the ABI check is not concerned. Describing it in the IDL is left for when the audio protocol is (TheJat-WSL keeps `idl/abi.lock` this week).

**The audio service** (`user/src/bin/mixer.rs`): each session keeps a level and a mute; the card keeps the whole sound's. Both are logged when changed (`[mixer] volume: 70%, muted`). They are not kept across a restart of the service (100, as at boot): keeping them is the settings service's (K150), with K237's settings page.

**The client** (`user/src/audio.rs`): `Audio::set_volume(all, level, muted)` and `Audio::volume()`.

**`volume`** (`user/src/bin/volume.rs`, a manifest with `uses audio`): `volume` says the level, `volume 50` sets it, `volume mute` and `volume unmute`. The level is kept through a mute.

**FLAC: the `flac` crate** (new, `no_std`, ours, from RFC 9639; no code from libFLAC):
- **Metadata:** "fLaC" and its blocks; STREAMINFO read, the others skipped. An ID3v2 tag before "fLaC" (some taggers write one) is stepped over.
- **Frames:** the header (block size, rate and sample size codes, the UTF-8-like coded number) checked by its CRC-8, the whole frame by its CRC-16 (a table made at compile time: it runs over every byte played).
- **Subframes:** CONSTANT, VERBATIM, FIXED (orders 0-4), LPC (orders 1-32), wasted bits; the residual's Rice partitions, 4- and 5-bit parameters, escapes. Stereo: left/side, side/right, mid/side.
- **Untrusted bytes:** every sample checked to fit its size after prediction, the Rice quotient bounded (a residual fits 33 bits folded), nothing allocated from a size the file gives but one block (65535 samples, 8 channels). Everything in i64: an order-32 predictor of 15-bit coefficients and 33-bit samples is under 2^53.
- **Streaming:** `header` and `frame` say "more needed" (None) rather than fail, so `play` decodes as the file service sends; `decode` does a whole file (the tests', the fuzzer's), with a limit on samples.
- `to_i16`: 4- to 32-bit samples made 16 (the top bits; dither would sound a little better, and is left).
- **Not done:** the MD5 of the samples in STREAMINFO is not checked (each frame's CRC-16 catches damage); frames whose rate or sample size differ from STREAMINFO's are refused (the format allows them; no encoder writes them).

**`play`** takes FLAC files, known by their first bytes ("fLaC", or "ID3"), not their names. Frames are decoded as they arrive, no more than a frame held (a frame cannot be over 2 MiB; more pending is an error, not memory). Of a file with more than two channels, the first two (front left and right in FLAC's order) are played. An ID3v1 tag after the frames (128 bytes, "TAG") is allowed; anything else left over is "it ends in the middle of a frame". It says `play: NAME: 300 ms at 44100 Hz, 2 channel(s), 24-bit FLAC, played`.

**Fuzzing:** `fuzz/src/bin/flac.rs`, seeded with the test files (`tools/fuzz.sh`): `decode`, and `header` then `frame` as `play` calls them.

**Test files** (`flac/testdata`): made by the reference encoder, libFLAC through libsndfile (`tools/flac-fixtures.py`, ctypes, no Python module needed), each with its samples as given to the encoder (`.pcm`). The `flac` command-line tool is not on this machine; libFLAC is. Seven files: 16-bit stereo at three compression settings (FIXED, LPC of high order, mid/side), 24-bit stereo at 48 kHz, 8-bit mono (CONSTANT silence, a square wave, VERBATIM noise), a 7-sample file, and the boot test's tone (24-bit, 300 ms of 612.5 Hz).

## How I checked it

- **Host tests:**
  - `hda` (23 tests, three new): the level curve; each stream's gain and the whole's; muted streams taken off their queues; the whole's volume before clipping, with sixteen full streams (no overflow).
  - `flac` (7): every test file decodes sample for sample to what the encoder was given; every subframe type and a decorrelated stereo frame met; fed 1, 7, 100 and 4096 bytes at a time, the same; every bit of the first 600 bytes of a frame flipped, one at a time - an error, or (where the flip is in a field the CRC covers but decoding ignores) the same samples, never different ones; cut at every length, an error or a prefix; the CRCs' check values for "123456789" (0xF4, 0xFEE8); an ID3v2 tag; the sample limit.
  - `make host-test` runs `flac`'s tests (a line of their own).
- **Fuzzed:** `tools/fuzz.sh run 300 flac`, two jobs: no crash, no hang, about 800,000 inputs, 523 edges.
- **`speech64-test` (the screen reader's voice, through the mixer): not run.** It was queued under the lock behind another track's long run (boot, gui, languages, speech and AArch64 tests) and stopped, so as not to build from a tree moved on to the next branch. At full volume the mix is bit for bit what it was: `scaled` returns a sample unchanged at UNITY, and every session and the whole start at 100 (the host test `streams_are_added_clipped_and_padded_with_silence` is the old one, unchanged in its numbers). It is for the night test.
- **`audio64-test`, under the test lock** (KVM): the recording has, after the old tones, the FLAC file's (300 ms, 612 Hz, peak 8192, as loud as the WAV file's 16-bit square), then the WAV file at `volume 70` (peak 4014: 0.49 of 8192, as the square curve says), then nothing for the muted play - though the driver was sent its 44096 bytes.

## Bugs

No bug was found in the system. Two in the tests' own assumptions:

1. **`mixed-tones.py` took the recording's last tone as the mixed one.** Evidence: with the volume tones played after the two mixed beeps, the last tone in the recording is the WAV file at 70%; the script would have checked it for 440 and 1000 Hz and failed. Cause: it was written when the mixed beeps were the last sound. Fix: it takes the longest tone (the mixed one is 3 s, every other under 1 s). Proof: `audio64-test` passed with three tones after it (`mixed: longest tone at 1207 ms, 2960 ms long; 440 Hz in 59 of 59 windows; 1000 Hz in 5 windows`).
2. **The 8-bit test file had no CONSTANT subframe.** Evidence: the test that counts subframe types found constant missing. Cause: 3000 samples of silence then a square wave - libsndfile asks for blocks of 4096, so no block was silent throughout. Fix: 8192 samples of silence, two whole blocks. Proof: the test passes, and it would fail again if a later encoder stopped writing one.

## What is still missing

- **Keys for the volume** (K237): left for K220's function keys. The keyboard path today has no media keys (PS/2's `E0 20/2E/30`, HID's usage page 0x0C); adding them is K220's.
- **A sound page in `settings`** (K237): not this branch (`settings.rs` is Track D's tonight).
- **The volume kept across reboots** (with that page, through the settings service).
- **Ogg Vorbis and Opus** (K238): not started - each is several thousand lines (Vorbis's floor and residue, Opus's SILK and CELT), more than a day's part. MP3 and AAC after them.
- **A stream's own volume from the shell:** `volume` sets the whole sound's; a program sets its own through `Audio::set_volume(false, ...)`.

## Testing note

`audio64-test` now also plays a FLAC file (flac/testdata/tone24.flac) and checks it in the recording, and plays the WAV file at `volume 70` (0.49 of the first peak, within 5 points) and muted (no tone, its bytes still sent). The driver's byte counts are `88200 52920 44096 529200 88200 52920 44096 44096`. `mixed-tones.py` checks the longest tone, not the last. `make host-test` runs the `flac` crate's tests; `tools/fuzz.sh` has a `flac` target. To remake the FLAC test files: `python3 tools/flac-fixtures.py flac/testdata` (needs libsndfile with FLAC).
