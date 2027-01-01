# k240-uac2-1 (M7, K240): USB Audio Class 2 speakers - the clock's rates asked and set; feedback endpoints found; the descriptor parser fuzzed

*Journal entry · TheJat-WSL, 2026-12-23. On k239-lead-1 (0e427ba2c); TheKernel k240-uac2-1 is TheKernel's k239-lead-1 (216d002), unchanged. TheTaaJ: usb (audio.rs and its tests, device.rs's set_up_speaker, tests/mod.rs, tests/sim.rs), the `usb` driver's speaker line, `usbaudio`'s pacing, a fuzz target (usb_audio) and its seeds in tools/fuzz.sh. No .service or .manifest change.*

## Why

K240 asks for USB audio: UAC1 first, then UAC2 if feasible, with the class descriptors parsed, the alternate setting chosen, isochronous OUT, and the descriptor parser fuzzed. usb-iso-1 (entry 724) built UAC1, which is what QEMU's `usb-audio` is, and the isochronous transfers. The audit of origin/main showed what was left:
- UAC2, which is what most USB DACs, headsets and docks sold now are;
- the feedback endpoint of an asynchronous speaker;
- recording;
- the speaker's own volume;
- more than one speaker;
- a fuzz target: `usb_descriptors` covers only `usb::descriptor`, not `usb::audio`.

This branch does UAC2 and the fuzz target, and finds feedback endpoints. Following the feedback while playing is the next branch.

## What changed

**UAC2 parsing** (`usb::audio::speaker`), from the class's 2.0 specification:
- An interface whose protocol is 0x20 is UAC2. `Speaker::version` is 1 or 2.
- In the AudioControl interface, the input terminals (their `bCSourceID`) and the clock entities are kept, at most `ENTITIES_MAX` (32):
  - clock sources: programmable when the frequency control's two bits are both set;
  - clock selectors: their first input, the default one;
  - clock multipliers: their source.
- A setting's AS_GENERAL (16 bytes) gives the terminal, the formats bitmap (bit 0 PCM) and the channels. Its FORMAT_TYPE I (6 bytes) gives the subslot and the bits.
- `clock_of` follows the terminal to its clock source in at most `CLOCK_STEPS_MAX` (8) steps. A loop, a missing entity or something that is not a clock gives no clock, and then the setting is not played.
- A UAC2 setting's rates are not in its descriptors. `rate_count` stays 0 until they are asked.
- UAC1 is read as before (the same tests pass), except that `RATES_MAX` is now 16 (it was 8).

**The clock's rates** (`ranges`, `one_rate`):
- A RANGE answer is read as follows:
  - a subrange of one rate gives that rate;
  - a wider subrange gives the usual rates within it that fall on its step (`USUAL_RATES`: 8 to 384 kHz, 48 and 44.1 kHz first).
- Bounds:
  - at most `RANGES_MAX` (32) subranges and `RATES_MAX` rates;
  - no rate that is 0 or past `RATE_MOST` (768 kHz), and none twice;
  - the reading stops at a count past what came, or at a subrange whose min is past its max;
  - a range the speaker had before is cleared.
- For a clock that answers no RANGE, CUR's four bytes are its one rate.

**Set-up** (`device::set_up_speaker`), for UAC2:
1. SET_CONFIGURATION. The class requests need a configured device.
2. RANGE of the clock (asked of the AudioControl interface, the clock's id in wIndex's high byte); else CUR.
3. If no rate is found, the device is not a speaker, and `speaker_problem` says "its clock said no rate". Then the packet size is checked against the best rate.
4. CUR is written to the clock (four bytes, 48 kHz if it takes it), only if the clock is programmable.
5. The endpoint is configured, and SET_INTERFACE chooses the setting.

UAC1's path is unchanged: SET_CUR goes to the endpoint, only if the endpoint takes it.

**Feedback endpoints**:
- UAC2: an isochronous IN endpoint of feedback usage in the setting.
- UAC1: the isochronous IN endpoint that the OUT endpoint's `bSynchAddress` names.
- What is kept in `Speaker`: the address, the interval and (UAC1) bRefresh.
- `feedback_rate` reads a value as the rate the speaker wants, in millihertz:
  - full speed: 10.14 in three bytes, or 16.16 in four (some full-speed devices send four bytes, which is told apart by the length);
  - high speed: 16.16 frames a microframe;
  - a value more than an eighth away from the rate played is refused.
- The driver does not follow the feedback yet. The `usb` driver's line says ", with feedback" for such a speaker, and ", USB Audio 2" for UAC2. QEMU's line is unchanged, so usbaudio64-test's pattern still matches.

**usbaudio's pacing**: no more packets in flight than the bus queues on the endpoint (`audio::QUEUED_MAX`, 48; see Bugs).

**Fuzz target `usb_audio`**:
- Input: a configuration (UAC1 or UAC2) and then the clock's answer, split by the first byte.
- What must hold:
  - no panic;
  - a speaker only of what can be played (1 to 8 channels of 1 to 4 bytes, the bits within them, an OUT data endpoint, a feedback endpoint that is IN, a clock for UAC2);
  - the rates within RATES_MAX, none 0, none past RATE_MOST, none twice;
  - any feedback rate within an eighth of the rate played.
- Seeds: QEMU's usb-audio with a 10.14 value; a UAC2 DAC with a three-subrange RANGE answer; the same DAC with a 16.16 value.

## How I checked it

| Check | Result |
|---|---|
| `cd usb && cargo test --release` (and debug) | 144 passed |
| `cargo clippy --release` in usb | no warnings in audio.rs or device.rs (three precedence warnings in feedback_rate, fixed) |
| `make user64`, `make user-aarch64` | built, no warnings |
| `tools/fuzz.sh run 300 usb_audio` | 300 s, cov 304, corpus 658, 0 crashes |
| Mutants (28, by hand) | 27 caught, 1 equivalent |

The new tests:
- a_uac2_dac_is_found_with_its_clock_and_feedback;
- a_clock_is_found_through_selectors_and_multipliers_and_loops_are_none;
- a_uac2_setting_without_its_clock_is_not_played;
- what_a_range_answer_holds_is_bounded;
- feedback_is_read_in_both_formats_and_checked;
- a_uac1_speakers_feedback_is_the_endpoint_it_names;
- only_a_feedback_endpoint_is_the_feedback;
- a_fixed_clock_is_not_programmable;
- a_uac2_devices_mistakes_end_the_walk_not_the_driver (every cut, and every byte set to 0, 1, 0x20, 0x29 and 0xFF);
- and, on the simulated controller, a_uac2_speaker_is_set_up_by_its_clock. It covers four cases:
  - a high-speed DAC: RANGE, then CUR set to 48 kHz before SET_INTERFACE, no endpoint SET_CUR, and eight 125 us packets played;
  - a clock that refuses RANGE: CUR read, 44.1 kHz;
  - a clock with no rate: not a speaker, and the reason said;
  - a fixed clock: not set.

The equivalent mutant lets `clock_of` find an entity with id 0. No entity with id 0 is ever kept, so nothing changes.

## Bugs

1. **More packets than the endpoint queues.** usbaudio limited what was in flight by the lead and by the buffer's 15 batch pages, never by the 48 packets the bus queues on an isochronous endpoint (`QUEUED_MAX`). Two cases went past it:
   - A UAC2 speaker at high speed with a packet every microframe: a batch is 8 packets of 125 us, so the 7th batch in flight would have been refused ("more packets than are queued at once"). Its lead is therefore at most 6 ms.
   - At full speed, a lead grown past 48 ms after underruns: ten 5-packet batches.
   pump now counts the packets in flight.
2. **The first mutants run had six survivors.** Five were missing tests, now added: every clock taken as programmable, a fixed clock set, the feedback usage not checked, a later IN endpoint replacing the feedback, an old range left after an empty RANGE, and a feedback value believed with no rate played. The sixth is the equivalent one above.
3. **A test's fixed clock was not fixed.** It changed the clock's attributes (internal fixed) but left its controls saying the frequency is host-programmable, and programmability is read from the controls. The test now sets both.

## What is still missing

- The feedback is found and read, but not followed. An asynchronous speaker is sent the nominal rate, so its buffer drifts: a small gap or repeat every few minutes, depending on the device. Next: usbaudio reads the feedback endpoint (an isochronous IN of 3 or 4 bytes) and adds or drops a frame a packet as `feedback_rate` says.
- A clock selector is followed to its first input, never set. A device whose default input is not the internal clock may say no rate.
- Recording (isochronous IN of samples), the speaker's own volume (its feature unit, UAC1 and UAC2), and more than one speaker are not built.
- At high speed with a packet every microframe, the lead is capped at 6 ms by the endpoint's 48-packet queue. A longer TRB ring for isochronous endpoints would lift that.
- Not tried on a real UAC2 device, nor on QEMU: QEMU's `usb-audio` is UAC1 only.

## Testing note

Not booted. These are the boot steps for MaK.

| Type / do | You should see |
|---|---|
| `make usbaudio64-test` | as before: QEMU's usb-audio is UAC1, and its `[usb] ... a speaker (46f4:0002, full speed): ...` line is unchanged |
| On a real PC, plug in a USB DAC or a USB headset (most are UAC2), then `play tone.wav` | `[usb] port N: a speaker (VVVV:PPPP, high speed, USB Audio 2, with feedback): 2 channel(s), 16-bit, 48000 Hz, packets of B bytes every 125 us - to usbaudio`; `[usbaudio] port N: speaker ...`; the tone heard |
| With such a DAC, `soundlag 10000` while it plays | its lead and underruns (usbaudio's lead is 20 ms, at most 6 ms in flight at 125 us packets): few or no underruns |
| A DAC whose clock answers no rate | `[usb] port N: VVVV:PPPP, high speed, a speaker - not driven: its clock said no rate`, and no crash |

Automated: `cd usb && cargo test --release`, `tools/fuzz.sh run 300 usb_audio`, and `make usbaudio64-test`.
