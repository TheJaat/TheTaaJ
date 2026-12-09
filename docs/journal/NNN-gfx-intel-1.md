# Which display controller, and what the firmware left it (gfx-intel-1: K217's first step)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09 (night). Wave 2 of the user's day of development. From `main`; stands alone.*

## Why

TheTaaJ draws on the framebuffer the firmware set up (UEFI's GOP, or the loader's VESA mode) and never changes the mode: one resolution, no second screen, no vertical sync. K217 is real display drivers. Nothing of a GPU driver can be tested without the hardware - QEMU emulates no Intel, AMD or NVIDIA GPU - and a wrong register write on a real one can leave the screen black. So this first step does only what is safe: **reads**. The kernel now says, at boot, which display controller the machine has and what the firmware gave it, so that every log from a real machine tells what a driver would have to deal with.

## What changed

- `kernel64/src/display.rs` (new, in the kernel library, host-tested): `identify(vendor, device)` - the maker (Intel, AMD, NVIDIA, a virtual machine's: QEMU's VGA, virtio GPU, QXL, VMware SVGA II, VirtualBox, Cirrus) and, for Intel, the family and graphics generation by device-ID ranges (Sandy Bridge, gen 6, to Lunar Lake, Xe2), and whether it is built in; `intel_memory(generation, gmch)` - the stolen memory's size and the GTT's from the GMCH graphics control register (config offset 0x50), decoded as Linux's `arch/x86/kernel/early-quirks.c` and i915 do for generations 6-7, 8 and 9+ (where 0xF0 and up count 4 MiB steps).
- `kernel64/src/devices.rs`: every class-03 function found at boot gets a line - its family, its memory BARs (sizes, prefetchable) from the sizing the kernel does anyway, and on Intel's built-in graphics from Sandy Bridge to Raptor Lake the stolen memory (size, and its base from BDSM: 32 bits at 0x5C, 64 at 0xC0 since generation 11) and the GTT size. In QEMU:
  `[gpu] 00:02.0 1234:1111: QEMU's standard VGA (Bochs display interface), BAR 0 16 MiB prefetchable, BAR 2 4 KiB - the firmware's framebuffer is used, no driver changes modes yet`
  Configuration-space **reads only**; no register of the card is touched. Cherry View (a register of its own) and Meteor Lake onwards (read differently by Linux's newer code) get no stolen-memory line rather than a guessed one.

## How I checked it

- Host tests (`kernel64` library, 3): cards known by their ids (UHD 630 is Coffee Lake, generation 9, built in; an Arc card is not built in; Apollo Lake's ids, which share their high byte with Cannon Lake's, matched first; AMD, NVIDIA, the virtual ones, an unknown maker); the GMCH register decoded for Sandy Bridge, Broadwell, Skylake's 4 MiB steps, Tiger Lake, and 0; sizes said plainly.
- `cargo check` of the kernel for x86-64 and AArch64: clean.
- Boot: `make boot64-test kernel64-test` (KVM, under the test lock): both passed, the three `display::tests` among `kernel64-test`'s. The boot log's line (booted as `[display]`; the prefix then changed to `[gpu]`, bug 2 - a change of the string only, the kernel checked again with `cargo check`): `[gpu] 00:02.0 1234:1111: QEMU's standard VGA (Bochs display interface), BAR 0 16 MiB prefetchable, BAR 2 4 KiB - the firmware's framebuffer is used, no driver changes modes yet` - the sizes QEMU's VGA has (16 MiB of video memory, the 4 KiB register BAR).

## Bugs

1. **Found reading Linux's decoders against the first version:** Cherry View was put with generation 8, whose GMCH decode is not Cherry View's (its stolen size has steps of its own) - the log would have said a wrong size. Removed from the table (it is an Atom-class 2015 chip); and Meteor Lake and later, which Linux's newer driver reads another way, are marked as not decoded (`Card::gmch`) rather than guessed. Proof: the test `cards_are_known_by_their_ids` checks which cards are decoded.

2. **The prefix.** The line was first `[display] ...`; the boot log showed it next to the display service's own `[display] painted the 1024x768 screen...`, and three tests (`screen-test.sh`, `gui-test.sh`, `speech-test.sh`) look for the service's `[display]` answers. Not a failure - they match more words - but two writers under one name is how a test ends up matching the wrong one. Now `[gpu]`.

## Design note: real modesetting drivers (K217's next steps)

**Which first.** In this order:
1. **QEMU's own displays, as the model.** Every driver needs the same parts - list the outputs and their modes (EDID), set a mode, put a buffer on a plane, flip at vertical blank - and only QEMU's can be tested here. `bochs-display`/std VGA (1234:1111: the DISPI registers in BAR 2's MMIO - a mode change is six register writes) and **virtio-gpu** (commands on a virtqueue: `GET_DISPLAY_INFO`, `RESOURCE_CREATE_2D`, `SET_SCANOUT`, `RESOURCE_FLUSH`; TheTaaJ has virtio already). These make the driver model and the `display` protocol's mode-setting messages, tested in every boot.
2. **Intel generation 9 (Skylake to Comet Lake: HD/UHD 520-630).** The most common laptops and desktops of 2015-2021, the display engine stable across them, and **every register documented openly**: Intel's Graphics Programmer's Reference Manuals per generation (Volume 2c "Command Reference: Registers", Volume 12 "Display"), published by Intel with no NDA. Linux's i915 is the working reference: `drivers/gpu/drm/i915/display/` (`intel_display.c`, `intel_ddi.c` for the ports, `intel_dpll_mgr.c` for the clocks, `intel_dp.c`/`intel_dp_aux.c` for DisplayPort and eDP's AUX channel, `intel_gmbus.c` for EDID over I2C, `skl_universal_plane.c` for planes) and `i915_reg.h`. Generation 12 (Tiger Lake, Alder Lake) is the next: the same documents exist for it.
   - *The safe first Intel step:* **keep the firmware's mode** (its pipe, transcoder, port and clock as they are, never reprogrammed) and only point the primary plane (`PLANE_SURF`) at buffers of our own through the GTT - double buffering and flips at vertical blank, no clocks touched. A wrong value there shows a wrong picture, not a dead panel. Mode changes (PLL, link training on eDP) come after, on a machine with a second way to see its log (serial or the network log).
3. **AMD**: documented (AMD's register headers are in Linux, `drivers/gpu/drm/amd/include/asic_reg/`), but its display code (DC) is very large and the newer generations need firmware (DMCUB) - after Intel. **NVIDIA**: its open kernel modules (since 2022, MIT/GPL) document Turing and later, but the display is driven through the GSP, a firmware blob - last.

**How it fits the driver model.** A driver is a program (as every driver here): `devices` matches class 03 and the PCI id, and hands it the device's handle; it asks for BAR 0 (registers; on Intel generation 8 and later the GTT is in the upper half of it) and BAR 2 (the aperture). It serves the `display` protocol to the window system, which today gets the firmware's framebuffer object from init. The kernel keeps nothing of the GPU's but the boot line above.

**And the IOMMU (K27).** A GPU reads its buffers by DMA through its GTT: each buffer must be mapped in the GPU's IOMMU domain (`DMA_MAP`), exactly as for disks. Two things the IOMMU code must do first on a real Intel laptop: (1) **more than one remapping unit** - Intel puts the integrated GPU behind a DRHD of its own, and `iommu.rs` today handles one unit only (and says so at boot); (2) **RMRRs** - the firmware's request that stolen memory stay identity-mapped for the GPU (the GOP keeps scanning out of it): without honouring it, switching translation on would blank the screen. Stolen memory itself is already safe from the allocator (the firmware's memory map reserves it).

## What is still missing

Everything that writes: mode setting, planes, flips, EDID. A driver for QEMU's displays first. The IOMMU's second unit and RMRRs before any Intel driver.

## Testing note

`make kernel64-test` runs the new host tests; `boot64-test`'s log has the `[gpu]` line (nothing checks it: it is information).
