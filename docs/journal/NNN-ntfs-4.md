# NTFS names one at a time, trees that shrink, big directories (ntfs-4)

*Journal entry #NNN · ntfs-4, written on TheJat-WSL, 2026-12-11. ntfs-3's Not done, in the coordinator's order. Based on `ntfs-3` (TheTaaJ 7812c27e); TheKernel `fcac0dc`, unchanged.*

## Why

ntfs-3 made a directory's index a B+ tree but left four things out:
- a file with more than one name (hard links) could not be removed or renamed;
- DOS 8.3 names were dropped in a rename, but nothing said what happens to them anywhere else;
- a tree whose root was left leading to one block stayed a level deeper than it needed;
- a directory big enough that its block bitmap no longer fits in its record could not be changed at all.

Writing the test for the last one turned up something worse: ntfs-3's order of writes could lose a name at a cut (Bug 1). That fix is the most important change here.

## What it is

**Names (`ntfs/src/create.rs`):**
- **What a name means** (`names_meant`): the `$FILE_NAME` with that name in that directory (as written, else in other letters), and its pair: a Win32 name's DOS 8.3 name, or a DOS name's Win32 one. Windows and ntfs-3g take the two away together, and so does this crate. A file can be named by its DOS name too (`rm LONGNA~1.TXT`), and both names go.
- **Removing one name of several** (`unlink`): its entries out of the directory's index, then its `$FILE_NAME`s out of the record, the link count one less for each and the time changed moved on. The record and its clusters are freed only with the last name.
- **Renaming one name of several:** only that name (and its DOS pair) changes. The others stay where they are.
- **Renaming onto another name of the same file** changes nothing, as POSIX's rename says.
- **The link count** in the record is the number of `$FILE_NAME`s, DOS names counted, as Windows and ntfs-3g keep it. (ntfs-3g shows it as is: a file with a long name and a DOS name has 2 links in `stat`.) `Stat::links` still counts only the names that are not DOS names.
- **New names get no DOS name** (Design decisions).
- **Clusters of a non-resident `$I30` bitmap** are freed with the directory.

**The tree (`ntfs/src/tree.rs`):**
- **The order of a plan's writes** (`order`; Bug 1): each changed node is written after every node that gains what it loses. A node's losses and gains count both names and the ways down to blocks: what a freed block held is lost when the way down to it is, and what a new block holds is gained when a way down to it is. A name moved up (a split, or the name before another taken up) goes in above first. A name moved down (a borrow, a merge) goes in below first. Among the nodes free to go, the top goes first, as before. If no such order exists, the change is refused before anything is written; no test reached that.
- **A tree a level less deep** (`shrink`, item 3): after a name is taken out, a root that holds no name and leads to one block takes that block's entries, if they fit in the record. The block is given back. The record is written before the block's bit is cleared, so a cut leaves a block nothing points at, never a lost name.
- **A big directory's block bitmap** (item 4):
  - **Read and written:** a `$BITMAP` `$I30` held in clusters of its own (as Windows and ntfs-3g make for big directories) is read into the plan like a resident one. Its bytes are written before anything leads to a new block, and again last to clear freed bits. It is grown by a cluster when its bytes pass its clusters.
  - **Moved out:** when the record no longer fits and moving the bitmap out of it is what makes it fit (`fit`), it moves to a cluster of its own. Its cluster is marked in step 1, its bytes written in step 2, and the record that leads to it written in step 3.
- **Taking clusters** (`take_clusters`): free pieces are cut around the clusters the plan has already taken, which are not marked until it is written (Bug 2).
- **`directory_shape(number)`** (public): depth, blocks, how many names the root holds, and whether the block bitmap is in the record. For tests and tools; `check_directory` runs first.

**NtfsStore:**
- removing one name of a hard-linked file leaves the file, and moves its stamp on rather than forgetting it;
- a rename onto another name of the same file is a no-op;
- the module's description of what is written is brought up to date (it still said ntfs-2's).

**The boot (`mnt-ntfs-test.sh`):** the volume gains `Long-name-file.txt` with the DOS name `LONG-N~1.TXT` (set through ntfs-3g's `system.ntfs_dos_name`). At the shell, `rm /mnt/hardlink` takes away one of hello.txt's two names, and `mv /mnt/LONG-N~1.TXT /mnt/short.txt` renames a file by its DOS name. After the boot, ntfs-3g finds `hardlink` gone, hello.txt with 1 link, neither old name there, and short.txt with 1 link.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| DOS 8.3 names for new names (item 1) | None, as ntfs-3g makes none: a name it makes is in the POSIX namespace, with no DOS name, unless one is asked for through `system.ntfs_dos_name` (checked: `stat` shows 1 link, and the record holds one `$FILE_NAME`). This is also what Windows does on a volume with `NtfsDisable8dot3NameCreation` set, the default for volumes other than the system one since Windows 8 / Server 2012 | Making them (Windows' old default): a second index entry and `$FILE_NAME` for every name, a generator that must find a free `~N` in the directory, and nothing in TheTaaJ that would use them |
| A DOS name when its long name goes | Removed with it, from the index and the record, in the same steps: removing a long name removes its DOS name, and a rename gives the new name alone. ntfs-3g does the same (checked on its mount: `mv` and `rm` of a Win32 name each took the DOS name too) | Kept for the new name (made for the old one: wrong, and maybe no longer unique); left behind (a DOS name with no long name is something chkdsk reports) |
| Which names are a pair | In the same directory, Win32 (1) with DOS (2). A Win32-and-DOS name (3) is one name | Matching the pair by its short form (the namespaces already say it) |
| The link count in the record | Every `$FILE_NAME`, DOS names counted, set from the names left after each change | Counting only long names (ntfs-3g and Windows count DOS ones; ntfs-3g's `stat` would show a link short) |
| Removing one of several names | Index first, then the record | Record first (a cut would leave an index entry naming a record that has no such name: a dangling name). This way a cut leaves a name in the record that no index lists, which chkdsk takes out, and the file is still named by its others |
| Rename onto another name of the same file | Nothing changes | Removing the old name (POSIX says both stay) |
| The order of a plan's writes | Each node after every node that gains what it loses (`order`), with the top first among nodes free to go | Top down (ntfs-3's: a borrow or merge loses a name, Bug 1); bottom up (a split loses its upper half's names, as ntfs-3 found); a log (no `$LogFile` records are written) |
| A tree a level less deep (item 3) | When the root holds no name and its one block fits in it, the root takes that block's entries and the block is given back | Leaving it (ntfs-3: valid, but every lookup reads one block more); pulling up only when the block is a leaf (an inner block fits just as well) |
| A big directory's block bitmap (item 4) | Moved to a cluster of its own when only that makes the record fit; written with the same plan-then-write rules | An attribute list (a second record for the directory: a much bigger change); refusing (a directory past a few hundred blocks would stop taking names) |
| **Growing $MFT (item 5)** | **Not done: still Full** | Any growth changes `$MFT`'s record 0: its `$DATA`'s sizes and runs, which are always in record 0 (even with an attribute list, the sizes stay in the first extent). `$MFTMirr` holds a copy of record 0, at another place on the disk, so the two can't be written in one write. I checked both orders on a mkntfs volume: with one byte of record 0 changed in `$MFT` only, ntfs-3g refuses to mount ("$MFTMirr does not match $MFT (record 0)"), and with it changed in `$MFTMirr` only, it refuses with the same message. So every order has a cut that ntfs-3g refuses. Windows covers that window with `$LogFile`, which this crate doesn't write |

**The windows a cut can still hurt**, besides ntfs-2's (within one record's or one block's write):
- **Duplicate names:** a tree change can leave a name twice (two nodes hold it), and a rename can leave a file under both names.
- **Unlisted names:** removing one name of several can leave a `$FILE_NAME` in the record that no index lists, with the link count one too high.
- **Unclaimed blocks:** a block or cluster can be left marked as taken that nothing points at.

ntfs-3g mounts and reads all of these, and `ntfsfix -n` passes them; chkdsk tidies them. A cut no longer loses a name: Bug 1 was the window that did.

## Bugs

1. **ntfs-3's order of writes could lose a name at a cut.** ntfs-3 wrote changed blocks from the top down. In a borrow, the parent's name between two blocks moves down into the emptied block and the neighbour's nearest name moves up. Top down, the parent was written first: its old name was gone from it, but not yet in the block below. A cut there lost the name. A merge does the same with the name that comes down into the merged block. ntfs-3's cut test only checked that ntfs-3g mounted and listed the directory, not which names it listed.
   - Found by this branch's big-directory cut test, which compares names: "blocks freed, the bitmap outside, cut after 72 of 129: ntfs-3g lost 1: 00999".
   - Fix: `order`. Every cut test now checks that no name outside the change goes missing.
   - Checked: with the old order put back, ntfs-3's own cut test, now checking names, fails ("a name out, blocks merged, cut after 255 of 260: names lost: 00080 ..."). With `order` it passes.
   - **ntfs-3 on its own carries this bug.**
2. **A plan's second cluster could be refused as Full.** `take_block` asked `find_free` for the clusters it wanted plus those the plan had already taken (they are not marked until the plan is written). It then threw away every free piece that overlapped a taken cluster, whole. A piece holding both the taken cluster and the free ones after it was lost, and the plan ended Full. It showed when the bitmap moving out needed a cluster after the allocation had grown in the same plan: the move never happened, and the directory stopped at 1930 names with "no room for its index root". Fix: `take_clusters` cuts the taken clusters out of each piece.
3. **Renaming a long name that had a DOS name failed with "no room for its new name".** The new `$FILE_NAME` went in at the old long name's place. That place was remembered before the DOS name was taken out, and the DOS name came earlier in the record. Fix: the new name goes in after the names left, with the old one's header.
4. **The shrink test passed without the shrink.** A root also loses a level when a merge empties it (ntfs-3's case: it then leads to one block and holds no names), so "shallower with blocks left" was true either way. Fix: the test also wants the root holding names, which only the shrink gives. Checked with `shrink` turned off: the test fails.
5. **The big directory never moved its bitmap out at 2000 names.** Names put in a scrambled order fill blocks fuller than names put in order, so 2000 names made fewer than the 641 blocks needed. Fix: 3000 names.
6. **After a cut, the big-directory test called the tree check, which failed with "names not in order".** A cut can leave a name twice, which the check calls out of order; that's allowed. Fix: after a cut, the test compares listings.

## How I checked it

- **`cd ntfs && cargo test`:** all pass, about 2 minutes.
  - **`tests/links.rs` (new), `names_go_one_at_a_time`.** ntfs-3g makes the volume:
    - a file with three names (`a`, `b`, `d/c`), 9000 bytes;
    - `Long name file.txt` with the DOS name `LONGNA~1.TXT`;
    - `Linked long name.txt` with a DOS name and a hard link `d/second`;
    - `Long directory name` with the DOS name `LONGDI~1`.

    ntfs-3g's link counts as made: 3, 2 and 3. Then ours:
    - finds a file by its DOS name;
    - removes `b`;
    - renames `d/c` to `e/c moved`;
    - renames `a` onto `e/c moved`, which is the same file, so nothing changes;
    - renames the long name, and its DOS name is gone;
    - renames the directory by its DOS name, and both of its names are gone;
    - removes `Linked long name.txt`, and its DOS name goes while `d/second` stays;
    - makes a new long name.

    ntfs-3g then lists exactly what's expected and reads the files. Its link counts: 2, 2, 1, 1 and 1. The new name has 1, so it has no DOS name. `ntfsfix -n` passes. Removing the second-last name frees no cluster; removing the last frees its 3 (ntfsinfo).
  - **`tests/links.rs`, `a_cut_at_any_write_of_a_name_change_loses_no_name`:** six changes, each cut after every one of its writes:
    - one of three names removed;
    - a hard link renamed across directories;
    - a long name renamed with its DOS name;
    - a long name removed with its DOS name, its hard link kept;
    - a directory renamed by its DOS name;
    - all three names of a file removed.

    After every cut, ntfs-3g mounts the volume and lists every directory, and every file is still under one of its names (but the last case's, once its last name is gone). `ntfsfix -n` passes, and ours mounts it.
  - **`tests/tree.rs`:**
    - **`a_directory_grows_and_shrinks_as_a_b_tree`:** also wants the tree a level less deep, with blocks left, at a checkpoint where the root holds names (only `shrink` gives that).
    - **The cut test:**
      - every cut now has to keep every name the change doesn't take out, compared with ntfs-3g's listing (Bug 1);
      - a renamed file must be under one name or the other;
      - a new case, "the tree a level less deep", asserts the depth fell with blocks left and the root holding names.
    - **`a_big_directory_moves_its_block_bitmap_out_of_its_record` (new):**
      - **Setup:** a 32 MiB volume with 512-byte clusters. ntfs-3g grows `$MFT` by making and removing 3300 files. Ours makes a directory with a 254-letter name, so its record is full enough that the bitmap has to move at 641 blocks rather than thousands, and puts 3000 names of 255 letters into it in a scrambled order.
      - **The move:** the bitmap moves out (at about 2600 names).
      - **ntfs-3g reads and writes it:** it lists the 3000, and `ntfsfix -n` passes. It then writes 20 names into the directory and removes 10, and ours lists 3010 and finds the bitmap still out.
      - **Ours empties it:** ours takes every name out, the tree goes back to its root, and ours removes the directory. ntfsinfo's free clusters come back to exactly what they were before, the bitmap's cluster included.
      - **Two cut cases, cut after every write:** the insert that moves the bitmap out (10 writes), and 20 names next to each other removed with the bitmap out, so blocks are freed (129 writes). After every cut, ntfs-3g and ours both list every name the change doesn't take out, and `ntfsfix -n` passes.
  - **`tests/writes.rs`:** removing the hard link `dir/hard link` now works, and `small.txt` keeps 1 link.
- **`cd fileserver && cargo test`:** 122 passed. The NtfsStore test renames hello.txt onto its own hard link (no change), then removes the hard link. hello.txt still reads, and its stamp moved on.
- **`tools/coverage.py`:** ntfs 92.4% (floor 90), fileserver 88.5% (floor 88).
- **Boots, one at a time under the lock, all passed on their first run:**
  - mnt64 and aarch64-mnt, whose NTFS step now also removes a hard link and renames by a DOS name; ntfsfix and ntfs-3g agree after;
  - boot64 and aarch64.

## Not done

- **Growing $MFT** (item 5), for the reason in Design decisions: with no free record, a new name is Full.
- **Making hard links and DOS names.** This crate removes and renames them; ntfs-3g (or Windows) makes them.
- **A directory or file whose attributes need an attribute list**, a `$FILE_NAME` too long for its record, and a block bitmap or allocation split across records: refused.
- **The allocation never shrinks:** freed index blocks stay in `$INDEX_ALLOCATION`, marked free, as Windows leaves them.
- **ntfs-2's remaining Not done:** `$LogFile` records, compressed, sparse and encrypted files, streams.

## Testing note

- **`cd ntfs && cargo test`:** needs mkntfs, ntfs-3g, ntfsinfo, ntfsfix and FUSE; without them each test says so and passes. `tests/tree.rs` takes about 2 minutes. The cut tests mount every cut volume in ntfs-3g, and the big directory's cuts each copy a 32 MiB image.
- **`make mnt64-test`** (and `aarch64-mnt-test`): the NTFS step also removes a hard link and renames a file by its DOS name. The host checks link counts with `stat -c %h` on the ntfs-3g mount.
