# Big directories, links, attributes and open files on ext4 (ext4-4)

*Journal entry #NNN · ext4-4, written on TheJat-WSL, 2026-12-12. The coordinator's list from ext4-3's Not done, all five items. Based on `ext4-3` (TheTaaJ c531c3aa); TheKernel unchanged.*

## Why

ext4-3 wrote ext4 through its journal, but left five gaps. Each one meant a request Linux takes would be refused here:
- a hashed directory refused a name once an index block was full (with 4 KiB blocks, after roughly 500 leaves);
- a linear directory never became hashed;
- symbolic links, chmod, chown and utimes were refused;
- a file removed while still open was freed at once, so the file service kept it under a real `.taaj-removed` directory on the volume;
- a file with an extended attributes block could not be removed.

This branch closes all five, as Linux does, each one transaction and safe to cut at any write.

## What it is

**1. Index blocks split and levels added (`ext4/src/names.rs`, `make_room`).** A leaf that must split needs one more entry in its index block. If that block is full:
- **An inner node** is split as Linux's `ext4_dx_add_entry` does: the upper half of its entries goes to a new block at the directory's end, and the parent gets an entry for it. If the parent is full too, it is made room for first, so the split recurses upwards.
- **The root** cannot split. While the directory has fewer than its most levels, the root's entries all move into a new node, the root is left with one entry (that node), and `indirect_levels` goes up by one. Most levels is 3 with large_dir and 2 without (Linux's `ext4_dir_htree_level`).
- **At the most levels with every block on the path full,** the create is refused with `Full`, which is Linux's "Directory index full" (ENOSPC).

Each new node gets its limit (one less with metadata_csum, which leaves room for the dx tail) and its tail checksum. The leaf split from ext4-3 then puts its entry in the room made.

**2. A one-block directory made hashed (`make_hashed`).** On a volume with dir_index, a name that doesn't fit in a linear directory's only block turns it into a hashed one, as Linux's `make_indexed_dir` does:
- the names after `..` move to a new block 1;
- block 0 becomes the root: `.`, `..` with the rest of the block, dx_root_info (hash version from the superblock's default), one entry pointing at block 1;
- the directory gets the INDEX flag;
- the name then goes in by its hash, which splits block 1.

All of that happens in the same transaction as the name. A linear directory of more than one block (which Linux leaves linear too) and a volume without dir_index still grow by blocks.

**3. Symbolic links, mode, owner, times (`ext4/src/attrs.rs`).**
- `symlink(parent, name, target)`: a target under 60 bytes is a fast link, kept in the inode's block map with no blocks and no extents flag, as Linux makes it. A longer one (up to 4095 bytes and under a block) is a slow link, one block mapped by an extent. Mode is 0120777 and the directory entry's type is 7.
- `set_mode` keeps the file type bits. `set_owner` sets both halves of uid and gid. `set_times` sets the access and modify times with nanoseconds and the epoch bits in the extra fields, and, like every change here, sets the change time to now (as POSIX asks).

**4. Files removed while open (the orphan list).**
- `orphan(parent, name)` removes the name. If that was the last link, the inode stays with links 0 and goes to the head of the volume's orphan list: the superblock's `s_last_orphan` names it, and its deletion time names the old head. Linux, e2fsck and this crate's mount all empty that list, so a cut while the file is open still frees it.
- `release_orphan` takes it off the list and frees it.
- `adopt` gives an orphan a name again: off the list, links 1.
- `clear_orphans` runs on every mount that is written, and empties a list left by a cut: inodes with no links are freed, any others just leave the list.

**5. An extended attributes block given up (`drop_attributes`).** When a file is freed, its attributes block's reference count goes down and the block's checksum is set again, or the block is freed if this was its last user. ext4-3's refusal (`removable`) is gone.

**The file service (`fileserver/src/ext4.rs`).**
- `set_mode`, `set_owner`, `set_times` and `symlink` go to the crate. `touch` sets the modify time from the clock.
- The file service's REMOVED directory (`.taaj-removed`, where `nodes.rs` keeps a file removed while open) is not made on an ext4 volume any more. It is kept in memory and backed by the orphan list:
  - a rename into it calls `orphan`;
  - a rename out of it calls `adopt`;
  - removing a name in it calls `release_orphan`.
- After a stop with a file still open, the next mount empties the list, so the space comes back (as `nodes.rs` expects of REMOVED).

**The boot (`tools/mnt-ext4-test.sh`).** The first boot also types `ln -s hello.txt /mnt/newlink`, `cat /mnt/newlink` and `ln /mnt/renamed.txt /mnt/hard`. On the host, debugfs finds `newlink` a fast link to `hello.txt` and `hard` with 2 links and 3000 lines, and e2fsck -fn stays clean.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A full index block | Split it, or add a level at the root, as Linux; `Full` past the most levels | Refusing (ext4-3); rebuilding the whole index (e2fsck -D's way): a big directory rewritten for one name |
| Most levels | 3 with large_dir, else 2, from the volume's features | Always 3: Linux without large_dir reads only 2 and e2fsck calls a third an error |
| Where new index nodes go | At the directory's end, as leaves do | Reusing empty blocks inside the directory: Linux doesn't either, and nothing here empties one |
| A linear directory | Made hashed when its one block is full (dir_index on), as Linux; one of more blocks stays linear | Indexing any linear directory as it grows: Linux doesn't, so a directory e2fsck finds linear stays so |
| Files removed while open | The classic orphan list (`s_last_orphan`, chained through deletion times) | orphan_file's blocks: Linux's mount and e2fsck read both, the list is one superblock field and one inode field per orphan, and its cut cases are fewer; orphan_file stays untouched (a volume with orphan_present is still refused) |
| The file service's REMOVED directory on ext4 | Kept in memory, each name in it an orphan on the volume | A real directory on the volume (ext4-3): a cut left files there that only our next start could free; Linux and e2fsck know nothing of it |
| Orphans left by a cut | Freed at our mount when the volume is written | Left for Linux or e2fsck: the space would stay lost on TheTaaJ until then |
| A fast link's target | In the inode's block map, no extents flag, as Linux | In a block always: wastes a block on every short link, and Linux makes them fast |
| A shared attributes block | Counted down, its checksum set again; freed at 0 | Freed always: another file still points at it |
| The free counts when a change is dropped | Restored to what they were before it | Read back from the disk: slower, and the counts in memory are what the next change uses |

## Bugs

1. **A dropped change left the free counts wrong in memory (ext4-3 has it too).** A transaction that failed after allocating (here, the create that met a full index) was abandoned on the disk, but `free_blocks` and `free_inodes` in memory kept its allocations. The next change then wrote counts one off, which e2fsck fixes and complains about. The large_dir test found it by comparing our counts with a fresh mount's ((45803, 21317) against (45803, 21318)). Fix: `transaction()` keeps the counts and puts them back on error. The test fails without the fix.
2. **The tests' name readers counted index nodes as names.** debugfs `ls -p` lists the fake entries of index nodes and empty slots (inode 0). With a second level that is hundreds of them (28125 names read for 27994). Fix: `names()` skips inode 0, as the tree reader already did.
3. **The tests read fast links as files.** The tree reader followed a fast link's block map as an extent tree ("a file's block is outside the volume"), and debugfs `dump` of a fast link writes nothing. Fix: ours uses `read_link`, and the debugfs side parses `Fast link dest:` from `stat`.
4. **A test run that never ran.** A command of mine left a `cat` waiting on its input, and the fileserver test run behind it waited 3 hours without starting. Found when the coordinator asked whether it was still running. Fix: killed, and run again with its input `/dev/null` and its log under `~/.cache`. Then two fileserver tests failed:
   - a 20000-byte write is more than one message holds (now 2000);
   - the generic open-files test expected an empty root, which mkfs.ext4's lost+found isn't (now a volume with it removed).

## How I checked it

- **`cd ext4 && cargo test`:** all 29 pass (4 unit, attrs 5, names 8, volumes 9, writes 3); about 4 minutes.
  - **`tests/names.rs`:**
    - `a_directory_past_one_block_is_hashed_as_linux_does`: 600 names in a new directory on the default, csum-64bit and no-dir_index volumes. The first two become hashed (debugfs `htree` dumps the root), the third stays linear. e2fsck -fn clean.
    - `a_big_directory_gets_a_second_index_level_and_splits_its_index_blocks`: default and csum-64bit, 4 KiB blocks. About 6060 long names (514 blocks) take it to `Indirect levels: 1` with the root at count 2; about 2 s each.
    - `large_dir_gives_a_third_level_and_without_it_a_full_index_says_so`: 1 KiB blocks so the counts stay small. With large_dir, levels 2 at about 30200 names (about 8 s). Without it, `Full` at about 32200 names with levels 1, as Linux. Then the free counts equal a fresh mount's, e2fsck -fn is clean, and debugfs reads every name.
    - `a_cut_at_any_write_of_an_index_change_loses_no_name`: the name that adds a level and the name that splits an inner node, on default and csum-64bit (26 and 28 writes). Cut after every write: replay and e2fsck -fy each read every name, before or after.
    - The name cut test from ext4-3 has a "directory made hashed" case (9 cases over default, csum-64bit and journal v3).
  - **`tests/attrs.rs`** (default and csum-64bit):
    - `symbolic_links_are_made_fast_and_slow`: debugfs reads both targets; too long and empty refused.
    - `mode_owner_and_times_are_set`: debugfs `stat` shows each, nanoseconds too.
    - `a_file_removed_while_open_stays_until_let_go`: e2fsck -fy finds the orphan and frees it, and so does our mount. Released and adopted orphans are checked too.
    - `a_shared_extended_attributes_block_is_counted_down_then_freed`: a block shared by two files (made with debugfs, refcount 2): the first removal leaves it at 1, the second frees it; e2fsck clean after each.
    - `a_cut_at_any_write_of_these_changes_leaves_them_whole_or_not_at_all`: 6 cases (fast and slow link, mode, orphan, release, adopt), cut after every write.
- **`cd fileserver && cargo test`:** 126 passed. New tests:
  - `links_modes_owners_and_times_are_set`;
  - `open_files_follow_their_file_on_ext4`: nodes.rs's open-file test on ext4, then e2fsck -fn clean;
  - `a_removed_open_file_on_ext4_left_by_a_stop_is_freed_at_the_next_mount`: the free bytes come back after the remount.
- **`tools/coverage.py`:** ext4 91.2% (floor 87; 89.3% at ext4-3), fileserver 88.5% (floor 88).
- **Boots, one at a time under the lock, all passed on their first run:** mnt64 and aarch64-mnt (the ext4 step also makes a symbolic link and a hard link; debugfs reads both, e2fsck -fn clean), boot64 and aarch64.

## Not done

- **orphan_file:** never written; a volume with orphan_present is still refused (Linux or e2fsck must finish it first).
- **Shrinking a hashed directory:** leaves and index nodes emptied by removals stay, as Linux leaves them.
- **A linear directory of more than one block** stays linear (Linux's way too); e2fsck -D indexes it.
- **Extended attributes themselves** are not written, only given up with their file.
- **Writing a file still on ext3's indirect blocks; inline_data, encryption, casefold, bigalloc, quota volumes:** refused, as in ext4-3.
- **Requests for MaK:** none; usbstorage, init and the registry are untouched.

## Testing note

- **`cd ext4 && cargo test`:** needs mkfs.ext4, e2fsck and debugfs (e2fsprogs 1.47.2 here). The level tests make tens of thousands of names; the cut tests copy an image for every cut. About 4 minutes in all.
- **`make mnt64-test`** (and `aarch64-mnt-test`): the ext4 step also makes a symbolic link and a hard link.
