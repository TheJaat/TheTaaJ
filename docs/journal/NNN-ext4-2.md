# An unclean ext4, read through its journal in memory (ext4-2)

*Journal entry #NNN · ext4-2, written on TheJat-WSL, 2026-12-11. ext4-1's biggest Not done, for real use. Based on `fat-case-1` (TheTaaJ 0549bb0d, which has ext4-1); TheKernel `fcac0dc`, unchanged.*

## Why

A Linux disk pulled out without unmounting, the common case for a stick, says `needs_recovery`. Its last changes may be only in its journal (jbd2), not yet written home. ext4-1 refused such a volume, because what its blocks hold is not what was last written, and replaying a journal is writing.

Linux's way does not fit: its read-only mount of an unclean ext4 still replays the journal onto the disk, and `noload` skips the journal (the stale blocks, or no mount at all). A replay kept in memory, as debugfs's journal reading does, both reads the last changes and writes nothing. This entry does the same: the volume is read as the replay would leave it, and nothing is written.

## What it is

**`ext4/src/journal.rs`** (new): jbd2's recovery, reading only.
- **The journal superblock**, v1 and v2:
  - the ring (`s_first`, `s_maxlen`), its start (`s_start`, 0 for "nothing to replay") and first transaction (`s_sequence`);
  - the features (revoke, 64bit, async commit, csum v2, csum v3);
  - with checksums, its own CRC32C, and the seed (the CRC32C of its UUID).
- **Descriptor blocks:**
  - tags of 8, 12, 14 or 16 bytes, as jbd2's `journal_tag_bytes`: 32 or 64-bit block numbers, csum v2's 16-bit and v3's 32-bit data checksums;
  - the 16-byte UUID after a tag without SAME_UUID; LAST_TAG; the block tail's checksum.
- **The escape flag:** a data block whose first word is the journal's magic is kept with it zeroed. The replay puts the magic back.
- **Revoke blocks**, with 4 or 8-byte records, and **commit blocks**, with csum v2/v3's checksum.
- **The three passes,** as jbd2's `do_one_pass`:
  1. *scan* from `s_start`: each block's sequence the next expected, each checksum right, ending in a commit. The first transaction that is not whole ends the journal;
  2. *revoke*: each revoked block with the newest transaction that revoked it;
  3. *replay*: each tagged block into the overlay, unless a transaction as new or newer revoked it. A data block whose checksum fails is not replayed, but the rest are, as in jbd2.

**The overlay:** a `BTreeMap` from block number to bytes, bounded at 64 MiB (`OVERLAY_MOST`; `mount_bounded` takes another bound). A replay that would hold more is refused: "its journal needs replaying and cannot be: its replay would hold more than the overlay may (64 MiB)". Every block read, `read_block_part`, looks in it first, so the file system's code is the same with a replay or without.

**Mounting:** `Ext4::mount` opens the volume as it is on the disk. With `needs_recovery`:
1. it reads the journal's inode (`s_journal_inum`) from the disk as it is, as the kernel does;
2. it replays the journal into the overlay;
3. it opens the volume again through the overlay, because the superblock and group descriptors may be in the replay;
4. only then does it check the root.

`Ext4::replayed()` says how many transactions were replayed. Details:
- **An external journal** (`s_journal_inum` 0) is refused with its UUID: "its journal needs replaying and is on another device (UUID ...), which is not read here".
- **A `journal_dev` volume**, a journal device itself, is refused by name as before.
- **Fast commits** are refused by name.
- **`NeedsRecovery`** is gone. In its place are `Journal(why)` and `ExternalJournal(uuid)`.

**Every number from the disk is checked before use:**
- the ring inside the journal's file, and the start inside the ring;
- the journal's block size equal to the volume's;
- each tagged block inside the volume;
- a revoke block's count inside its block;
- a hole in the journal's file is an error;
- a scan walks at most the ring's length, however the sequence numbers lie.

**Ext4Store** gives the store's `replayed()`. **mnt** says: `[mnt] install.disk's ext4 volume was not unmounted cleanly: its journal (N transactions) replayed in memory, read only`. ext4 is read-only at /mnt anyway.

**ext4tool** has a `replayed` command: the count, or "clean".

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the overlay is | In `Ext4`, looked in by `read_block_part`, which every read goes through | A `Device` wrapping the device (a second type parameter for every user, `Ext4Store` included, for the same effect) |
| The superblock in the replay | Open, replay, open again through the overlay | Patch fields after the replay (the replayed superblock may change counts, flags and features, and the descriptors may change with it) |
| The journal's own inode | Read from the disk as it is | Through the overlay: nothing is there yet, and jbd2 reads it from the disk too |
| A data block whose checksum fails | Not replayed, the rest are (jbd2's choice) | End the replay there (jbd2 does not; e2fsck's replay would then differ) |
| A descriptor or revoke block whose checksum fails | Ends the scan: its transaction is not whole | jbd2's lazy-init allowance for stale blocks in the scan (a detail of journals made without zeroing, and it ends the same place here) |
| The bound | 64 MiB, refused with its reason; `mount_bounded` for another | No bound (a damaged or huge journal could take all of mnt's memory); a bound that drops blocks (it would read wrong) |
| Fast commits | Refused by name | Replayed (their format is per-inode deltas, a replay of its own; mkfs does not turn them on) |
| Commit checksum v1 (COMPAT_CHECKSUM, CRC32 of the data) | Not checked | Checked (an old, optional format; v2/v3 are checked) |
| Test images | debugfs's `jo`/`jw`/`jc` on a real volume: a copy changed by debugfs, its changed blocks written into the first's journal | fuse2fs (not installed); the kernel (needs root and a loop device); a journal made by hand (it would test the reader against my own reading of jbd2) |

## Bugs

1. **The first junk block of the revoke test hid B2's change.** The test put junk into the root inode's block in transaction 2 and revoked it in transaction 3. A revoke also cancels every older copy, so transaction 1's real copy (B1's new root, with one more link) was not replayed either, and e2fsck then found the root's link count 4, not 5. The crate and e2fsck agreed; my test was wrong. Fix: the junk goes on an inode-table block no transaction changes (that of a file left alone, found with `imap`).
2. **The tests raced on one probe volume:** each asked whether debugfs has `jo` by making the same image. Fix: the probe runs once (`OnceLock`).
3. **The block-by-block comparison with e2fsck's replay** counted the journal's own blocks as differences. They are not contiguous at 4 KiB (8-17, 19-33, 67-...). Fix: the journal file's blocks are listed by `debugfs blocks <8>` and left out.

## How I checked it

- **Making unclean volumes:** e2fsprogs 1.47.2's debugfs has `jo [-c] [-v ver]`, `jw [-b blocks] [-r revoke] [-c] file` and `jc`. `jo` sets `needs_recovery`, and `jw -b` writes the listed blocks, their bytes from a host file, as one committed transaction; `jw -r` writes a revoke. Each unclean volume is:
  - **A:** a small volume made by `mkfs.ext4 -d`;
  - **B1:** a copy changed by debugfs: a file rewritten, two written (one starting with the journal's magic), a directory made with a file in it, a link, a file removed;
  - **B2:** B1 changed again: a 60 KB file, a subdirectory, removals;
  - **A's journal**, written by `jo`/`jw`/`jc`: transaction 1, B1's changed blocks; transaction 2, B2's changed blocks plus junk in an inode block no change touches; transaction 3, a revoke of that block.
- `cd ext4 && cargo test`: all pass, 9 volume tests (5 new), over three journals: csum v3 with 64-bit tags at 4 KiB, csum v2 at 1 KiB, and ext3's (no checksums, 32-bit tags). The tests assert each journal's format.
  - `an_unclean_volume_is_read_as_its_journal_replayed_leaves_it`:
    - 3 transactions replayed;
    - the tree, every byte, is B2's;
    - the escaped block reads with its magic;
    - the device is byte for byte as it was;
    - `e2fsck -E journal_only` on a copy, then `e2fsck -fn` clean, reads the same tree;
    - its blocks are B2's except the superblock and the journal's own.
  - `a_revoked_block_is_not_replayed`: the file whose inode block the junk was in reads. The same journal with the revoke record pointed elsewhere (its checksum redone) replays the junk, and that inode fails its checksum.
  - `a_damaged_commit_ends_the_replay_at_the_last_good_transaction`: transaction 2's commit damaged (a checksummed byte, or ext3's magic) gives 1 transaction replayed and B1's tree. e2fsck's replay of the same damaged copy gives the same.
  - `a_replay_bigger_than_the_overlay_may_hold_is_refused`: at a bound of 8 KiB, refused with the reason; at 64 MiB, read.
  - `random_damage_to_a_journal_gives_errors_never_a_panic`: 400 rounds per journal shape, flips and 0xFF bytes in the journal's blocks. No panic; about 390 read (damage ends the replay early) and 7-12 refused per shape.
  - `what_must_be_refused_is_and_says_why`: `needs_recovery` with an empty journal reads with 0 replayed; an external journal gives `ExternalJournal(uuid)`.
- `make ext4check`: 21279 checks as before, plus 141 of three unclean volumes. There, debugfs dumps (`rdump`) a copy that e2fsck has replayed and finds clean, and ext4tool's tree and every file of the unclean volume must match that dump byte for byte. This compares the crate with debugfs, not with itself.
- `cd fileserver && cargo test`: passes (Ext4Store's statuses for the new errors).
- `tools/coverage.py`: ext4 90.1% (floor 87; it was 87.9%), fileserver 88.3% (floor 88).
- `make mnt64-test`'s ext4 step boots a second time, with an unclean volume: one transaction holding a rewritten hello.txt and a new directory. mnt says it replayed it, `ls` and `cat` read what only the journal holds, and the disk is unchanged after.
- Boots, one at a time under the lock, all passed: mnt64 (its unclean boot printed `its journal (1 transaction) replayed in memory, read only`), aarch64-mnt (the same two ext4 boots on AArch64), and touched-parts' boot64 and aarch64. ext4check, the third touched part, is above.

## Not done

- **Fast commits** (`fast_commit`, off by default) are refused, not replayed.
- **Commit checksum v1** (COMPAT_CHECKSUM) is not checked; v2 and v3 are.
- **The orphan list** is not processed. Files deleted while open, which Linux's mount would free, are already unlinked, so they are not seen; only their blocks stay counted as used.
- **An external journal device** is refused. Reading it would need mnt to find a second disk by UUID.

## Testing note

- `cd ext4 && cargo test`: the unclean-volume tests need e2fsprogs 1.43 or later (debugfs's `jo`/`jw`); without, they say so and pass.
- `make ext4check`: the unclean step is skipped with a line if debugfs lacks `jo`.
- `make mnt64-test` (and `aarch64-mnt-test`): the second ext4 boot, "an unclean ext4".
