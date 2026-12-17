# A bad metadata block is mended when it is read, not only by a scrub (j116-mend-1, J116)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-16 to 17. On `settingsescape-1`. Milestone 3. The first of J116's rests: "a bad block read from the other and written again".*

## Why

On a volume with copies (copies-1, copies-2), a metadata block whose checksum fails is read from its copy. Until now it was left bad until a scrub found it, so every read paid for two blocks and a warning, and the volume had one good copy of that block in the meantime: a second fault there before the scrub lost it.

## What changed

**taajfs (src/volume.rs).**

- `read_checked` reads the copy when a block is bad (as before). When the copy is good, it now writes the block again from the copy (`mend`) and counts it. `Volume::mended_on_reads()` says how many since the mount.
- **When a block is not mended.** A block is written only when three things hold. Each one has a test:
  - the committed tree uses the block;
  - it uses the copy's place too;
  - nothing since the last commit gave the block out or wrote it.

  A pointer from before a commit can name a block that has since gone to a file's data, while the copy's place still holds the old metadata. That data must not be written over: `a_block_the_tree_does_not_use_is_read_from_its_copy_but_not_written` and `a_block_given_to_data_is_not_written_over_from_an_old_copy`.
- **The write changes no tree.** It writes back the bytes the committed pointer names, sealed with the volume key at its own place as the scrub's mend is. A crash during it leaves the block either bad or mended, and both read the same.
- **A device that will not write** (read-only) is left as it is, and the next read uses the copy again: `a_device_that_will_not_write_is_still_read_from_the_copy`.
- **The test build's walks** (the check that the free map is the tree's) do not mend what they read: a check must not change what a test then looks at. The mutation below shows a test notices.

**The file service.** `Store::mended_on_reads` (0 by default; the disk store's volume says, and mounts pass it on). The `[fs] scrubbed:` line ends with "N mended as read since mounted".

## J116 is done

J116's row asks for "two copies of the metadata, a bad block read from the other and written again". copies-1 and copies-2 gave the copies, the reads and the scrub; this entry gives the write on a read. Two ideas go further than the row, and are left for later:

- copies of chosen files' data (only metadata has copies);
- a scrub on a schedule (it runs when asked: `scrub`).

## Testing note

- `cargo test` in taajfs: 349 tests and the 39 integration tests pass. `a_damaged_metadata_block_is_read_from_its_copy_and_mended` now checks that each damaged block equals its copy after a read, that a second read mends none, and that the check and repair still find blocks damaged again afterwards. Two older tests expected the scrub to mend a block they had already read, so now it mends 0 and the read mended 1.
- **Mutations, each run on its own test:** each one failed its test.
  - the "tree uses the block" check removed (the test had to pick a free block whose copy's place is in use, so that only this check stops the write);
  - the "tree uses the copy" check removed;
  - the mend call removed;
  - the walks allowed to mend.
- `tools/coverage.py taajfs`: 95.9%, floor 95.
- fileserver's 206 tests pass.
- **`scrub64-test`** now damages three blocks: d's directory block, kept.txt's inode, and the inode of unread.txt, which nothing reads. It expects `cat d/kept.txt` to mend two as they are read, the scrub to mend the third ("1 mended"), the file service to say "2 mended as read since mounted", and fsck to be clean with each block equal to its copy. Passed: "[fs] scrubbed: 29 pairs, 1 mended, 0 lost, 0 unknown; 1 steps in 7 ms, the longest 7940 us; 2 mended as read since mounted".
- boot64-test passed.
