# Writing ext4 through its journal (ext4-3)

*Journal entry #NNN · ext4-3, written on TheJat-WSL, 2026-12-12. The coordinator's ext4 writing, all four items. Based on `ntfs-4` (TheTaaJ 92c18632, which has ext4-2); TheKernel `fcac0dc`, unchanged.*

## Why

ext4-1 read ext4 and ext4-2 read an unclean one through its journal, but nothing was written: a Linux disk plugged in was read only. ext4 is what Linux disks and sticks carry, so this branch writes it. The rule is Linux's own in data=ordered mode: every metadata change goes through jbd2, and a file's data is on the disk before the commit that points at it. Then a cut at any write leaves a volume that Linux's mount, e2fsck and ext4-2's replay all bring to the change whole or not at all.

## What it is

**One transaction (`ext4/src/write.rs`):** a change is made in memory first. Every metadata block it touches (bitmaps, group descriptors, the superblock, inode table blocks, extent tree nodes, directory blocks) is read, changed, its checksum set, and kept in `pending`, which every read looks in first. Then `commit`:
1. the files' new bytes, already written to blocks no committed metadata points at (or a file's own blocks, in place), are flushed;
2. the transaction goes into the journal's ring from its first block: descriptor blocks with their tags, the metadata blocks (escaped where they begin with jbd2's magic), flushed. The volume is marked needs_recovery (written straight to the superblock, as Linux does) and the journal superblock's start set, flushed. Then the commit block, flushed;
3. checkpoint: each block written home, flushed;
4. the journal emptied (start 0, sequence one on), flushed; needs_recovery cleared, flushed.

The journal is empty again after every transaction, so no revoke records are needed. Blocks freed by a transaction aren't given out again in the same one (`freed_now`): until it is committed they are still their old file's.

**Writing the journal (`ext4/src/journal.rs`, `lay_out`):** descriptor blocks hold as many tags as fit: v3's 16-byte tags with a crc32c of each block when the journal has checksum v3, else the classic tags (8 or 12 bytes, 64-bit if the journal is), with a 16-bit checksum under checksum v2. The first tag carries the UUID, the rest SAME_UUID, the last LAST_TAG; a descriptor's tail checksum is set with v2/v3. The commit block carries its crc32c and the time. A transaction bigger than the ring is refused before anything is written.

**What is written:**
- **Allocation:** blocks from a goal (after the file's last block, else its group's start), as few runs as can be, round the volume. A group whose block bitmap was never set up (BLOCK_UNINIT) gets one made as Linux's `ext4_init_block_bitmap` makes it; INODE_UNINIT likewise. Each bitmap's checksum, each descriptor's (crc32c with metadata_csum, crc16 with gdt_csum), the free counts in the descriptors and the superblock are set. An inode is the lowest free one from the parent's group on; the group's unused-inode count falls if it was past it.
- **Files' bytes (`change.rs`):** written in place where the file has blocks; new blocks for holes and past the end; an unwritten extent's block written whole and split out as a written one. Grown or cut (`truncate`): blocks past the end freed, the last block's bytes past the end zeroed. The cut's zeroing goes through the journal (inside the old length, so a cut must not show zeros there), the growth's straight to the disk (past the committed end, where nothing reads it).
- **Extent trees (`extent.rs`):** a file's whole tree is read into a list, the list changed, and written back as a tree: in the inode's 60 bytes if four extents or fewer, else in node blocks, as many levels as it takes (the old nodes used again, more taken, the rest freed), each node's tail checksum set.
- **Names (`names.rs`):** `create`, `make_directory`, `unlink`, `remove_directory`, `rename`, `link`.
  - A **linear directory** takes a name in the first block with room, else a block more at its end.
  - A **hashed directory** takes it in the leaf its hash leads to. With no room, the leaf is split as Linux's `do_split` does: its entries sorted by hash, the upper half (by bytes) moved to a new block at the directory's end, an index entry for it put after the old leaf's, the low bit set if the split falls inside a run of one hash. An index block with no room for that entry is not split (NotWritten).
  - A **name taken out** is folded into the entry before it in its block, or, first in its block, its inode set 0, as Linux does.
  - A **file's last name gone**, its blocks, tree nodes and inode are freed and its deletion time set.
  - **rename** removes what is there first, as POSIX says (a file over a file, a directory over an empty directory), refuses a directory into itself, and moves a directory's `..` and both parents' link counts. All of it is one transaction.
- **Which volumes are written** (`read_only_because`): a clean ext4 one with a journal that is empty, whose every feature this crate writes: extents, 64bit, flex_bg, metadata_csum (and its seed), gdt_csum, dir_index and large_dir, huge_file, dir_nlink, extra_isize, sparse_super, large_file, filetype and meta_bg (but see Design decisions). Any other is read only and says why: no journal, ext3's (no extents), inline_data, encryption, casefold, bigalloc, quota, project, verity, mmp, ea_inode, orphans to finish, journal on another device, fast or async commit in the journal, not cleanly unmounted (replayed in memory, or just marked), errors, a disk that can't be written, 64 KiB blocks. A single file still mapped by ext3's indirect blocks on an ext4 volume is NotWritten, the volume written.

**The file service (`fileserver/src/ext4.rs`):** `Ext4Store::mount(device, write)`. A written volume takes write, truncate, touch, make_directory, remove, rename and link (J109's hard links, which the store had refused), each one transaction, on the disk when it is answered. `read_only_because` and `set_clock` as NtfsStore's.

**mnt (`user/src/bin/mnt.rs`):** the ext4 device writes and flushes (sectors read first where a write doesn't cover them whole, as NTFS's). An ext4 volume is mounted to be written unless the disk or the crate says otherwise; then the ready line ends ", read only" and the next says why: `[mnt] install.disk's ext4 volume is read only: it was not unmounted cleanly: ...`.

**The boot (`tools/mnt-ext4-test.sh`):** the first boot now writes made.txt, writes and removes gone.txt, adds a name to the hashed directory `many` and removes another, makes newdir, moves made.txt into it, renames big.txt, makes and removes empty. Then on the host, e2fsck -fn finds the partition clean and debugfs reads every change. The second boot (the unclean volume) also types a write, refused, and mnt says why it is read only.

**Linux's disks as made today.** The coordinator asked whether mkfs.ext4's real defaults are written. They are: this host's e2fsprogs 1.47.2 makes `has_journal ext_attr resize_inode dir_index orphan_file filetype extent 64bit flex_bg metadata_csum_seed sparse_super large_file huge_file dir_nlink extra_isize metadata_csum`, 4 KiB blocks, 256-byte inodes, and every test's "default" volume is exactly that (plain `mkfs.ext4`, no options). Per feature:

| Feature | Kind | Written? |
|---|---|---|
| has_journal | compat | Required: every change goes through it |
| ext_attr | compat | Yes (attributes in the inode kept as they are; a file with an attribute block is not removed) |
| resize_inode | compat | Yes: its reserved descriptor blocks counted when a never-used group's block bitmap is made; nothing here resizes |
| dir_index | compat | Yes: hashed directories written, leaves split, dx tail checksums |
| orphan_file | compat | Yes: left untouched (nothing here keeps an orphan); a volume with orphan_present set is refused |
| filetype, extent, 64bit, flex_bg | incompat | Yes (64-bit descriptors and block numbers, the high halves of every count) |
| metadata_csum_seed | incompat | Yes: the seed from the superblock |
| sparse_super, large_file, huge_file, dir_nlink, extra_isize | ro_compat | Yes (huge_file: a file flagged HUGE_FILE is not written, the volume is) |
| metadata_csum | ro_compat | Yes: superblock, group descriptor, block and inode bitmap, inode, extent node tail, directory leaf tail and dx tail checksums |
| journal_checksum_v3, journal_64bit | journal | Yes, when the journal has them (Linux's mount turns v3 on with metadata_csum; mkfs leaves it off) |

The tests print `dumpe2fs -h` for every volume they make (`cargo test -- --nocapture`), and for "default" and "csum-64bit" (`-b 4096 -O metadata_csum,64bit`, asked for explicitly) assert the features above and 4 KiB blocks, so a host whose mkfs.ext4 makes something else says so.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Metadata | Through jbd2, one transaction a change, as data=ordered | Writing in place in a careful order (ntfs-2's way): ext4 has a journal that Linux will replay, and the coordinator's rule is to use it |
| Data | Written before the commit, straight to its blocks | Journaled data (data=journal: twice the writes); after the commit (data=writeback: a cut could show old blocks' bytes in a file) |
| When the journal is emptied | After every transaction, checkpointed at once | Keeping transactions in the ring for later checkpoints (Linux's way): needs revoke records for blocks freed and reused, and a ring that wraps; one transaction at a time needs neither |
| needs_recovery | Set on the disk's superblock before the journal's start, cleared after it is emptied; the superblock copy in the transaction keeps it set | Through the journal only: a cut after the commit then leaves a volume Linux may mount without replaying |
| Blocks freed and taken in one transaction | Not taken again (`freed_now`) | Taking them: a file's new bytes would be written over blocks the committed metadata still gives the old file, before the commit |
| An extent tree changed | Read whole, rebuilt whole, old node blocks used again | Linux's insert and split of single entries: more code, and a rebuilt tree is as valid; files of thousands of extents rewrite more nodes than they need |
| Directories made | Linear, as Linux makes a small one; a linear one grows by blocks and is never indexed here | Indexing a linear directory past one block (Linux's `make_indexed_dir`): not needed for a valid volume, e2fsck -D does it |
| A hashed directory's full index block | Refused (NotWritten) | Splitting index blocks or adding a level: with 4 KiB blocks the root alone leads to 508 leaves, tens of thousands of names; left for later |
| A file's last name gone | Freed at once | Linux's orphan list (for files still open): nothing here keeps a file open past its name |
| Removing a file with an extended attributes block | Refused | Lowering its reference count and freeing it at 0: not needed by anything here yet |
| Deletion time with no clock | The volume's last write time (s_wtime), at least past the inode count | 1 or the inode's change time (Bug 2) |
| Owner of what is made | 0:0, modes 0644 and 0755 | The parent's (the file service has no users yet) |
| meta_bg | Read, but a never-used group's block bitmap on it is refused | Making that bitmap (meta_bg moves the descriptors; mkfs.ext4 doesn't use it by default) |

## Bugs

1. **debugfs listed names the test then couldn't find.** `ls -p` lists empty entries (inode 0) too, which this crate leaves when it removes the first name in a block, as Linux does. The test's tree reader took them for names and asked debugfs to `stat <0>`. Fix: the reader skips inode 0.
2. **e2fsck called removed inodes an orphan list.** With no clock, a removed inode's deletion time was its change time or 1. e2fsck reads a small deletion time on a free inode as the next link of an orphan list ("Inodes that were part of a corrupted orphan linked list found"). Fix: with no clock, the deletion time is the volume's last write time, and never below the inode count. Files made with no clock take that time too, rather than 1970.
3. **The cut test of a leaf split counted three transactions as one.** It made three names, so a cut between two of them left a state that was neither before nor after. Fix: the test finds the one name that splits the leaf and makes the change just that name.

## How I checked it

- **`cd ext4 && cargo test`:** all pass.
  - **`tests/writes.rs`:**
    - `files_are_written_in_place_grown_and_cut`: on mkfs.ext4's default volume, one asked for with `-b 4096 -O metadata_csum,64bit`, 1 KiB blocks, no metadata_csum, and 32-bit without metadata_csum: in place within a block and across blocks, appended, past a gap, into a hole, cut within a block, cut to nothing, grown with a hole, written past the old end. Then a file of 400 extents (debugfs `ex` shows two levels of nodes with 1 KiB blocks, one with 4 KiB), cut back to one block. e2fsck -fn clean, debugfs `dump` byte for byte, ours mounted again the same.
    - `a_cut_at_any_write_of_a_file_change_leaves_it_whole_or_not_at_all`: appended, cut within a block, written in place, a fifth extent (a node block), on the default volume, the explicit metadata_csum,64bit one, 1 KiB blocks, and the default one with the journal with checksum v3 (`jo -c`). Cut after every write: ext4-2's replay and e2fsck -fy's each hold every file as before or as after, and e2fsck -fn is clean after.
    - `volumes_not_written_say_why`: no journal, inline_data, bigalloc, unclean, the disk read-only, ext3, each with its reason; a write and a truncate get ReadOnly.
  - **`tests/names.rs`:**
    - `names_are_made_removed_renamed_and_linked` on five volumes (default, explicit metadata_csum,64bit, 1 KiB, no metadata_csum, 32-bit): files and directories made, removed (and refused: Exists, NotEmpty, IsDirectory, Name), linked, renamed in place, across directories, a directory across (its `..` and the link counts), over a file, over an empty directory, into itself refused. debugfs's tree (every name, its link count, each file's bytes) equals the expected one, and so does ours; e2fsck -fn clean.
    - `hashed_directories_take_names_and_split_their_leaves`: 600 names hashed by e2fsck -D, 900 added (leaves split), 200 removed, a directory made in it; default, explicit metadata_csum,64bit, 1 KiB and no-csum. e2fsck -fn clean (it checks every leaf's hashes against the index), debugfs `htree` reads it.
    - `a_linear_directory_grows_by_blocks`: 300 names in a new directory with 1 KiB blocks, half removed.
    - `files_debugfs_made_are_changed_and_removed`: debugfs's `write` and `mkdir` make them; ours writes past the end, renames, then removes both.
    - `a_cut_at_any_write_of_a_name_change_leaves_it_whole_or_not_at_all`: a file made, a directory made, a file removed, a directory removed, a directory moved, renamed over a file, linked, a hashed leaf split; on the default volume, the explicit metadata_csum,64bit one, and the default one with journal checksum v3. Cut after every write: ext4-2's replay and e2fsck -fy's each read the whole tree as before or as after, every name; e2fsck -fn clean after -fy.
- **`cd fileserver && cargo test`:** 123 passed. `changes_are_written_and_e2fsck_finds_them_clean`: write, append, truncate, touch, mkdir, rename, link, remove, a rename over a file, through the store; e2fsck -fn clean.
- **`tools/coverage.py`:** ext4 89.3% (floor 87), fileserver 88.5% (floor 88).
- **Boots, one at a time under the lock, all passed on their first run:**
  - mnt64 and aarch64-mnt: the ext4 step writes (a file made, written, moved, removed; a name added to and taken from the hashed `many`; a directory made and removed), then e2fsck -fn is clean and debugfs reads every change; the unclean volume is read only, says why, refuses a write, and is unchanged;
  - boot64 and aarch64.
  - After the defaults were added to the tests, mnt64 and aarch64-mnt passed again. The boot step now prints the written volume's features: the host's defaults, with 4 KiB blocks.

## Not done

- **An index block split, or a level more, in a hashed directory:** refused NotWritten. Linux or e2fsck -D can grow it.
- **Indexing a linear directory** as it grows (valid unindexed; slower lookups in a big one).
- **Symbolic links made, set_mode, set_owner, set_times:** still refused ReadOnly-style by the store.
- **Removing a file with an extended attributes block; writing a file still on ext3's indirect blocks; inline_data, encryption, casefold, bigalloc, quota volumes:** refused, each saying so.
- **Orphan handling for open files:** a file's last name frees it at once.
- **Requests for MaK:** none; usbstorage, init and the registry are untouched.

## Testing note

- **`cd ext4 && cargo test`:** needs mkfs.ext4, e2fsck and debugfs (e2fsprogs 1.47 was used); without them each test says so and passes. The cut tests copy a 32 MiB image for every cut and run e2fsck twice on each; about 2 minutes in all.
- **`make mnt64-test`** (and `aarch64-mnt-test`): the ext4 step now writes; the host checks with e2fsck -fn and debugfs.
