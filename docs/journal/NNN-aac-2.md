# aac-2: AAC-LC, step 2 - the samples: stereo tools, noise, TNS, the filterbank, and `play` reading `.aac`

*Journal entry · MaK-WSL/devices, 2026-12-18. On `aac-1` (8d71ef46e). TheTaaJ only: the `aac` crate (new: maths.rs, tools.rs, filterbank.rs, tests/samples.rs, testdata/tone441.aac; changed: lib.rs, tests.rs, Cargo.toml), `play` (user/src/bin/play.rs, user/Cargo.toml), a fuzz target (fuzz/src/bin/aac.rs, fuzz/Cargo.toml), and the lock files of user, libc and fuzz. No kernel, nothing of TheJat-WSL's.*

## Why

Step 1 (aac-1) read AAC-LC frames down to each channel's dequantized spectral coefficients; nothing could be heard. Step 2 is the signal processing that turns them into samples, and `play` using it - so K238's fifth and last format plays, as FLAC, Opus, Vorbis and MP3 do.

## What changed

- **`maths`:** sine and cosine (Taylor series after a reduction by pi/2, in f64), the square root (Newton's method), the zeroth modified Bessel function (its power series, for KBD), and 2^(n/4) in f32. `core` has none of them without the standard library. They use `mp3`'s methods, in f64, so that the tables, made once, are exact to f32.
- **`tools`, the spectral tools in the standard's order** (ISO/IEC 14496-3, 4.6.13, 4.6.8.1, 4.6.8.2, 4.6.9):
  - **Perceptual noise substitution.** Each noise band is filled from a deterministic linear congruential generator, so a stream decodes the same every time, on every machine. It is then scaled so that the band's energy is 2^(nrg/2). In a pair, where mid/side is on for a band that both channels code as noise, the right channel replays the left's generator state: the same noise, at its own energy (correlated noise).
  - **Mid/side stereo.** left = m + s, right = m - s in each band that is marked (per band, or all bands). A band is skipped where either channel codes it as noise or intensity.
  - **Intensity stereo.** The right channel's band is the left's scaled by 2^(-pos/4): in phase for codebook 15, out of phase for 14. The phase is flipped where mid/side is per-band and on for that band (`invert_intensity`).
  - **TNS.**
    - Each filter's coefficients are sign-extended from their 2-4 bits and mapped through the arcsine quantizer at 3 or 4 bits of resolution (`iqfac`/`iqfac_m`). The step-up recursion turns them into LPC.
    - The all-pole filter `y[n] = x[n] - sum a[j] y[n-j]` runs upward or downward over the bands each filter covers, from the top down. This works for the long window and each of the eight short windows.
    - The bands are bounded by the rate's TNS bands (table 4.155, AAC-LC) and by max_sfb. A bit count out of range gets the filter that changes nothing, not a shift overflow.
- **`filterbank`:**
  - **The inverse MDCT** for N = 2048 and 256, through an N/4-point complex FFT: pre-rotation, a radix-2 inverse FFT, post-rotation, then the outputs unfolded by the transform's symmetries. The scale is the standard's 2/N, so the samples come out at 16-bit level directly. It was checked first in numpy against the term-by-term formula (error 3e-14 relative), then in the host tests.
  - **The windows.** Sine, and KBD with alpha 4 (long) and 6 (short): the Kaiser window from I0, then the root of its running sum.
  - **One frame of a channel, with overlap-add.** It covers ONLY_LONG, LONG_START (ones, a short falling half, zeros), EIGHT_SHORT (eight windows at 448 + 128w) and LONG_STOP (zeros, a short rising half, ones). A window's rising half takes the previous frame's shape, which is what makes the aliasing cancel across a shape switch.
  - Floating point, as `mp3`'s and `vorbis`'s filterbanks are. The targets have FPUs, and the crate already kept its coefficients in f32.
- **`Stream`, the decoder of a whole stream** (lib.rs):
  - `decode(data, &mut Vec<i16>)` takes one ADTS frame. It appends 1024 interleaved samples per channel for each raw data block, and returns the frame's length.
  - `decode_raw(config, data, out)` takes one MP4 sample, for the `.m4a` reader to come.
  - Per output channel it keeps the overlap and the last window shape.
  - The channels come in element order (a pair counts as its two), as many as the channel configuration says (1-6, or 8 for configuration 7). Missing channels are silent; extra ones are dropped.
  - A change of rate or configuration starts the memories afresh. On an error nothing is appended and the memories are unchanged.
  - Samples are rounded and clipped to i16 (`to_i16`; NaN gives 0).
- **`play`:**
  - It takes `.aac` (ADTS) files, recognised by the ADTS sync: twelve ones, then layer 0. MP3's layer is 1-3, so the two never collide. An ID3v2 tag before the sync is stepped over, as for FLAC and MP3.
  - Frames are decoded as the file service's pieces arrive. `pending` holds at most a frame (8191 bytes) plus a piece.
  - A damaged frame plays as 1024 samples of silence, and `adts::sync` finds the next frame. A frame that is refused as unsupported (Main/SSR/LTP profile, PCE layout) before any frame has played fails with the reason.
  - Channels go into the WAVE order the mixer folds (`aac_to_wave_order`: AAC's centre-first order to L R C LFE ...). Above two channels, all are sent if the card takes them, else the front pair, by Ogg's rule (`start_ogg`).
  - It prints `play: NAME: N ms at R Hz, C channel(s), AAC-LC, played`, adding the damaged count if there was any.
- **Fuzz target `fuzz/src/bin/aac.rs`:**
  - It runs a stream through frame after frame, as `play` does, resynchronising after an error. Every frame that decodes must say a length inside the input and give whole blocks of 1024 samples per channel.
  - It also runs one raw block, with the configuration taken from the first byte.
- **`aac/testdata/tone441.aac`:** 22 frames (511 ms) of 441.4 Hz, 44.1 kHz mono, made by the tests' encoder. This machine has no AAC encoder, and this file is for the boot's audio test. A test holds the file to what the encoder makes, and to its tone.

## Bugs

None reached a commit. Found while writing:
- **The single-line test's wrong assumption.** I first tested the pipeline by coding a single spectral line and expecting a tone at (k + 1/2) fs/2048. A constant MDCT line repeated frame after frame is not a stationary sinusoid: successive frames differ in phase by pi(k + 1/2), and the overlap-add splits the energy between the neighbouring bins. The DFT peak came out at bin 2k, not 2k + 1, at every line. The test was wrong, not the decoder. It now codes a real tone, windowed and run through a forward MDCT in the test, then quantized, and holds the decoded samples to the input (61-71 dB SNR).
- **The comparison window off by a frame.** The SNR first compared frame f's output with input [1024(f-1), 1024f) and came out at -3 dB. Frame f plays input [1024f, 1024f + 1024), which the TDAC test already used; the tone tests now do too.
- **Clippy (1.100.0):**
  - `approx_constant`: PI and pi/2 were written out. They are now `core::f64::consts`; the f64 nearest pi/2 is the same number the literal gave.
  - A negated float comparison in `sqrt`.
  - An indexed loop in a test.
- **Mid/side skipping only on the right channel's codebook.** As first written, a band was skipped only where the right channel was noise or intensity. It now skips where either channel is, as 4.6.8.1 says; a left-channel noise band is already filled as left.

## Tests

`cd aac && cargo test --release`: 28 pass (17 of step 1, 11 new), in 1.0 s; they also pass in debug, with overflow checks on.
- **The inverse MDCT** at both sizes, against the standard's formula computed term by term in f64, on random input: within 2e-5 of the peak at every output.
- **Princen-Bradley:** w[n]^2 + w[n + N/2]^2 = 1 within 2e-6 for sine and KBD, long and short. The windows rise, and KBD sits below sine at its start (alpha takes effect).
- **Perfect reconstruction through every sequence and shape switch.** A random signal is analysed in the test with the standard's windows and a forward MDCT through ONLY_LONG, LONG_START, EIGHT_SHORT ×2, LONG_STOP, ONLY_LONG, LONG_START, EIGHT_SHORT, LONG_STOP and ONLY_LONG, switching sine and KBD, the EIGHT_SHORTs included. It comes back from the filterbank within 0.05 at every sample (the signal is ±10000).
- **TNS on an impulse:**
  - The impulse response of 1/(1 + k z^-1) is (-k)^n, upward and downward over a long window, and nothing past TNS's top band (42 at 44.1 kHz).
  - A short window's filter stays in its window.
  - The coefficient mapping is checked for a negative value (`iqfac_m`) and for the step-up recursion at order 2.
- **Mid/side:** an encoder's (l+r)/2 and (l-r)/2 come back as l and r in the marked bands. Unmarked bands, a right-noise band and bands past max_sfb are left alone; mode 0 changes nothing.
- **Intensity and noise:**
  - The intensity scale and phase are checked for codebooks 15 and 14, with and without `invert_intensity`.
  - Noise bands have exactly their energy.
  - A correlated right band is the left's noise scaled; an uncorrelated one is new noise; nothing outside the noise bands changes.
- **Whole streams:**
  - Coded tones at 81, 203 and 600 cycles in 4096 samples (44.1 kHz) play back at their DFT bin, with an SNR of 61.9, 61.5 and 71.2 dB against the input.
  - A pair plays two tones, without mid/side and with mid/side on every band, each in its own interleaved slot at its own bin (SNR > 35 dB).
  - Silence at three rates is all zeros; clipping and rounding are checked.
- **Robustness:**
  - Three frames (step 1's two rich ones and a KBD one) are cut at every length, and nothing comes out of a refused frame.
  - Every byte is changed five ways, through one stream whose memories carry over.
  - 3000 made-up frames go through as ADTS and as raw blocks with random configurations, refused or decoded and never a panic. Every frame that decodes says its own length and gives whole blocks.
- **Mutations, each caught:**
  - the first short window taking the current shape;
  - LONG_START's short half reversed;
  - `invert_intensity` dropped;
  - correlated noise dropped;
  - TNS's band limit dropped.
- **Fuzzing:** `tools/fuzz.sh run 120 aac` with an empty corpus gave 535 inputs, coverage 701, no crash.
- **Speed (host, release):** 11 µs a frame (1024 samples), about 2100× real time for mono 44.1 kHz. `Stream::new` (tables and windows) takes 0.3 ms.
- **Checks:**
  - clippy (1.100.0) on the crate and its tests: clean;
  - `play`'s clippy release build for x86-64: nothing in play.rs or aac;
  - `cargo check --release --target aarch64-unknown-none --bin play`: clean;
  - the fuzz target builds.

## What is still missing

- **Conformance against real files.** Everything here is held to the standard's formulas and to this repository's own encoder; there is still no AAC encoder or reference decoder on this machine. One must be found, as LAME and libmpg123 were for `mp3`. Without it, two mistakes can survive the tests: a swapped pair of same-length codewords (noted in aac-1), and a misreading of the standard that the test encoder shares.
- **`.m4a`:** an MP4 box reader (moov/trak/stsd's esds for the AudioSpecificConfig, then stsz/stco for the samples) feeding `Stream::decode_raw`. Done in m4a-1 (`aac::mp4`, NNN-m4a-1.md).
- **More channels and tools:** PCE layouts, coupling channels (CCE), and HE-AAC (SBR, then PS) as step 3; the ADTS CRC is still not checked.
- The test tone file is the only `.aac` the boot test can use until a real encoder's file is added.
- The fuzz corpus starts empty. Seeding it with `aac/testdata/tone441.aac` and the tests' rich frames would reach deeper faster; that is TheJat-WSL's script's call.

## The goals

Quality first: a decoder of untrusted files that cannot panic, spin or grow without bound. Every index comes from checked counts and is clamped again where TNS ranges are computed; floats cannot panic, and an overflow at worst makes one frame loud. Every tool is held to the standard's formula or to an exact property (reconstruction, Princen-Bradley, impulse responses), not to its own output. Nothing in the kernel and no new privilege: `play` keeps only its audio channel and the file service.

## Testing note

- **Host tests:** `kernel64-test`'s line `cd aac && cargo test --release` (from aac-1) now runs the 28 tests, including the reconstruction, tone, stereo and robustness tests. No Makefile change.
- **audio64 (`audio64-test`, TheJat-WSL's `kernel/kernel64/scripts/audio-test.sh`):** not changed here; a step is proposed for its owner:
  1. put `aac/testdata/tone441.aac` on the disk as `tone.aac` (beside `tone.mp3`);
  2. type `play tone.aac` after `play tone.mp3`, and wait for `play:,tone.aac:`;
  3. check the line `^play: tone\.aac: 511 ms at 44100 Hz, 1 channel\(s\), AAC-LC, played$`;
  4. in the recording, look for a thirteenth tone at about 441 Hz (22528 frames at 44.1 kHz, resampled by the mixer to 48 kHz, about 24521 frames).
- **By hand:** in a boot with sound (`make run64`), copy a real `.aac` file (for example one cut from an MP4 with `ffmpeg -i in.mp4 -vn -acodec copy out.aac`, on another machine) onto the disk and `play` it. Listen for clean sound, and check that the printed length and rate match the file's.
