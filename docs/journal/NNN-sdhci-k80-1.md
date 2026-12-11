# The SD card's ADMA2 at the client's memory (sdhci-k80-1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track E. My own pick from the drivers lane; the coordinator agreed it, and set its limits: 4-byte aligned addresses (8 for 64-bit ADMA), 64 KiB per descriptor, under 4 GiB without 64-bit ADMA - anything else copied, host-tested.*

This branch is on `devices-sd-2` (K220's eMMC, TheKernel 8ed619a), with `iommu-4` merged in (it brings `iommu-2` and `iommu-3`: K27, K80; TheKernel cdd0fa0). The merge had no conflict but the kernel's pointer. So this branch merges after both, in `drivers.md`'s order (after its lines 10-12).

## Why

`iommu-2` (K80's rest) let blk, nvme and ahci give their controllers the clients' memory itself, mapped through the IOMMU (`DMA_MAP`), instead of copying it through a buffer of the driver's. Those three are served by `block_service::serve_queued`. `sdhci` is served by `serve`, the unqueued loop, which had no such path: every READ_MANY and WRITE_MANY was copied through the controller's data buffer, even with an IOMMU there.

The SD controller can be told where the data is: its ADMA2 table lists the data's runs, each by address and length. So the client's mapped memory can go in the table, as the data buffer does now.

## What changed

**`sdhci/src/lib.rs`:**
- `transfer_at(write, block, count, at)`: as `read`/`write`, with the data at `at` in the controller's addresses. It answers None, having done nothing, when ADMA2 cannot be told that address:
  - the controller has no ADMA2 (`Transfer::Pio`: data through the buffer port, which has no address);
  - `adma_reaches(at, bytes)` is false.
- `adma_reaches(address, bytes)`: the limits of this driver's ADMA2, which uses only 32-bit descriptors (`descriptor`, `DMA_ADMA2_32`):
  - the address 4-byte aligned (the specification keeps its low 2 bits 0);
  - the whole run ending at 4 GiB at most;
  - a length that is a multiple of 4 (blocks always are), not 0.

  No 64-bit ADMA here, so no 8-byte case. A run longer than 64 KiB is no limit: `table` already splits it, 64 KiB a descriptor (length 0 meaning 65536).
- `transfer`, `move_data` and `table` take the data's address. The buffer's (`dma.physical + DATA`) is used when none is given, as before. `move_data`'s PIO branch asserts it was given none.

**`user/src/block_service.rs`:**
- The unqueued `Device` trait gains `direct()` and `transfer_at()`, both defaulting to "copy", as `Queued` has `direct()` and `start_at()`.
- `transfer_many` (READ_MANY, WRITE_MANY) tries the direct way first when the device has a handle. It checks the request against the disk (`refused`), maps the client's memory for the device, transfers, and closes the mapping before answering: the kernel flushes the IOMMU on the close, so the device reaches the pages no more when the client hears back. If the driver says None, it copies, as before.
- The mapping is shared with `begin_direct` as `map_direct`:
  - a read into memory lent read-only is refused (BAD_REQUEST), as the copy's writable mapping would be;
  - no IOMMU (NotFound) stops trying for good (`DIRECT_NONE`);
  - any other error copies.

  The once-only line "[block] clients' memory mapped for the device through the IOMMU (K80): no copies" is `direct_works`.

**`user/src/bin/sdhci.rs`:** `Card` has `direct`, set as nvme and ahci set theirs: the device's handle only if its DMA sees the CPUs' caches (`device::coherent`, K164). The driver could not sync the caches for memory that is not its own. `transfer_at` passes the controller's answer on, its errors said as the buffered ones are.

**`kernel/kernel64/scripts/iommu-test.sh`** takes `DISK_ON=sdhci`: QEMU's `sdhci-pci` with an `sd-card` (16 MiB, as `sdhci-test.sh`'s). **`Makefile`:** `iommu64-test` runs it at once with the NVMe boot, on its own 4096-block disk.

## Tests

`sdhci`'s host tests: 22 pass (20 before), two of them new:

- `adma_moves_data_at_a_clients_memory_and_leaves_the_data_buffer_alone`:
  - The sim's memory runs past the driver's `Dma` (`Memory::with_client`, `start_with_client`), so the client's memory is memory the driver does not own.
  - 200 blocks are written from an address that is 4-byte but not 8-byte aligned, and read back. The card holds them; two descriptors are used (64 KiB at the address, then 36 KiB at +64 KiB, the last).
  - The data buffer, filled with 0xEE first, is untouched, and so are the bytes before the address.
  - A data CRC error comes back as `Some(Err)`, and the next transfer works.
- `what_adma_cannot_reach_is_left_to_the_data_buffer`:
  - None for an address off 4-byte edges, for a run past 4 GiB, and for one starting there; nothing is sent to the card.
  - A run ending exactly at 4 GiB is reachable.
  - None for a controller without ADMA2.

Each new test was seen failing:

- with `table` always given the buffer's address, the first fails (the card does not get the client's bytes);
- with `adma_reaches` not checking alignment, the second fails.

`user`: `cargo check` for x86_64 and AArch64. Kernel: `cargo check` for both, with placeholder programs.

## Bugs

None found in this work. Checked, and found sound:

- `transfer_at`'s `count` is never above `blocks_max`: `block_service` allows at most `block::SECTORS_MAX`, and `sdhci`'s DMA memory holds that many (`DATA_MAX`), as it must for the copy.
- The IOMMU's window for a device is below 4 GiB (`dma_map_for(..., 32)`), and the memory object is mapped from its start, page-aligned, so `adma_reaches` refuses nothing a working IOMMU gives. Its checks are for a kernel or a controller that differs.

## Testing note

The night's tests, after this branch is merged (after `devices-sd-2` and `iommu-4`):

- `iommu64-test`, its new SD boot (`build/iommu64.log.sdhci`):
  - `[sdhci] SD host controller 2.00 at ...: card ..., ADMA2`;
  - `[block] clients' memory mapped for the device through the IOMMU (K80): no copies`;
  - `disk check`, `wc long` and the copy written and read back;
  - edu's checks, and no refused DMA but edu's.
- `sdhci64-test`: no IOMMU there, so `serve` copies as before; the SD and eMMC boots pass unchanged.

QEMU's SD controller has ADMA2 and no 64-bit ADMA, so the PIO fallback and the address limits are host-tested only.
