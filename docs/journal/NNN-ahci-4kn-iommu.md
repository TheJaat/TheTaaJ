# Track C's 4Kn AHCI with Track E's TRIM and IOMMU (ahci-4kn-iommu)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track E. Asked for by the coordinator: `drivers.md`'s S, the one merge between the lanes that was not mechanical. **The ahci code is Track C's** (`ahci-ports-1` to `ahci-4kn-1`, K9). This branch changes it only where Track E's branches meet it, and the coordinator tells Track C.*

This branch is on Track C's `ahci-4kn-1` (21c3663ba, TheKernel 4dbf68e), and merges in two of Track E's branches:

- `blk-discard-1` (J117: DISCARD, TRIM, Dataset Management);
- `iommu-4`, which brings `iommu-2` and `iommu-3` (K27, K80).

It does not merge `vtd-ir-2` or `amdvi-ir-1`. They change nothing in `ahci`, `nvme`, `blk` or `block_service`, and they merge after this branch as `drivers.md` says.

## Why

Merged by hand at night, in either order, the three stacks would have met in `ahci/src/lib.rs` with no clean resolution:

- `ahci-4kn-1` made a command's data a list of pieces (`send_list`), in the DMA memory's offsets. It also added a scratch buffer around a read that is not on a 4 KiB sector's edges, and a read-modify-write for such a write.
- `iommu-2` (K80) gave `send` the data's address in the HBA's terms, so that `begin_at` can point the HBA at a client's memory mapped through the IOMMU. That memory is not in the driver's DMA memory, so it has no offset there.
- `blk-discard-1` added TRIM and Dataset Management at the places in `ahci` and `nvme` where Track C added LPM, APST and the 4Kn fields.

`ahci-4kn-1` carries Track C's whole power stack, so this branch does too. It takes `ahci-4kn-1`'s place in `devices.md`'s order, never earlier (`drivers.md`, the corrected row).

## What changed

**The kernel** (TheKernel `ahci-4kn-iommu`, 3a2e8fe): `ahci-4kn-1`'s kernel with `blk-discard-1`'s and `iommu-4`'s merged in. One conflict, in `main.rs`: keep `iommu-2`'s `report_iommu(iommu::init(...))`, then K227's `machine::set_loader` and `set_firmware`.

**`ahci/src/lib.rs`:**
- `send_list` takes pieces in the HBA's addresses (`u64`), not in DMA offsets, and checks each with `prd_can_say`. The callers that use the DMA memory convert:
  - `send` (the slot's buffer);
  - `issue_list` (offsets, for `write_unaligned`'s reads);
  - `around` (now returns addresses);
  - the NCQ error log's read.

  The new `issue_pieces` sends pieces already in addresses.
- `begin` and `begin_at` both go through `start_transfer`. The slot remembers where its data is (`issued_at`), so that the resend after a failed queued command (`ahci-ncq-log-1`'s `queue(n)`) goes to the same place: the slot's buffer, or the client's memory.
- `begin_at` takes only a transfer on the disk's own sectors' edges. It asserts this, as well as `prd_can_say`. On a 512-byte disk every transfer is on the edges. Off the edges of a 4Kn disk, the data goes through the slot, where the scratch and `write_unaligned` are (below).
- `discard` on a 4Kn disk trims only the disk's own sectors wholly inside the range, named in those sectors (as `nvme`'s `discard_blocks` does). If no sector is whole, nothing is sent. The block of ranges is still 512 bytes: DATA SET MANAGEMENT counts its data in 512-byte blocks. It settles LPM first and goes through `issue_fis`.
- `Identity` has both sides' fields: `trim`, with `logical`, `hipm`, `dipm`, `sata_capability` and `firmware`.

**`nvme`:** `Controller` has both sides' fields (`dataset_management`, with `vendor`, `apst` and the power states), and both sides' functions and tests. No change of meaning: `blk-discard-1` already discards only whole blocks on a 4 KiB namespace.

**`user/src/bin/ahci.rs`:**
- `Sata` has `done` (ahci-4kn-1) and `direct` (K80).
- `direct` is set for every disk on the controller (`several`, ahci-ports-2): one device, one handle.
- `start_at` says None for a transfer off a 4Kn disk's edges. The service then copies it through the slot, and `start` does the read-modify-write.
- `discard_limits` gives the disk's own sector as the granularity: 8 of 512 bytes on a 4Kn disk.

**`user/src/bin/blk.rs`:** `drivers.md`'s B. DISCARD and ACCESS_PLATFORM are asked for in one expression.

## Can a client write off a 4 KiB disk sector's edges? Yes

The coordinator asked this first: if a client can, refusing such a write would break it. Clients can, and do, write single 512-byte sectors:

- `install` writes the partition table, and the BIOS loader, one sector at a time (`user/src/bin/install.rs` lines 151 and 155, `Disk::write`: one 512-byte sector).
- The shell's sector write (`shell.rs` line 1683).
- `mnt`'s FAT volumes: `fat/src/volume.rs` writes the table's changed sectors and the FSInfo sector one at a time (lines 354 and 368, `write_sectors`), each one volume sector - 512 bytes on most.

So nothing is refused. On a 4Kn disk, such a write goes through the slot. There, `ahci-4kn-1`'s `start` lets what is in flight end, reads the disk sectors the write shares, and writes them whole (`write_unaligned`). Only `begin_at`, the IOMMU's direct path, takes no such write: its caller (`start_at`) sends it the other way.

## Tests

- `ahci`: 50 host tests, 4 of them new:
  - `begin_at_moves_data_at_a_clients_memory`: on a 512-byte disk and on a 4Kn disk, a write and a read straight from and to memory outside the driver's DMA memory, leaving the slot's buffer untouched.
  - `off_a_4kn_disks_edges_a_transfer_goes_through_the_slot`: a 2-sector write at sector 3, its neighbours kept, and read back.
  - `begin_at_refuses_a_transfer_off_a_4kn_disks_edges`.
  - `a_discard_on_a_4kn_disk_trims_only_its_whole_sectors`.
- `nvme`: 34 host tests. `virtio`: 26.
- The kernel library's host tests: 377.
- `cargo check`: the kernel for x86-64 and AArch64; `user` for `x86_64-unknown-none` and `aarch64-unknown-none-softfloat`.
- `idl check`: passes.

No boots today (development only).

## Bugs

1. **Lost DISCARD (found by the trial merge, `drivers.md` B).**
   - Evidence: merging `blk-discard-1` and `iommu-2` with both sides kept writes `let wanted = ...` twice in `blk.rs`, once for each device kind. It compiles.
   - Cause: the second line shadows the first, so virtio-blk would never be asked for DISCARD.
   - Fix: one expression with both features.
   - Proof: read in the merged `blk.rs`; `cargo check` of `user`.
2. **`discard` without the data's address (`drivers.md` C).**
   - Evidence: `blk-discard-1`'s `send(0, &fis, SECTOR, true)` against `iommu-2`'s `send(n, fis, data, bytes, write)`. It does not compile.
   - Fix: `discard` now goes through `issue_fis`, which takes the slot's buffer by itself.
   - Proof: `ahci`'s tests.
3. **A 4Kn TRIM would have trimmed the wrong sectors.**
   - Evidence: `blk-discard-1`'s `discard` named 512-byte sectors in its ranges. On a 4Kn disk the LBAs are the disk's 4 KiB sectors, so a discard of 512-byte sectors 10-29 would have trimmed 4 KiB sectors 10-29: 80 KiB elsewhere on the disk.
   - Fix: only the whole disk sectors inside the range, in the disk's numbers.
   - Proof: `a_discard_on_a_4kn_disk_trims_only_its_whole_sectors`, where the sim zeroes in the disk's units.
4. **A resend would have lost a client's memory.**
   - Evidence: `ahci-ncq-log-1` resends a failed queued command by rebuilding it from `issued[n]` (`queue(n)`), always from the slot's buffer. A `begin_at` transfer resent like that would read or write the slot's stale bytes instead of the client's.
   - Fix: `issued_at[n]`.
   - Proof: Track C's host test `a_begin_at_transfer_sent_again_after_a_queued_error_uses_the_clients_memory`, on `ahci-4kn-iommu-resend` (951d2bb38, stacked on this branch: it merges right after it). It fails when `issued_at` is ignored (its journal, `NNN-ahci-4kn-iommu-resend.md`).

## Testing note

The night's tests, after this branch is merged in `ahci-4kn-1`'s place (`devices.md` line 29):

- `ahci64-test`, `discard64-test` (AHCI's TRIM, the image read back).
- `iommu64-test`: `[block] clients' memory mapped for the device through the IOMMU (K80): no copies` on the AHCI disk.
- `nvme64-test`: APST's lines, and the discard line.

QEMU gives no 4Kn SATA disk, so the 4Kn paths are host-tested only. On a 512-byte disk, every transfer takes `begin_at` when the IOMMU is in use, as before.
