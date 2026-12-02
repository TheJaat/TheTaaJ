# K48's microphone and K47's audio service: recording, and several programs at once

*Journal entry #292 · MaK-WSL/sched, 2026-12-02. A group of the evening's branches (the user's list of 2026-12-02: every open item of MaK-WSL's lanes, grouped into branches; developed first, then night-tested and merged): MaK-WSL/devices' K47 and K48, the parts entry 265 left. Stacked on `sched-2`.*

## Why

Entry 265 left two things out:
- **K48's second half:** a microphone recorded to a file.
- **K47's audio service:** the driver plays one stream, so a START ends whatever was playing. A program's beep cut off another's music.

## What changed

### Recording (K48)

**The `hda` crate:**
- **`find_input`:** the way in. On any codec's audio function group, an ADC with an input-capable, connected pin before it - directly, or through up to three mixers or selectors (as `find_output`, the other way round).
- **`open_input`:** powers the path, gives the ADC its stream tag (2, apart from the output's 1) and the format, chooses each connection towards the pin, unmutes the amplifiers at 0 dB, and turns the pin's input on (pin control bit 5).
- **The input stream:** the controller's first stream descriptor (inputs come first). `stream_setup`, `stream_run` and `position` now each have an input twin, on one shared implementation.
- **`Recorder`:** its own BDL and 64 KiB ring, in the second half of the driver's DMA memory (`Dma::split`). It counts what the controller has written with the same `Ring` the player uses, the other way round.
  - **`take`** copies out what came since the last take, in whole 4-byte pieces.
  - **If it is not taken in time:** before the controller can write over what waits, the oldest is given up - down to half the ring - and counted as lost. What is taken after stays in order; it is never a ring-old sound.
- **`Player::with_input`:** a card with no way in plays as before.

**The driver (`audio`):**
- It takes twice the DMA memory (34 pages): the output's half, then the input's.
- It says what it found: `...; in: codec 1, pin 5 to ADC 4`.
- New requests: RECORD (rate, channels), TAKE (what came, up to a message), RECORD_STOP (bytes recorded and lost).
- While recording it looks at the input ring every tick, so a program that takes late has its loss counted, not hidden.

**`record FILE MS [RATE [CHANNELS]]`** (new):
- Takes the samples as they come and gathers them.
- Writes a 16-bit PCM WAV file when done, and says how many bytes, and how many were lost.
- The shell gives it the audio and the files, writable (`play` only reads).

### The audio service (K47): `mixer`

**What it is:** a program between the programs and the driver.
- init starts it with the driver, and it serves the name "audio" in the driver's place. The driver's requests are now the mixer's alone.
- A program opens a stream of its own (`abi::audio::OPEN`, a channel), and the requests it knew go on that channel.
- `taaj::audio::Audio::find` opens one, so `beep`, `play` and `record` changed in nothing. A program that never opens one is served on the shared channel, as one more stream.

**What it does (`hda::mix`, host-tested):**
- Each stream is made the mixer's 44.1 kHz stereo as it arrives. One channel goes to both; another rate is resampled by straight lines between neighbouring frames.
- A sound keeps its length to the frame. 5512 frames at 22.05 kHz are 11024 here: the last frame is held for the frames that fall after it.
- The streams are added and clipped at full volume, a tick at a time, and sent to the driver 10 ticks ahead of the clock.

**When a program gets its answers:**
- **SAMPLES:** answered while the stream's queue holds under 400 ms, which keeps a program at the sound's pace, as the driver did.
- **DRAIN:**
  - When it is the last sound, it is answered through the driver's own DRAIN, which is exact.
  - With others still playing, it is answered at the clock's time for its last frame.
- **A program that exits or closes its stream** has its sound dropped.
- **INFO and recording** go to the driver as they are.

## How I checked it

- **`hda`, `cargo test`: 20 tests, 11 new.**
  - **Recording**, on a simulated input stream that writes a known sound through its BDL:
    - the way in on QEMU's `hda-micro` (pin 5 to ADC 4), set up as it should be;
    - no way in on a codec without an ADC, and the player made all the same;
    - what is recorded is taken in order, byte for byte, at the rate - with takes smaller than a tick, then larger;
    - taken too late: the oldest lost and counted, in whole frames, and what follows is in order;
    - playing and recording at once.
  - **Mixing:**
    - 44.1 kHz passes unchanged, however the bytes are split;
    - one channel goes to both;
    - half the rate gives twice the frames on straight lines;
    - every rate the card takes keeps a second's length to a frame;
    - a 1 kHz tone at 48 kHz keeps its pitch (1995-2001 sign changes a second);
    - streams are added, clipped and padded with silence.
- **`make audio64-test`.** QEMU now has a second codec, `hda-micro`, whose sound is QEMU's "none" audio: silence at the real rate.
  - The old steps still pass. Through the mixer, the tones are exactly 500, 300 and 250 ms long; before, they were 507, 307 and 250.
  - **Two at once:** `beep 440 3000 &`, then `beep 1000 300` while it plays.
    - The mixer says `stream 6: 44100 Hz, 2 channel(s), with others playing`.
    - The recording's fourth tone is 3000 ms long.
    - The new `mixed-tones.py` finds 440 Hz in all of its 50 ms windows and 1000 Hz in 6 of them: 300 ms. (It measures each frequency's share of a window's energy with the Goertzel filter. It was checked first on a WAV file made on the host.)
  - **What the driver played, sound by sound, to the byte:** 88200, 52920, 44096, 529200, 88200 bytes. Any silence the mixer added would show here.
  - **`record mic.wav 500`:** `22050 bytes, 0 lost`.
    - `play mic.wav` plays it back.
    - The file, read off the disk on the host, has the right header, exactly 22050 bytes of samples, and is all silence.
  - `record x.wav 0` is refused.
- `make unsafe-check`, and `coverage.py hda devices`: `hda` 92.3% of lines. `make boot64-test` passed (the shell and the disk changed: `record` is on it).
- **This branch's night test:** `make test64` with main merged in, passed before the merge (`night-test.py --merge` merges only a branch whose whole test passed, on exactly what is merged).

## Bugs

**1. The mixer put silence into a sound's first tenth of a second.**
- **Evidence:** the first `audio64-test` with the mixer passed, but the driver said `played 89464 bytes` for a 500 ms beep. That is 88200 bytes, plus 316 frames: 7 ms of silence. The 300 ms beep had the same 316 frames extra. The recording measured the tones 507 and 307 ms long.
  - The test still passed, because its one line `played 88200 bytes` was matched by the microphone's playback, later in the log.
- **Cause:** the mixer's clock started with the first piece of samples, and sent a lead of 10 ticks at once. A program's first message holds 4095 frames, less than the 4410 of 10 ticks, so the tenth tick was mixed before the next message came. Its gap became silence in the middle of the sound.
- **Fix:**
  - A stream joins the mix only once a lead's worth is queued, or all of it is (draining). After that, a queue run dry is silence again: the program fell behind.
  - The test now checks every `played` line, in order and to the byte, so that no line can be matched by another sound's.
- **Proof:** the second run: 88200, 52920, 44096, 529200, 88200, and tones of exactly 500 and 300 ms.

## What is still missing

- **A microphone that hears something:** QEMU's input here is silence. Recording a real sound waits for a real PC (K1-K4), or QEMU's PulseAudio/PipeWire input on a host with a microphone.
- **WAV files other than 16-bit PCM** (8-bit, 24-bit, float, extensible headers): still refused by `play`.
- **A volume per stream:** the mixer adds at full volume; two loud sounds clip.
- **Recording by several programs at once:** one at a time, through the driver.

## Testing note

`audio64-test` now has two codecs, the second (`hda-micro`) on QEMU's "none" audio. The driver's description line ends `; in: codec 1, pin 5 to ADC 4`. `[mixer] stream N: R Hz, C channel(s)` is each program's sound, with `, with others playing` when it is mixed with another. The driver now always plays at 44.1 kHz stereo, whatever the programs' rates: those are the mixer's. `build/audio64.log.tones` has `mixed-tones.py`'s line for the two beeps at once, and `build/audio64.log.mic.wav` is the recording read off the disk.
