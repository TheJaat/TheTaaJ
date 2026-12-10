# Indexes as B+trees: TaajFS version 12 (index-tree-1)

*Journal entry #NNN · index-tree-1, written on TheJat-WSL, 2026-12-09, after the user's "start this lane's leftovers". The first of the storage lane's leftovers from J112 and J113; after query-c-1.*

## Why

Version 11 (J112) kept each index as one sorted list in a file, and a change wrote the whole file again. Worse, every change that touched any index first read every index file and the names map whole. So the cost of rating one song grew with the number of songs, and with the number of indexes. That is fine for a test disk and wrong for the volumes indexes are meant for, which is why J112's journal listed "indexes as B+trees" as not done. BFS keeps its indexes as B+trees for the same reason.

## What it is

- **Version 12 (`VERSION_INDEX_TREES`)**: an index file may be a B+tree.
- **The tree is the index file's own blocks** (`taajfs/src/btree.rs`):
  - Node 0 is a header: "JIXT", the type, the root, the height, the attribute's name, the record count, the node count and the first free node.
  - Every other node is one block: a leaf (records: key, file number), an inner node (children and separators), or free (the next free node).
  - Nodes name each other by their number in the file, not by a disk block. So a changed node is written to a new disk block (copy-on-write, as everything) and its parent does not change: only the file's block pointers are written again.
- **Splits and joins**: a node that passes 4 KiB splits in two of about equal bytes. A node under a quarter full is joined with a neighbour if both fit in one, else the two share their records evenly. A root left with one child gives way to it. A freed node goes on the free list and is used before the file grows.
- **The module reads nothing itself.** A `Nodes` gives it the blocks it asks for, and `written` hands back the changed nodes, with the header, to write at their places in the file. The volume's `FileNodes` reads them through the file's inode, one node at a time.
- **The volume** (`volume.rs`):
  - `load_indexes` reads only each tree's header, and a list (version 11) whole as before.
  - The names map is read only when a change or a query needs it (`names_of`). An attribute change to a file that has a number already does not read it.
  - `index_insert`, `index_remove` and `index_range` work on either layout. `run_plan` answers a query's plan through them.
  - `store_indexes` writes a tree's changed nodes (`write_tree`), and a list whole.
  - A file's last name going takes it out of each tree by its keys, read from its attributes before its inode goes (`last_attributes`). A list could take every record of a number out by scanning; a tree is ordered by key.
- **Version 11 still reads.** `make_index` raises a volume to 12, and makes every index again, as trees. A list on a volume at 12 by other means is written as a tree when it next changes. On a volume left at 11, lists stay lists.
- **The check** reads an index file of either layout (`btree::read_index`). A tree is checked as a tree, then compared with the files as before:
  - each node reached once, and every leaf at the same depth;
  - each record and separator within its parent's bounds, in order across leaves;
  - the header's count right;
  - the free list free;
  - no node neither in the tree nor free.

## Design decisions

- **Nodes numbered within the file, not pointers to disk blocks.** With pointers, a changed leaf moves on the disk, so its parent changes, and its parent's parent, up to the root: every change writes the height of the tree. With numbers within the file, the parent stays, and the file's own pointer blocks (one or two for any index) take the change. The file system already does copy-on-write for files, so the tree did not need to.
- **Separators are whole records (key and number)**, so they are unique even when many files share a value (a rating of 5). A range of one key may then cross leaves, which the walk handles like any range.
- **No leaf chain.** A range walks down from the root with a stack instead of following next-leaf pointers. A chain would make every split and join change a third node, and give the check one more thing to verify. The walk reads inner nodes again, which a cache answers.
- **Lists are not converted at mount.** A mount that writes would surprise a read-only use and a check. A list converts when it changes, and making an index rebuilds them all.
- **The names map stays a list, for now.** A tree of whole paths would still rewrite the path of every file under a directory that is renamed; storing names a directory at a time avoids that, and is a design of its own (the next branch). Reading the list only when needed removes it from the common case: changing an attribute's value.

## How it was written

The tree first, alone, against an in-memory file and Rust's `BTreeSet`; then the volume's `Indexes` rebuilt around it; then the check; then the tests of the volume, the book and the boot tests.

## Bugs

1. **My upgrade test was wrong about `make_index`.** It expected an old list to stay a list after a new index was made. `build_indexes` makes every index again, so it became a tree. That behaviour is right; the test now raises the version directly to reach a list on a version-12 volume.
2. **Held changes filled the test volume.** The write-count test made 1200 changes under `hold`, which keeps every block they replace until the commit: 16 MiB was not enough. It now commits each change, on a bigger volume.

## How I checked it

- **`btree.rs`'s own tests** (5):
  - 20,000 random inserts and removals of int32 records, compared with a `BTreeSet` after each, written and opened again every 997 changes, checked whole, and a range read.
  - 200-byte text keys, so inner nodes split and join too, with the free list used again before the file grows.
  - One change writes the header and one leaf.
  - An emptied tree is one leaf again.
  - Damaged trees refused, each with a reason: a type not indexed, a wrong count, a wrong node count, records swapped, a wrong key size, a node of no kind, not a tree.
- **The volume's new tests**:
  - A version-11 volume keeps lists through changes and a delete; raised to 12, its list still reads; changed, it becomes a tree; a new index makes both trees. Each step's volume is checked clean.
  - One attribute change, counted at the device: 48 blocks written with a list of 38 blocks, 13 with a tree.
- Every earlier index test now runs on trees: queries, every change kept true, 400 files over several blocks, a power cut at every write while an index is made or kept, and damage found and repaired. `check`'s every-version test covers 11 (lists) and 12 (trees).
- `cargo test` in `taajfs/`: 206 tests. Coverage: taajfs 95.5% (floor 95), fileserver 89.1% (floor 88).
- `make query64-test live64-test attrs64-test boot64-test`.

## Not done

- **The names map as a tree.** It is still rewritten whole when a numbered file is made, renamed or removed. It is the next branch of this lane.
- **A directory renamed** updates the paths of every file under it in the names map: still a scan of the whole map.
- **`name`, `size` and `modified` indexes**, which need every file numbered.
- **Nodes are not compressed** (keys sharing a prefix are each written whole).

## What I learned

- Numbering nodes within their file let the file system's own copy-on-write do the tree's, and kept each change to a few blocks without a single line about it in the tree.
- Checking a tree against a plain ordered set, at random, found nothing here, but it is why the split and join code could be trusted without a boot.

## Testing note

- `cd taajfs && cargo test`: "206 passed". `a_change_to_a_big_index_writes_a_few_blocks_of_it_not_all` compares the blocks one change writes.
- `make query64-test`: the disks are made at version 12 by `tfstool mkindex`, and `tfstool fsck` checks the trees after the boot.
