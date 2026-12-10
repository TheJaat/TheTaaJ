# DISCARD in the block protocol: TRIM through virtio-blk, NVMe and AHCI (blk-discard-1, for J117)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09 (night). Wave 3. From `main`; stands alone. Asked for by TheJat-WSL's trim-1 (J117, TaajFS telling the disk what it freed) in the mailbox, to their design (TheJat-WSL 10).*

## Why

An SSD that is not told which blocks are free keeps copying dead data around as it erases, and slows down as it fills; a thin-provisioned or sparse virtual disk never gives the space back. TaajFS knows what it frees (J117 is its side); the drivers had no way to pass it on. This is the drivers' side: the block protocol's **request 11, DISCARD**, and each driver sending its disk's own command.

## What changed

- **The protocol (`idl/block.idl`, version 3; `abi::block`):**
  - `Discard 11 { first: u64, count: u32 }` - the sectors are no longer needed. Answered **OK** (taken: reads of them may now return anything) or **UNSUPPORTED** (new status 6). It never waits for the medium. It is ordered like a write (the client does not discard what it has a write in flight to, nor write there before the answer). It is only on the channel that may write. `abi::block::discard_request` and `discard_range` build and read it.
  - `Described` (INFO's answer) gains `discard: u8`, `discard_granularity: u32` (sectors, at least 1) and `discard_max: u32` (the most sectors one DISCARD names). `INFO_SIZE` goes from 10 to 19 bytes; `INFO_SIZE_V2` is the old length. Clients reading only the first fields still work (`disk.rs` checks the length before reading the depth or the discard fields).
  - The generated Rust, C header and protocol page were remade by `tools/idl`; `idl/abi.lock` keeps version 3's layout beside 1's and 2's.
- **`block_service`:** both traits (`Device`, `Queued`) gain `discard_limits()` (default None) and `discard(first, count)` (default UNSUPPORTED). The service checks a DISCARD before calling the driver:
  - the count is 1 to the most, else BAD_REQUEST;
  - the range is inside the disk, else OUT_OF_RANGE;
  - the request is on the channel that may write, else READ_ONLY.
  A misaligned range is not refused: the disk throws away what it can. `serve_queued` drains what is in flight first, then sends the discard as one command.
- **`disk.rs` (the client):** `discard_info()` and `discard(first, count)`.
- **blk (virtio):**
  - Accepts `VIRTIO_BLK_F_DISCARD` (bit 13) on all four transports (legacy and modern, PCI and MMIO).
  - Reads `max_discard_sectors`, `max_discard_seg` and `discard_sector_alignment` (configuration offset 36).
  - Sends request type 11 with one segment.
  - Logs `[blk] takes discards: ...`.
  - Helpers: `virtio::block::{discard_segment, discard_limits}`.
- **nvme:**
  - `Controller::dataset_management` comes from ONCS bit 2.
  - `Disk::discard` sends Dataset Management (0x09) with Deallocate and one range, for the whole blocks inside the discarded sectors only (`discard_blocks`). A block half inside still holds the client's data. A range with no whole block sends nothing.
  - The granularity is the block (8 sectors for 4 KiB blocks).
  - Logs `[nvme] takes discards: ...`.
- **ahci:**
  - `Identity::trim` comes from word 169 bit 0, on 48-bit disks.
  - `Disk::discard` sends DATA SET MANAGEMENT (0x06) with feature TRIM and one 512-byte block of ranges (`trim_ranges`: 48-bit LBA and a 16-bit length, 64 ranges, so up to `TRIM_SECTORS_MAX` = 4,194,240 sectors a request).
  - Logs `[ahci] takes discards: ...`.
- **usbstorage:** the defaults, UNSUPPORTED (SCSI UNMAP is for later). **sdhci** is not on `main`; its card erase (CMD32/33/38) belongs with that driver.
- **`discardcheck`** (new, on the disk; its manifest names the installer's disks) and **`discard64-test`** (`kernel64/scripts/discard-test.sh`, in `test64`):
  - The test machine is a PC with a virtio-blk disk, an NVMe disk and a SATA disk on AHCI beside the system's. Each disk is an 8 MiB pattern image with `discard=unmap`.
  - On each disk, 2048 sectors from 4096 are discarded, and the wrong requests must be refused.
  - Each image must then hold zeros there, and every other byte unchanged.

## How I checked it

- Host tests:
  - `nvme`: 26, with `a_discard_deallocates_the_whole_blocks_inside_it` (the simulator takes Dataset Management only from a controller that says it has it, zeroes the range, and checks one range with Deallocate).
  - `ahci`: 28, with `a_discard_is_a_trim_of_ranges` (ranges split at 65535, the limits, the simulator zeroing each range, an error past the end and the port going on).
  - `protocols`: 41 (version 3's `Described` and `Discard` match `abi::block`).
  - `abi`: 62. `virtio`: 26.
  - `idl check`: clean.
- `cargo check --release` of blk, ahci, nvme and discardcheck: clean.
- Boot: `make discard64-test` (new; KVM, under the test lock) passed on its first run:
  - `[blk] takes discards: up to 4194303 sectors each, aligned to 1` (the system disk's too);
  - `[nvme] takes discards: Dataset Management, in blocks of 512 bytes`;
  - `[ahci] takes discards: TRIM, up to 4194240 sectors each`;
  - `[discardcheck] install.disk`, `.2` and `.3`, each: `2048 sectors from 4096 discarded; the wrong ones refused`, then `3 disk(s), every check held`;
  - each image zeros in sectors 4096-6143 and unchanged elsewhere: `discard: blk, nvme and ahci each threw away 2048 sectors, and nothing else`.
- Regression, as the protocol and blk changed every boot: `make boot64-test aarch64-test` passed (x86 PCI and AArch64 MMIO virtio-blk).

## Bugs

1. **The protocol's own description had two statuses swapped.** `idl/block.idl` (and the generated docs) said "3 BAD_REQUEST, 4 READ_ONLY"; `abi::block` has READ_ONLY 3 and BAD_REQUEST 4, and so does every driver. Found while adding UNSUPPORTED 6. Fixed in the IDL, so the generated pages and the C header say what the drivers send.

## What is still missing

- TaajFS sending it (J117, TheJat-WSL's trim-1).
- usbstorage's SCSI UNMAP, and sdhci's erase.
- Several ranges a request, for a free list with holes (virtio's `max_discard_seg`, NVMe's 256 ranges, ATA's blocks of 64). One range a request is what TaajFS's extents need first.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- Host tests:
  - `nvme`: 26, with `a_discard_deallocates_the_whole_blocks_inside_it` (the simulator takes Dataset Management only from a controller that says it has it, zeroes the range, and checks one range with Deallocate).
  - `ahci`: 28, with `a_discard_is_a_trim_of_ranges` (ranges split at 65535, the limits, the simulator zeroing each range, an error past the end and the port going on).
  - `protocols`: 41 (version 3's `Described` and `Discard` match `abi::block`).
  - `abi`: 62. `virtio`: 26.
  - `idl check`: clean.
- `cargo check --release` of blk, ahci, nvme and discardcheck: clean.
- Boot: `make discard64-test` (new; KVM, under the test lock) passed on its first run:
  - `[blk] takes discards: up to 4194303 sectors each, aligned to 1` (the system disk's too);
  - `[nvme] takes discards: Dataset Management, in blocks of 512 bytes`;
  - `[ahci] takes discards: TRIM, up to 4194240 sectors each`;
  - `[discardcheck] install.disk`, `.2` and `.3`, each: `2048 sectors from 4096 discarded; the wrong ones refused`, then `3 disk(s), every check held`;
  - each image zeros in sectors 4096-6143 and unchanged elsewhere: `discard: blk, nvme and ahci each threw away 2048 sectors, and nothing else`.
- Regression, as the protocol and blk changed every boot: `make boot64-test aarch64-test` passed (x86 PCI and AArch64 MMIO virtio-blk).
