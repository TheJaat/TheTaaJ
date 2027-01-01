# The mixer's 16-bit hiss shaped, moved to where hearing is dull (noise-shape-1)

*Journal entry #1090 · MaK-WSL/devices, 2026-12-18, K242. On `main` (63ee58680). TheKernel: unchanged (0c2b8b6).*

## Why

K242 (better sound) is MaK-WSL's. sound-6 (entry 727) dithered the mixer's 24 bits when a card takes only 16: triangular (TPDF) noise of one step, added before the rounding, so the cut bits become a steady hiss at about -96 dB instead of an error that follows the sound. Its "What is still missing" named the next step: "Noise shaping, which moves the hiss up to where hearing is less sensitive. It is worth it only for a 16-bit card on real speakers; plain TPDF first."

QEMU's HD Audio card takes 16 bits, and so does much real hardware; so do USB speakers like QEMU's `usb-audio` (usbaudio-test). On them the hiss is flat across the spectrum, so as much of it falls at 1-5 kHz, where hearing is keenest, as anywhere.

## What changed

- **`hda/src/mix.rs`:** `Dither::narrow_shaped(channel, x)`, an error-feedback noise shaper around the dithered rounding.
  - **The filter:** Lipshitz, Pocock and Vanderkooy's five-tap "minimally audible" weights (E-weighted), from "Minimally Audible Noise Shaping", J. Audio Eng. Soc. 39(11), 1991: 2.033, -2.165, 1.959, -1.590, 0.6149, kept as 1/4096ths (8327, -8868, 8024, -6513, 2519). Integer arithmetic, as the rest of the mixer.
  - **How:** each past error times its weight is taken off the next sample before it is dithered and rounded; the error remembered is what the card gets less what was wanted, dither included (so the dither is shaped too, as is standard).
  - **The result:** the noise reaching the speaker is filtered by 1 - h1 z^-1 - ... - h5 z^-5: about 17 dB less near 0 Hz, less up to some 7 kHz, and more above 10 kHz. The whole hiss is louder (the weights' squares and one sum to 16.6: about 12 dB, so still about -85 dB of full volume), but heard as quieter. The weights were made for 44.1 kHz; at 48 kHz the curve sits about 9 % higher.
  - **Each channel** keeps its own five errors.
  - **Bounded:** an error is remembered as at most two steps (`ERROR_MAX`). A clipped sample's error can be anything up to the whole range; fed back through weights whose magnitudes sum to 8.4, unbounded, it would ring and clip the next samples too. Rounding's own error with the dither is under 1.5 steps and is never touched.
  - **Exact where nothing is cut:** as `narrow`, a sample with no bits to cut passes exactly - and the channel's memory is then forgotten. Digital silence after a sound is silent at once (not a shaped hiss dying away), muted output is zeros, and a 16-bit file at its own volume reaches the card bit for bit.
  - **`Dither::reset()`** forgets every channel's errors.
  - **`clip`** (and so `mix`) now uses `narrow_shaped` for 16-bit cards. `narrow` stays (plain TPDF) and its test is unchanged. 32-bit cards get the 24 bits untouched, as before: no rounding, nothing to shape.
- **`user/src/bin/mixer.rs`:** `start` resets the shaper when a card starts a new sound.
- **`user/src/bin/usbaudio.rs`:** a 16-bit USB speaker's samples are shaped too, each channel with its own memory (mono is channel 0), and reset when a stream starts.
- **Always on for 16-bit output.** No setting: a switch (for someone who prefers flat noise, or a card whose own filter dislikes high-frequency noise) is for later.

## Bugs

None found in the code. Two in my own first tests, caught before committing:
- My near-silence bound (±8 steps) was a guess and too tight: the filter's own bound is 1.5 steps per remembered error times 8.36 (its weights' magnitudes), plus one: 14. The test now says so and checks ±14 and the RMS (measured about 2 steps, as 0.5 × √16.6 predicts).
- My full-volume test asked every sample to keep its sign; at a zero crossing a sample wanted at +0.004 steps rightly comes out as -1. A wrap shows far from zero, so the sign is checked only beyond 100 steps.

## Tests

- **hda: 39 host tests pass (37 before).**
  - New `shaped_noise_is_less_where_hearing_is_keen_and_more_where_it_is_dull`: a 1 kHz sine at 0.4 of a 16-bit step, made 16 bits plainly and shaped from the same noise; the error's power summed over 50 Hz steps (the signal's 1 and 3 kHz left out). **Measured: 7.1 dB less below 4 kHz, 10.6 dB more from 12 to 20 kHz.** The test asks at least 6 dB and 3 dB. The noise is the same xorshift from the same seed every run, so these are the same numbers each time. The quiet sine is still heard at its level (0.36-0.44 steps), no tone at its 3 kHz harmonic, no DC.
  - New `shaping_stays_small_on_near_silence_and_bounded_at_full_volume`: near silence within ±14 steps and an RMS of 1.5-2.5; digital silence silent at once with the memory forgotten; a 1 kHz sine at 1.2 × full volume (clipped on every peak) never wraps, each sample within 20 steps of what was asked; the two channels' memories apart; `reset` forgets.
  - Changed `the_card_is_given_24_bits_in_32`: a constant 0x1234.5 made 16 bits was 0x1234 or 0x1235, about half each; shaped, the hiss spreads a few steps either way, so it now checks every sample within 16 steps and their average 0x1234.5 within 0.05 (the shaper takes most of the noise out near 0 Hz). The 16-bit-clean channel is still exactly 0x1234 every time.
- **mixer and usbaudio:** clippy release builds for x86_64; the same 30 warnings before and after, file by file, none in the new lines.
- **The boot tests read the recordings, and none compares bytes:** `wav-tones.py` counts only samples above a twentieth of full volume (1638; the hiss is at most 14), and audio-test's volume check compares peaks of about 10000 within 5 points. Muted output is zeros, so "no tone" stays. Those scripts are TheJat-WSL's by the agreed split (MaK-WSL's are schedbench, check-boot, imaged, suspend and the race tests); nothing in them needs to change.

## What is still missing

- A setting to turn shaping off (flat TPDF), and shaping chosen by rate (weights made for 48 kHz, or for 96 kHz cards, which would put nearly all of the noise above hearing).
- A sample that happens to have no bits to cut, inside a sound, forgets the memory: about one sample in 256 of a dense sound. That costs a little of the shaping, never correctness; kept for the exactness of 16-bit files and silence.
- Heard on real speakers: the measure here is spectral, from the host tests.

## The goals

The mixer's 16-bit output sounds as clean as 16 bits can: the cut bits are a hiss, not a buzz (sound-6), and now a hiss placed where it is least heard - integer arithmetic only, bounded whatever comes in, exact where nothing is cut.

## Testing note

audio64-test (QEMU's HD Audio at 16 bits: every tone found, the volume's peak at 0.49 within 5 points, the muted one silent), usbaudio64-test (the USB speaker at 16 bits: its tones, lengths and silence), aarch64-sound-test (virtio sound: the same tones). By hand, on a real 16-bit card with headphones: `play` a quiet fade (a reverb tail) at full volume - the hiss behind it should sound softer and higher than before, with no tone in it.
