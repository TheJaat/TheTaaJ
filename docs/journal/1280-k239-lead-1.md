# k239-lead-1 (M7, K239): the sound's lead down to 10 ms, stepping back after a stall, and `soundlag` to measure it

*Journal entry · TheJat-WSL, 2026-12-23. On origin/main (80f402666); TheKernel k239-lead-1 on TheKernel's main (6212584). TheTaaJ: hda (lib.rs, tests.rs), the `audio` driver, `usbaudio`, `mixer`, `taaj::audio`, the new `soundlag` program and its manifest, the Makefile's disk programs, a fuzz target (audio_latency) and its seeds in tools/fuzz.sh. TheKernel: abi (audio::LATENCY, audio::Latency and its tests), kernel64/scripts/audio-test.sh. No .service change; one new .manifest (servicefile's tests pass).*

## Why

K239 asks for about 10 ms from a sample's arrival to its being heard. sound-3 (entry 723) brought it from about 100 ms to 20: the card's interrupt paces the driver, the mixer runs at priority -8 and sends a 5 ms block at a time, and the driver keeps a 20 ms lead that grows by 10 ms with each underrun. Three things were left:
- The lead started at 20 ms, and a stream joined the mixer's sum only with 20 ms queued.
- A lead that grew never shrank: one stall of the machine (another program's burst) kept the sound up to 100 ms late for the rest of the sound.
- The lead and the underruns were said only in the driver's log line at each drain. A program could not ask for them, so they could not be measured while music plays on a real machine.

## What changed

**The lead** (`hda`): `LEAD_MS` is 10. That is two of the output's segments (5.8 ms each at 44.1 kHz stereo, 5.3 at 48 kHz), and each segment's interrupt wakes the driver and then the mixer. An underrun still adds `LEAD_STEP_MS` (10), up to `LEAD_MOST_MS` (100).
- New: after `RELAX_MS` (5 s) of sound played with no underrun, a lead that grew is a step shorter again, down to `LEAD_MS` and no shorter. Every underrun and every step back restarts the 5 s.
- A machine that cannot keep the short lead therefore has an underrun at most every few seconds, not each time the lead steps back.
- `Player::lead_most` is the longest the lead was in the sound. `start` resets it.

**The mixer**: a stream joins the sum with `JOIN_FRAMES` of 10 ms queued (it was 20). The sum still goes out a block (5 ms) at a time, one block in flight.

**LATENCY** (TheKernel's abi, `audio::LATENCY` = 12): a new request. Its reply payload is an `audio::Latency` of 29 bytes:
- a byte: 1 if a sound is playing, 0 if the numbers are of the last one;
- then seven u32 LE, in microseconds: the lead now, the longest lead, the underruns, and how far ahead of the card the sound was as each piece was taken (least, most, average, how many pieces).

`decode` reads it untrusted. It must be exactly 29 bytes, the first byte 0 or 1, the lead within its longest, and least ≤ average ≤ most; when nothing was measured, the three must be zero.
- The HD Audio driver answers LATENCY from its player. It keeps the last sound's numbers at DRAIN and at STOP.
- `usbaudio` answers from its stream (its lead grows only: `LEAD_MS` 20 there; K240's).
- The mixer passes LATENCY on to the card, as it does INFO.
- A driver from before this branch answers BAD_REQUEST. `vsound` does too.
- The driver's drain line also says the longest lead: `...; lead L ms, U underrun(s), at most M ms`.

**`soundlag [MS]`**: a new disk program. It needs `uses audio` and nothing else.
- With no argument, it says LATENCY: the sound playing now, else the last one.
- With MS (1 to 60000), it plays a quiet 250 Hz tone that long, asks LATENCY twice a second while it plays, and asks once more after it.
- A line looks like this: `soundlag: now: lead 10.0 ms (at most 10.0 ms), 0 underrun(s); ahead of the card 4.2 ms to 10.0 ms, 7.9 ms on average, over 96 piece(s)`.

**audio-test.sh** (`audio64-test`):
- Its drain-line pattern now needs the new `at most M ms`.
- After the MP3 file, it types `soundlag`, and checks that the last sound's lead, its underruns and how far ahead of the card it was are said.
- The fourteen played-byte counts and the "one average at 30 ms or less" rule are unchanged.

**Fuzz target `audio_latency`**:
- What it checks: any bytes are decoded; what is taken is written back the same, and keeps decode's rules.
- Seeds: a playing answer, and one with nothing measured.

## How I checked it

| Check | Result |
|---|---|
| `cd hda && cargo test --release` (and debug) | 40 passed. New test: a_lead_that_grew_steps_back_after_steady_playing (two stalls make 30 ms; not back before 5 s; one step after 5 s; another after 5 s more; never under 10 ms; `lead_most` kept, and reset by the next start). The 10 ms lead is a tick of the simulated controller, so the feeding tests now feed four times a tick (`State::parts`): what_is_fed_is_played_in_order_then_silence also asserts no underrun at that pace |
| `cd kernel/abi && cargo test --release latency` | 2 passed: round trip and layout, and every refusal (short, long, flag 2, lead past its longest, least past the average, average past the most, a count of 0 with numbers) |
| `cd servicefile && cargo test --release` | 52 + 4 passed (the new manifest is listed) |
| `make user64`, `make user-aarch64` | built, no warnings |
| `cargo clippy --release` in hda | no warnings |
| `bash -n audio-test.sh` | ok |
| `tools/fuzz.sh run 180 audio_latency` | 180 s, cov 21, corpus 7, 0 crashes |
| Mutants (15, by hand; script in the session's scratch) | 14 caught, 1 equivalent (below) |

The mutants:
- lead back at 20 ms;
- never steps back;
- steps back at once;
- steps all the way back to 10 ms;
- a step back or an underrun not restarting the 5 s;
- `lead_most` never growing, or kept from the last sound;
- decode taking long answers, a flag past 1, numbers with nothing measured, an average outside least..most, or a lead past its longest;
- encode not writing the flag.

All of these were caught. The equivalent mutant drops the "lead > LEAD_MS" guard before a step back: the step back is then `max(LEAD_MS)` of LEAD_MS, which changes nothing that can be seen.

## Bugs

1. **The first mutants run left `lead_most` kept from one sound into the next undetected.** No test started a second sound. The relax test now starts one, and checks that the lead, its longest and the underruns are back to the start.
2. **A 10 ms lead underran in the simulated controller at once.** The simulated controller plays a whole tick (10 ms) per step, so a 10 ms lead with one feed a step is always caught up with. This was a fault of the test's pace, not of the player. The simulated controller can now play a tick in parts (`parts`), and the feeding tests feed four times a tick, as the driver does at each segment's interrupt.

## What is still missing

- The real machine's numbers. Under QEMU the lead was 17 ms at sound-3's 20 ms. What 10 ms gives on KVM, under TCG and on a real PC is for MaK's boot steps below.
- A controller without MSI is polled once a tick. Its 10 ms lead underruns at once and grows to 20, as it should; no step is taken to avoid that.
- `usbaudio`'s lead is still 20 ms, growing only. Shrinking it belongs to K240's isochronous work.
- The key-to-sound time (a key pressed to its click heard) is not measured; this branch measures only the card side.

## Testing note

Not booted. These are the boot steps for MaK.

Start: `make audio64-test`, which now also types `soundlag` at its end. Or `make run64` with QEMU's `-device intel-hda -device hda-output` and the test disk.

| Type | You should see |
|---|---|
| `play tone.wav` | `[audio] played N bytes; ahead of the card A to B ms, C on average; lead 10 ms, 0 underrun(s), at most 10 ms` (under KVM). Under TCG the lead may grow (`lead 20 ms, 1 underrun(s), at most 20 ms`) |
| `soundlag` | `soundlag: the last sound: lead 10.0 ms (at most 10.0 ms), 0 underrun(s); ahead of the card ... on average, over N piece(s)` |
| `soundlag 12000` | every half second a `soundlag: now: ...` line; after a stall (start `beep 440 300 &` meanwhile, or load the machine) the lead may grow to 20 ms, and about 5 s later it should be back to 10 ms; the last line is `the last sound` |
| On a real PC, with music playing (`play song.flac &`), `soundlag` | the average ahead of the card, about 10 ms; underruns, if any, few |

Automated: `cd hda && cargo test --release`, `cd kernel/abi && cargo test --release latency`, `tools/fuzz.sh run 180 audio_latency`, and `make audio64-test`.
