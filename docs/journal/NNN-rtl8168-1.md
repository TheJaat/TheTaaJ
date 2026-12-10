# Realtek RTL8111/8168: the crate (rtl8168-1: K6) - step 1 of 2

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Two steps: the `rtl8168` crate, then the driver program and its wiring. Kernel: TheKernel `rtl8168-1` (the program built in). Nothing here has run on hardware: QEMU has no RTL8168, and no PC with one has been tried.*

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

## Step 2: the driver program

- **`user/src/bin/rtl8168.rs`** gives the crate the card's real registers and memory and serves it with `taaj::nic_service`, as `nic` and `e1000` are served. The network stack can't tell them apart.
  - **Registers:** BAR 2, in memory, the 8168s' memory BAR. Linux takes the first memory BAR, which on these is BAR 2. The mapping must reach past `reg::LAST`, and every access is bounds- and alignment-checked.
  - **Interrupt:** MSI, else polled. MSI-X (the 8168E onwards) is not used: one vector is all the driver needs.
  - **DMA through the IOMMU (iommu-2's rule):** the rings and buffers are the program's own `memory_create`d pages, mapped for the card with `device::dma_map` below 2^32. Linux gives 64 bits only from RTL_GIGA_MAC_VER_18 on, so 32 suits every revision driven. The card reaches those pages and nothing else, and the mapping is held for as long as the driver runs.
  - **No IOMMU (`dma_map` says NotFound):** as e1000 does, the card gets init's contiguous DMA memory (26 pages, the devices table's row), checked to be big enough and below 4 GiB. The log says once per start: `no IOMMU: the card can reach all memory`. Any other `dma_map` error refuses the card.
  - **A bridge that does not snoop the CPUs' caches** (`device::coherent` false) is refused with a line. The crate does not sync its rings, and no machine driven here needs it.
  - **Refused revisions** log the crate's reason, which names the XID and, for the firmware ones, Linux's firmware file.
  - **The start-up line names** the chip, its XID, the address, the link, the rings, and MSI or polled.
- **`devices`:**
  - The `rtl8168` row: `PciIds(0x10EC, [0x8168, 0x8161])`, kind Card, `layout::NEEDED` in pages (26).
  - Tests: both ids match, and the 8169 and RTL8139 don't.
- **init:** `driver_of` names `rtl8168` for such a card, so `card.service`'s `program $card` starts it. No service file changed.
- **The kernel:** `rtl8168` joins both built-in program lists, beside e1000. The image grows by 39 776 bytes (x86-64 release).
- **The Makefile:** `cd rtl8168 && cargo test` with the other crates' tests. `tools/unsafe-check.sh` lints the crate. Its unsafe blocks and the program's say why, and the clippy lints pass.

**Believed to work (none has run on hardware):**
- the 8168B (XID 0x380, 0x7c8);
- the 8168C/CP (XID 0x3c0-0x3c9).

**Refused, by XID:**
- **Linux loads PHY firmware for them:** D, E, F, G, H, the 8411 and 0x54a.
- **They need a start-up of their own:** DP, EP and 0x54b.
- **Unknown ones.**

## How I checked it

- `cd rtl8168 && cargo test`: 9 tests against a simulated card.
  - Revisions, refusals, the set-up, both rings round twice, a full ring, groups and interrupts.
  - A fuzz of the receive path: 2000 rounds of made-up descriptor words, addresses and buffers.
- Step 2: `cargo build --release --bin rtl8168`; `cargo check` for init and kernel64; `cd devices && cargo test`; the unsafe lints on the crate and the program.
- **Boot tests: none possible.** QEMU has no RTL8168. The night's boots check only that nothing else changed: without such a card, init still picks `nic` or `e1000`.

## Bugs

None found in this step.

## Testing note

When a PC with an RTL8111/8168 is at hand, the driver's start-up line names its XID. Refused revisions say why.
