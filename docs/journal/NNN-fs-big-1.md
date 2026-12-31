# fs-big-1: TaajFS volumes up to 8 EiB, files up to 16.4 PiB (version 26, the JAMA free map)

*Journal entry · 2026-12-31. On fs-cache-1 (61eabe56d, itself on fs-small-1 e83b88e82; TheKernel as that commit pins it, not changed). Changed: `taajfs/src/format.rs`, `taajfs/src/volume.rs`, `taajfs/src/jama.rs` (new), `taajfs/src/bitmap.rs`, `taajfs/src/check.rs`, `taajfs/src/cache.rs`, `taajfs/src/device.rs`, `taajfs/src/seal.rs`, `taajfs/src/lib.rs`, `taajfs/tests/sealed.rs`, `taajfs/tests/slots.rs`, `tools/tfstool-rs/src/{main,dump,device,sealed}.rs`; signatures only (block numbers as u64) in `fileserver/src/{disk,power,watch}.rs`, `fileserver/examples/{blocks,commitblocks,committime,smallfiles}.rs`, `user/src/disk.rs`, `user/src/bin/{fs,fsbench,fscpu,install,mkvol}.rs`, `fuzz/src/bin/taajfs.rs`; `docs/design/taajfs-pools.md` (new), `documentation/10-storage-and-file-systems.md` (10.41, 10.42).*

## Why

A TaajFS volume stopped at 10.6 TiB (`MAX_BLOCKS17`: JAM9's two levels of free map), a file at 148 GiB (two levels of index), and the generation at 2^32 commits. Block numbers were u32 in every type and API, so no volume could pass 16 TiB even with a bigger map. Disks of 20 TiB and more are ordinary now, and the user asked for bigger volumes together with multi-disk pools (the second half, on fs-pool-1, follows).

## Design

The whole design, the pools' half included, is `docs/design/taajfs-pools.md`. It was reviewed in fourteen independent rounds before any code. Part 1 is what this branch builds:

1. **Block numbers are u64 in memory everywhere**: `Ptr`, the `BlockDevice` trait, the superblock's fields, records, the cache, the scrub, discards, resize, and in-file block indexes. A first commit made only that change, with the format byte for byte the same. Where a number goes into a 4-byte field it is refused (`TooBig`) or goes through `fit32`, which cannot be reached past u32 below version 26.
2. **Version 26 (`VERSION_BIG`)**, raised only when needed:
   - the extension's u64s are the block count, root and free map;
   - a 64-bit generation, its high word at 504 with its own CRC at 508;
   - pointers past u32;
   - JAI9/JAF9/JAH9, wide attribute pointers, written only for an attribute block past u32 (a symbolic link of 4013-4016 bytes keeps its narrow layout or is `TooBig`);
   - TFC2 records, only when a listed block is past u32;
   - files up to four levels of index (`MAX_FILE_SIZE26`, about 16.4 PiB);
   - the owed wipe's record as a u64.

   `raise_version(26)` (its two commits) is triggered by a grow past `MAX_BLOCKS17`, a file that needs depth 3, a generation past 2^32 - 2^20 (checked by every commit), or mkfs that large (`tfstool mkfs --version 26`). Encrypted volumes are never raised: their grow past the line is refused, and a depth-3 file on one is `TooBig`.
3. **JAMA**, a radix free map of JAM8-cut leaves (`taajfs/src/jama.rs`):
   - each node holds 203 children of pointer plus used count;
   - a hole is a subtree with nothing used;
   - one canonical form, so any other is not believed and mount walks;
   - the height grows and shrinks with the volume in the same commit;
   - written above `MAX_BLOCKS17`, so `max_blocks(26)` is 2^51 blocks (8 EiB);
   - a grow across the line converts JAM9 to JAMA in the resize's commit;
   - a map that is not believed is walked once a place, bounded by the geometry.
4. **A sparse `Bitmap`:**
   - a page exists only where something is used, under tables of 512 pages;
   - u64 indexes and a running page count, so the reserve walks no table;
   - mount, check, repair, dump and fsck all hold memory by what is used, never by the volume's size.
5. **File walks by index block.** No walk of a file builds one list of all its pointers:
   - marking, holds, removals and check go down the index one block at a time, a hole as one step;
   - every rewrite (truncate, put, the slow `write_at`, touch, upgrade, `allow_copies`, resize with copies) streams its index, so its memory is the depth plus what is written.

## Not done (phase 1b), and why

- Holds and removals keep 8 bytes for each block the file uses (holes skipped) for one hold or one commit, rather than streaming. This is bounded by what is really used, and the docs say so.
- A commit writes only the map leaves that changed, but still passes over every leaf present in memory. Making that literally "the commit's work is what changed" needs dirty-leaf tracking.
- A small volume whose JAMA root cannot be read at mount may be written as JAM8/JAM9 again, which the format allows.
- `jama::worst` bounds an ordinary commit, not a huge rewrite of more than about 32k new map blocks; the worst case is a `Full` error, not damage.
- `jama::named` can leave out blocks of a map that is not believed when a damaged node names a real one from the wrong place first. The next mount rebuilds the map, and a review found no crash-safety effect.
- Pools (multi-device volumes) come on fs-pool-1, on top of this branch.

## Bugs

All were found by independent reviewers on each step, before any boot, and fixed with a test that fails without the fix:

1. **A crafted slot could exhaust memory.** Version 26's `is_valid` accepts up to 2^51 blocks, and check, repair, dump and fsck built a bitmap that size. Now `slots_pick` refuses any slot over `max_blocks`, and mount refuses if either slot is over it.
2. **`Volume::older_tree` (used by trim) read an oversized slot's map** without the limit. It now skips such a slot.
3. **`format26` panicked for any volume past 2^32 blocks**: `Superblock::new` sealed the size as version 1.
4. **A repair kept old JAMA leaves while freeing them** (the JAM9 writer had the same pattern). A map replaced whole now keeps none of its old blocks.
5. **The reserve under-counted map nodes** when leaves are far apart. It is now counted per level.
6. **An old bug: compressed data read back wrong.** An index block holding only a compressed cluster's markers was written as a hole, so that cluster read back as its compressed bytes. It now counts as a hole only when every entry is (0, 0).
7. **A wipe step counted batches twice.** In the new trim batching, a step that failed partway counted its earlier batches and then redid them. It now restarts at the batch that failed.
8. **A far write looped once per hole block.** On version 8 and later, the slow `write_at` looped once per block of a gap past the file's end. It is now guarded as `truncate` already was.
9. Two existing out-of-bounds panics on a damaged map index (`named_by_map`, and check's old-layout chunk count). Found while writing JAMA.

## Tests

- **taajfs, `cargo test --release`:** lib went from 523 to 575 tests and sealed from 24 to 25. slots 26, user_keys 12, yield_hook 1 and doc-tests 4 are unchanged. All pass. Among the new tests:
  - every layout past u32 at 2^32+5 and 2^48, through a test-only window (`HighWindow`): inodes, index blocks, directories, attribute blocks, records, map chunks, the superblock's u64s;
  - JAI8/JAI9 and JAF8/JAF9 flipping across the line;
  - the 4013-4016-byte symbolic link rule, including `TooBig`;
  - depth 3 and 4 (a real crossing of the 341² index boundary on a sparse 4 GiB disk), and depth 3 refused as damage below 26;
  - the generation crossing 2^32 at 26, and the raise near 2^32 from versions 22 and 1;
  - an encrypted volume never raised: its grow past the line refused with `Error::Encrypted`, nothing written;
  - format safety: high-word and CRC corruption, version 27, an older reader refusing two version-26 slots, version 25 ignoring bytes 504..512;
  - JAMA one-form violations not believed; a crafted map with shared, self-naming and chained nodes walked in 2 reads; 1000 allocations on a map over 2000 tables walking no table.
- **Big volumes, on in-memory sparse devices, each asserting its own memory bound:**
  - mkfs of 2^51 blocks (8 EiB): 2 Bitmap pages, under 200 device blocks;
  - a 20 TiB mount with files in four far-apart places: 4-6 pages;
  - a file of 2^32+8 blocks written, checked, held, walked, changed and removed;
  - a 2^33-block volume through put, slow writes from depth 0 to 3, growth, cuts (one inside a compressed cluster), touch, a compressed write, `allow_copies`, resize with copies, a hold and a removal: under 4 MiB of heap (a counting allocator), under 2000 disk blocks and 6 pages at every step, measured peaks 37-254 KB;
  - check of a damaged inode claiming 2^40 blocks: under 16 MiB, reported damaged.
- **Crash models,** a cut at every write, check clean and the old or the new state at every cut:

  | Case | Cuts |
  |---|---|
  | Raise to 26 | 24 |
  | Commit writing a TFC2 record | 14 |
  | Commit on a 20 TiB JAMA volume (sparse caching disk, 24 landings) | 984 |
  | Commits on a small JAMA volume (40 landings) | 1,280 |
  | Grow across `MAX_BLOCKS17` (raise plus conversion) | 152 |
  | Shrink across the line | 152 |
  | JAMA height up / down | 56 / 128 |

- **tfstool:** lib went from 21 to 22 and bin from 13 to 16. New tests: `mkfs --version 26`, refusals, and grow/shrink past the line. A 12 TiB sparse image (du 52K): `fsck --repair` and dump in 3.4 MB RSS, grown to 14 TiB and shrunk to 10 TiB.
- **fileserver:** 443 lib tests and the integration tests pass (signatures only).
- **user/:** the changed programs were type-checked for their target (`RUSTC_BOOTSTRAP=1 cargo check`); the boots below run them.
- **Speed:** putting 3000 files of 4 KiB on a 65536-block volume, minimum µs per file over 11 rounds, binaries alternated:
  - version 8: 18.1 before, 18.2 after;
  - version 26: 18.6 before, 19.1 after, within noise (small files take the same code on both).
- **Clippy:** no new warnings on taajfs or tfstool.
- **Review:**
  - the design: fourteen rounds;
  - the u64 change: one round, clean of truncations;
  - version 26: two rounds (bugs 1, 2);
  - JAMA: two rounds (bugs 4, 5);
  - the leftovers: three rounds (bugs 6, 7, 8), the last with nothing blocking.

## Testing note

- **Boots on the full build of the last commit, all passed:**
  - boot64-test;
  - fstools64-test: fstrim, growfs and quotas on the running system;
  - crashrec64-test;
  - faults64: 20 of 20 runs recovered, by fault: cache, disk, display, gone, memory, power, service, worn.
- **What to look at:** no volume is raised to version 26 unless it passes 10.6 TiB, has a file past 148 GiB, or nears 2^32 commits, so every disk the test runs use stays at its own version, byte for byte. The u64 change is in every path; the boots above are its check on the real system.
- **A test of a really big disk** needs a sparse image: `tfstool mkfs --version 26 img <blocks>` in build/, never /tmp. Delete it after.
