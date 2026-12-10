# Dither when the mixer cuts 24 bits to 16 (sound-6)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `sound-5` (and so on `sound-4`, whose 24-bit mixer and "still missing" list this follows). TheKernel: unchanged from sound-5's `2d7f725`.*

## Why

sound-4 made the mixer 24-bit from end to end. A card that takes only 16 bits gets the sum rounded to 16. sound-4's "What is still missing" named the cost:
- Rounding's error follows the signal. A fade's last bits become a buzz (harmonics of the sound), not noise.
- A sound quieter than half a 16-bit step (reverb tails, a fade's end) rounds to silence.

The HD Audio card in QEMU takes 16 bits. sound-4's boot showed it: "the card started at 16 bits after its 32 was refused". So does much real hardware.

## What changed

- **`hda::mix::Dither`**: a noise source (xorshift32) and `narrow`, which makes a 24-bit sample 16 bits.
  - TPDF dither is added before the rounding: triangular noise of one 16-bit step each way, the difference of two uniform numbers 0-255.
  - Only a sample with bits to cut is dithered. A sample that is already 16 bits (every 16-bit file played at its own rate and full volume) passes exactly, and digital silence stays silent: no hiss between sounds.
  - The result is clamped: dither at full scale cannot wrap.
- **`clip` and `mix`** take a `&mut Dither`. The 32-bit card format is unchanged: 24 bits reach it whole.
- **`mixer`**: one `Dither` in its `Card`, kept from block to block, so the noise does not restart with each block.
- **`usbaudio`** (the second commit): it makes the mixer's 24 bits a 16-bit speaker's samples, and it had simply dropped the low 8 bits. That cut is the rounding error sound-4 listed, and worse: it biases every sample down by half a step. Its `put_frame` now uses `Dither::narrow` too, from one `Dither` in its `Driver`. Speakers of 24 or 32 bits get the top bytes as before.

## How I checked it

- **Host tests** (`hda`, 36; one new, one changed):
  - `dither_keeps_a_sound_under_one_step_and_adds_no_tone`: a 1 kHz sine at 0.4 of a 16-bit step.
    - Rounded alone, it is all zeros.
    - Dithered, its level measured by correlation is 0.36-0.44 steps: it is still there.
    - The error has no DC, is 0.45-0.55 steps RMS (theory: 0.5), and has nothing at 3 kHz, the harmonic rounding would make.
    - Silence stays zero; full scale is clipped, not wrapped.
  - `the_card_is_given_24_bits_in_32` (changed): it had asked for 0x12_3480 to round to exactly 0x1235. Now it asks for 0x1234 or 0x1235, about half and half over 4000 frames. 0x12_3400 is still 0x1234 every time.
  - The other mixer tests use whole 16-bit values and pass unchanged: those values are not dithered.
- **Builds:** `mixer` for x86_64 and AArch64; `usbaudio` for x86_64.
- **The boot tests' checks, read for exact sample values the dither would change** (the coordinator's question): there are none.
  - `wav-tones.py` and `mixed-tones.py` count a sample as sound only above 1/20 of full scale (1638 steps).
  - `speech-wav.py` uses 1/50 (655 steps).
  - The peak comparisons allow 5-15%.
  - The `record` check is of the input path, which does not go through the mixer.

**Boot tests: for the night:** `make audio64-test` and `make usbaudio64-test`. `audio64-test` (the card takes 16 bits in QEMU, so every sound now goes through the dither). Its checks allow for it:
- the byte counts are unchanged;
- the tones' lengths and pitches are unaffected by one step of noise;
- the peak comparisons are within 5 to 15%; one step is 0.01% of the tones' 8192.

`make usbaudio64-test` (QEMU's speaker is 16-bit, so `usbaudio` now dithers; its checks are byte counts, lengths and pitches).

## Bugs

1. **`usbaudio` cut a 16-bit speaker's samples, not rounded** (found while looking for the other place 24 bits become 16). *Evidence:* `put_frame` copied the top two bytes of the 32-bit sample, dropping the low 8 bits. *Cause:* written in sound-4 for every sample size at once ("the top `bytes` bytes"), which is right for 24 and 32 bits and a truncation for 16. *Fix:* 16-bit samples go through `Dither::narrow`, as the mixer's do. *Proof:* `narrow`'s host test (no DC: the bias is gone; a sound under a step is kept); the boot is for the night.

## What is still missing

- Noise shaping, which moves the hiss up to where hearing is less sensitive. It is worth it only for a 16-bit card on real speakers; plain TPDF first.

## Testing note

If `audio64-test` fails only on a tone's peak, by a step or two, that is the dither, and the check's margin is too tight. With 8192-step tones it should never happen. `dither_keeps_a_sound_under_one_step_and_adds_no_tone` measures with floats on the host, in about 0.1 s.
