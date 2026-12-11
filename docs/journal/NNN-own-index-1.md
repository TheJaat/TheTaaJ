# A file's own name, size and time indexed: TaajFS version 14 (own-index-1)

*Journal entry #NNN · own-index-1, written on TheJat-WSL, 2026-12-09. The third of the storage lane's leftovers, after index-tree-1 and names-tree-1.*

## Why

Since query-1, a query could ask about `name`, `size` and `modified`, but only to narrow what an attribute's index had found: `size > 1000000` alone was refused, because no index held it. These are the questions people ask most ("what is big", "what changed today", "where is report.txt"). They were left out because indexing them means numbering every regular file on the volume, and keeping the indexes true on every write.

## What it is

- **`make_index` takes `name`, `size` and `modified`**, each of one type only:
  - `name` as a string: one key per different last part of the file's names (a file with two names in different directories, both called `a`, has one key).
  - `size` as an int64: the file's bytes.
  - `modified` as a time, in seconds, as a query compares it.
  - Any other type for them is refused (BadSize).
- **Only regular files are held.** A symbolic link has a size and a time, but they are not what anyone searching for files means.
- **`query::Indexed`** is a file as an index sees it: its attributes and, for a regular file, its size, time and the last parts of its names. `Indexed::keys(name, kind)` gives the keys an index holds it by. Building an index, keeping it, and the check all ask it, so they cannot disagree.
- **The volume keeps them true**:
  - **A new regular file**, where such an index exists, is numbered in the inode table as it is written, named in the names map, and put in every index (`own_made`, from `rewrite_path_from`).
  - **A write, truncation or new time** of a numbered file replaces its entry in the inode table; `own_changed` compares the old and new inode's size and time (in seconds) and moves its keys only if they differ.
  - **A rename, link or unlink** changes the `name` index: a key goes only when no other name of the file still ends the same.
  - **A file's last name going** takes it out of every index, by its attributes, size, time and name read before it went (`LastFile`).
  - `own_indexed` asks whether the tree has such an index. Every new file asks, so the answer is kept with the pointer of the indexes' directory it was read from.
- **Version 14 (`VERSION_OWN_INDEXES`)**, raised only when the first index of a file's own field is made. A volume with only attributes' indexes stays 13.
- **The check** compares those indexes with every regular file. A regular file with no number, where one is indexed, is reported as such ("has size, and no number for the index of it to hold"); repair makes the indexes, and the numbers, again.
- **Programs**: `index make size` picks int64 by itself, `modified` time, `name` string; `-t` still names a type. The planner (`query::plan`) uses these indexes when they exist, so `size > 100 && name == "c*"` is answered from them.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which files | Regular files only | Symbolic links too: their sizes are their targets' lengths, never what is searched for; directories have no number to hold |
| The `name` key | The last part of each name, one key per different one | The whole path: that is the names map's job, and a rename of a directory would change every key under it |
| `modified`'s unit | Seconds | Nanoseconds, as the inode keeps it: a query compares seconds, and every write in one second would move the key |
| Where the keeping happens | Where an entry of the inode table or of a new file is written (`rewrite_path_from`) | In each of `write_at`, `put_at`, `truncate`, `set_times`, `create`, `touch`: every new write path would have to remember |
| A new version | 14, only for these indexes | Staying 13: older code reading a disk with a `size` index would leave it wrong on the first write, and its fsck would then call the disk damaged |
| Is an index there? | Asked once per indexes directory, and kept with its pointer | Asked on every write: one more directory read per file written |

## How it was written

`Indexed::keys` first, so building, keeping and checking share one answer. Then the planner's refusal of these names was taken out, then `make_index` let them in, then the build. Last, the keeping, in `rewrite_path_from` rather than in each write function as first planned (see Bugs).

## Bugs

1. **I first meant to add the keeping to each public write.** There are eight of them, and a ninth later would quietly leave the indexes wrong. Every one of them ends in `rewrite_path_from` with a new entry for the file, which is where the hard links' inode table was already handled, so the keeping went there.
2. **The new version was nearly left out.** The tests all passed with the indexes on version 13. Only on writing the journal's "older code" sentence did it show that older code would leave a `size` index wrong without noticing. Version 14 is now raised by the first such index.
3. **A test borrowed an index mutably twice** (its body and its inode for the reader). It was split into one borrow of the index.

## How I checked it

- **New volume tests**:
  - `a_files_own_name_size_and_time_are_indexed_and_kept_true_by_every_change`: with all three indexes, through a write, a truncation, new files, a new time, a rename, a link, both names removed, a rename over a file and a rename of a directory, checked clean between groups; a symbolic link left out; an attribute's index used beside them; the three removed and a file written after. It also checks that an attribute's index alone leaves the volume at 13, and a `size` index raises it to 14.
  - `a_power_cut_while_a_file_whose_size_is_indexed_is_written_leaves_old_or_new`: cut at every write of a write and a new file, the volume checks clean and the index holds the old size or the new one, never both or neither.
  - `a_files_own_fields_not_in_their_index_are_found_by_the_check`: a record taken out of the `size` index, and a file made with no number, are each reported.
- **`check`'s every-version test** covers 14, with `size` and `name` indexes and a file written after.
- **The file service's test**: `size` with the wrong type is BadRequest.
- `cargo test` in `taajfs/`: 217 tests; `fileserver/`: 92. Coverage: taajfs 95.4% (floor 95), fileserver 89.1% (floor 88).
- `make query64-test`: `index make size` at the shell, then `query -d /docs 'size == 6 && name == "c*"'`, on both CPUs; the host asks the disk the same after the boot, and `tfstool fsck` checks it clean.

## Not done

- **Both sides of an `&&` are read whole, then intersected** (`run_plan`): `size > 0 && name == "report.txt"` reads every file's `size` record to find one. Reading the narrower side first and checking the other file by file would be cheaper; that needs an estimate of each range's size.
- **Raising a volume to 14 numbers every regular file at once**: on a disk of many files, the first `index make size` writes the inode table and every directory once.

## What I learned

- A format change hides in "it works": every test passed without version 14. Writing down what older code would do with the disk found it.

## Testing note

- `cd taajfs && cargo test`: "217 passed". `a_files_own_name_size_and_time_are_indexed_and_kept_true_by_every_change` walks each change.
- `make query64-test`: "20 answers as they should be" on each CPU; its disk is version 14 after the boot.
