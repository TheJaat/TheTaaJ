# Sound: the HD Audio crate

*Journal entry #NNN · K47's first part (MaK-WSL/devices), built overnight on 2026-11-30 on MaK-WSL/sched's session, not merged.*

## What is built

`hda/`: the Intel HD Audio controller in the same shape as `e1000` and `nvme`:
- the controller's reset, its codecs found, and commands sent through the immediate command registers;
- a DAC-to-pin path found through mixers and selectors, then opened (power, stream tag, format, amps unmuted, pin out, EAPD);
- an output stream on a BDL ring;
- `Player`, which feeds the ring, plays silence when it is starved (never a ring-old sound) and drains.

8 host tests (`cd hda && cargo test`) run it against a simulated controller and codec, both QEMU's `hda-output` tree and one with a selector and a mixer.

## Bugs

None found yet. Nothing has run on QEMU yet.

## What is still missing

- `user/src/bin/audio.rs`, the driver program. It would be written like `e1000.rs`: `claim_pci`, the BAR mapped, `Bus` over it, DMA from init's `DRIVER_DMA_PAGES`.
- init's table entry (class 04/03) and the kernel's program list.
- An `audio` service and a test: QEMU `-device intel-hda -device hda-output,audiodev=a -audiodev wav,id=a,path=...`, with the WAV checked.
- K48.
