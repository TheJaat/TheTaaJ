# A modern virtio disk on its pin, through its ISR structure (blk-pin-1, K14)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track C. Stacked on `k14-prt-3` (TheTaaJ cae87e074, TheKernel 9778b86). TheKernel: branch `blk-pin-1` (4a5f37f, the test). Approved by the coordinator, on one condition: the ISR is found through its virtio capability (the BAR and offset the device gives), never through QEMU's layout; if it can't be mapped, the disk stays polled and the log says why.*

None of TheJat-WSL's files: blk, `virtio::modern` and the kernel's prt test are the `devices` lane's.

## Why

k14-prt-3 put nvme, ahci and the legacy virtio-blk on their pins when they have no MSI. It left one gap: a modern virtio-blk (a 1.0 device, no I/O ports) without MSI-X stayed polled.

On its pin, such a device holds the line up until its interrupt status byte (ISR) is read. In a modern device the ISR is not a register beside the others. It is a structure of its own, at whatever BAR and offset its `VIRTIO_PCI_CAP_ISR_CFG` capability names. blk never mapped it, so it could not let the pin down and could not ask for the pin at all.

## What changed

- **`virtio::modern::Structures`:**
  - `main_bar`: the BAR that the common configuration, the notify area and the device configuration share. This is what blk maps. `one_bar`, which also wanted the ISR in that BAR, still serves gpu and nic.
  - `isr_at(bar, bar_size)`: the ISR's offset in the mapped BAR, as the capability says, or why it can't be read there: "its ISR is in another BAR than the one mapped", "its ISR structure is empty", or "its ISR is past the end of its BAR".
- **blk, modern path:**
  - It claims `[MSIX, WIRED]` (before this, `[MSIX]` only), on `main_bar`. A device whose ISR is elsewhere is still driven: on MSI-X, or polled. Before this, such a device was turned away ("structures in more than one BAR").
  - `start_modern`, when given the pin (no MSI-X), asks `isr_at` with the BAR's real size.
    - If it can be read: `Transport::Notify` keeps the byte's address, and `interrupt_seen` reads it, which lets the pin down. The read happens before each look at the queue, in the same order as the legacy port read.
    - If not: it logs `[blk] not on its pin: <why> - polled`, closes the line and polls.
  - The queue is given no MSI-X vector when on the pin (`vector` only with MSI-X). Before this, an interrupt meant MSI-X, and vector 0 was always asked for.
  - The start line says "its pin's interrupts (wired)" for the modern disk too.
- **`prt-test.sh`:** a second boot. A q35 with the pcie-pci-bridge and, as the system disk, a modern-only virtio-blk without MSI-X (`disable-legacy=on,vectors=0`) in slot 3 behind it. Its INTA# leaves the bridge as INTD# (+3). The test checks:
  - init's route line, through 1 bridge as INTD# of 00:08;
  - blk on its pin, on the modern interface;
  - that the shell starts from that disk;
  - no panic, and no driver given up.

## How I checked it

- **virtio's host tests:** 27 pass, including the new `the_isr_is_where_its_capability_says_or_it_is_not_read`. It covers:
  - QEMU's layout: BAR 4, the ISR at 0x1000;
  - a BAR exactly one byte too short, and one just long enough;
  - a device with its ISR in BAR 2 while the rest share BAR 4: `main_bar` 4, `one_bar` none, `isr_at` refused;
  - an empty ISR structure.
- **Builds:** blk builds for x86_64 and AArch64 with no warnings.
- **Boot tests:** for the night (`prt64-test`'s new second boot).

## Bugs

None found.

## Merging

- **rv-iommu-2 (Track D, TheKernel dcd2910)** adds `pci::Gate`, which holds back bus mastering until the IOMMU is decided. blk turns bus mastering on in `claim_pci`, after the interrupt and the BAR, the same as before. This branch changes which interrupt kinds blk asks for, not when bus mastering is turned on. Once both are merged, `prt64-test`'s two boots should pass unchanged. If the disk then stalls at its first request, look at whether the gate opened for a device on a pin behind a bridge.
- Merges after `k14-prt-3`, which it is stacked on.

## What is still missing

- **gpu and nic:** a modern virtio card's pin, the same way. Both still claim with `one_bar` and MSI-X only.
- **An ISR in a BAR of its own:** blk would have to map a second BAR. No device seen so far does this, and the log names it if one does.

## Testing note

- `make prt64-test` boots twice. The second boot's log is `build/prt64.log.modern` (`.clean`, `.out`).
- Look for:
  - `[init] disk...: XX:03.0 has no MSI: INTA# arrives at GSI N, through 1 bridge as INTD# of 00:08`;
  - `[blk] virtio disk at XX:03.0, the modern interface: ..., its pin's interrupts (wired)`.
- **If blk says `not on its pin: <why>`,** the capability's ISR is outside what was mapped. The reason names which check failed.
- **If the boot hangs at the disk's first read with no such line,** the pin is not being let down. Check that `interrupt_seen` reads the ISR, and that the line's GSI is the one init was told.
