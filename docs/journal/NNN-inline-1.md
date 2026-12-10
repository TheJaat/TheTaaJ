# Small files in their inodes - TaajFS version 19 (inline-1)

*Journal entry #NNN · inline-1, written on TheJat-WSL, 2026-12-10. J115's plan item 3 (smallfiles-1's ranked list), in the `taajfs` lane; on fstools-1.*

## Why

smallfiles-1 measured what a small file costs: its inode and a data block, both written at every commit that touches it, and both read to read it. Most of the data block is empty, and so is most of the inode, whose pointers a small file hardly uses. ext4 keeps such a file's bytes in the inode (inline_data); this does the same for TaajFS.

## What it is

**Version 19** (`VERSION_INLINE`, now `VERSION_NEWEST`), its feature `FEATURE_INLINE` (8) in the features word.

- **How many bytes fit: 4016** (`INLINE_MAX`), measured from the format.
  - A version-8 inode is one block of 4096 bytes. Its header (`INODE8_HEADER`) is 80 bytes: magic, type, size, stamp, time, block count, the 28 bytes of metadata, the link count and depth, the attribute block's pointer.
  - After it come a file's pointers, or a symbolic link's target (`SYMLINK_MAX`, the same 4016).
  - A file kept in its inode needs no pointer, so every byte after the header is its room.
- **The mark:** the inode's depth says `INLINE_DEPTH` (0xFF00). No other inode has a depth past 2. Its block count is 0, and its bytes follow the header, `size` of them.
- **The rule:** on a volume with the feature, every change that leaves a file of at most 4016 bytes stores it in its inode, and one that grows it past writes its bytes out to blocks first.
  - The changes are `write_at`, `put_at`, `truncate` and `touch`.
  - A file moves back in when a cut makes it small.
  - `Volume::write_inline`, `file_blocks_out` and `file_head` do the work.
  - Hidden files (indexes, the names map, quotas) are written by their own code and stay in blocks.
- **The raise, at first use** (`Volume::allow_inline`): version 19 and the feature bit in both slots, two commits with the tree unchanged, before any inline inode is written.
  - It happens inside the first write that would keep a file in its inode (`inline_first_use`), before that write's change, where `set_inline_raise` allows. A power cut leaves the volume as it was, or raised with the write not made.
  - The file service allows it at mount (`DiskStore::mount`), which writes nothing. The host's tool does not, as it never raises a version on its own.
  - Until the raise, files on a volume below 19 are written to blocks exactly as before.
  - A volume only mounted, or read, or behind a read-only channel (which never reaches the store with a write) keeps its version byte for byte. A stick shared with an older build, or an install medium, is not rewritten by being looked at.
  - A file small before the raise stays in its block until it is next written.
- **Old code:** code of version 18 would read an inline file as all holes, because its block count is 0 and its size is not. It never sees one: a volume of 19 is not valid to it.
- **What follows the inode:**
  - Reads come from the inode, and `Volume::file_layout` gives no data blocks.
  - So the free map, the tree's comparison, TRIM and snapshots need nothing new. A snapshot keeps the old inode, and with it the old bytes.
  - Copies of metadata (version 16) copy the inode, bytes and all, and the scrub mends them with it.
  - Metadata, attributes, hard links and the upgrade all write the inode whole.
  - A quota charges an inline file its inode alone (`Inode::charge`).
  - A small file with the compression attribute is kept inline, not compressed; once out, it is compressed as before.
- **check:**
  - An inline file says more bytes than its inode holds: `Kind::Inline`, which repair cuts to the 4016 bytes the inode has.
  - An inline file on a volume without the feature is damage.
  - `fsck` labels the first "inline length".
- **tfstool dump** marks inline files `(inline)`, says the feature, and describes versions 18 and 19.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How many bytes | All 4016 after the header | A small fixed number (ext4 keeps 60 in the inode, more in an extended attribute): TaajFS's inode is a whole block, mostly empty |
| When a file moves in | Every change that leaves it small, a cut too | Never back: a file once big would keep a data block for a few bytes for good |
| Its mark | A depth no other inode has | A bit in the type: every reader of the type would mask it; a new magic: every inode reader would learn it |
| Turning it on | At the first write of a small file, where the file service allows it | At the file service's mount (this branch's first version): a disk only mounted or plugged in would be rewritten, against the house rule that a feature raises the version at first use; tfstool's mkfs only: every volume TheTaaJ has would go without it |
| Quotas | The inode alone | Its length in blocks, as for a file in blocks: a block charged that is not used |
| Compression | Inline first | Compressed and inline: a cluster needs two blocks to save one, so a file of 4016 bytes never would be |
| Hidden files | Left in blocks | Inline too: their own code writes them block by block, and few are small |

## Bugs

1. **A test of mine assumed a data block** (fileserver's quota test, from fstools-1). Evidence: "1 blocks, 1 files" where it asked for at least 2. A file of 3000 bytes is now its inode alone, which is the point. The test now asks for at least 1.
2. **query-test asked for exactly version 14.** Evidence: query64-test, "index make size did not make the disk version 14". Cause: the boot writes small files (logs, crash reports) before `index make size` runs, so the disk is 19 by then. Fix: query-test.sh (TheKernel) accepts 14 or later, as pipe-test and times-test already did for theirs. That check now no longer shows that `mkindex` raised the version: a disk TheTaaJ has written a small file to is 19. The other boot tests ask for "or later".
3. **The first version raised every volume at mount.** The coordinator's review: the house rule is that a feature raises the version at its first use (a long name, copies or quotas asked for), and a disk merely mounted must not be rewritten. Fix: the raise is the first small write's (`set_inline_raise`, `inline_first_use`). Proof: `the_raise_to_19_waits_for_the_first_small_file_and_only_where_allowed` (taajfs) and `a_volume_of_18_mounted_and_read_stays_18_until_a_small_file_is_written` (fileserver): mounted and read, the device's blocks are byte for byte as they were; a read-only channel's write changes nothing; the first small file raises it.
4. **No bug of the code was found by its tests, so I checked that they can fail.** I let files of twice INLINE_MAX be "inline": the move-in-and-out test and the random test both failed at once, on the inode's "overfilled" assertion.

## How I checked it

- `taajfs`: 277 tests, 5 new.
  - **Every operation:** in, out at 4017 bytes, back in by a cut, grown by a cut, written past its end; touch, mode, attributes and a hard link keeping the bytes.
  - **The other features:** snapshots, copies (an inline file read from its inode's copy, and the scrub mending it), quotas, compression and TRIM.
  - **300 random writes, puts and cuts** compared with a plain copy, each checked in its inode exactly when it fits.
  - **A power cut at every write** of the raise to 19 and of files moving in and out.
  - **check and repair** of an inline length past the inode; version 18 refusing the feature.
  - **The every-version check test** now also builds 18 and 19.
- `fileserver`: 103 tests.
- **Coverage:** taajfs 95.0% (floor 95), fileserver 89.0% (floor 88).
- **Measured inside TheTaaJ** with smallfiles-2's harness (`QUICK=1`, KVM, one CPU, 512 MiB, a disk of 256 MiB, 1000 files). "Before" is fstools-1 with smallfiles-2, "after" is inline-1 with smallfiles-2: two local merges, never pushed and deleted afterwards. Three runs each, alternated, on a host other sessions also used. µs per file, the mean, the range in brackets:

  | Size | Step | Before | After |
  |---|---|---|---|
  | 100 B | made | 1529 (1450-1597) | **1285** (1160-1406) |
  | 100 B | looked up | 56 (53-60) | **31** (30-32) |
  | 100 B | read | 147 (137-156) | **66** (63-69) |
  | 100 B | removed | 537 (527-544) | 493 (479-517) |
  | 0 B | made | 765 (649-926) | 757 (634-908) |
  | 0 B | read | 65 (53-89) | 66 (54-84) |
  | 4096 B | made | 1612 (1477-1751) | 1670 (1395-1884) |
  | 4096 B | read | 167 (163-175) | 171 (158-183) |

  - **100 bytes:** a read is 2.2 times faster (the data block's read is gone), and making a file 16% faster (one block less written at its commit).
  - **Empty files** had no data block before either, so they are unchanged.
  - **Files of 4096 bytes** are past the 4016 an inode holds and stay in blocks, so they are within the runs' spread.
  - The harness's "TaajFS's code alone (host)" rows were built from the worktree, which was on "before" for every run, so they are not compared.
- Boot tests, one at a time under the lock: boot64, aarch64 (all `touched-parts` names), query64 (after the fix in Bugs), scrub64 and kill64 all passed.
- The disk boot64-test leaves: version 19, "features: small files in their inodes", 48 files `(inline)` in tfstool's dump (crash reports, the log's `latest`, `swap`), and `fsck` clean.

## Not done

- **Bigger inline files** would need an inode bigger than a block, or the attribute block's room; 4016 bytes covers smallfiles-1's sizes but not files of a whole block.
- **Directories in their inodes:** a small directory is still a block of its own beside its parent's entry.
- **tfstool** cannot turn the feature on: it writes no inline file itself, though it reads them (`dump`, `get`, `fsck`).

## What I learned

- The room was already there: a symbolic link's target had used the same 4016 bytes since version 8. A feature that reuses a layout the code already reads and writes is mostly a matter of finding every place that rebuilds an inode from its blocks.
- A test suite that passes at once proves less than one that fails when the thing it guards is broken. Breaking the limit on purpose showed these tests guard it.

## Testing note

- `cd taajfs && cargo test`: "277 passed". `cd fileserver && cargo test`: "103 passed".
- boot64, aarch64, query64, scrub64, kill64: each "passed".
- And the boot tests that read their disks back on the host: attrs64, live64, times64, pipe64, packages64, fsbench64, trimdisk64, fstools64, longnames64: each "passed".
- After the raise moved to the first small write, run again one at a time under the lock: boot64, aarch64, query64 and those nine, each "passed". boot64's disk after the boot: version 19, 48 files `(inline)`, raised by the small files the boot writes.
