# TRIM on TheTaaJ's own disks (trim-2)

*Journal entry #NNN · trim-2, written on TheJat-WSL, 2026-12-10, the night the user asked for every item's next real step. J117's last step, in the `taajfs` lane; stacked on trim-1, with MaK-WSL's `blk-discard-1` merged in.*

## Why

`trim-1` taught TaajFS which blocks may be thrown away, and when. On TheTaaJ that went nowhere: the block protocol had no discard request, so the file service's device kept the default that does nothing. MaK-WSL's `blk-discard-1` added the request (DISCARD, block protocol version 3) and drivers for virtio-blk, NVMe and AHCI. This branch connects the two.

## What it is

- **`taajfs::discard_pieces`** turns blocks into what a disk is asked. It takes the blocks `first..first+count` of a volume starting at sector `offset`, and gives pieces of the disk's own sectors:
  - **rounded inward** to the disk's discard unit, because the rest of a unit may hold live data;
  - **split** at the most sectors one request may name (0: no limit), each piece a whole number of units;
  - **none at all** when a unit is longer than that limit, since no request could be right.
- **`Region`** (`user/src/disk.rs`, the file service's view of its disk):
  - `discards()` asks the driver `discard_info()` the first time only. A disk that cannot be asked takes none.
  - `BlockDevice::discard` sends `Disk::discard` for each piece, one at a time, each answered before the next.
  - An `UNSUPPORTED` answer turns discards off for that disk and returns Ok. The volume is never told: discarding saves space, and no change depends on it.
- **`fs`** asks at mount. A disk that takes discards gets `set_discard(true)` (new on `DiskStore`), and the log says "[fs] the disk takes discards: units of N sectors, up to M a request". On QEMU, virtio-blk says up to 4,194,303 sectors and NVMe has no limit, both in units of one sector.
- **`trimdisk64-test`** (`kernel/kernel64/scripts/trimdisk-test.sh`): the system's own disk with `discard=unmap`, on virtio-blk and then on NVMe.
  - The host puts a 2 MiB file of the text TRIMDISK on it. At the shell: `cp pattern big`, `rm big`, `rm pattern`, then two more commits.
  - On the host afterwards, no block of the image holds TRIMDISK, and at least 9 in 10 of the pattern's blocks are zeros. The run gave 495 of 512 on virtio-blk and 493 on NVMe; the rest were taken again by the commits after. `tfstool fsck` is clean.
- **The merge of `blk-discard-1`** in both repositories. `idl/abi.lock` conflicted: each side had added lines (files' Query to Live, block version 3), and both are kept.

## Why the order holds

The protocol's rule is that no write to a sector may be in flight when it is discarded, and none may be sent before the discard's answer. TaajFS also needs a rule of its own: no tree a crash could come back to may still use a discarded block. Each step of `trim-1`'s schedule gives one part:

1. Commit N frees blocks. They are only noted (`freed`), not discarded, because the other slot's tree, N-1, may still use them, and it is what a torn commit falls back to.
2. Commit N+1 runs `commit_now` to its end. That is a flush, the superblock, and a flush again, with every write before it answered. Only then does `commit_as` discard commit N's blocks that are still free: neither N nor N+1 uses them, and those are the two trees the slots name.
3. The cache's held writes were all written by that last flush, so no write to anything is in flight. `Cache::discard` forgets what it held of those blocks, and `Region::discard` waits for each answer. Only after `commit_as` returns can a later change take one of those blocks and write it, after the discard was answered.

The test `a_discard_comes_after_both_trees_let_go_and_every_write_is_durable` checks this on a device that watches. At every discard it asserts two things: nothing was written since the last flush, and no block of the range is reached by either slot's tree, their free maps, or a snapshot, as `check`'s walk finds them on the disk at that moment. It runs 150 random writes, cuts, held groups, snapshots, deleted snapshots and trims through the block cache. I broke the schedule on purpose, discarding a commit's blocks at that same commit, and the test failed: "block 2 discarded, and the tree of generation 3 reaches it".

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where blocks become sectors | `taajfs::discard_pieces`, tested on the host | Inside `Region`: only a boot could test it |
| A partial discard unit | Kept: rounded inward | Rounded outward: the rest of the unit may be live |
| A limit smaller than a unit | Nothing sent | One unit anyway: the disk would refuse it, every time |
| Asking whether the disk discards | Once, at mount | At each discard: an INFO request per commit |
| UNSUPPORTED | Discards off for that disk, no error | An error: a change would fail over a saving |
| Discards sent | One at a time, each answered | Several in flight: more speed, but the ordering argument would need the answers counted |
| The boot test's disk | The system's own, with `discard=unmap` | A second disk: the file service only uses its own |

## Bugs

1. **A limit below the discard unit sent a whole unit anyway.** I found it while writing the test for `discard_pieces`: the first version made each piece at least one unit, so a disk saying "units of 16, at most 4" would have been sent 16. Fix: such a disk gets nothing. Proof: the case in `discards_are_rounded_inward_and_split`.
2. **A test's undo copied the wrong file.** To show that the ordering test catches a wrong schedule, I changed one line of `volume.rs` and kept a copy to put back. The copy went to `/tmp` (the job directory variable was empty after the restart), and the restore read an older copy of the same name from an earlier session. The check after the restore caught it: the line was missing. The right copy was put back, and the diff against the branch was checked to be only the new test. No commit was ever made from the wrong file.

## How I checked it

- `cargo test` in `taajfs`: 266 passed, 2 new (`discards_are_rounded_inward_and_split`, and the ordering test above, which fails when the schedule is broken).
- `fileserver`: 93 passed.
- `trimdisk64-test` on virtio-blk and on NVMe, as above.
- The boot tests `tools/touched-parts.py origin/trim-1` names, one at a time under the lock: `boot64-test`, `aarch64-test`, `discard64-test` and `trimdisk64-test`.

## Not done

- **AHCI in the boot test.** The drivers take discards there too (`discard64-test`), but the system's disk on a SATA controller was not tried. It is one more case in the script's loop.
- **Discards in flight.** Each is answered before the next is sent. Commits that free many runs wait for each; sending several at once needs the answers counted before the next write.
- **`fstrim` on TheTaaJ.** `Volume::trim` is only reached from tfstool. A request to the file service and a program would give it to TheTaaJ.
- **Which blocks a discard took back.** The host's check counts zeros; TaajFS keeps no count of what was discarded.

## What I learned

- A test of ordering is only worth something if it fails when the order is broken. Breaking the schedule by one line, on purpose, showed this one does.
- A file of the same name from an earlier day is not the copy just made. A temporary file is best named for the moment it is made, or checked before it is put back.

## Testing note

- `cd taajfs && cargo test`: "266 passed".
- `make trimdisk64-test`: "trimdisk: blk: 495 of the pattern's 512 blocks are zeros again, no copy's block left; fsck clean", the same for nvme with 493, then "trimdisk64-test passed".
