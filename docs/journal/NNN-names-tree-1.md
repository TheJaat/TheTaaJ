# The names map by directory: TaajFS version 13 (names-tree-1)

*Journal entry #NNN · names-tree-1, written on TheJat-WSL, 2026-12-09, after the user's "go ahead with the names map". The second of the storage lane's leftovers; after index-tree-1.*

## Why

After index-tree-1, an attribute change wrote a few blocks of its index. The names map was still a list of whole paths, written whole whenever an indexed file was made, renamed or removed. And renaming a directory changed the path of every indexed file under it: the list rewritten, and a tree of whole paths would have been no better, since every one of those records changes.

## What it is

- **Version 13 (`VERSION_NAME_TREES`)**: the names map's file may be a B+tree (`btree.rs`), of the kind "NAMS", holding names a directory at a time (`taajfs/src/names.rs`):
  - `f` number dir name → number: file `number` is `name` in directory `dir`.
  - `d` dir name → parent: directory `dir` is `name` in `parent` (the root is 1).
  - `p` parent name → dir: the same, found going down.
  - `n` → next: the next directory number.
  - Numbers big end first, so one file's names, or one directory's record, are one range of keys.
- **`NameTree`**, on any `Nodes`:
  - `insert`, `remove` and `paths` of a file's names.
  - `moved_file` and `moved_dir`. A directory renamed changes its own `d` and `p` records and nothing under it. One renamed over an empty directory takes its place.
  - `dir_removed`: a directory's records go with it.
  - `check_all`: the records read back as paths, checked:
    - every directory found both ways;
    - numbers between 2 and the next;
    - every file's directory leading to the root;
    - only records of the four kinds.
- **The volume**:
  - `NameMap` is a list or a tree. `load_names` reads a list whole or a tree's header, and on a version-13 volume takes a list as a tree from then on.
  - `names_insert`, `names_remove`, `names_moved` (a file's name with its number, or a directory), `names_dir_removed` and `names_paths` replace the calls on the list.
  - `delete` of a directory calls `index_dir_removed`.
  - `make_index` raises a volume to 13.
- **The check** reads either layout (`names::read_names`).
- **`btree.rs`** takes a tree of kind "NAMS", whose keys are 1 to 73 bytes (a tag, two numbers, a name of at most 64 bytes).

## Design decisions

- **Directories get numbers of their own**, from a counter in the map. A directory's place on the disk moves on every change (copy-on-write), and directories are not in the inode table.
- **Two records per directory**, by number and by parent and name. Going up builds a path; going down finds a directory from one.
- **Only directories on the way to an indexed file are in the map**, made when the first file under them is named. A volume of many directories and few indexed files keeps a small map.
- **A removed directory's records go with it.** Leaving them would be harmless (a directory made again with the same name would take its old number), but the map would only grow.

## How it was written

The tree on its own first, against `Whole` in memory; then the volume's calls, one for one with the list's; then the tests of renames and removals through the volume, and the write count.

## Bugs

1. **I had the longest name wrong.** I took a path to be up to 16 names of 255 bytes (the attribute name limit), which would not fit a node. A file name is at most 64 bytes (`LONG_NAME_MAX`), so a path is at most about 1.1 KiB. The design still stands for renames, but index-tree-1's journal and the book gave the wrong reason; both are corrected on index-tree-1, and the names tree accepts only names a volume can have. A test with 100-byte file names was what showed it: the volume refused them.
2. **The first write-count test was too small to show anything**: 300 short paths are a 5-block list, about what the tree writes anyway. Its files are now under three directories of long names, so the list is 18 blocks.

## How I checked it

- **`names.rs`'s tests** (5):
  - names by directory read back as paths, through renames of files and directories, removals and a directory removed;
  - a path 17 names deep, each name as long as one can be;
  - a directory renamed over an empty one;
  - a list of 300 names made a tree with the same names;
  - damaged trees refused, each with a reason: a record of no kind, a directory one way only, one numbered past the next, a file whose directory is not there, a file's number not its value, no counter, a tree of another kind.
- **The volume's new tests**:
  - A version-12 volume's list is read on 13, becomes a tree when it changes, and follows a rename.
  - Directories renamed, removed, and renamed over an empty one, with a hard link, each step checked clean.
  - Renaming a directory with 300 indexed files under it: 21 blocks written with a list, 9 with a tree.
- Every earlier index test now runs with a names tree: power cuts at every write, damage and repair, 400 files, every change kept true. `check`'s every-version test covers 11, 12 (lists) and 13 (trees).
- `cargo test` in `taajfs/`: 214 tests. Coverage: taajfs 95.4% (floor 95), fileserver 89.1% (floor 88).
- `make query64-test live64-test attrs64-test boot64-test`: the query test renames a directory of indexed files (`mv docs/old docs/archive`) and queries again.

## Not done

- **`name`, `size` and `modified` indexes**: the next leftover.
- **A directory's records are not taken out when the last indexed file under it goes**, only when the directory does. A directory once on the way to an indexed file keeps its two records while it exists.

## What I learned

- A test that wanted a long name found a wrong number I had carried through a whole design. Read a limit off the code, not off memory.

## Testing note

- `cd taajfs && cargo test`: "214 passed". `renaming_a_directory_writes_two_records_not_every_path_under_it` compares the blocks a rename writes.
- `make query64-test`: the disks are made at version 13, and `tfstool fsck` checks the names tree after the boot.
