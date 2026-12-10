# AHCI: 4Kn disks - sectors of 4096 bytes behind the block protocol's 512 (ahci-4kn-1: K9)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `ahci-ncq-log-1`. K9's last piece; the coordinator asked for it before USB hubs. Changes `ahci/` and the `ahci` driver; no kernel change.*

## Why

Until now the driver refused a disk whose logical sectors are not 512 bytes ("its sectors are not 512 bytes", entry 84). 4Kn disks, with sectors of 4096 bytes, are common among big SATA drives. NVMe has served big blocks since K8 (by copying within the slot's buffer); AHCI did not.

## What changed

- **IDENTIFY:** words 117-118 (when word 106 bit 12 says they are there) give `Identity.logical`.
  - Accepted: a power of two from 512 up to `LOGICAL_MAX` (32 KiB). Any other size is refused by name.
  - `Identity.sectors` is now counted in 512-byte sectors whatever the disk's own size, so the block protocol and the driver's range checks did not change.
- **Two of the disk's sectors of scratch at the end of the DMA memory.** The slots get the rest, so with the device table's room for 8, a 4Kn disk runs 7 deep. Too little memory for the scratch is refused (`too little DMA memory for the disk's sectors`), never overrun.
- **Reads: one command, even off the edges.** A read always covers whole disk sectors. A PRD list of up to three entries sends the bytes before the request and after it into the scratch (which nobody reads, so concurrent reads may share it), and the request's own bytes to the start of the slot's buffer. No copying, and a read still goes queued (NCQ).
- **Writes off the edges:** `Disk::write_unaligned`.
  1. It reads the first and the last disk sector into the scratch.
  2. It writes all of them, the bytes around the request from the scratch and the request's own bytes from the slot.
  - It runs start to finish, unqueued, with nothing in flight. First `Disk::finish_all` lets what is in flight end, and the driver keeps those results for `finished` (`Sata::done`).
  - **No command starts between the read and the write.** `start` returns only after the write, and the block service starts nothing meanwhile. Otherwise a queued write to the same disk sector, landing between the read-back and the write, would be lost under the old bytes (the coordinator's check).
  - A queued `begin` of such a write is refused (assert).
  - Writes that start and end on the edges go queued as before. The file system's 4 KiB blocks always do.
- **`send_list`:** one PRD entry per piece (at most `layout::PRDS_MAX`, 8, all the table has room for). `send` and READ LOG EXT use it too.
- **The startup line** says `, 4096-byte sectors` for such a disk, and nothing for 512-byte ones (as before).

## How I checked it

- **ahci host tests: 44 pass** (39 before, five new). The simulator now takes PRD lists and has a logical sector size.
  - `a_4kn_disk_is_counted_in_512_byte_sectors`: the sizes, `sectors_max`, `aligned`, and the refusal when there is too little memory.
  - `a_4kn_disk_reads_whole_sectors_and_hands_back_only_the_request`: reads on and off the edges, unqueued and with NCQ. The commands in the disk's own sectors are checked.
  - `a_4kn_disk_keeps_the_bytes_around_a_write_not_on_its_edges`: a write over an edge, one inside a single disk sector (bytes kept on both sides), and an aligned one, unqueued and with NCQ. Each time the whole disk is compared.
  - `an_unaligned_write_is_never_queued`.
  - `writes_into_one_4kn_sector_one_after_another_lose_nothing`: a queued aligned write to the disk's sector 0 ends first, then two overlapping writes inside it. Every byte is the one written last.
  - The identify test now takes 4096 and refuses 256 bytes, 6000 bytes and 64 KiB.
- `cargo check --release --bin ahci`; devices' 54 tests.
- **Boot tests: for the night.** QEMU's IDE/AHCI disks take only 512-byte logical sectors (`ide-hd` has no `logical_block_size` above 512), so `ahci-test` checks only that nothing changed for them. A 4Kn disk is checked by the host tests until a real one is at hand.

## A torn sector on a power cut

A write off the edges rewrites the disk's whole 4096-byte sector, including the request's neighbours, which nobody asked to write. If the power is cut during it, the disk may keep the whole sector torn, so bytes outside the request can be lost too. A 512-byte disk's sectors are atomic and have no such risk. Two things make this safe:

- **TaajFS never takes this path.** Its blocks are 4 KiB and aligned, so its writes always start and end on the edges and go as before, whole disk sectors and queued.
- **What does take it** is a whole-sector rewrite of the first sector by the installer and partition tools: an MBR or one 512-byte sector at a time. They write before any files are there.

## Bugs

None found in this step.

## Testing note

A 4Kn disk on QEMU's AHCI cannot be made. When one is at hand, check its startup line (`4096-byte sectors`, 7 deep) and that an MBR written at sector 0 (one 512-byte sector: a read-back-and-write) leaves the rest of the disk's first sector as it was.
