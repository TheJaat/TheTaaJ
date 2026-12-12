# Recording at 24 bits (sound-7)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `sound-6` (and so on sound-5 and sound-4). TheKernel: branch `sound-7` on sound-5's `2d7f725` (the audio ABI's comment and the audio test).*

## Why

sound-4 made playing 24-bit from end to end. Its "What is still missing" listed recording: `record` and the HD Audio input stayed at 16 bits. A real codec's ADC usually takes 24 bits, and a microphone's quiet parts are where the extra 8 bits matter.

## What changed

- **`hda`:**
  - `Controller::adc_bits` reads the way in's ADC sizes as `dac_bits` reads the DAC's: its own SUPPORTED_PCM, else its group's. Both now share `converter_bits` and a pure `largest_bits`.
  - The quirk that keeps a codec at 16 bits keeps its ADC there too.
  - `Player::take`, and the oldest dropped when taking falls behind, now go in multiples of 8 bytes, not 4. A stereo frame of 24 bits in 32 is 8 bytes, and 4 could split a frame between two takes (bug 1).
- **`audio` (the driver):** `RECORD` takes an optional sixth byte, as `START` has since K242. It asks for 24 or 32 bits, and gets UNSUPPORTED if the ADC does not take them. Its log line names the size: `[audio] recording: 22050 Hz, 1 channel(s), 16-bit`.
- **TheKernel's `abi`:** `audio::RECORD`'s comment says so.
- **`taaj::audio::Audio::record_bits`:** 16 is sent in five bytes as before, so an older driver is not confused.
- **`record FILE MS [RATE [CHANNELS [BITS]]]`:**
  - BITS is 16 or 24.
  - At 24, the samples come in four bytes (the sample at their top) and are kept as WAV keeps 24 bits: three bytes a sample, a plain PCM "fmt " of 24 bits. The `wav` crate (sound-5) and `play` read that.
  - On a card whose input takes only 16, `record` says `record: the card records 16 bits at most - recording 16` and records 16, rather than failing.
  - Its last line says `, 24-bit` when it is. The 16-bit line is unchanged, which the boot test needs.
  - The recording is started before the memory is reserved now (the sizes depend on what the card took), and stopped if the reservation fails.
- **`audio-test.sh`:** after `record x.wav 0`, it types `record deep.wav 300 22050 1 24`. QEMU's micro codec's ADC says 16 bits only, so it expects the fall-back line and `record: deep.wav: 300 ms at 22050 Hz, 1 channel(s), 13230 bytes, 0 lost`.

## How I checked it

- **Host tests** (`hda`, 37):
  - `the_adcs_sample_sizes_are_read`: 16 only (QEMU's); 20 bits used at 16; 24; 32; the group's when the ADC says none; kept at 16 by a quirk.
  - `taken_too_late_the_oldest_is_lost_and_counted`: changed for whole 8-byte takes (see bug 1).
  - The rest pass unchanged.
- **Builds:** `record`, `audio` and `mixer` for x86_64.
- **The 16-bit path keeps its numbers:** `record` takes until it has what it wants and cuts the last take to it. The 500 ms recording is still 22050 bytes, even though 22050 is not a multiple of 8.

**Boot tests: for the night:** `make audio64-test` (the 24-bit request, refused by QEMU's 16-bit ADC, and recorded at 16).

## Bugs

1. **A take could split a frame** (found while writing it, before any run). *Evidence:* `Player::take` gave multiples of 4 bytes. That is right for 16-bit stereo (4-byte frames). At 24 bits in 32, a stereo frame is 8 bytes, so a take could end between left and right, and `record`'s per-take conversion would mix the channels up. *Cause:* written when only 16 bits existed. *Fix:* multiples of 8 for taking and for what is dropped when behind; 8 is whole frames of every format (2, 4 and 8 bytes). *Proof:* the lost-and-taken test now asks for multiples of 8, and that each byte is taken, lost or, under 8, left for the next take.

## What is still missing

- No 24-bit input to test against: QEMU's ADC is 16-bit only, so the 24-bit path itself (the format word, the 4-to-3-byte packing) is covered by the host tests and the WAV crate, not by a boot. A real PC (K1) will show it.
- `record` at 32 bits: the driver takes it, `record` does not offer it. Real ADCs give 24 at most.

## Testing note

If `audio64-test` fails at "record did not fall back to 16 bits on a 16-bit card", look for `record: the sound card cannot play that rate or that many channels`. That means the driver refused the 16-bit retry too, or an old `record` that does not know BITS printed its usage. The second `[audio] recording:` line (`22050 Hz, 1 channel(s), 16-bit`) shows the retry reached the driver.
