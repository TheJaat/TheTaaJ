# Sound through virtio-snd: AArch64's voice (vsound-1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `sound-8`, so that it has the latest `abi::audio` (sound-7's record bits). TheKernel: unchanged from sound-8's.*

## Why

K127's screen reader (desktop-2) speaks through `taaj::speaker` and the audio service, `mixer`. On x86_64 the sound card is HD Audio (`audio`, K47). The AArch64 machine, QEMU's `virt`, has no HD Audio, so the reader has no voice there. K127 lists this as "Left: ... AArch64 sound".

QEMU's `virt` machine (and RISC-V's) can have **`virtio-sound-device`**: virtio-snd (virtio 1.2, section 5.14) over virtio-mmio, device 25. This branch adds a driver for it that serves the same `abi::audio` protocol as `audio`. The mixer, `taaj::speaker`, `play`, `record` and the reader then work unchanged.

The search found no virtio-snd work on any branch. sound-5 to sound-8 are unmerged, so this stacks on sound-8.

## The coordinator's conditions

- The device's input (PCM lengths, jack and stream events) is untrusted, and host-tested.
- Track D's rv-devices-1 made the virtio-mmio code shared with RISC-V, so `vsound` has no AArch64-only assumption.
  - **Adding it to RISC-V's built-in list is one line** once the rv branches merge.

## What changed

### Step 1, first part: the `vsound` crate, the device's messages and the start

- **A new crate, `vsound`: no dependencies, no `unsafe`.** It holds the driver's logic. The queues are the program's, behind a `Transport` trait, so the logic is tested here against a simulated device.
- **The wire format, from the specification:**
  - the configuration's fields;
  - the four queues;
  - the request, event and status codes;
  - the PCM_INFO and JACK_INFO entries, SET_PARAMS, the stream header, the transfer header and status, the event.
  - Only two sample formats are asked for:
    - S16 for 16 bits;
    - S32 for 24 or 32. `abi::audio` puts 24 bits at the top of four bytes, which is an S32 sample.
- **Untrusted, each in its own way:**
  - Stream and jack counts: at most 8 of each are asked about (`STREAMS_MAX`, `JACKS_MAX`), whatever the device says. Its own count is only reported.
  - Each answer must have a status header, a status of OK, and a used length covering everything asked. Anything else refuses, naming the length or status.
  - An answer is never read past what was asked.
  - A stream is used only if its formats, rates and channel range really take the format.
  - An event shorter than 8 bytes is dropped.
- **`find`:** PCM_INFO, then JACK_INFO, where an error is only reported.
  - The output is the first output stream that plays 16-bit stereo or mono at 48 or 44.1 kHz, which is what the mixer asks for. The input is the first input stream that does the same.
  - No such output refuses with `NoOutput`.

## How I checked it

`cd vsound && cargo test`: 4 tests pass, against a simulated device.

- **The simulated device is QEMU's, from its source** (hw/audio/virtio-snd.c, v10.2.0, read for this):
  - two streams, the first half outputs and the rest inputs;
  - S8, U8, S16, U16, S32, U32, FLOAT;
  - all fourteen rates;
  - channels 1 to 2;
  - no jacks by default.
  - My first sim guessed narrower rates and two jacks. It was corrected to the source before anything was committed.
- **`qemus_device_is_found_with_its_output_input_and_jacks`:** the stream choices, the jack count, the order of the requests, and `takes` for rates, formats and channels.
- **`a_device_that_lies_about_its_counts_and_lengths_is_refused_or_bounded`:**
  - 4 billion streams and jacks: asked about 8.
  - A short answer, an answer shorter than its header, an error status, or no answer: each refused.
  - No usable output; a direction of 7 skipped.
  - A failed JACK_INFO is no refusal.
- **`random_answers_never_panic_and_a_chosen_output_really_plays`:** 20 000 random PCM_INFO answers and used lengths. No panic, and every output chosen (some hundreds) really plays.
- **`requests_are_laid_out_as_the_specification_says`:** byte for byte.
- **Boot tests:** for the night.

## Bugs

None found in this step.

## Testing note

No log lines yet: the program comes in a later step.
