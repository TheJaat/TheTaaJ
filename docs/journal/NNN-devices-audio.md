# Sound: an Intel HD Audio driver

*Journal entry #NNN · K47, its first part: sound out of a PC's HD Audio card, through a driver programs find by the name "audio" (MaK-WSL/devices). K48 (WAV files, a microphone) is not built: see the end. Built overnight on 2026-11-30 on MaK-WSL/sched's session (the user's order: build the lanes, nothing merged).*

## Why

TheTaaJ had no sound. Nearly every PC since 2004 has an Intel High Definition Audio controller, and QEMU has one (`-device intel-hda`, with `hda-output` or `hda-duplex` behind it). A driver for it is the way to the first beep, and later to music and voice (Era 11).

## What changed

**1. The `hda` crate** (`hda/`), in the shape of `e1000` and `nvme`: everything that is not a system call, written against a `Bus` trait and tested on the host.
- `Controller::start`: the link reset (GCTL.CRST off, then on), and the codecs that answered (STATESTS).
- `command`: one verb at a time through the *immediate command* registers (ICOI/ICII/ICIS). Three registers and no DMA, where the CORB/RIRB rings would need both. QEMU's controller has them, and so do most real ones.
- `find_output`: on the first codec's audio function group, an output pin that something is plugged into (its default configuration does not say "nothing connected"), and a DAC behind it - directly, or through up to three mixers or selectors.
- `open`: everything on the way powered (D0); the DAC given the stream's tag and format; each node told which input leads to the DAC; every amplifier unmuted at 0 dB; the pin's output and EAPD on.
- `stream_setup`, `stream_run`, `position`: the first output stream, round a buffer descriptor list.
- `Player`: the ring, a page per buffer.
  - `feed` writes samples as far as there is room, never into what the card is reading.
  - `poll` keeps a quarter of the ring of silence ahead of the card when the feeding falls behind. Without that, a slow program would hear the ring's old sound again.
  - `pending` counts only what was fed, not the silence, so a drain ends.
- 8 host tests against a simulated controller and codec. The codec is either QEMU's tree or one with a selector and a mixer on the way. The tests cover: the formats; the reset; the paths; a codec that never answers (an error, not a hang); sound fed in pieces coming out whole, in order, at its rate; a starved stream playing silence and then what comes next, never the old ring.

**2. `abi::audio`**: INFO, START (rate and channels), SAMPLES (answered once they are in the ring, which keeps a program at the sound's pace), DRAIN (answered once all of it has played), STOP. Each request carries the channel its answer goes back on.

**3. The driver, `audio`** (`user/src/bin/audio.rs`):
- `claim_pci` with no interrupt (it polls), the registers mapped, a `Bus` over them.
- It serves the requests. While a stream runs it looks at the card every tick; otherwise it sleeps until asked.
- It says what it found: `[audio] Intel HD Audio 1.0: codec 0, DAC 2 to pin 3, a ring of 64 KiB`.

**4. init**:
- A controller of class 04/03 gets 17 pages of DMA (`DRIVER_DMA_PAGES`), and `audio` is started for it once, like the GPU's driver: not watched, not restarted.
- Its requests channel is registered as "audio" (grant 66), in the shell's namespace.
- No card: the channel is closed, and a program asking is told at once.

**5. `beep [HZ [MS]]`** (a disk program): a square wave, 440 Hz for 500 ms by default, at 44.1 kHz stereo.

**6. `audio64-test`** (in `make test64`):
- One PC with `-device intel-hda -device hda-output`, recording through QEMU's `wav` audiodev. It types `beep`, `beep 1000 300` and `beep 5` (refused).
- `scripts/wav-tones.py` measures the recording on the host: two tones, 500 ms at 440 Hz and 300 ms at 1000 Hz, each within 5%.

## Bugs

**1. A drain that would never end** (mine, found on reading back, before anything ran). `Player` first counted "not yet played" as everything written to the ring less what was played. Once the stream runs, `poll` writes silence ahead of the card for ever, so that count never reaches 0, and a DRAIN would wait its whole limit every time. `Player` now keeps where the fed sound ends (`fed`). The playing test checks that `pending` stays 0 through the silence after the sound.

## How I checked it

CHECKS

## What is still missing

- **K48:** WAV files played from the disk (a `play` program reading a WAV header, any of the rates `hda::format` takes), and a microphone recorded to a file (an input stream: `hda-duplex`'s input pin, the same ring the other way).
- **More than one program at a time:** a START ends whatever was playing. Mixing several is an audio service's job, on top of this driver: K47's "audio service", not built.
- **Interrupts:** the driver polls every tick while it plays. A buffer-completion interrupt (MSI) would let it sleep between buffers.
- **Volume:** every amplifier is at 0 dB. No request sets it yet.
- **Real hardware:** codecs on real boards have many pins (headphones, speakers, line out) and need the right one chosen by its default configuration (front/rear, jack/fixed). This takes the first output pin that is connected.
- **CORB/RIRB:** a controller without immediate commands would need the rings.

## Testing note

```
make audio64-test
```

| Look for | You should see |
|---|---|
| `build/audio64.log` | `[audio] Intel HD Audio 1.0: codec 0, DAC N to pin N, a ring of 64 KiB`, then `beep: 440 Hz for 500 ms, played` |
| `build/audio64.log.tones` | `tone at ... ms: 500 ms, 440 Hz` and `tone at ... ms: 300 ms, 1000 Hz` |
| `build/audio64.log.wav` | play it on the host: two beeps |

To hear it: run QEMU with `-audiodev pa,id=snd0 -device intel-hda -device hda-output,audiodev=snd0` (or `sdl`) added, and type `beep`.
