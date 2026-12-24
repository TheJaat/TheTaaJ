# fs-mount-mem-1: fs's cache stops growing while memory is short, not only once fs has heard of it

*Journal entry · TheJat-WSL, 2026-12-24. TheTaaJ: `taajfs/src/cache.rs` (`Cache::with_room`), `user/src/bin/fs.rs` (`room`, `CACHE_LEAST`).*

## Why

r2-test-1's hole B (swap64-test, about 1 run in 25): fs is killed while `swapcheck 160` swaps, init starts it again, and the new fs went from 507 frames to 1574 in 5 ticks, at most 1720. A program swapping leaves a new fs only the room between reclaim's aim and the kernel's reserve, 1660 frames on 192 MiB. When fs reaches the reserve it waits for memory, swapd waits on fs, and memd ends swapcheck. MaK asked whether fs's mount-time memory can be shrunk. r2-test-1 had ruled out the cache, since holding it down at fs's first look did not move the lowest free frames.

Measured on the host: the mount is not where the memory goes. What does take it is the block cache filling with swapd's first writes, in the ticks before fs's serve loop runs its first look.

## What changed

**Measured first.** A host program mounted a copy of a swap64 test disk (131072 blocks, `var/swap` 161 MiB) through `taajfs::Cache` with a counting allocator. It then did what swapd does after a restart: writes of 64 pages (`write_at` on `var/swap`) and 4 KiB reads.

| Step | Cache blocks (1 frame each) | Heap |
|---|---|---|
| `Volume::mount` and DiskStore's settings | 13 (13 device reads) | 4 frames live, 12 at the peak |
| Each MiB swapd writes, 64 pages read | +350 to +430 (256 of them the data written, the rest new metadata) | +7 frames live (the cache's maps) |
| Each 256 KiB write, while it runs | | about 1 MB more at its peak (240 frames): the whole file's block list, built three times (`file_layout8` in `file_blocks`, `write_inode8_as`, `subtree_blocks` in `write_free_map`), 8 bytes for each of the file's 41216 blocks |
| fs's image (for comparison) | | 1.32 MiB text, 69 KiB read-only, 13 KiB data: about 360 frames of the 507 before the mount |

So 3 MiB from swapd is about 1100 cache frames, which matches the trace's 507 -> 1574. The cache may grow to a quarter of fs's limit (about 10000 blocks on 192 MiB). It gives memory back only from the serve loop (`CacheKeep`), once the pressure thread has woken it. By then fs is waiting in a page fault for one of its own cache pages.

**`Cache::with_room(floor, room)`** (taajfs): past `floor` blocks, the cache asks `room()` before it adds a block. If there is no room, it makes room as it does at its limit: data first, then the oldest clean metadata. When every block is held to be written, it writes them early, as a full cache always has. So it reuses a page it already has. It asks once every 8 blocks added (ROOM_EVERY), not for each one. Without the hook nothing changes: `may_grow` is the old `blocks.len() < limit`.

**fs** gives both of its caches (plain and unlocked) `with_room(CACHE_LEAST, room)`. `room` is "the memory-pressure handle is not ready": the signal `CacheKeep` already gives the cache back on, ready while free frames are under twice the reserve. CACHE_LEAST is 256 blocks (1 MiB), the least `cache_blocks` gives and the serve loop's CACHE_FLOOR. Neither memd's aim nor the pressure level changes.

Saving, in hole B's case: the cache stops growing as free frames cross twice the reserve (2808 on 192 MiB), not at the reserve (1404). That leaves the about 1400 frames between the two for fs's other needs, about 250-300 at the peak of a write. At the measured 400 frames a MiB, the trace's 1100 cache frames would have stopped at whatever was free above 2808. When memory is not short nothing changes, except one poll every 8 blocks the cache adds (a few hundred in a whole boot).

## Bugs

1. **A restarted fs could take the machine's last frames for its cache before it could hear memory was short** (r2-test-1's hole B). Cause: the cache grows by a page for every block written or read (swapd's writes: about 400 a MiB). fs gives pages back only in its serve loop, after its pressure thread wakes it. The new fs starts unlimited, and memory was not short at its start, because the dead fs's frames had just been freed. Within two ticks swapcheck had taken them, and fs's next cache pages took the rest down to the reserve. Fix: the cache asks before it grows (above). Proof: host tests (below); a swap64 boot is left for the test machine.

## Tests

- `cargo test` in taajfs: 414 + 24 + 22 + 8 passed. Four new tests:
  - `with_no_room_the_cache_stays_at_its_floor_and_keeps_every_block_right`: 300 writes and reads, some flushed, through a cache of 64 whose machine has no room past 6. The cache stays at 6 blocks and 6 arena slots, every read gives the last bytes written, every block reaches the device, and runs read are not kept past the floor.
  - `room_is_asked_only_past_the_floor_and_the_cache_grows_again_when_there_is_some`: no asks under the floor and one every 8 blocks past it. With no room, at most 8 more blocks. With room again, it grows again.
  - `with_no_room_and_every_block_held_to_be_written_they_are_written_to_make_room`: 20 held writes over a floor of 4, written early and all on the device after the flush.
  - `a_volume_over_a_cache_with_no_room_reads_back_every_file`: a volume over such a cache with 24 copy-on-write writes of 64 blocks over a file (as swapd's). The file reads back right, the cache stays at its floor of 64, and `check::check` finds no problem.
- fs built for x86_64 (`cargo build --release --bin fs` in user/): no warnings.
- The host measurement again with a cache that has no room past 256: 12 MiB of swapd's writes and 768 reads leave 256 cache blocks (4953 without). Device reads go from 2566 to 8923, the cost while memory is short. The old fs's floor while held down cost the same.
- No boot (none was run for this branch): swap64-test, and a run of hole B's case, are for the test machine.

## What is still missing

- **The write path's whole-file block lists** (about 240 frames at the peak of each write to a 161 MiB file). They grow with the file: at swapd's FILE_MAX of 1 GiB, about 2 MiB each and three of them, near 1500 frames at a write's peak. Building only the changed range's pointers in `file_blocks`, `write_inode8_as` and `subtree_blocks` would save almost all of it. That is a change to the volume's layout code, so it gets its own item with its own tests.
- **Written file data stays in the cache as metadata** (`Kind::Meta`) after its write-back. It competes with the directories and inodes, and when memory is not short it fills the cache. Moving it to the data share's probation after write-back would keep read-after-write fast and protect the metadata. That changes the cache's policy, so it gets measured on its own (cargo64's incremental build) first.
- fs's image is about 360 of the 507 frames before the mount. Out of scope here.
- A swap64-test boot of this branch, and hole B's case run many times (r2-test-1's injection), on the test machine.

## Testing note

Automated: `make swap64-test`, `make heapswap64-test`; host: `cargo test` in taajfs.

| Type | You should see |
|---|---|
| `swapcheck 160 &`, then while it runs `service kill fs` | `[init] fs ended with code -1001 - restarting it`, `[fs] ready: ...`, then `swapcheck: 160 MiB of swap memory: 40960 pages written and read back in N ticks; every page as written`, and no `killed: out of memory` |
