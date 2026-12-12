# The mixer at 48 kHz, a windowed-sinc resampler, 24-bit and multichannel sound, and the codec quirk table (sound-4: K242, K241)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09, Track C's wave 3, second branch. Stacked on `usb-iso-1` (which is stacked on `sound-3`): `usbaudio`, the USB speaker's driver, is one of the two cards the new mixer feeds, and its test is changed here.*

## Why

K242 asked for the sound path a modern desktop has: the mixer at 48 kHz (what almost every DAC, USB speaker and HDMI sink runs at natively - 44.1 kHz was CD's), a resampler good enough that a 44.1 kHz song played on a 48 kHz card does not alias (the linear interpolation of sound-2 folds every high harmonic back into the audible band), samples of more than 16 bits from end to end (a 24-bit FLAC file was cut to 16 at `play`), and 5.1/7.1 files played on two speakers. K241 asked for the structure every real PC's HD Audio needs: a table of codecs and their fixes.

## What changed

**The resampler** (`hda::mix`, rewritten):
- A **windowed-sinc** filter: 64 taps (`TAPS`), 128 positions between two input frames (`PHASES`; between two positions the weights are interpolated on a straight line), a Kaiser window (β = 8). Its cutoff is the lower of the two Nyquist frequencies: going up (and staying), the input's; going down (88.2, 96, 192 kHz to 48), the output's - so nothing folds back.
- **Integers when it runs.** TheTaaJ's programs are built without the FPU (`x86_64-unknown-none` and `aarch64-unknown-none-softfloat`: the kernel does not save FPU state yet), where every float operation is a library call and a sine thousands of instructions. The filter's weights are 30-bit fixed point; a sample is a sum of 64 products in 64 bits. The table every stream of 48 kHz or less needs (cutoff 0.5) is **worked out when the program is compiled** (a `static` from a `const fn`: `sin`, `sqrt` and the Bessel function `i0` written as const series); a rate above the output's has its own worked out once, at its START.
- **Exact lengths.** The position is kept as a whole frame and a remainder in the output's rate (no rounding): N input frames are exactly ceil(N × to / from) output frames, however they come in pieces. The old 44.1 kHz numbers in the tests (11024 frames for 5512 at 22.05 kHz) become 11999.
- `Format` (rate, channels, bits): a program's START may now say 1 to 8 channels and 16, 24 (three bytes) or 32 bits (four) - a sixth byte; five bytes are 16 bits, as before. `read_sample` makes any of them 24 bits.
- **Down-mixing** (`down_mix`): 3 to 8 channels in WAVE/FLAC order folded to two with the ITU-R BS.775 weights - centre and surrounds at -3 dB, the LFE left out - in 14-bit fixed point, normalised so that a full-scale signal on every channel does not clip.
- The mixer's own frames are **24-bit** (`Frame = (i32, i32)`), summed in 64 bits; `clip` writes the card's samples: 16 bits (rounded) or 24 bits in a 32-bit container.

**The mixer** (`mixer`): 48 kHz stereo, 24-bit (`[mixer] 48000 Hz stereo, 24-bit, up to 15 streams at once`). It STARTs its card asking for 32-bit samples first (`CARD_BITS`); a card that says UNSUPPORTED (or a driver from before this, BAD_REQUEST) is started at 16. Streams of any rate to 192 kHz, 1 to 8 channels and 16/24/32 bits are taken (before: only the rates the HD Audio card took, one or two channels, 16 bits). The stream's line names its sample size when it is not 16.

**The HD Audio driver** (`audio`, `hda`):
- START's optional sixth byte: 24 or 32 bits only if the DAC takes them - `Controller::dac_bits`, from the DAC's SUPPORTED_PCM parameter (bits 19 and 20), or its group's when the DAC says none - else UNSUPPORTED. QEMU's codecs take 16 bits only, so under QEMU the mixer falls back to 16.
- `format_bits` (the format word's 24- and 32-bit sizes), `bytes_per_second` (4-byte containers).
- Its line names the codec: `codec 0 (1af4:0012, QEMU hda-output), DAC 2 (16-bit) to pin 3`.

**The quirk table** (`hda::quirks`, K241): `Quirk { id, name, pins, only_16_bits, note }` - a codec's vendor:device id, the default configurations to put in place of the codec's own pins' (what BIOS straps get wrong most often: a speaker said to be "not connected", a jack called the wrong thing), and whether it must be kept at 16 bits. `Controller::find_output` and `find_input` read a pin's configuration through it (`config_default`). The first entries are QEMU's six codecs (`hda-output`, `hda-duplex`, `hda-micro`, with and without their mixer), which need no fixes - named, so the boot log says what was found. A real PC's entry is its codec id (from `[audio] ... codec 0 (vvvv:dddd...)`), its pins, and a note.

**The USB speaker's driver** (`usbaudio`): takes the mixer's 32-bit stream (`[usbaudio] playing: 48000 Hz, 2 channel(s), 32-bit, made 48000 Hz, 2 channel(s), 16-bit`) - at the speaker's own rate, nothing is resampled; `put_frame` writes the 24-bit frames as the speaker's sample size.

**`play`**: WAV files of 16, 24 or 32 bits and 1 to 8 channels (PCM, or WAVE_FORMAT_EXTENSIBLE with the PCM sub-format - what 24-bit and surround files are written as); a FLAC file of more than 16 bits or two channels is sent as 24-bit samples of all its channels (`start_bits`), and as 16 bits of the first two only if what plays it refuses (a driver from before K242). `taaj::audio::Audio::start_bits`.

**The tests**: `audio64-test` and `usbaudio64-test` count the bytes at 48 kHz (96000, 57600, 47996, 576000, ... for HD Audio's 16-bit stereo; 192000, 115200, 95992 for the speaker's 32-bit stream), and check the new lines: the mixer at 48 kHz, 24-bit; the 24-bit FLAC file going to the mixer as 24 bits; the codec named by the quirk table; the card started at 16 bits after its 32 was refused.

## How I checked it

- **Host tests** (`hda`, 35; 14 of them the mixer's):
  - `the_frequency_response_is_flat_and_what_folds_back_is_gone`: sine waves of 100 Hz to 20 kHz (up to 0.45 of the lower rate) through the resampler for each conversion (44.1, 22.05, 96 and 8 kHz to 48; 48 to 44.1 and to 16), measured by correlating with sine and cosine at the frequency: flat within 0.05 dB; what would fold back - 25 kHz going from 48 to 44.1 (it would land at 19.1 kHz), the images of 20 kHz going from 44.1 to 48 and of 3 kHz going from 8 to 48 - below -70 dB. Measured with the integer filter (the test's values printed once): at most 0.013 dB off, the alias at -83.6 dB, the images at -83.0 and -78.8 dB.
  - every rate keeps its length to the frame, however the input is split (one frame, odd pieces, half frames); the mixer's own rate passes unchanged; a tone keeps its pitch.
  - `surround_is_folded_into_two_channels`, `one_channel_goes_to_both`, `samples_of_every_size_are_read_to_24_bits`, `start_says_its_format`, `the_card_is_given_24_bits_in_32`, `sin_and_sqrt_are_right`, and the mix's sum, volumes and clipping (sound-2's and sound-3's tests, now at 24 bits).
  - `a_quirk_puts_a_pin_back_that_the_codec_said_was_not_there` (a pin the codec says is not connected, put back by a quirk for that codec and only that codec); `the_dacs_sample_sizes_are_read` (16, 24, 32; the group's; kept at 16 by a quirk); the format words and bytes a second for 24 and 32 bits; `quirks`: every entry once and findable.
- **Builds:** the ISO and every user program, x86_64 and AArch64 (`make iso64`, `make user-aarch64`) - the compile-time filter table builds on both.
- **`audio64-test` and `usbaudio64-test`, under the test lock** (KVM, from a copy of this branch's ISO and test disks made by its Makefile): both **passed**. `audio64-test`: `every sound heard; ahead of the card on average (ms): 17/17/17/17/17/17/17/17`, the bytes 96000 57600 47996 576000 96000 57600 47996 47996, `[audio] Intel HD Audio 1.0: codec 0 (1af4:0012, QEMU hda-output), DAC 2 (16-bit) to pin 3, ...`, the card started at 16 bits after its 32 was refused, `[mixer] stream 9: 44100 Hz, 2 channel(s), 24-bit` for the FLAC file. `usbaudio64-test`: `every sound heard; ahead of the speaker on average (ms): 19/19/19; underruns: 0/0/0; batches missed: 0/0/1` - the speaker given the mixer's 32-bit stream (192000, 115200, 95992 bytes).

- **`aarch64-test`** (the AArch64 part `tools/touched-parts.py` picks for this stack), under the lock: **all passed**.

## Bugs

1. **The first filter would have been far too slow where it runs.** *Evidence:* written and host-tested in `f32`, it passed; then the targets: TheTaaJ's programs are built for `x86_64-unknown-none` (no SSE: the kernel does not save FPU state) and `aarch64-unknown-none-softfloat`, so every float multiply is a library call - 64 of them, and a sine per table entry at each START, for each output sample. *Cause:* a design for a host, not for these targets. *Fix:* integers when it runs (30-bit weights, 64-bit sums), and the table every stream of 48 kHz or less needs worked out by the compiler (`const fn` series for sine, square root and I0); only a rate above 48 kHz has its table made at its START, once. *Proof:* the same frequency-response test, now of the integer filter: 0.013 dB, -83.6 dB; the boots play in real time with no underruns.
2. **`audio64-test` failed on the FLAC file's loudness, not on the sound.** *Evidence:* `FAIL: the recording does not have the tones, or the quieter one at 70%`; the FLAC tone peaked at 10419 against the WAV tone's 10427 (then 10450 against 10263, then 9295 against 10306 in the next runs), where the test asked for the same peak exactly. *Cause:* the test was written for the linear resampler, with which a square wave's samples are its own values; a band-limited square wave overshoots at its edges (Gibbs), and its sampled peak depends on where the edges fall between the output's samples - and QEMU resamples again, 48 kHz to the recording's 44.1. *Fix:* the two files' peaks within 15% (the volume's check, the same file against itself, stays within 5 points, and passed every time). *Proof:* the third run passed; every other check had passed in all three.

3. **The USB speaker's "1 missed" per sound** (usb-iso-1's open question). *Evidence:* one batch a sound answered with completion code 13 (Short Packet) - 1/1/1 in usb-iso-1's boot, 0/0/1 in sound-4's first. *Cause:* QEMU's `usb-audio` takes an isochronous packet only if it is exactly its nominal size (`streambuf_put` in `hw/usb/dev-audio.c` returns 0 for any other size: 192 bytes, 48 frames); `usbaudio` sent each sound's last batch with its frames split as evenly as they go, so the last packet was short whenever a sound's frames at 48 kHz were not a multiple of 48 - and those under-a-millisecond frames were not heard. sound-4's numbers fit exactly: 24000 and 14400 frames (multiples of 48: no error) and 11999 (not: one). *Fix:* the last batch is padded with silence to whole packets (`pump`, under 1 ms); `usbaudio-test.sh` now asks for no missed batch at all. *Proof:* `usbaudio64-test` under the lock: `batches missed: 0/0/0`, and the WAV file's tone in QEMU's recording is now 250 ms long (240 ms before: its last, short packet had not been heard).

## Written up, not built

**MIDI** (K242's optional part). A small General-MIDI-ish synth as a program the mixer plays like any other stream: `midi FILE` reads a Standard MIDI File (format 0 and 1: the header, the tracks' delta times and the tempo meta event), and renders note-on/off events with a few voices per program (a sine and a square with an ADSR envelope; 16 channels, 24 voices, channel 10 as noise-based drums), integer-only like the resampler. The instrument map (128 programs) starts as 8 families each with one sound. A SoundFont reader is the later step. Host-testable: a file in, the rendered samples' pitches out (as `wav-tones.py` measures). Not built tonight: the resampler and sample sizes came first.

**Intel's SOF DSP** (K241). Since Skylake, many laptops' sound goes through an audio DSP (Intel's "Smart Sound Technology"), not plain HD Audio: the PCI device is the same controller class (0x0403, or 0x0401 on some) but the codecs are behind the DSP, and digital microphones are on the DSP's own links (DMIC). What it needs:
- **Firmware:** the DSP runs Sound Open Firmware (SOF, BSD-licensed: the firmware and its topology files are freely redistributable), loaded by the host into the DSP's memory over the controller's "code loader" DMA, then booted through the IPC registers.
- **Topology:** a binary file describing the DSP's pipelines (host DMA → mixer → SSP/DMIC/HDA link), loaded after the firmware, one per machine (the PC's maker's choice of codec and amplifier: I2S codecs from Realtek, Cirrus, Maxim on SSP ports).
- **IPC:** the host talks to the firmware through a mailbox (IPC3 or IPC4 messages: create pipeline, set params, trigger).
- **The I2S codecs and amplifiers** are I2C devices with their own drivers (K174's I2C first).
- The **way in** for TheTaaJ: on machines where the BIOS offers the "legacy HD Audio" mode, `audio` works as it is; the quirk table records which machines need SOF (their `hda` entry's note), so the log can say "this PC's sound needs the DSP" instead of finding no codec. A first SOF step after that is loading the firmware and seeing it boot (its "FW ready" IPC) on a real laptop: QEMU has no DSP.

## What is still missing

- Cards that play more than two channels (the mixer folds everything to stereo; HDMI's 5.1/7.1 needs a multichannel mix and a channel map).
- The mixer at the card's own rate when it is not 48 kHz: the HD Audio card and QEMU's speaker both take 48 kHz, so the mixer's rate is fixed; a speaker that takes only 44.1 is made 44.1 by `usbaudio`'s own resampler (the same filter).
- Dither when 24 bits are cut to 16 (rounded now: below the 16-bit noise floor of real DACs, but audible in very quiet fades).
- Recording at more than 16 bits (`record` and the HD Audio input stay 16-bit).
- Real machines' quirk entries: the table has QEMU's only.

## Testing note

`audio64-test` and `usbaudio64-test` now expect the 48 kHz byte counts. A failure in "the driver played N bytes" with numbers near 44.1 kHz's (88200, 52920, 44096) means an old `mixer` in the image. The frequency-response test is the resampler's check; it takes about 2 s in a debug build (`cargo test` in `hda/`), 0.2 s in release.
