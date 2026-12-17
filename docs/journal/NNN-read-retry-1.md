# read-retry-1: a block whose check fails is read again from the medium before its copy

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-17. On `k180-1`. TheTaaJ only. MaK-WSL asked for this in reviewing cache-data-1 (mailbox 326), and I took it (247).*

## Why

`Volume::read_checked` reads a block through a pointer that carries the block's CRC32 (J74). When the check fails, on a volume with copies (version 16) it reads the copy, and j116-mend-1 writes the good bytes back over the block.

The cache (J115, and MaK-WSL's cache-data-1) keeps what it read, including bytes that came back wrong. So a read the device got wrong once, through a cable, a bus or a controller's hiccup, would stay wrong in memory:
- with a copy, the block is mended: written over, although the medium was good;
- without a copy, every later read fails from memory until the cache lets the block go: the file or directory looks lost when it isn't.

## What changed

In `read_checked` (taajfs/src/volume.rs), a check that fails is followed by one more read through `read_medium`, before the copy. J116's scrub already uses `read_medium`:
- the cache forgets its clean copy and reads the device;
- a held write is returned as it is, and fails again, correctly;
- `Sealed` opens the block again from the medium.

Only a block that matches its check is believed. Anything else goes on as before, to the copy or the error. Errors that aren't a check (a device error, a locked volume) are not retried: those are the device's to retry.

What it costs: one more read, only for a block that is already failing.

## Tests

- **New:** `a_block_read_wrong_once_is_read_again_from_the_medium_not_mended`. A test device gives a directory block's bytes wrong at its first read, and the volume is mounted over a cache.
  - With copies and without, the file reads right and nothing is mended.
  - The block on the disk is not written.
  - With the retry taken out, the test fails: the block is mended (1, expected 0).
- The existing mend tests (`a_damaged_metadata_block_is_read_from_its_copy_and_mended` and the scrub's) still pass: damage on the medium still goes to the copy and is mended.
- taajfs: 355 unit tests, sealed 23, slots 15, user_keys 8. fileserver: 203 + 3.
- Boot tests: diskfail64, scrub64 and tfscrypt64 pass. **Not yet run:** smallfiles64 (cut when the machine had to sleep) and aarch64-tfscrypt. Run them before this branch goes into a full test.
