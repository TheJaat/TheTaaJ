# A copy of every metadata block, and mending from it (copies-1)

*Journal entry #NNN · copies-1, written on TheJat-WSL, 2026-12-09, the night the user asked for every item's next real step. J116, in the `taajfs` lane; stacked on snap-1. TaajFS version 16.*

## Why

Since entry 282 every block TaajFS reads through a pointer is checked against the CRC32 the pointer carries. A bad block is found, but it is lost: a damaged directory block loses every name in it, a damaged inode loses its file, and repair can only remove them. ZFS and Btrfs keep two copies of their metadata (ZFS's "ditto blocks", Btrfs's DUP profile), and a scrub reads everything and mends the bad copy from the good one. J116 asks for the same.

## What it is

- **Version 16** (`VERSION_COPIES`): every metadata block has a copy, written with it:
  - directory blocks and hashed indexes;
  - inodes, symbolic links among them;
  - a file's index blocks and its attribute block;
  - the free map's index and chunks.

  Data blocks have none. Older code would give the copies out as free blocks, so it must refuse the volume.
- **Where the copy is:** at a fixed place, `copy_of(total, n)`, half the data area further on, wrapping. Nothing records it: a pointer to block `n` carries `n`'s CRC32, and the copy is believed only if it matches that. One damaged stretch of the disk does not take both.
- **Writing:** `write_meta` allocates a pair, the lowest block whose copy's place is free too (`allocate_meta`), and writes both. Every metadata writer goes through it; the data writers do not.
- **Reading:** `read_checked`, which every metadata read goes through, reads the copy when the block cannot be read or is not what its check says. A volume with one bad copy of something reads as if nothing happened.
- **The free map:** every walk that counts a metadata block counts its copy:
  - `mark_one_tree`;
  - `changed_blocks` and `subtree_blocks`, for what a commit frees and uses;
  - the map's own blocks.

  So a copy is used exactly while its block is. The test build compares the map with a walk at every commit, as before.
- **Turning it on** (`Volume::allow_copies`, `tfstool copies IMAGE`) writes every metadata block of the live tree and of every snapshot again, each with its copy, together with the free map, in the one commit that raises the version. On a volume of 16, every metadata block has its copy. A volume too full for the copies is left as it was, version and all. The commit that raises it walks the new tree, as a snapshot's commit does, since the old tree has no copies to compare.
- **The scrub is the check:** `tfstool fsck` reads every block. On a volume of 16, `check` also reads each metadata block's copy:
  - a copy that is not what was written is `Kind::Copy`;
  - a block that is not, with a good copy, is `Kind::Mend`, and the walk goes on with the copy.

  `fsck --repair` writes the bad one again from the other, in place. Those are the bytes the pointer's check already says, so nothing that points to it changes, and a power cut while writing leaves the other one whole. Only when both are bad is the entry lost, as before (the message says "and so is its copy").

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where a copy is | A fixed function of the block's number, the check telling a copy from a stranger | Two numbers in every pointer: a new pointer layout in every block that holds one. A table of copies: one more structure every commit writes |
| How far away | Half the data area | The next block: one bad stretch of the disk takes both |
| What is copied | Metadata only | Data too: double every write. "Chosen files" (J116's last part) is a per-file choice for later |
| Turning it on | Every metadata block written again in the commit that raises the version | Copies from then on only: a walk could not tell which blocks have one |
| Mending | In place, from the other copy | A new block and a new path to the root: a commit for each mend, and the damaged block's neighbours rewritten for nothing |
| Mending in normal reads | No: a read only falls back to the copy | Writing while reading: a read-only mount, or a reader with no right to write, would have to be told apart |
| Index files' data | No copies: they are file data | Copies: repair already makes the indexes again from the tree (entry 358) |

## Bugs

1. **An attribute block had no copy after `allow_copies`.** Evidence: the first check after it found "the copy of block 5, block 2052, is not what was written", at the inode table's file 2. Cause: `upgrade_directory` writes each inode again but kept the pointer to its attribute block, so that block was never written with a copy. A symbolic link's inode was kept as it was too. Fix: with copies on, both are written again. Proof: `a_volume_with_copies_checks_clean_and_keeps_them_through_changes`, and the damage test, which damages an attribute block and has it mended.
2. **A failed `allow_copies` left the volume at version 15.** Evidence: `copies_that_do_not_fit_leave_the_volume_as_it_was` found the version raised and the copies not there. Cause: it raised the version to 15 with a commit of its own before the rewrite that failed. Fix: the version is raised by the rewrite's own commit, straight to 16. Proof: the same test.
3. **My test's mistake:** the damaged file was named by its inode table path, not "big", because it is numbered.

## How I checked it

- `cargo test` in `taajfs`: 228 tests, 4 new:
  - every kind of change on a volume with copies (write, rename, delete, attributes, truncate, a snapshot taken and deleted, held changes), then everything deleted, with nothing leaked;
  - a directory block, an inode, an index block and an attribute block damaged at once: the files read whole; the check names the four to mend; repair mends them, after which each block equals its copy;
  - a copy damaged and mended; both copies damaged, and the entry lost;
  - a power cut at every write of `allow_copies` and a write after it: clean, and the old or the new;
  - a volume too full for its copies, left as it was.
- `fileserver`: 92 tests. `make coverage`: taajfs 95.5% (floor 95).
- By hand: `tfstool copies` on an image, a byte flipped in block 2, `tfstool ls` unaffected, `fsck` saying "mended from its copy", `fsck --repair` then clean, and the file's bytes equal to the original.

## Not done

- **On TheTaaJ:** the file service mounts and writes version 16 (the same `taajfs` code), but no disk is made with copies yet, and there is no scrub program on TheTaaJ (there is no `fsck` there either, entry 282). Next: the test disk made with `tfstool copies` for one boot test, and a scrub request in the file service.
- **Copies of chosen files' data** (J116's "and of chosen files"): an attribute asking for it, and the data writers using `write_meta` for that file.
- **Reads do not mend:** a block read from its copy stays bad on the disk until a check mends it.

## What I learned

- The CRC32 a pointer carries (entry 282) is what makes a copy at a fixed place possible: a block found where a copy should be is believed only if its sum is the one the pointer says, so nothing needs to record where the copies are.

## Testing note

- `cd taajfs && cargo test`: "228 passed".
- `tfstool copies v.img`, a byte of a metadata block flipped, then `tfstool fsck v.img`: "mended from its copy - block N is not what was written ...; its copy, block M, is - read from it". `tfstool fsck v.img --repair`, then "clean".
