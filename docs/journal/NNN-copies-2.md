# A scrub on TheTaaJ: the file service reads every metadata block with its copy, and mends (copies-2)

*Journal entry #NNN · copies-2, written on TheJat-WSL, 2026-12-10, the night the user asked for every item's next real step. J116, in the `taajfs` lane; stacked on names255-2 (the file protocol's version 2).*

## Why

copies-1 gave TaajFS version 16: a copy of every metadata block, read when the block is bad, and mended by `tfstool fsck --repair` - on the host. Its Not done said what was missing on TheTaaJ itself:
- no disk with copies had been booted;
- there was no scrub: a bad block was read from its copy at every read, and stayed bad until something wrote it again.

A ZFS or Btrfs volume is scrubbed while in use. This entry does that.

## What it is

- **`Volume::scrub_start` and `scrub_step`** (taajfs):
  - The list is every metadata block of the committed tree, its snapshots and the free map, each with the CRC32 its pointer carries. It comes from the walk that builds the free map (`mark_tree`), run on a bitmap of its own while recording two things: every pointer read through (`read_checked`), and every block marked as metadata (`mark_meta`). The attribute block, marked by number and never read in that walk, is recorded from the inode.
  - Only the blocks marked as metadata are on the list. A data block has no copy; what is at its "copy's" place is another block, which a mend would overwrite.
  - A step reads up to `budget` pairs from the medium:
    - both good: nothing to do;
    - one good: the other is written again from it, in place;
    - neither good: counted as lost;
    - no check known (an older version's block, under a parent with none): the two are compared, and if they differ, counted as unknown, with neither written.

    The writes are flushed at the end of the step.
  - **A commit between steps** (another generation): the list is made again from the tree as it is now, and the scrub goes on from the block number it had reached. Blocks freed are no longer on it; blocks written since were written with their copies.
- **`BlockDevice::read_medium`:** what the disk holds, not what a cache remembers. The file service's block cache forgets a clean block and asks the disk; a block held to be written is returned as held.
- **The file protocol's SCRUB, request 100** (version 2):
  - It is answered when the scrub is done, with four u64s: pairs read, mended, lost, unknown.
  - It is refused on a channel for reading (ReadOnly), while another scrub runs (Busy), and on a store or volume without copies (NotSupported).
  - 99 is left for df-1's SPACE (35 under version 1).
- **The request loop** (`common/serve.rs`):
  - keeps SCRUB's answer;
  - takes a step of 32 pairs whenever no request is waiting (its wait gives up at once while a scrub is under way), and after every group of requests, so a busy service still finishes;
  - logs `[fs] scrubbed: ... steps in N ms, the longest M us`.
- **`scrub [PATH]`:** asks and waits up to ten minutes. Its manifest asks only for `files`. Exit 0 if nothing was lost.
- **`scrub64-test`:**
  - A disk made on the host with `tfstool copies`, and two blocks damaged there: d's directory block and kept.txt's inode.
  - On TheTaaJ, `cat d/kept.txt` reads it whole, and `scrub` says "2 mended".
  - On the host afterwards, fsck is clean and each block equals its copy.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the list comes from | The free-map walk, recorded | A walk of its own: a second copy of the knowledge of what is metadata, which a new kind of block (index files, quotas) would have to remember to update |
| What is on the list | Only blocks marked as metadata, plus the map's | Every pointer read in the walk: a data block's "copy" is another block, and a mend would destroy it |
| Steps across commits | The list made again, going on by block number | Stopping the scrub at a commit: under steady writes it would never finish. Keeping the old list: a block freed and given out again would be "mended" with stale bytes |
| Reading | From the medium, past the cache | Through the cache: a block read before the disk went bad would look good |
| When steps run | When idle, and after every group | Only when idle: a service kept busy would never finish. A thread of its own: the store is not shared between threads |
| Who may scrub | The root channel that may change files | Any channel: a scrub writes |
| Unknown checks | Compared, never written | Guessed: either could be the good one |

## Bugs

1. **My test's mistake:** `with_copies` has no directory `e`. The test's late block was chosen again: the highest block on both the old and the new list, past the cursor.
2. **My test's mistake:** the first late block (a new directory) was given block 14, before the cursor. Allocation reuses low numbers, so the test now picks the block from the lists rather than by making one.

No bug was found in the code by the tests; the review points above (data blocks off the list, the cache read past) were designed in before the first run.

## How I checked it

- **taajfs:** 271 host tests, 5 new:
  - the mends: 5 damaged blocks and one damaged copy, 6 mended, none lost or unknown, each equal to its copy, and a second scrub mends nothing;
  - small steps of 3 do what one step does, block for block;
  - commits between steps: a block damaged after the list was made again is mended, and ten untouched files read whole, so no data block was written;
  - a power cut at every write of the mends: the file reads whole, and a later scrub finishes with nothing lost;
  - no copies: NoCopies.
- **fileserver:** 96 host tests, 1 new: a scrub in steps through DiskStore, Busy for a second, NotSupported without copies.
- `make idl-check`.
- **`scrub64-test`** (new, in test64) passed. Blocks 33 (d's directory) and 32 (kept.txt's inode) were damaged on the host; kept.txt read whole; `scrub` said 2 mended; fsck was clean, and each block equal to its copy. The file service logged `[fs] scrubbed: 26 pairs, 2 mended, 0 lost, 0 unknown; 1 steps in 7 ms, the longest 7791 us` (KVM). So a step of up to 32 pairs, 64 reads from the virtio disk, keeps other requests waiting about 8 ms at most. The list's walk is taken when the scrub starts, inside that request.
- **The other boot tests,** from `touched-parts.py`: `boot64-test` and `aarch64-test` passed, each under the lock.

## Not done

- **The longest pause is one step of 32 pairs plus,** after a commit, the walk that makes the list again: one metadata walk, the same as a mount's. A volume with very many files would want that walk in steps too.
- **A scrub is not started on its own:** there is no schedule. `scrub` asks.
- **Data blocks are not read.** A file's data has no copy (copies-1); its checksum is read at every read of the file.
- **J116's row** lives on `spawn-1`, not under this branch: its note ("a scrub on TheTaaJ, entry NNN") waits for a later branch, as J114's and J118's do.
- **If the file service is started again mid-scrub,** the scrub's answer is lost (it is not in the hold, K146): `scrub` reports that it could not be asked, and can be run again.

## Testing note

- `cd taajfs && cargo test scrub`: "5 passed".
- `make scrub64-test`: "scrub64-test passed", after "scrub: d/kept.txt read whole through two damaged blocks; scrub mended both".
- On TheTaaJ, on a disk with copies: `scrub` prints `scrub: N metadata blocks read with their copies; 0 mended, 0 lost, 0 unknown`.
