# Sound through virtio-snd: AArch64's voice (vsound-1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `sound-8`, so that it has the latest `abi::audio` (sound-7's record bits). TheKernel: branch `vsound-1` (step 2: the AArch64 built-in list, and the boot test's script).*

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

### Step 1, second part: playing

- **What QEMU's device does with buffers** (hw/audio/virtio-snd.c v10.2.0, read for this):
  - A transmit buffer comes back, with used length 8 and status OK, once its audio backend has taken the bytes. Buffers given before PCM_START wait.
  - After a stop, buffers come back unplayed, still with status OK. RELEASE gives every buffer back.
  - A malformed buffer comes back with BAD_MSG.
  - **A receive buffer's status goes straight after the data written, at `used - 8`.** When a buffer comes back short, as on a stop, that is inside the data area, not in a status place of its own.
    - So `Transport::heard` gives the device-writable area as one span, and the driver reads the status where the device put it (the recording part).
- **`Sound`:** `start`, `feed`, `poll`, `begin`, `drain`, `stop`, `pending` and `lead`, matching `hda::Player`, so the program serves `abi::audio` as `audio.rs` does.
  - **Periods and lead:**
    - Periods of 10 ms; at most 4 with the device (40 ms); PCM_START once 2 are there (a 20 ms lead, as HD Audio's `hda::LEAD_MS`) or at a drain.
    - At most 2 channels and 192 kHz, so the largest period is 15 360 bytes (`PERIOD_MAX`). The mixer folds more channels to two.
  - **A START** stops what is playing first (STOP, RELEASE), as `abi::audio`'s START ends whatever played. Then SET_PARAMS and PREPARE.
  - It's refused with `Unsupported`, before the device is asked anything, when the stream's info doesn't take the rate, channels or format. The device's own NOT_SUPP is `Unsupported` too; any other status is `Device`.
  - **A drain** sends what's staged, padded with silence to a whole frame, starts the stream if it hadn't started, and waits at most 2 s (`DRAIN_WAIT`). Then it stops.
  - **A stop** sends STOP if started, then RELEASE, and waits at most 1 s for the buffers to come back.
- **Untrusted, on this side:**
  - Each buffer given back is counted against the oldest one given (their lengths are kept in order). A buffer back when none was given is dropped (`dropped`); a count never underflows.
  - A used length under 8 or a status that isn't OK fails `poll` (the program answers DEVICE).
  - **Events:**
    - XRUN counts only for the stream played;
    - XRUN and PERIOD_ELAPSED for any stream the device has are ignored;
    - JACK_CONNECTED and JACK_DISCONNECTED are kept only for jacks the start asked about;
    - anything else, short or unknown, is dropped.

### Step 1, third part: recording

- **`record`, `record_poll`, `take`, `record_stop`, `recording`,** as `hda::Player`'s, for `abi::audio`'s RECORD, TAKE and RECORD_STOP.
  - **RECORD** on the input stream:
    - with no input stream, `NoInput`; a form it doesn't take, `Unsupported` (as for playing);
    - SET_PARAMS (periods of 10 ms) and PREPARE;
    - 4 receive buffers of a period each offered;
    - START. If START fails, the recording is stopped and `Device` answered.
  - Recording and playing at once are two streams, each with its own state.
- **What comes back is kept in a 64 KiB ring until taken** (a third of a second of 48 kHz stereo in four-byte samples, as `abi::audio::TAKE` asks programs to take that often). When it's full, the oldest is lost and counted, as HD Audio's ring does. Each buffer is offered again as it comes back.
- **Untrusted:**
  - The status is read where the device put it, at `used - 8`.
  - A buffer brings nothing, is dropped and fails the poll when:
    - its used length is under 8, or over its period and status;
    - its status there isn't OK.
  - A buffer back when none was offered is dropped. The transport never copies more than the area, and the driver never reads past it.
  - XRUN on the input stream counts as an overrun.
- **The `abi::audio` side:** RECORD_STOP returns the bytes recorded and lost. A stop sends STOP and RELEASE and waits at most 1 s for the buffers; what comes back then isn't kept.
- **The crate now uses `alloc`**, for the staging period and the ring, so a program's stack doesn't hold 80 KiB. `audio.rs` uses `alloc` already.

### Step 2: the program, its device row, init, the kernel's list, a boot test

- **`user/src/bin/vsound.rs`:** the crate's `Transport`, over four `virtio::Queue`s in the DMA memory. It serves `abi::audio` exactly as `audio` does, so the mixer can't tell them apart.
  - **The modern interface only** (`modern::start`, no features: virtio-snd defines none). A version 1 device is refused with "the legacy interface: virtio-snd has only the modern one". QEMU offers this device only with `-global virtio-mmio.force-legacy=false`.
  - **The DMA layout** (41 pages, asserted against the devices row):
    - four queue areas of 8 KiB;
    - a request, an answer and eight event buffers;
    - four transmit slots of 16 KiB: the header, a period's data, and the status at the slot's end;
    - four receive slots: the header, then data and status as one writable span. QEMU writes the status straight after the data, wherever the data ends.
  - **Untrusted input:**
    - A descriptor taken back is mapped to its slot only if that slot is busy; anything else is skipped.
    - A control request not answered in 50 ticks marks the control queue lost, so a late answer is never taken for a later request's.
    - Every length goes to the crate, which checks it.
    - Registers are reached only through `Mapped`, which is bounds-checked. The DMA memory is reached only through `put` and `get`, which assert their bounds.
  - **The serve loop** mirrors `audio`'s. It waits on the requests and the interrupt, and looks at the device every tick while playing or recording. SAMPLES is answered when the device has room for the next piece, which paces the mixer.
  - **Its log lines:**
    - `[vsound] virtio sound: N stream(s), N jack(s) (N plugged in); out: stream N, ...`
    - `[vsound] playing: ...`
    - `[vsound] played N bytes (N ms), N underrun(s), N message(s) from the device dropped`
    - `[vsound] recording: ...` and `[vsound] recorded N bytes, N lost`
- **`devices`:** the row `vsound` (Kind::Audio, `Match::Mmio(DEVICE_SOUND)`, 41 pages), with tests. `virtio::mmio::DEVICE_SOUND = 25`.
- **`init`:** `audio_device` holds a `Device` (PCI or MMIO). A Kind::Audio device in memory takes the same slot as HD Audio: the first sound card found wins. `start_audio` sends the description and starts `audio` or `vsound` to match, with the same grants and the audio priority. The mixer is then started on it as before.
- **TheKernel:** `VSOUND` in the AArch64 built-in list. **RISC-V:** once Track D's rv branches merge, its list gets the same line, `("vsound", VSOUND)`, with the static's `cfg` widened. Nothing in vsound is AArch64-only: the device, the registers and the DMA are all virtio-mmio's, through the shared crates.
- **`aarch64-sound-test`** (new, in TEST64_PARTS):
  - QEMU's `virt` with `virtio-sound-device` recording to a WAV file, and the disk made modern by the same `force-legacy=false`;
  - `beep` and `beep 1000 300` are typed;
  - the log must show vsound finding its output, playing, and "0 underrun(s), 0 message(s) ... dropped";
  - `wav-tones.py` must find 440 Hz for 500 ms and 1000 Hz for 300 ms in the recording.
  - It doesn't check recording: QEMU's `wav` audio driver has no input, so the input stream would never give anything back. Recording is host-tested.
- **Not here:** reporting `Queue::lies()` and `broken()` (virtio-used-1, a separate branch from main). That is done in **`vsound-2`**: vsound-1 with virtio-used-1 merged in, and vsound's transport calling `taaj::device::check_queue` after each take, as `blk`, `nic`, `hid` and `gpu` do. Merge order: sound-8, vsound-1, virtio-used-1, vsound-2.

## How I checked it

`cd vsound && cargo test`: 14 tests pass, against a simulated device.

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
- **`a_second_of_sound_is_played_whole_in_order_a_lead_ahead`:** 1 s of 48 kHz stereo arrives at the device byte for byte, in order, once. The requests are SET_PARAMS, PREPARE, START, STOP, RELEASE; the counts end at 0.
- **`nothing_starts_before_the_lead_and_a_short_sound_starts_at_its_drain`:** one period doesn't start the stream and two do. A 3 ms sound of odd length is padded to a whole frame and played at its drain.
- **`a_device_that_never_plays_holds_at_most_four_periods_and_the_drain_gives_up_in_time`:** four periods with the device and one staged, then no more is taken. The drain fails within its bound, and RELEASE empties the queue.
- **`what_the_device_gives_back_is_checked_and_a_lie_never_underflows`:** a used length of 3 or IO_ERR fails. Ten buffers back for one given: nine dropped, nothing counted twice.
- **`events_are_read_by_their_ids_and_bad_ones_dropped`:** each kind of event, plus 50 000 random ones: no panic, no jack outside the known ones.
- **`what_the_stream_cannot_take_is_refused_before_the_device_is_asked`:** 3 channels, 8 bits, an unknown rate and 384 kHz are refused with no request sent. The device's NOT_SUPP, IO_ERR and BAD_MSG map as above. 24 bits at 192 kHz uses the largest period. A START while playing stops the old stream first.
- **`recording_takes_what_the_input_brings_in_order_and_offers_each_buffer_again`:**
  - The requests are made on the input stream, and 4 buffers offered and offered again.
  - Two periods are taken in pieces, in order.
  - A short buffer with its status inside the data (QEMU's stop) is read right.
  - The stop reports what was recorded.
- **`a_recorded_buffer_that_lies_brings_nothing_and_never_reads_past_its_area`:**
  - Each of these brings nothing: a used length of 3; 1 000 000; one byte over the area; IO_ERR; OK written somewhere other than where the used length puts it. A buffer never offered is dropped.
  - Then 20 000 random used lengths and areas: what's recorded is exactly the well-formed ones, and what's lost is exactly what the ring couldn't hold.
- **`what_is_not_taken_in_time_is_lost_oldest_first_and_counted`:** 37 periods, never taken; the newest 64 KiB is kept, and the rest counted as lost.
- **`recording_without_an_input_or_in_a_form_it_does_not_take_is_refused`:**
  - With no input: `NoInput` for RECORD and TAKE.
  - 4 channels and 12 bits: `Unsupported`.
  - A failed START: `Device`, not recording.
  - Playing and recording at once.
- **Bug in my own test, found by running it:** the random case wrote its status past the area for used lengths over a period plus its status. The driver was right; the test now writes a status only where it fits.
- **Step 2:**
  - `vsound`, `init` and `mixer` build for x86_64 and AArch64 with no warnings;
  - clippy's unsafe-block lints pass on vsound for AArch64;
  - `cd devices && cargo test` passes;
  - `make kernel-aarch64` builds with vsound in its list (1 min 53 s);
  - `sh -n` passes on the new script, and `make -n aarch64-sound-test` gives the commands expected.
- **Boot tests:** for the night: `aarch64-sound-test` (new), `aarch64-test`, `aarch64-keys-test`, `audio64-test`. The new test hasn't been booted yet: the day is for development (the user's rule).

## Bugs

None found in this step.

## Testing note

- `make aarch64-sound-test` writes these logs:
  - `build/aarch64/sound.log`: `[vsound] virtio sound: 2 stream(s), 0 jack(s) (0 plugged in); out: stream 0, 16 and 32-bit` (QEMU's defaults), `[vsound] playing: ...`, `beep: 440 Hz for 500 ms, played`, and `[vsound] played N bytes (N ms), 0 underrun(s), 0 message(s) from the device dropped`;
  - `build/aarch64/sound.log.wav`: QEMU's recording; play it on the host to hear the two tones;
  - `build/aarch64/sound.log.tones`: what `wav-tones.py` found.
- If it fails with "vsound did not find the device's output stream", look for `[vsound] the device would not start: ...` in the log. "the legacy interface" there means `force-legacy=false` was lost from the QEMU line.
- By hand: `make run-aarch64 RUN_A64="-global virtio-mmio.force-legacy=false -audiodev pa,id=snd0 -device virtio-sound-device,audiodev=snd0"` (PulseAudio, which WSLg has), then `beep` or `say Hello`.
