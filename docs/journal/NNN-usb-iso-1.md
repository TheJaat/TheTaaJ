# A USB speaker: isochronous transfers, and its class driver feeding the audio service (usb-iso-1: K240)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09, the night the user asked that every planned item get its next real step. Track C's wave 3, first branch. Stacked on `sound-3` (the audio service's card protocol, paced by the card's answers, is sound-3's; `usbaudio` speaks it).*

## Why

K240, "more devices": until now the only sound card TheTaaJ drove was Intel HD Audio. A USB headset, a USB speaker or a DAC dongle - the commonest sound device after a PC's own - was named by `usb` ("audio (class 0x01) - not driven") and left alone. USB audio needs a kind of transfer the xHCI driver did not have: **isochronous** - a packet every interval (1 ms at full speed), at a time the bus keeps, never retried.

## What changed

**Isochronous transfers** (`usb::xhci`):
- `configure_isoch_out` sets up an isochronous OUT endpoint with one Configure Endpoint command: type 1, no retries (CErr 0, as xHCI requires for isochronous), the packet size, the interval as xHCI counts it (`isoch_interval`: 2^n × 125 µs - full speed's bInterval is 2^(b-1) frames, so 3 for every millisecond; high speed's 2^(b-1) microframes), and a ring of 64 TRBs (`ISOCH_RING_TRBS`: the endpoint page's first span, a speaker has one endpoint).
- `queue_isoch` queues packets one after another, each a TD of one Isoch TRB with "start isoch as soon as possible" (SIA: the interval after the last one queued), only the last asking for an event. It returns that last TRB, which the event names.
- New TRB type `ISOCH` (5), bit `SIA`, endpoint type `ISOCH_OUT`, completion codes `RING_UNDERRUN` (14) and `MISSED_SERVICE` (23).

**USB Audio Class 1** (`usb::audio`, new):
- `speaker()` reads a configuration's audio interfaces: the AudioControl interface and its first feature unit, each AudioStreaming alternate setting with its AS_GENERAL (PCM only), FORMAT_TYPE I (channels, bytes per sample, bits, the rates - discrete or a range), its isochronous OUT endpoint (packet, interval, sync type) and EP_GENERAL (whether the rate can be set). Of the playable settings it takes the best for the mixer's sound: stereo, then 16-bit, then the rest.
- `Speaker::best_rate` (48 kHz if taken, else 44.1, else the highest), `fits` (an interval's frames fit the largest packet), `interval_us`.
- `set_interface`, `set_rate` (SET_CUR of the endpoint's sampling frequency), `rate_bytes`.
- `split` cuts a batch's frames into packets as evenly as whole frames go (44.1 kHz: 44 or 45 frames a millisecond), `packets_for`.
- `BUFFER` (16 pages), `BATCH_SPAN` (a page per batch: no packet crosses a page, so none crosses 64 KiB), `BATCH_PACKETS_MAX` (8), `QUEUED_MAX` (48 packets on the ring at once).

**Enumeration** (`usb::device`): a device with no keyboard, mouse or stick but a playable speaker is set up (`set_up_speaker`): configured, its endpoint configured, its streaming interface put in the chosen setting (from alternate 0, which has no endpoint), its rate set where the endpoint takes it. `Attached` has `speaker` (`Playing`: the setting, the DCI, the rate) and `speaker_problem`.

**The class protocol** (`usb::class`): `What::Speaker(Sound)` (DCI, largest packet, interval in µs, channels, bytes per sample, bits, rate) and `Message::Iso { seq, slot, dci, at, frames, frame, packets }` - a batch from the sound buffer, answered with `Done` once its last packet has gone. `iso_allowed` checks it as `bulk_allowed` checks a stick's: the speaker's own endpoint and frame size, 1 to 8 packets none past the largest, inside the buffer and inside one page of it.

**The bus driver** (`usb`): a third class driver, `usbaudio` (startup handle 6), welcomed with the sound buffer as `usbstorage` is with the sticks'. It names a speaker (`[usb] port 1: a speaker (46f4:0002, full speed): 2 channel(s), 16-bit, 48000 Hz, packets of 192 bytes every 1000 us - to usbaudio`), checks and queues each `Iso` (`queue_batch`: refused past 16 batches or 48 packets), and answers it when the controller's event names its last TRB (`sent`: and any batches before it whose events did not come; an event for any other packet is an error on it - a missed interval - and the batch's own event follows).

**The speakers' class driver** (`usbaudio`, new): a sound card's driver to the audio service, on the same protocol as `audio` (START, SAMPLES, DRAIN, STOP, INFO; recording is NO_INPUT). What the mixer sends - its 44.1 kHz stereo - is made the speaker's rate (`hda::mix::Resampler::between`, new: the mixer's linear resampler to any rate) and format (`put_frame`: its channels - one is the mean of left and right, more than two get left and right and silence - and its bytes per sample, MSB-justified), queued, and sent in batches of 5 ms (fewer packets if they are long) as `Iso`s, each in a page of the sound buffer. The bus's answers are its clock, as the HD Audio card's interrupt is `audio`'s: a SAMPLES is answered once what is ahead of the speaker - queued and in flight - is within the lead (20 ms; 10 more after each underrun, 100 at most: `hda::Player`'s rule), with how far ahead that is, so the mixer's pacing (K239) works unchanged. At each drain: `[usbaudio] played N bytes; ahead of the speaker A to B ms, C on average; lead L ms, U underrun(s), M missed`. A bus that does not answer a batch in a second: the speaker is given up.

**init** and the services:
- the sound buffer (`devices::USB_SOUND_BUFFER_PAGES`, 16 pages, kept as `<controller>.sound` so a restarted `usb` gets the same) goes to `usb` after the sticks' buffer in its description message (the old form, sticks only, still read);
- `usb.audio.link`/`usbaudio.link`, `usbaudio.ping.*`, and `usbaudio.card`: the mixer's card channel when there is **no HD Audio card** but a USB controller - the mixer is started on it, and `usbaudio` (a service: `usbaudio.service`, `when usb`, started after `usbstorage`) receives it;
- `usbaudio` runs at the audio priority (-8), as `audio` and `mixer` do.

**The kernel**: `usbaudio` among the built-in programs, on both architectures.

**The test** (`usbaudio64-test`, `kernel/kernel64/scripts/usbaudio-test.sh`, in test64 after audio64-test): a PC with QEMU's `usb-audio` on `qemu-xhci` and no HD Audio card, its sound recorded to a WAV file. `beep`, `beep 1000 300` and `play tone.wav` (22.05 kHz mono); checked: the speaker named by `usb` and `usbaudio`, the stream started at 48 kHz, each sound played to its last byte (88200, 52920, 44096 bytes of the mixer's), none more than 100 ms ahead of the speaker on average, no batch refused, and the three tones in QEMU's recording at their frequencies and lengths (within 5%).

## How I checked it

- **Host tests** (`usb`, 47, 10 new):
  - `audio`: QEMU's `usb-audio` descriptors (as `hw/usb/dev-audio.c` builds them with `multi=off`) read as they are - interface 1 alternate 1, endpoint 0x01, 192 bytes every frame, adaptive, 2 channels of 16 bits at 48 kHz, feature unit 2; a speaker with three settings (mono 16-bit, stereo 24-bit over a range of rates, stereo 16-bit at 44.1 or 48 kHz - the one chosen) and a microphone's setting (passed over); a range of rates read; what is not a speaker (a keyboard, a format that is not PCM, no rate, nine channels, 24 bits in 2 bytes) is not one; every cut of the descriptors and every byte made 0, 1 or 0xFF - never a panic, never a speaker that breaks the rules; the requests are the spec's bytes; frames split evenly for every count from 0 to 499 in 1 to 8 packets.
  - `class`: every message comes back as it went, the speaker's and `Iso` among them; a speaker reaches only its own endpoint, frame size and buffer, in one page, with no overflow.
  - the simulator (`tests/sim.rs`) now has a speaker: SET_INTERFACE, SET_CUR, an isochronous endpoint (CErr 0, a full-speed interval of a frame or more), Isoch TRBs with SIA, no packet past the endpoint's size or across 64 KiB, none before SET_INTERFACE (QEMU's stalls them). `a_speaker_is_set_up_and_played_to`: QEMU's speaker enumerated and set up; 80 batches of five packets - round the 64-TRB ring six times - arrive whole and in order, one event each, naming its last packet. `isochronous_intervals_are_xhcis`.
- `hda` (29): `the_mixers_rate_made_a_speakers_48_khz` - a second at 44.1 kHz is 48000 frames, give or take the one held at the end.
- **Builds:** the ISO and every user program.
- **`usbaudio64-test`, under the test lock** (KVM, from a copy of this branch's ISO and a test disk made by its Makefile): **passed**: `usbaudio-test: every sound heard; ahead of the speaker on average (ms): 19/19/19; underruns: 0/0/0; batches missed: 1/1/1`. The speaker named by `usb` (`port 5: a speaker (46f4:0002, full speed): 2 channel(s), 16-bit, 48000 Hz, packets of 192 bytes every 1000 us - to usbaudio`); 88200, 52920 and 44096 bytes played; QEMU's recording: 440 Hz for 500 ms, 1000 Hz for 300 ms, 731 Hz for 240 ms (the file's 735 Hz square wave, 250 ms - within the 5% and 30 ms allowed).
  - **One batch per sound is answered with completion code 13 (Short Packet)**, counted as "missed" (and now named in the line). Every sound is still whole in the recording, so it is the end of a sound, not a gap in it; why QEMU's `usb-audio` takes less than it was given there is not yet known. Recorded here, and K240's next step: look at which batch it is (likely the last, whose packets are the shortest), and count Short Packet on an isochronous OUT as delivered if it is.

## Bugs

1. **The test's descriptors were one byte off.** *Evidence:* the host test of QEMU's descriptors found no speaker. *Cause:* the test built its FORMAT_TYPE I descriptor with a bLength one more than the bytes it wrote (8 + 3n for 8 + 3n - 1 bytes): the parser, rightly, took the next descriptor's first byte as this one's last and found the endpoint missing. QEMU's own (`hw/usb/dev-audio.c`) is 0x0B long for its one rate: 8 + 3. *Fix:* the test's length counted from what it writes; the parser was right. *Proof:* `qemu_usb_audio` reads QEMU's bytes as QEMU sends them.
2. **`usbhid` did not build** once `What::Speaker` and `Message::Iso` were added: its matches on the class protocol were exhaustive. *Fix:* both named there (a speaker is not usbhid's; an Iso is never sent to it). *Proof:* the build.
3. **init's table of names was one size too small** after the five new channel names (`named` is a fixed array): a compile error, fixed (109 to 114).
4. **The first boot failed its tone check, with every byte played** (`FAIL: the recording does not have the three tones`; the tone tool found one 1049 ms tone at 671 Hz). *Evidence:* the WAV file had 46260 frames - 1.05 s, the three sounds' length together - and no silence in it. *Cause:* QEMU's `usb-audio` hands its audio backend only what the packets carry: between two sounds no packets come, and the WAV writer writes nothing, so the three sounds are back to back; `wav-tones.py` (audio64-test's) separates tones by the silence between them, as the HD Audio card's recording has. *Fix:* `usbaudio-test.sh` finds the tones by their frequency, in 10 ms windows (zero crossings), a new tone where the frequency changes. Not a fault of the driver. *Proof:* the same recording gives 440 Hz 500 ms, 1000 Hz 300 ms, 731 Hz 240 ms, and the second boot passed.

## Testing note

`usbaudio64-test` (new, in test64 after audio64-test): one machine, about a minute. It needs QEMU's `usb-audio` device and its `wav` audiodev (both in Ubuntu's `qemu-system-x86`). A failure names what was missing; the recording is `build/usbaudio64.log.wav` and its tones `build/usbaudio64.log.tones`. Under TCG a loaded host may show underruns (the lead then grows, as on the HD Audio card); the test fails only past 100 ms ahead on average, a refused batch, or a tone missing.

## Written up, not built (K240's other devices)

**HDMI and DisplayPort audio.** On a PC these are HD Audio codecs of their own on the same controller - Intel's display codec (vendor 0x8086, "Intel Kabylake HDMI" and the like) or the graphics card's (AMD 0x1002, NVIDIA 0x10DE), found at codec addresses 2 and up. What they need beyond the analogue codec `hda` drives:
- **Digital converters and pins:** the widget types are the same (an audio output converter, a pin), but the pin is a digital one (its config default says HDMI or DisplayPort), with **pin sense** saying whether a monitor is plugged in (unsolicited responses: `hda`'s first use of them).
- **ELD** (EDID-Like Data): read from the pin (`GET_HDMI_ELDD`), it says what the monitor can play - its formats, rates and channel layouts, from the monitor's own EDID. The stream's format is chosen from it.
- **The audio infoframe** (`SET_HDMI_DIP_*`): the channel count and layout the stream carries, sent to the monitor beside the picture.
- **Channel mapping** (`SET_HDMI_CHAN_SLOT`): which converter channel goes to which HDMI slot - stereo is two lines; 5.1 and 7.1 need K242's channel layouts first.
- **Intel's display codec only wakes when the graphics side powers it** (the "display audio" power well, which i915 on Linux turns on): with K217's graphics cards, not before - so after K217.
- QEMU has no HDMI codec to test against; it is real hardware's (K241) - the first step there is a list of codecs found and their pins (`audio` can name them).

**Bluetooth audio.** After K219 (Bluetooth itself: the HCI over USB, L2CAP, pairing). Then:
- **A2DP** (high-quality output): an L2CAP channel (AVDTP signalling, then a media channel); the stream is **SBC**-encoded (mandatory; AAC, aptX and LDAC optional) - an encoder in the class driver, about 1500 lines, host-testable against the reference decoder's output.
- **HFP** (headset: microphone and speaker, low quality): SCO links over the HCI, CVSD or mSBC.
- **The pace:** there is no card clock; the speaker's buffer is far away (100-200 ms over the air). The driver paces from the HCI's "number of completed packets" events - the same shape as `usbaudio`'s answers: a lead, and the mixer paced by the answers. `usbaudio`'s structure is the model: a class driver speaking the audio-card protocol.
- No emulated Bluetooth controller in QEMU worth testing against; a USB Bluetooth dongle passed through, or the host's BlueZ as the far end over a virtual HCI, are the ways.

**Choosing the device, and switching when one is plugged in** (K240's last part): now the mixer has one card - HD Audio if there is one, else `usbaudio`. Next: the mixer takes every card's channel (init gives it HD Audio's and `usbaudio`'s both), with a "default output" setting (K121's settings service), and moves the sum to a speaker when one is plugged in (as desktops do with headsets) and back when it goes - `usbaudio` already answers START with DEVICE when no speaker is there, which is what the mixer would see.

## What is still missing

- **UAC2** (USB 2 high-speed audio interfaces: clock source entities instead of a rate per endpoint, high-speed intervals) - the parser and set-up are UAC1's only. `isoch_interval` and `interval_us` already count high speed's microframes.
- **The feedback endpoint** of an asynchronous speaker (sync type 1: its own clock, telling the host on an IN endpoint how many frames it wants per packet). Played to at the nominal rate, such a speaker slips by its clock's error (tens of ppm: a click every few minutes). The parser records the sync type; the feedback endpoint is the next step.
- **Recording** (a microphone's isochronous IN endpoint): `usbaudio` answers RECORD with NO_INPUT.
- **The speaker's own volume** (its feature unit's SET_CUR): the mixer's volume (K237) is applied before the samples go out, so a speaker plays at its own default.
- **One speaker at a time**; a second is named and not used.
- **An HD Audio card and a speaker both**: the card is the mixer's, the speaker is not used (see "Choosing the device", above).
- `usb` stays at its interactive priority (-5): a batch's answer waits behind nothing heavier than the display. If underruns show on a loaded machine, `usb` at the audio priority is the next thing to try.
