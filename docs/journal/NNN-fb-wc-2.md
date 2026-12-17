# A card's video memory write-combining for its driver, named card by card (fb-wc-2)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-17. On `display-frame-1`. K283, step 2. fb-wc-1 made the firmware's framebuffer write-combining. A framebuffer after a mode change is a BAR the kernel hands a driver (`bochs`, K217's drivers), and every memory BAR was mapped uncached. Now the BAR that a card's table names as its video memory is mapped as the firmware's framebuffer is.*

## Why

fb-wc-1's "Not done": `bochs` sets a mode and gives init BAR 0, the whole video memory, as the new framebuffer. devices.rs mapped every memory BAR `NO_CACHE | WRITE_THROUGH`, uncached. On a real PC every pixel the display then presents would be a bus write of its own, as with the firmware's framebuffer before fb-wc-1.

## The first design, and why it was not kept

The first version decided by the BAR alone: a display controller's (PCI class 0x03) *prefetchable* memory BAR is video memory. Prefetchable means reads have no side effects and writes may be merged, which is what write-combining does. `mode64-test` passed with it.

Reviewing it before pushing, it was wrong for two kinds of display controller:

- **A virtio GPU** (1AF4:1050, class 0x0380): virtio's modern registers (common configuration, notifications, ISR) are in a 64-bit prefetchable memory BAR, as QEMU makes it. Write-combined, a notification could be held in the buffer or merged with the next one.
- **AMD's cards** put their doorbells in a prefetchable BAR (BAR 2). Those are registers too.

So the prefetchable bit does not say "pixels". That version was never committed.

## The change (TheKernel)

- **`display::video_memory_bar(vendor, device)`**: which BAR of a card is its video memory, named card by card. Only the cards that a driver of TheTaaJ's asks for the video memory of:
  - QEMU's standard VGA and bochs-display (1234:1111): BAR 0. QEMU documents BAR 0 as the framebuffer and BAR 2 as the DISPI registers. Its driver is `bochs`.
  - A modesetting driver for another card (K217) adds its card there. The comment names Intel's aperture (BAR 2) and a Radeon's VRAM (BAR 0, not its doorbell BAR 2).
- **devices.rs's `bar`**: a memory BAR is mapped `WRITE_THROUGH` alone (write-combining on x86 since fb-wc-1; the non-cacheable "normal" or weakly ordered type on AArch64, RISC-V and LoongArch, as paging.rs maps it) when **both** hold:
  - the table names it;
  - it is prefetchable, a second check against the table.
  Everything else stays `NO_CACHE | WRITE_THROUGH`. It says so: `[pci] 00:02.0: BAR 0, 16 MiB of video memory, for its driver write-combining (K283)`.
- **`pci::ids`**: the function's vendor and device ids, read from its configuration (the BAR code has the address, not the scan's record).

## Tests

- Host tests (kernel64, 650 passed):
  - `only_named_cards_have_video_memory_mapped_write_combining`: QEMU's VGA is BAR 0; a virtio GPU, a Radeon, an Intel iGPU, a GeForce, QXL and VMware's SVGA get none;
  - `the_ids_are_read_from_the_function_s_configuration`.
- `mode64-test` checks the new `[pci]` line for QEMU's VGA. Its screenshots after `mode 800x600` and `mode 1280x800` check that the screen drawn through the write-combining mapping is right.
- `screen64-test` checks that the virtio GPU's boot has no such line: its registers stay uncached.
- Under KVM the speed does not change, as fb-wc-1 measured: QEMU's video memory is host memory either way. The real PC's measure joins fb-wc-1's on part B's list, once a modesetting driver for its card exists.

## Goals kept

| goal | how |
|---|---|
| registers never write-combined | the card's table names the BAR; a guess from the prefetchable bit was found unsafe (virtio, AMD) and dropped; screen64-test checks the virtio GPU |
| fast on real PCs | a mode change's framebuffer mapped as the firmware's is |
| one rule on every architecture | `WRITE_THROUGH` alone is "framebuffer memory" in paging.rs for all four |

## Not done

- Cards without a driver here (VMware SVGA's BAR 1, VirtualBox's BAR 0, Cirrus's BAR 0, Intel's aperture, a Radeon's VRAM): added with their drivers, each checked against its documentation then.
- An NVMe controller's memory buffer (prefetchable) is its driver's to want write-combined or not; nothing asks for that.

## Testing note

- mode64-test, screen64-test, boot64-test, gui64-test, deskbench64-test, aarch64-screen-test, aarch64-test: all passed. The four kernel targets build (x86 with main's one warning).
- See Tests. By hand: `mode 800x600` in the terminal on a PC with QEMU's standard VGA, and the screen is drawn right at the new size.
