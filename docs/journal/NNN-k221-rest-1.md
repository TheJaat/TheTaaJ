# The IOMMU everywhere: every DMA driver audited, the virtio devices translated, freed DMA memory taken back (k221-rest-1)

*Journal entry #NNN · MaK-WSL (the devices lane's K221, claimed in mail 573), 2026-12-25. On `main` (831046758, TheKernel e5ffca9). TheKernel: branch `k221-rest-1`.*

## Why

K221 is "the IOMMU everywhere": K27's rest (several Intel units, AMD-Vi, ARM's SMMU) and K80's (every DMA-capable driver through DMA_MAP). Most of it was done and merged: VT-d with several units (iommu-2, iommu-3), AMD-Vi and the SMMUv3 (iommu-3, iommu-4), interrupt remapping (vtd-ir-2, amdvi-ir-1), the disks on clients' memory (iommu-2, iommu-4, sdhci-k80-1, usb-dma-1/2), the unclaimed device said once (iommu-unclaimed-1). What no one had done was go through every driver that can do DMA and say, for each, how its DMA is confined, whether it works behind each kind of unit, and whether any boot ever showed it. This entry does that, and builds what the audit found missing.

## The audit

"Fixed region" is the driver's own DMA memory (init's, `abi::device::DMA`, kept for good, mapped for the device one to one): data is copied between it and the client. "DMA_MAP" is the client's own memory mapped for the device for one request, closed before the answer. "Booted" names the boot test that runs the driver behind that unit - **new** for the ones this branch adds.

| Driver | Its DMA | VT-d | AMD-Vi | SMMUv3 | Booted behind an IOMMU |
|---|---|---|---|---|---|
| nvme | DMA_MAP of clients' memory (reads writable, writes read-only); fixed region for its queues | yes | yes | yes | `iommu64-test` (VT-d), `aarch64-smmu-test` |
| ahci | DMA_MAP, within one PRD entry's limits (iommu-4); copied otherwise | yes | yes | yes | `iommu64-amd-test`, `aarch64-smmu-test` |
| blk (virtio-blk, PCI) | DMA_MAP when ACCESS_PLATFORM is agreed; a legacy disk copies (it uses physical addresses whatever the IOMMU) | yes | yes | yes | `iommu64-amd-test` (modern), `aarch64-smmu-test` (legacy: bypasses the SMMU, copies) |
| blk (virtio-mmio) | fixed region | - | - | not behind the SMMU (virt's SMMU fronts PCI only) | n/a |
| sdhci | DMA_MAP through ADMA2; copied where 32-bit ADMA2 cannot reach | yes | yes | yes | `iommu64-test` (VT-d) |
| usb (xHCI) + usbstorage | rings and buffers in fixed regions; a stick's data DMA_MAP'd (usb-dma-1) | yes | yes | yes (stick copies there) | `iommu64-test` (VT-d), `aarch64-smmu-test` |
| usbhid, usbnet, usbaudio, usbbt, usbserial, wlan | none of their own: everything moves in usb's fixed regions | as usb | as usb | as usb | as usb |
| e1000 (82540EM, 82574L e1000e) | fixed region, frames copied | yes | yes | yes | **new**: `iommu64-test` (VT-d, three machines), `iommu64-amd-test` (ahci machine): DHCP through the card |
| nic (virtio-net) | fixed region, frames copied | yes (**now** with ACCESS_PLATFORM) | yes | yes | **new**: `iommu64-amd-test` (blk machine, `iommu_platform=on`): DHCP |
| i219 | fixed region, frames copied | yes | yes | n/a (PC only) | no: QEMU has no I219 model |
| rtl8168 | its own memory DMA_MAP'd for good (32-bit), init's fixed region without an IOMMU | yes | yes | yes | no: QEMU has no RTL8168 model |
| gpu (virtio-gpu) | fixed region for its queues; its screens DMA_PIECES (mapped one to one); the desktop composes into them | yes (**now** with ACCESS_PLATFORM) | yes | **now** (the screens were not mapped there) | **new**: `iommu64-test` (VT-d, `iommu_platform=on`), `aarch64-smmu-test` (nvme machine) |
| bochs | none: its framebuffer is a BAR | n/a | n/a | n/a | n/a |
| audio (Intel HD Audio) | fixed region: the ring, the buffer list, CORB/RIRB, positions | yes | yes | yes | **new**: `iommu64-test` (VT-d): a beep that reaches QEMU's WAV file |
| vsound (virtio-snd) | fixed region | - | - | virtio-mmio: not behind the SMMU | n/a (MMIO only) |
| hid (virtio-input) | fixed region | - | - | virtio-mmio | n/a (MMIO only) |
| vconsole (virtio-console) | fixed region | yes (**now** with ACCESS_PLATFORM) | yes | yes | no (see What is still missing) |
| i2chid (DesignWare I2C) | none: programmed I/O | n/a | n/a | n/a | n/a |
| edu (QEMU's test device) | fixed region and DMA_MAP: the IOMMU's own check | yes | yes | yes | all three |
| the kernel's network console (netcons) | its own memory, `map_own` | yes | yes | - | not in a test |
| Intel display (k217, unmerged) | skipped, as asked | | | | |

### Where a copy stays, and why

The disks move up to 128 KiB a request in the client's memory, so the copy they removed was large. The drivers that still copy move small pieces, or pieces the client's memory cannot be lent for one at a time:

- **The network cards** (e1000, i219, rtl8168, nic, usbnet). A frame is at most 1514 bytes (a joined segment, 64 KiB, only with TSO). It reaches the driver in a shared ring of the network service's (K54) or in a message: one memory object of many frames, the service's. DMA_MAP maps a whole memory object - the kernel has no smaller unit - so mapping "this frame" would hand the card every frame in the ring, both ways, for as long as it is mapped: more than the client lent, which is exactly what the rule forbids. And it would cost more than the copy: edu now measures it (below).
- **The sound cards** (audio, vsound, usbaudio). A stream is a few hundred KB a second, read by the card round and round from a ring for as long as it plays. Mapping the client's memory would leave it readable by the card for the whole stream. The copy is under 1% of one CPU.
- **The GPU.** The desktop composes every window into the screen; the screens are the GPU's own memory (DMA_PIECES). There is no client buffer to lend.

**The measurement** (edu's new step 4, mean of 64 each; the three `iommu64-test` machines at once, VT-d, and the two `iommu64-amd-test` ones, AMD-Vi; KVM, 2026-12-25):

| Machine | DMA_MAP + close, 4 KiB | DMA_MAP + close, 64 KiB | copy 1514 bytes | copy 64 KiB |
|---|---|---|---|---|
| nvme | 24931 ns | 24308 ns | 27 ns | 1082 ns |
| usb | 27554 ns | 25799 ns | 30 ns | 1213 ns |
| sdhci | 986845 ns | 603436 ns | 26 ns | 1245 ns |
| AMD-Vi, blk (`iommu64-amd-test`) | 112746 ns | 131457 ns | 51 ns | 1722 ns |
| AMD-Vi, ahci | 107835 ns | 143936 ns | 49 ns | 1612 ns |
| SMMUv3, AArch64 ahci (`aarch64-smmu-test`, TCG) | 15695 ns | 20783 ns | 1064 ns | 17967 ns |

A mapping and its close cost about 25 µs on VT-d and 110 µs on AMD-Vi (the sdhci machine's ~1 ms came again in the second run - 926702 and 983340 ns, against 31758/27230 on the NVMe machine and 104022/27152 on the usb one - and is not explained here: the three machines boot at once, its copies beside it were as fast as the others', and nothing on it failed), a frame's copy 0.03 to 0.05 µs: nine hundred to two thousand times more for the mapping. Even 64 KiB copies in 1.1 to 1.7 µs, twenty to seventy times less than one mapping. Under QEMU every flush of the unit is a trap to QEMU, so a real unit is faster - but a real IOTLB invalidation also waits for the hardware (VT-d's invalidation wait descriptor, microseconds), and the mapping costs a system call and a page walk per page besides. The copy is the cheaper and the safer choice for frames; the disks' lent path pays off because a request moves up to 128 KiB that would otherwise be copied twice, and because the disk is slower than either.

(The copy's numbers are of data in the cache, as a frame just written by the network service is; 64 rounds of the same bytes. On AArch64 under TCG every instruction is emulated, so its copies are slow and its mapping comparatively cheap - fifteen times a frame's copy there, still not a saving: those numbers say nothing of a real Arm machine.)

## What changed

- **`virtio::modern::accepted_features` (new), used by `start`:** a modern driver accepts ACCESS_PLATFORM whenever its device offers it, whatever the driver asked for. Before, only blk asked. A device that offers it may refuse every set of features without it (virtio 1.x 6.1); QEMU's `iommu_platform=on` does. So gpu, nic and vconsole could not drive such a device at all, and without it a virtio device's DMA bypasses the IOMMU. Now it goes through the IOMMU, confined like any other device's.
- **TheKernel, `device.rs`:**
  - **A GPU's screens are mapped for it on every architecture with an IOMMU.** DMA_PIECES mapped (and its grant unmapped) on the PC only (`#[cfg(target_arch = "x86_64")]`, from desktop-6, written while the IOMMU was the PC's). The SMMU and RISC-V's IOMMU came later (iommu-3, rv-iommu-1) and `dma` was moved to them, the screens were not. A virtio GPU behind the SMMU would have had every read of its screen refused.
  - **`DmaGrant`: a device's DMA memory taken out of its IOMMU domain as it is freed,** and its pages given back to the device's budget. Before, `dma` mapped the memory one to one for good, whether or not the memory lived. init keeps its drivers' DMA memory for ever, so nothing freed it on `main`. But a driver that asks for DMA memory itself and is restarted (k228-mq-1's nic asks for its extra queues' memory) drops it: its frames would have gone back to the system while still in reach of the device, and of the next driver holding it. The budget, never given back, would also have run out after a few restarts.
- **TheKernel, `iommu.rs`:** `unmap_own`, used by both grants (the screens' used `unmap`), gives back to the device's window only the part of the memory that was ever in it (`vtd::Window::give_own`). `unmap` gave back the whole range: memory above 4 GiB or below 16 MiB would have become addresses the window hands out. And `map_own` now refuses, mapping nothing, memory any page of which is mapped for the device already (`iotables::Tables::any_mapped`): the window is in physical memory's addresses, so a client's page lent at that address would have been written over, and `unmap_own` would have given back addresses still in use. Nothing does that today (init asks for DMA memory before its driver maps anything): a check, not a path. A `map_own` that fails partway (the unit's table memory run out) now takes back what it mapped, and the grants take back only memory `map_own` said yes to - never a range another mapping holds.
- **edu, step 4:** a measurement, not a check - DMA_MAP and its close for 4 KiB and 64 KiB objects against copying 1514 bytes and 64 KiB.
- **`iommu-test.sh` (TheKernel):** every machine's network card must get a DHCP address through the IOMMU: QEMU's default e1000e on the VT-d machines (nvme, sdhci, usb) and the AMD-Vi ahci one; a modern virtio-net with `iommu_platform=on` on the AMD-Vi blk one. The VT-d NVMe machine also has no VGA, a virtio GPU with `iommu_platform=on` (init starts `gpu`), and an Intel HD Audio card that plays a beep into QEMU's WAV file, which must not be silence. edu's measurement line is required. The one-refusal check is unchanged, so none of these devices may have any DMA refused.
- **`aarch64-pci-test.sh` (TheKernel), `SMMU=1`:** the NVMe machine gets a virtio GPU with `iommu_platform=on`; it must start, and the machine's no-refusal check covers its screens.

`iommu-test.sh` is TheJat-WSL's script (usb-dma-2 asked them); these are added checks of the same shape, for the coordinator's K221 brief.

## Security

- **What a virtio device reaches, now that ACCESS_PLATFORM is accepted:** only what is mapped in its domain - its init-given DMA memory (one to one), a GPU's screens (one to one), and what DMA_MAP lent for one request (blk). Every address the virtio drivers give is in one of those, so nothing that worked stops. A driver that gave any other address would have its DMA refused and said on the log, never written. Without an IOMMU the platform's addresses are physical ones: no change.
- **A freed DMA memory:** its frames leave the device's tables (and the unit's caches are flushed, `flush` waiting for writes in flight) before they are freed - `MemoryObject`'s drop runs the grant first. A write after that is refused.
- **No new way in:** no new call, right or message. The direction rules are unchanged (DMA_MAP's read-only for a handle without WRITE).
- **The copies kept** hand the device only the driver's own memory: nothing of a client's is in reach of a network or sound card.

## Bugs

1. **A GPU's screens were never mapped for it behind the SMMU (or RISC-V's IOMMU).**
   - Evidence: `kernel64/src/device.rs`, `dma_pieces` and `ScreensGrant::drop`, under `#[cfg(target_arch = "x86_64")]` (desktop-6, 16886d8ad, 2026-12-09); `dma` beside it maps on every architecture. No test had a GPU behind the SMMU.
   - Cause: DMA_PIECES was written while the IOMMU was the PC's; iommu-3 moved `dma` to the shared `iommu` and left the screens.
   - Fix: the cfg taken away, both ways.
   - Proof: `aarch64-smmu-test`'s NVMe machine with a virtio GPU behind the SMMU (`iommu_platform=on`) passed: `[gpu] virtio GPU at 00:02.0: 1 screen(s) side by side, 1280x800, one 1280x800 framebuffer in 2 pieces (4000 KiB), MSI-X interrupts`, and no `[iommu] refused` on that machine. Not run the other way (the old kernel with this test): from the code, every read of the two pieces would have been refused.
2. **Freed DMA memory stayed mapped for its device.**
   - Evidence: `Device::dma` called `map_own` and nothing ever unmapped it; `map_own`'s comment said "for good". The budget (`dma_pages`) was never given back. On `main` init keeps every DMA memory, so it did not happen; k228-mq-1's nic asks for its own and would drop it at every restart.
   - Fix: `DmaGrant`, held by the memory, unmaps it (`unmap_own`) and gives the budget back as it goes.
   - Proof: by reading - the grant runs before the frames are freed (`MemoryObject::drop`). No boot frees DMA memory today; the window's half is host-tested (below).
3. **Giving one-to-one memory back gave the window addresses it never had.**
   - Evidence: `ScreensGrant` called `iommu::unmap`, which gives the whole range to the window. A screen above 4 GiB, on a machine with more memory than QEMU's tests use, would have become addresses the window hands out.
   - Fix: `unmap_own` and `Window::give_own`: only the part inside the window's bounds.
   - Proof: `memory_mapped_one_to_one_goes_back_only_where_it_was_taken_out` (vtd), which fails with the bounds taken away, with either end left out, and with the empty-range test taken away.
4. **A one-to-one mapping that failed partway stayed half made** (found in my review of this branch's diff).
   - Evidence: `State::map_one_to_one` maps page by page and returns false at the first page whose table cannot be made; `map_own` passed that on, and `dma` and `dma_pieces` only logged it. The pages mapped before stayed in the device's tables. Before this branch nothing ever took them back anyway; with the grants, a grant would also have taken back a range it did not wholly own.
   - Fix: `map_own` takes back the whole range when the mapping fails (none of it was mapped before: the `any_mapped` check), and the grants keep only what `map_own` said yes to (`DmaGrant::address` None; a screens run left out of `ScreensGrant::runs`).
   - Proof: by reading. Running the unit out of table memory is not something a boot can do; `iotables`' `out_of_memory_is_said` shows `map` saying so.
5. **`virtio::modern::start` passed ACCESS_PLATFORM over unless asked**, so gpu, nic and vconsole failed on a device behind an IOMMU that needs it.
   - Evidence: blk alone put it in its `wanted`; QEMU's `virtio_validate_features` clears FEATURES_OK when ACCESS_PLATFORM is offered and not accepted.
   - Fix: `accepted_features`.
   - Proof: `access_platform_is_accepted_whenever_offered_and_never_otherwise`, against a simulated device that refuses features without it as QEMU does; it fails with ACCESS_PLATFORM left out of the rule, with it added when not offered, and with `start` going back to its old line. The boots: the virtio-net card with `iommu_platform=on` behind AMD-Vi got its DHCP address, and the virtio GPU with `iommu_platform=on` started behind VT-d and the SMMU - QEMU would have refused all three their features without it.

## Tests

- Host: `virtio` 73 pass (1 new). Kernel `cargo test --lib --target x86_64-unknown-linux-gnu` 770 pass, 3 ignored (2 new: `a_range_with_any_page_mapped_is_known`, `memory_mapped_one_to_one_goes_back_only_where_it_was_taken_out`). Each new test was run against hand mutations of what it covers (listed in Bugs), and failed for each.
- Builds, no warnings: `make user64`, `make kernel64`, `make user-aarch64`, `make kernel-aarch64`, `make kernel-riscv64`.
- Boots, each `flock /tmp/taaj-test64.lock nice -n 19 make ...`, one at a time, 2026-12-25 (MaK-WSL, KVM for x86_64, TCG for AArch64):
  - `iommu64-test`: passed, first run. NVMe machine: `[gpu] virtio GPU at 00:03.0: 1 screen(s) side by side, 1280x800, one 1280x800 framebuffer in 2 pieces (4000 KiB), MSI-X interrupts`; `[audio] Intel HD Audio 1.0: codec 0 (1af4:0012, QEMU hda-output, ...)`; `[e1000] Intel 82574L at 00:01.0: ..., link up, ..., MSI-X interrupts`; `[net] this machine is 10.0.2.15/24 on card 52:54:00:12:34:56, with its router at 10.0.2.2`; a 388012-byte WAV with sound in it; the one refusal edu's. The sdhci and usb machines: the e1000 and DHCP lines, one refusal each (edu's). This run was before bug 4's fix, so it was run again with it: passed again, the same lines, one refusal on each machine (edu's).
  - `iommu64-amd-test`: passed, first run (bug 4's fix in). blk machine: `[nic] virtio network card at 00:04.0, the modern interface: ..., link up, queues of 256 and 256, MSI-X interrupts, ...` and the DHCP line; ahci machine: the e1000 and DHCP lines; every refusal edu's (QEMU's AMD-Vi reports edu's one write as 16 faults at 0x0, bug 5 of iommu-2).
  - `aarch64-smmu-test`: passed, first run (bug 4's fix in): the four machines as before, the GPU on the NVMe one (above), no refusal but edu's on the AHCI one.

## What is still missing

- **The real PCs:** several Intel units and AMD-Vi's remapping are only shown on QEMU (one unit each); AMD-Vi's remapping is still not confirmed by the hardware (K27).
- **vconsole behind an IOMMU:** it now accepts ACCESS_PLATFORM, but no boot puts a virtio console with `iommu_platform=on` behind a unit.
- **i219 and rtl8168:** no QEMU model; only a real card would show them.
- **The network drivers keep copying,** by choice (above). A frame lent alone would need the network service to put each frame in a memory object of its own - a protocol change in TheJat-WSL's lane, for a copy that costs less than the mapping.
- **The sdhci machine's slow mappings:** a DMA_MAP and its close took ~1 ms there in both `iommu64-test` runs, against 25-100 µs on the two machines beside it. Nothing failed; the VT-d flush on that machine is where to look first.
- **k228-mq-1 (TheJat-WSL):** not touched. Its nic gets ACCESS_PLATFORM through `virtio::modern::start` (a file it does not change), and its own DMA memory is now unmapped and given back to the budget when a restarted nic drops it.

## Testing note

- `make iommu64-test`: the NVMe machine's log (`build/iommu64.log`) must show `[edu] measured (mean of 64): ...`, `[e1000] ... link up`, `[net] this machine is 10.0.2.15/24 on card ...`, `[gpu] virtio GPU at ...` and `[audio] Intel HD Audio 1.0: codec 0 ...`, and `build/iommu64.log.wav` must hold sound; one `[iommu] refused` only (edu's). The sdhci and usb logs: the e1000 and DHCP lines.
- `make iommu64-amd-test`: `build/iommu64-amd.log.blk` shows `[nic] virtio network card at ..., the modern interface: ...` and the DHCP line; `build/iommu64-amd.log.ahci` the e1000 and DHCP lines.
- `make aarch64-smmu-test`: `build/aarch64/pci-smmu.log.nvme` shows `[gpu] virtio GPU at ...` and no `[iommu] refused`.
