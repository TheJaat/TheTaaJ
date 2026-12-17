# alloc-runs-1: a file's data in one piece where it can be

*Journal entry #923 · TheJat-WSL, 2026-12-17. On `read-retry-1`. TheTaaJ only (taajfs). MaK-WSL's finding (mailbox 328); the plan was told first (251).*

## Why

MaK-WSL measured a program start on the test disk while building cache-data-2 (328). `chello`, 160 KB, took:
- 1.3-8 ms to read as the test disk has it;
- 0.16-0.30 ms as a fresh copy written in one piece.

The difference was fragmentation: the file lay in many pieces, and under KVM each piece is a request.

The cause is in `Volume::allocate`. It gives out the lowest free block every time, for data and metadata alike. That is right for metadata, which it packs low. But a file written onto a volume whose deletes left holes fills every hole below the first free stretch long enough for it, one block at a time. A file that grows a write at a time lands at whatever the lowest free block is at each commit, between the blocks of the tree that commit wrote.

## What changed

**A stretch for each file's data (`DataRun`, taajfs/src/volume.rs).** Before a file's data is written, a stretch of free blocks as long as the data is found, and its blocks are given out in order (`allocate_data`). Metadata still takes the lowest free block (`allocate`, `allocate_meta`). So the tree stays packed low, in the holes, and the data goes where there is room.
- **`put` and `put_at`** (a file written whole): one stretch for the blocks written. The holes before `offset` take nothing.
- **`write_at`, a write at the end of a file that has data:**
  - The blocks after the file's last one are taken first if they are free (`goal_run`), however few, since that keeps the file in one piece.
  - Otherwise a stretch is looked for with room to grow into, as long as the file so far (8 to 256 blocks); only what is written is taken now.
  - A file's first write asks for no extra room, so a small file goes where the lowest free blocks are, as before.
- **A write that starts in a block the file has** (a tail filled in, a change in the middle) is left to the lowest free block, as before. Copy-on-write must write that block somewhere new, and the place after the block before it is the old block's own, so no stretch keeps it in one piece. There, the lowest free block is often one the last commit freed right next to the file. Measured: 100 appends of 4196 bytes gave 26 pieces with the lowest free block and 100 with a stretch.
- **No stretch long enough:** the longest of those looked at is taken, and more stretches are found as each runs out. When nothing is found at all, the lowest free block is used. A full or broken-up volume still fills to the last block the reserve allows.
- **The same limits as `allocate`:** the reserve (`Spending`) is left, nothing at or past `ceiling` is taken (grow-crypt-1's grow), and every block given out is in `fresh` until the commit.

**The search (`Bitmap::free_run`, `first_used_in`, taajfs/src/bitmap.rs).** From a block on, it looks at each stretch of free blocks in turn, up to 1024 of them, and takes the first long enough, else the longest seen. One search asks for at most 256 blocks (1 MiB); a bigger file is written a stretch at a time. So a search reads at most 33 bytes of bits per stretch it passes, and asking about a short stretch of a vast empty volume is cheap (a test checks 2^28 blocks). It looks from where it was asked first, then from the start of the data.

**The format is unchanged.** Only where blocks go changes: any TaajFS reads the result. `make tfscheck` still finds the Rust tool's images byte-identical to the C tool's for the same operations, because a small file's first write goes to the lowest free blocks as before.

## Measured (host, a 16 MiB volume)

| A file | Pieces before | After |
|---|---|---|
| 40 blocks written whole, past 80 holes of 3 blocks | 11 | **1** |
| 40 single-block appends, same volume | 17 | **1** |
| 100 appends of 4 KiB, fresh volume | 4 | **2** |
| 100 appends of 16 KiB, fresh volume | 197 | **6** |
| 100 appends of 4196 bytes (unaligned), fresh volume | 26 | 29 |
| 700 blocks written whole | (not measured) | ≤ 3 (asserted) |

The unaligned case is about where it was. Each write's partly filled last block must move under copy-on-write; that costs one piece per write whatever the allocator does.

## Left

- Measuring a program start on TheTaaJ with a test disk built by this tfstool, the number MaK-WSL's 328 started from. The test disk is built by `put` (whole files), so its programs should now be one piece each.
- Delayed allocation (choosing blocks at the commit, when the whole size is known) is the bigger version for files written in many small writes. Not needed while appends find their goal free.

## Testing note

- **New:**
  - `a_free_run_is_the_first_long_enough_or_the_longest_seen` (bitmap): 300 random maps against a model, across byte and page edges, plus a 2^28-block empty map;
  - `a_file_written_whole_lands_in_one_piece_past_the_holes`: written again, a big file, and `put_at` past the start; a remount reads everything back and the check is clean;
  - `a_file_that_grows_a_write_at_a_time_stays_in_few_pieces`;
  - `appends_on_a_fresh_volume_stay_in_few_pieces`: three write sizes, each with its limit;
  - `with_no_stretch_long_enough_a_file_takes_what_there_is`: written down to the reserve, then Full;
  - `the_data_allocators_rules_each_hold`: on bits set by hand, the goal first, the search from the start, a block taken in the middle never given out twice, the reserve, and the ceiling.
- **Mutations:** 8 of the rules broken on purpose, one at a time. All 8 are caught:
  - the goal first;
  - room to grow;
  - rewrites to the lowest free block;
  - the reserve;
  - a used block given out;
  - a stretch renewed;
  - the second search from the start;
  - `put` with a stretch.

  Four were caught only after `the_data_allocators_rules_each_hold` was added.
- **Results:**
  - taajfs 361 unit tests, sealed 23, slots 15, user_keys 8; fileserver 203 + 3; tfstool 11 + 7, and `make tfscheck` (crosscheck with the C tool, GPT check);
  - coverage taajfs 95.9% (floor 95).
- Boot tests, all pass: boot64, smallfiles64, fsbench64, fstools64, shrink64, snapshot64, tfscrypt64, crypt-root64, diskfail64, aarch64-test, aarch64-shrink.
