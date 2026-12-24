# voice-1-wip (M7, K242): the microphone's noise suppression and echo cancelling - WORK IN PROGRESS

*Journal entry · TheJat-WSL, 2026-12-24. On origin/m7-1 (TheTaaJ 77ed9a750); TheKernel voice-1-wip is m7-1's 6882aa7e5, unchanged. TheTaaJ: hda (new src/voice.rs, lib.rs), `record` (user/src/bin/record.rs). No .service or .manifest change.*

**WIP: handed over unfinished on 2026-12-24.** Development moved to MaK-WSL for the day.

What works:
- `record -n` cleans what it records with `NoiseSuppressor`.
- user64 and user-aarch64 build with no warnings.

What is missing:
- A mutants run. The script was written, but not run or committed.
- The echo canceller is not wired in anywhere yet (see the next steps).
- A boot check.

## Why

K242's row leaves "the microphone's echo and noise cancelling". `record` wrote the microphone's sound exactly as it came, with any fan, hum or hiss in it. Nothing could take out what the speakers put back into the microphone.

## What is built

The new module `hda::voice` (no_std, f32: programs are hard float since hardfloat-1):
- **`Fft`**: a radix-2 complex FFT, in place, with its twiddles from `mix::sin`.
- **`NoiseSuppressor`**: spectral noise suppression.
  - Frames of about 20 ms, rounded up to a power of two (256 at 8 kHz, 512 at 16-22.05 kHz, 1024 at 44.1/48 kHz).
  - The frames overlap by half, with square-root Hann windows for analysis and synthesis, so unchanged sound comes back exactly.
  - In each bin, the noise's power follows the minimum of the smoothed power (smoothing 0.7). It falls at once and rises at most about 6 dB a second.
  - The gain is 1 - 8 × noise/power, never below 0.1 (-20 dB). Gains fall smoothly but rise at once.
  - The over-subtraction factor of 8 also covers the minimum tracker's low bias. The values were chosen by a sweep, measured on the voice-like burst test signal: white noise 17-18 dB down, the bursts kept to within 0.2 dB.
  - `clean()` cleans a whole recording in place with no delay.
- **`EchoCanceller`**: an NLMS adaptive filter (step 0.5, normalized by the far-end power).
  - Double talk is detected by Geigel's rule (threshold 0.5), with a hangover of 240 samples.
  - It runs on f32 samples at the microphone's rate.
- **`record [-n] FILE MS ...`**: with `-n`, each channel is cleaned before the file is written, and the result line adds ", noise taken down".

## Checks so far

- `cd hda && cargo test --release` (3 GB memory cap): 52 tests pass, 9 of them new in `voice::tests`:
  - the FFT against direct sums, and its round trip;
  - the frame sizes;
  - with no noise, the sound comes back (over 30 dB SNR);
  - steady noise down more than 15 dB at 8, 16 and 48 kHz, with bursts kept within 0.5 dB;
  - a noise that grows by 20 dB is followed within 5 s;
  - echo down more than 25 dB, and less with a filter shorter than the echo;
  - double talk detected, the near voice passed through, and the echo still down more than 20 dB afterwards;
  - full-scale input and clicks stay finite;
  - silence from the far end changes nothing.
- `cargo clippy --release` on hda's library: no warnings. The `--all-targets` warnings are in older test code (mix.rs, tests.rs), not in voice.rs.
- `make user64` and `make user-aarch64`: built, no warnings.

## Next steps (for MaK-WSL)

1. **Run mutants.** Mutate voice.rs (FFT sign and scale, bit reversal, the noise tracker's rise and fall, floor, over-subtraction, gain smoothing, mirror bins, overlap-add, `clean`'s alignment, Geigel, hangover, normalization, power refresh, echo subtraction). Run each under `systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 -- timeout 300 cargo test --release --lib voice`. Add tests for any survivors.
2. **Wire the echo canceller in.** The natural place is the `audio` driver (user/src/bin/audio.rs). It holds both the playback ring (what the speakers play) and the capture ring. Steps:
   - feed the played mix, resampled to the capture rate, as `far`;
   - delay-align it by the ring positions;
   - apply it to captured frames before TAKE answers;
   - enable it per recording, with a flag in RECORD.
3. **Boot check.** `record -n mic.wav 2000` near a fan should sound quieter than plain `record`. audio64-test's microphone is a file fed through `hda-micro`, so a test could put a noisy tone there and compare.
4. Then K242's last item: a setting for noise shaping.

## Bugs

1. The first noise tracker ratcheted upward and never came back down. With slow smoothing (0.85) and a slow fall, the smoothed power did not get back to the noise floor in a 300 ms gap, so the estimate rose a little with every burst. The tracker now uses smoothing 0.7 and an immediate fall, with over-subtraction 8 to cover the bias.
2. After silence, bins with no noise were floored to -20 dB, and their smoothed gain then dulled the voice's onset. Bins with no noise heard are now kept whole.

## Testing note

Not booted. These are the boot steps for MaK.

| Type / do | You should see |
|---|---|
| `record mic.wav 2000` then `record -n quiet.wav 2000`, with steady background noise | the second line ends `..., noise taken down, N bytes, 0 lost`; played back, its hiss is clearly lower and speech is intact |
| `make audio64-test` | unchanged (it does not use `-n`) |

Automated: `cd hda && cargo test --release voice`.
