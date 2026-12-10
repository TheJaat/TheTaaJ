# Realtek RTL8111/8168: the crate (rtl8168-1: K6) - step 1 of 2

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Unfinished: this step is the `rtl8168` crate alone. Step 2 is the driver program (`user/src/bin/rtl8168.rs`), the driver-table line, init's name, and the DMA through `device::dma_map`, falling back to init's memory with the log line "no IOMMU: the card can reach all memory" (the coordinator's rule).*

## What is here

- **`rtl8168/src/lib.rs`:**
  - The registers, the descriptors, and `Card`: start, receive, send, take_sent, set_groups and interrupts.
  - The register offsets and bits are checked against torvalds/linux tag **v6.12**, `drivers/net/ethernet/realtek/r8169_main.c`.
- **Revisions** (the XID table checked against the same file, `rtl8169_get_mac_version` and `rtl_chip_infos`):
  - **Driven:** 8168B (XID 0x380, mask 0x7c8) and 8168C/CP (0x3c0-0x3c9). Linux runs these without firmware.
  - **Refused with the XID and the firmware file named:** the revisions Linux loads `rtl_nic/*.fw` for: 8168D, E, F, G, H, 8411 and 8117's 0x54a.
  - **Refused as "a start-up of its own, not yet":** 8168DP, 8168EP and 8117's 0x54b.
  - **Refused as unknown:** everything else, including the rows Linux has commented out.
- **Not applied:** the per-revision PHY, PCIe PHY and ASPM settings of `rtl_hw_start_8168b/c*`. Only r8169's common start-up is done, in Linux's order. **No revision has run on hardware**; the driven ones are believed to work, nothing more.
- **A card that lies:** a received descriptor is trusted only with no error, FIRST and LAST both set, and a length that fits the buffer and is a frame (`frame_length`). The address in a descriptor is never read back, and is written again each time the descriptor is given back.

## How I checked it

- `cd rtl8168 && cargo test`: 9 tests against a simulated card.
  - Revisions, refusals, the set-up, both rings round twice, a full ring, groups and interrupts.
  - A fuzz of the receive path: 2000 rounds of made-up descriptor words, addresses and buffers.
- **Boot tests: none possible.** QEMU has no RTL8168.

## Bugs

None found in this step.

## Testing note

When a PC with an RTL8111/8168 is at hand, the driver's start-up line names its XID. Refused revisions say why.
