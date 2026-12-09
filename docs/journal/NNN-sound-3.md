# Less delay for sound: the card's interrupt paces it (sound-3: K239)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09, the night the user asked both machines to finish the planned work. Track C's wave 2, first branch. Stacked on `sound-2` (both change the audio service's `mixer.rs`).*

## Why

K239: a sound was heard about a tenth of a second after a program sent it. Measured before this branch (`audio64-test`, KVM, two CPUs; the driver now says, at each drain, how far ahead of the card the sound was as each piece was fed):

| stream | ahead of the card (least to most, average) |
|---|---|
| the WAV file (88200 bytes) | 61 to 94 ms, 66 |
| the two beeps, mixed | 79 to 98 ms, 83 |
| the long file (529200 bytes) | 72 to 96 ms, 75 |

Where it came from:
- **The audio service** sent the sum `LEAD_TICKS` (10 ticks, 100 ms) ahead of the tick clock, and a stream joined the sum only with 100 ms queued.
- **The driver** started the card only once 100 ms was in its ring (`START_TICKS`), looked at the card once a tick (10 ms), and kept three ticks of silence ahead of it whenever the feeding fell behind (`SILENCE_TICKS`) - a gap in the sound whenever the lead was shorter than that.
- Both ran at priority -5, with the way from a key to the screen.

## What changed

**The controller interrupts** (`hda` crate): the output's BDL is now in segments of a quarter page (`SEGMENT`, 1 KiB: 5.8 ms at 44.1 kHz stereo), each with IOC, and `Controller::interrupts` lets the stream's interrupt through (its IOCE, GIE and its bit in INTCTL); `acknowledge` clears its status. A controller nobody asked to interrupt is set up as before.

**A lead, not a fill** (`hda::Player`): `feed` takes no more than `lead` bytes ahead of the controller - `LEAD_MS`, 20 ms, at first. The stream starts once a lead is in. If the feeding falls behind (the controller passes what was fed, after the stream's first 100 ms - `START_GRACE_MS`, when QEMU's `hda-output` takes 8 KiB at once into a buffer of its own), that is an **underrun**: counted, and the lead grows by 10 ms, to 100 ms at most - a machine that cannot keep 20 ms gets the lead it can keep, with one gap per step rather than many.

**No padding ahead, silence behind:** `poll` zeroes what the controller has played. If the feeding falls behind, the controller plays silence, never the ring's old sound - without silence written ahead of it, which what came next would have waited behind. What is fed after an underrun goes a segment ahead of where the controller is now (`feed` looks first).

**The driver** (`audio`): asks for its MSI; waits on its requests and its interrupt together; a SAMPLES is fed as the card makes room, waiting on the interrupt (a tick at most, for a lost one or a controller without MSI). Its answer now says how far ahead of the card the sound is (4 bytes after the status, which old readers ignore). At each drain it says the lead it saw: `[audio] played N bytes; ahead of the card A to B ms, C on average; lead L ms, U underrun(s)`.

**The audio service** (`mixer`): paced by the card, not the tick clock. It sends the sum a block (`BLOCK_FRAMES`, 5 ms) at a time, one block in flight, not waiting for the answer: the driver's answer, which comes when the card has room, wakes it to mix the next. A stream joins the sum with 20 ms queued (`JOIN_FRAMES`). What is being heard - for a sound that ends while others play on - is now what was sent less what the driver says is ahead, not the tick clock's guess. It says, for each stream, how long its first sound waited before it went to the card.

**Priority** (`init`): the audio service and the driver at -8 (`AUDIO_PRIORITY`), real time (K99), above the way from a key to the screen (-5): a frame drawn late is seen late, a block of sound sent late is a gap heard. They take little CPU.

## How I checked it

- **Host tests:** `hda` (4 new): what is taken is bounded by the lead (3528 bytes at 44.1 kHz stereo) and a lead's worth starts the stream, room coming as it plays; an underrun lengthens the lead by 10 ms each time to 100 ms at most, and none is counted within the start's grace; the output's BDL is in quarter-page segments each with IOC, and the stream's interrupt let through (IOCE, GIE and its INTCTL bit); a player not asked to interrupt leaves them off. The two older tests of feeding and starving pass unchanged but for a comment: what is fed comes out whole and in order; starved, the controller plays silence, never the ring's old sound, and what comes later is heard after at most a segment and a tick.
- **Builds:** the ISO, the user programs.
- **`audio64-test`, under the test lock** (KVM, from a copy of this branch's ISO and a test disk made by its Makefile): passed. After:

| stream | ahead of the card (least to most, average) | lead, underruns |
|---|---|---|
| the WAV file (88200 bytes) | 12 to 20 ms, 17 | 20 ms, 0 |
| the 1000 Hz beep | 13 to 19 ms, 17 | 20 ms, 0 |
| the 22.05 kHz file | 13 to 20 ms, 17 | 20 ms, 0 |
| the two beeps, mixed | 13 to 20 ms, 17 | 20 ms, 0 |
| the recording played back | 11 to 20 ms, 17 | 20 ms, 0 |
| the FLAC file | 13 to 19 ms, 17 | 20 ms, 0 |

  That first run failed on `volume 70` (Bugs, below). Run again with that fixed and the new delay check: passed, all eight sounds `17` ms ahead on average, lead 20 ms, no underrun.

  From ~75 ms on average (66-83) to 17 ms: the sound is heard about 60 ms sooner, every stream's first block went to the card the moment it joined (`0 ms after it came`), and no underrun in any of them. QEMU's `hda-output` adds its own 8 KiB (46 ms at 44.1 kHz stereo) after the DMA - an emulator's, not ours; a real codec's FIFO is a few samples.

## Bugs

None in the system. In this branch, before it was pushed:
- **The lead would have kept the stream from starting.** With `feed` taking no more than 20 ms, the old start - once 100 ms was in the ring - would never have come but at a drain. The stream now starts once a lead's worth is in.
- **What was fed after an underrun could land behind the controller.** `feed` placed it after where the controller was at the last look, a tick old - by then the controller had passed it, and played the sound's end before its start (the host test `starved_it_plays_silence_and_then_what_comes` caught it). `feed` now looks first.
- **Sound-2's volume was lost in the move to this branch's mixer**: the VOLUME and VOLUME_GET answers were not carried over (they come after the STOP arm in sound-2's `serve`, and the piece taken was cut at STOP), and `audio64-test` failed on `volume 70` ("the driver refused the request"). Put back, and the test run again.

## What is still missing

- **K240, USB audio class 1 output** (QEMU's `usb-audio`, as a driver program on the `usb` crate): not done tonight. It needs isochronous transfers, which the xHCI driver (`usb::xhci`) does not have yet - an isochronous OUT endpoint context, Isoch TRBs scheduled a frame at a time - and a handover from `usb` to a new class driver (a startup handle more for `usb`, a service). A branch of its own; the audio service needs nothing for it - the driver serves `abi::audio` as `audio` does, and init gives the mixer whichever card there is.
- **HDMI audio** (an HDA codec behind the GPU: the same driver, a pin of another kind, with ELD from the monitor) and **Bluetooth audio** (A2DP over a Bluetooth stack, which TheTaaJ has not got) are left as they were written in K240.
- **A lead shorter than 20 ms** is possible with the interrupt (a segment is 5.8 ms), but leaves little for a machine under load; 20 ms is where Linux's PulseAudio starts too. The lead could also shrink back after a quiet while: it only grows within a stream (a new stream starts at 20 ms again).
- **The mixer's own clock for draining sounds** is the driver's report at each block; between blocks it does not move. Exact enough for answering a DRAIN (a block is 5 ms).

## Testing note

`audio64-test` now also checks the delay: the driver says at each drain `ahead of the card A to B ms, C on average; lead L ms, U underrun(s)`; every one of its eight must be said, none may average past 100 ms (the old lead), and at least one must average 30 ms or less. Under KVM here every one is 17 ms with no underrun. Under TCG, on a loaded machine, the lead may grow (10 ms per underrun, a short gap each): the test allows that, and says the averages.
