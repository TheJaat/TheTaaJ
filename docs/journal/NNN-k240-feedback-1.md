# k240-feedback-1 (M7, K240): an asynchronous USB speaker's feedback followed - batches paced at the rate it asks for

*Journal entry · TheJat-WSL, 2026-12-24. On k240-uac2-1 (f2fa95085); TheKernel k240-feedback-1 is TheKernel's k239-lead-1 (216d002), unchanged. TheTaaJ: usb (audio.rs's `Pace` and its tests, class.rs's `Message::Feedback`, xhci.rs's `configure_isoch` and `queue_feedback`, device.rs, tests/mod.rs, tests/sim.rs), the `usb` driver, `usbaudio`, `usbhid` (the new message in its list of others'), the usb_audio fuzz target. No .service or .manifest change.*

## Why

k240-uac2-1 found an asynchronous speaker's feedback endpoint but sent the nominal rate. Such a speaker plays by its own clock, so its buffer slowly fills or empties: a gap or a repeated piece every few minutes, depending on how far apart the two clocks are. Most UAC2 DACs are asynchronous.

There was also a smaller fault: every batch carried the packets' largest frame count, rounded up. At 44.1 kHz (45 frames a 1 ms packet, against 44.1) that sends about 2% too much whenever the queue is full. It never showed with QEMU's speaker, which plays 48 kHz.

## What changed

**`usb::audio::Pace`**: the frames a batch carries are the rate times the batch's time, with the fraction carried to the next batch. Over many batches exactly the rate is sent:
- 48 kHz, five 1 ms packets: 240 every batch;
- 44.1 kHz: 220 and 221 by turns.

A batch is never more than its packets' room. When the room cuts a batch, the fraction owed is dropped rather than owed for ever. `follow` takes a rate from the feedback only within an eighth of the nominal one.

**xHCI** (`configure_isoch`): the feedback endpoint is set up with the OUT one in a single Configure Endpoint command.
- Feedback endpoint: isochronous IN, its own packet size and interval, CErr 0, a 16-TRB ring after the OUT ring in the slot's endpoint page.
- `queue_feedback` asks for its value once (3 or 4 bytes into the endpoint page's buffer); `feedback` reads what came.
- A feedback endpoint that is not IN is refused.
- `configure_isoch_out` stays, now a call of it with no feedback.

**The `usb` driver**: while a speaker with feedback plays, it reads the value at a batch's end, at most every 10 ticks (`FEEDBACK_EVERY`), with one read in flight.
- A value near the rate played (`audio::feedback_rate`) goes to usbaudio as `Message::Feedback { slot, millihertz }`. This is message 22; no branch on origin numbered a message 22.
- A missed interval or a value that is not one is dropped; the next read is asked later.

**usbaudio**:
- Each batch's frames are now the pace's, within the packets' room.
- Feedback for its speaker is checked again (`follow`), and the first rate taken is said once: `[usbaudio] the speaker's feedback: it wants 48008.056 Hz`.
- The pace is reset when a speaker comes.

**Fuzz target usb_audio**: a feedback value that is taken is now followed for 64 batches. Each batch must be within its room, and the total exactly the rate times the time, unless the room cut a batch.

## How I checked it

| Check | Result |
|---|---|
| `cd usb && cargo test --release` (and debug) | 145 passed. New: a_pace_sends_its_rate_over_many_batches (48 kHz exact; 44.1 kHz in 220/221, 22050 in 100; 48.008056 kHz at high speed gives 48008 in a second; far values not followed; the room's cut drops what was owed; no overflow at the largest interval). a_uac2_speaker_is_set_up_by_its_clock now also checks: the feedback endpoint (DCI 3) configured as isochronous IN with the OUT one; one read giving 6 frames a microframe in 16.16, which `feedback_rate` reads as 48 kHz; an OUT endpoint not read; an OUT "feedback" endpoint refused. every_message_comes_back_as_it_went covers `Feedback` |
| `make user64`, `make user-aarch64` | built, no warnings |
| clippy in usb | nothing new (the `Message` size warning is older) |
| `tools/fuzz.sh run 240 usb_audio` | 0 crashes, cov 1174, corpus 630 |
| Mutants (16, by hand) | 15 caught by tests, 1 by the compiler (the slot not moved for controllers: `slot_mut`'s match is exhaustive) |

## Bugs

1. **usbhid did not build.** Its match on the bus's messages lists every one that is not its own, and `Feedback` was missing from the list. It is listed now.
2. **The first mutants run had two survivors.**
   - The room's cut keeping what was owed: the test cut a batch only when nothing was owed. It now cuts after a half frame is owed.
   - An OUT endpoint taken as the feedback by `configure_isoch`: nothing called it with one. The device test now does.
3. **The 44.1 kHz over-send** described in Why, fixed by the pace.

## What is still missing

- Not tried on a real asynchronous speaker; QEMU's `usb-audio` has no feedback endpoint. The values and their rate of change on real devices are for MaK's boot steps.
- The feedback is read every 100 ms at most. A device whose clock moved fast would need more, but crystals drift by parts per million an hour.
- An implicit-feedback device (UAC2's usage 2: the rate taken from its recording endpoint) is not followed.
- Recording, the speaker's own volume, more than one speaker, and setting a clock selector are still not built (k240-uac2-1's list).

## Testing note

Not booted. These are the boot steps for MaK.

| Type / do | You should see |
|---|---|
| `make usbaudio64-test` | as before. QEMU's speaker has no feedback, plays 48 kHz, and gets 240 frames a batch as before |
| On a real PC, plug in an asynchronous USB DAC (most UAC2 ones), then `play tone.wav` | `[usb] ... a speaker (..., high speed, USB Audio 2, with feedback): ...`, then once `[usbaudio] the speaker's feedback: it wants 4799X.XXX Hz` (or 4800X: within a few hertz of 48000); the tone heard |
| Play a long file (`play long.flac`, minutes) on it | no gap or click every few minutes; `[usbaudio] played N bytes; ...` at the end with 0 underruns and 0 missed |

Automated: `cd usb && cargo test --release`, `tools/fuzz.sh run 240 usb_audio`, and `make usbaudio64-test`.
