# NTFS directories as B+ trees: splits, merges, directories, renames (ntfs-3)

*Journal entry #NNN · ntfs-3, written on TheJat-WSL, 2026-12-11. ntfs-2's Not done, in the coordinator's order. Based on `ntfs-2` (TheTaaJ eeca8b03); TheKernel `fcac0dc`, unchanged.*

## Why

ntfs-2 wrote NTFS only as far as a directory's index had room. A new name in a full node, or the last name taken out of a block, was refused, and so were directories and renames. A directory people use fills its first node after a handful of long names, so in practice ntfs-2 could only add a few files to most directories. This branch makes the index a real B+ tree and adds the rest.

## What it is

**`ntfs/src/tree.rs`: a directory's index changed as a B+ tree.** A change is planned whole in memory first: every node's new entries, the blocks to take and to give back, and the directory's record with its new root, `$INDEX_ALLOCATION` and `$I30` bitmap. Only once the plan fits is anything written.
- **A name in:**
  - it goes down to the leaf it falls in, by $UpCase and then as written;
  - a full block splits at its middle by bytes: the middle entry goes up to the parent, leading to the left half, and the right half goes to a new block, which the parent's old entry now leads to;
  - a full parent splits in turn;
  - a root that no longer fits in its record moves its entries into a block, and the root keeps only its last entry, leading there: the directory becomes a "large index", or the tree grows a level;
  - new blocks come from the `$I30` bitmap, or from `$INDEX_ALLOCATION` grown by a block (by a cluster, when clusters are bigger than blocks);
  - a directory's first blocks create its `$INDEX_ALLOCATION` and `$BITMAP` attributes.
- **A name out:**
  - a name in a node that leads down is replaced by the name before it (the last one in the subtree on its left), which is then taken out of its leaf;
  - a block left with no names takes one from a neighbour through the parent's entry between them (borrow), or merges with a neighbour that has only one;
  - a parent left with no names by a merge is mended the same way, up the tree. Inner nodes and leaves are mended alike, so every leaf stays as deep as every other;
  - a root left with one way down leads there, and a root whose last block empties becomes a small index again.
- **`check_directory(number)`** walks an index and checks:
  - names in NTFS's order;
  - every leaf at one depth;
  - each node either leading down everywhere or nowhere;
  - no block reached twice, and each block marked in the bitmap.

  It returns the depth and the number of blocks. The tests use it after every change.

**`ntfs/src/create.rs`:**
- **Files and directories made** (`make_directory`: the directory flag, `$FILE_NAME`'s "has an index" flag, and an empty `$I30` root shaped like its parent's).
- **Files removed, and empty directories removed** (`remove_directory`: NotEmpty otherwise, and its index blocks' clusters freed).
- **Renamed** within a directory, in other letters, or across directories, directories with all that is in them. A directory moved into itself is IntoItself, and a name that is there is Exists. A rename drops the file's DOS 8.3 name: it was made for the old name.
- **The parent directory's own times** (modified, changed, record changed) move when a name is added or taken out, with a clock. So do its index entry's copies in its own parent (item 2).
- **New records copy the parent's `$SECURITY_DESCRIPTOR`**, where it has one (ntfs-3g gives every record its own, with a 48-byte `$STANDARD_INFORMATION` and no security id). ntfs-2 gave a file made in an ntfs-3g directory no security at all.

**NtfsStore:**
- `make_directory` makes a directory, and `remove` removes a file or an empty directory.
- `rename` gives a new name, replacing what is there as POSIX says: a file over a file, a directory over an empty directory. A name in other letters is the same file, renamed.

**The boot (`mnt-ntfs-test.sh`):** `mkdir /mnt/newdir`, `mv` a file into it, `mv` a file in place, a directory made and removed. ntfs-3g reads the disk after.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How a change is made | Planned whole in memory, checked to fit, then written | Written node by node as the algorithm goes (a refusal half-way, a node too full for a longer name moving up, would leave half a change) |
| The order of the writes | 1: clusters for the allocation marked in $Bitmap; 2: new blocks; 3: the directory's record (root, allocation, bitmap); 4: changed blocks, top down; 5: freed blocks' bits cleared (the record again) | Bottom up (a cut after a leaf gave up its upper half, before its parent knew of the new block, would lose those names). Top down, a cut leaves a name twice (a node above has it, a node below still does); ntfs-3g mounts and lists that, and chkdsk tidies it |
| A block left with no names | Borrow a name from a neighbour; merge when the neighbour has only one | Leave it empty (an empty node in a B+ tree is not one Windows makes); free it and drop the parent's pointer (the parent would then mix entries that lead down with entries that do not) |
| A parent emptied by a merge | Mended the same way, up the tree | Its one child pulled up into its place (leaves at different depths; whether Windows' chkdsk accepts that is not known, so not done) |
| A name in an inner node | Replaced by the one before it | Refused (ntfs-2): a name ends up in an inner node in any index of more than one level |
| Rename | The new name in, the record's `$FILE_NAME`, the old name out | Old name out first (a cut would leave the file under no name) |
| Replacing on rename | In the store: what is there removed first, then renamed | In the crate (the store already knows POSIX's rules, as FatStore and ExFatStore do) |
| **Growing $MFT (item 5)** | **Not done: still Full, and said** | Growing it rewrites $MFT's own record 0, which $MFTMirr mirrors. A cut between the two copies leaves a volume ntfs-3g refuses to mount ("$MFTMirr does not match $MFT"), the same window that ruled out $Volume's dirty flag in ntfs-2. For the same reason, a volume whose $MFT bitmap is in record 0 (resident) is not given new records at all: mkntfs and Windows keep it non-resident |

**The window a cut can still hurt** is ntfs-2's: inside one record's or one block's write, between its sectors. On top of that, a cut in a rename or a tree change can leave a name twice. The rename window: after the new name is in and before the record's `$FILE_NAME` is changed, the new index entry's copy of the name is not the record's. ntfs-3g reads both names, and chkdsk mends it.

## Bugs

1. **My dump script never ended:** a loop over a record's attributes left out `at += length`. That was in the script used to read ntfs-3g's formats, not in the crate.
2. **The tests ran out of records ("no free space") at about 200 files:** mkntfs makes $MFT small, and nothing here grows it (item 5). Fix: the test volumes have ntfs-3g make 1200 files and remove them first, so $MFT is grown and its records are free.
3. **The cut test's "names out" case asked for names that were never made:** its tree stopped growing at the third kind of split, about 35 names, and it removed 40. Fix: that tree is filled to 150 names first. Found by reproducing it on its own, with the tree checked after every removal: the crate was right.
4. **The "leaf split" cut case did not split:** its name was shorter than the one that set off the split, so it fitted. The test now asserts that each case makes the change it is named for (blocks or depth before and after), and the name is as long as the trigger's and sorts as late.
5. **The boot test's check for a failed `mkdir`, `mv` or `rm` matched the registry's own log line** ("shell gave mv: files tmp mnt ..."), so mnt64-test's first run failed with every command done. Fix: the check is anchored to the start of a line, where the programs' errors are.
6. **ntfs-2 gave a file made in an ntfs-3g directory no security.** ntfs-3g keeps a `$SECURITY_DESCRIPTOR` in each record and no security id in `$STANDARD_INFORMATION`. Fix: new records copy the parent's descriptor.

## How I checked it

- `cd ntfs && cargo test`: all pass, 3 new tests (`tests/tree.rs`, with helpers shared in `tests/common/`).
  - `a_directory_grows_and_shrinks_as_a_b_tree`, with 4 KiB and 512-byte clusters:
    - 700 names of 90 characters go into a directory ntfs-3g made, in a scrambled order;
    - at 1, 2, 3, 5, 10, 30, 100, 300 and 700 names: `check_directory` passes, and every seventh name is looked up;
    - the root moved into a block and the tree reached three levels or more; ntfs-3g lists exactly the 700 and reads one written; `ntfsfix -n` passes;
    - then all 700 are taken out in another scrambled order, checked every 50, and listed by ntfs-3g at the halfway point;
    - the tree ends as a small root, the directory is removed, and ntfsinfo's free clusters are back to exactly what they were before (every index block and data cluster given back).
  - `directories_and_renames`:
    - directories made and nested; a file renamed in place, in other letters, and across directories; a directory renamed with what is in it;
    - IntoItself, Exists, and NotEmpty (twice); an emptied directory removed;
    - ntfs-3g lists and reads it all, and `ntfsfix -n` passes; then ntfs-3g writes 40 files into a directory ours made, and ours reads it as a tree that checks.
  - `a_cut_at_any_write_of_a_tree_change_leaves_a_volume_ntfs_3g_mounts`: seven changes, each asserted to do what it is named for:
    - the root moved into a block;
    - a leaf split;
    - the tree a level deeper;
    - 40 names out, with blocks merged;
    - names out, inner nodes among them;
    - a rename across directories;
    - a directory made and removed.

    Each is cut after every one of its writes. Every result mounts in ntfs-3g, which lists the directory and reads an untouched file, passes `ntfsfix -n`, and mounts in the crate.
  - ntfs-2's tests: as before, with one change. Removing a directory through `remove` is IsDirectory now; `remove_directory` removes it.
- `cd fileserver && cargo test`: 122 passed. The NtfsStore test makes, fills and empties a directory, removes it, renames in place and in other letters, renames a file over a file, and checks NotEmpty, NotDirectory, IsDirectory and IntoItself.
- `tools/coverage.py`: ntfs 91.9% (floor 90), fileserver 88.5% (floor 88).
- Boots, one at a time under the lock, all passed: mnt64 (its second run; Bug 5 the first, whose disk, checked by hand, was right), aarch64-mnt (the new NTFS step on AArch64, ntfsfix and ntfs-3g after), boot64 and aarch64.

## Not done

- **Growing $MFT** (item 5), for the reason above. With no free record, a new file or directory is Full.
- **A tree a level shorter:** a root that leads to one block that would fit in the root is left that way. That is a valid tree, but deeper than it needs to be.
- **Hard links:** a file with more than one name is not removed or renamed.
- **DOS 8.3 names** for new names; renames drop them.
- **Big directories' records:** a directory whose block bitmap is not resident, or whose attributes need an attribute list, is not changed.
- ntfs-2's remaining Not done (`$LogFile` records, attribute lists, compressed, sparse and encrypted files, streams).

## Testing note

- `cd ntfs && cargo test`: needs mkntfs, ntfs-3g, ntfsinfo, ntfsfix and FUSE; without them each test says so and passes. `tests/tree.rs` takes about a minute (the cut test mounts each cut volume in ntfs-3g).
- `make mnt64-test` (and `aarch64-mnt-test`): the NTFS step makes, moves and removes directories and files, and checks the disk after with ntfsfix and ntfs-3g.
