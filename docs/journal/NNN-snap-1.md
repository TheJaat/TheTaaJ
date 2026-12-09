# Snapshots of a TaajFS volume (snap-1)

*Journal entry #NNN · snap-1, written on TheJat-WSL, 2026-12-09, the night the user asked for every item's next real step. J114, in the `taajfs` lane; stacked on own-index-1. TaajFS version 15.*

## Why

TaajFS never writes over a committed block: a change writes new blocks up to a new root, and one superblock write publishes it. So the tree as it was before a change is still on the disk, whole, until the free map gives its blocks out again. Keeping it is nearly free. ZFS, Btrfs and APFS do the same, and it is what a failed update needs (J102): keep the tree before it, and go back.

## What it is

- **A snapshot is a directory entry.** The root has a hidden directory, `SNAPSHOTS_DIR` (`"\x7fsnapshots"`: DEL first, like the inode table and the indexes, so no path can name it). Each entry in it is a root directory: the live root as it was when the snapshot was taken, less the snapshots' directory itself. A snapshot therefore holds no snapshots, and deleting one frees exactly what only it reached.
- **Taking one** (`Volume::snapshot(name)`) writes at most a copy of the root's directory without that entry, and the entry. Every other block is shared with the live tree. The live tree goes on changing as before; a block it replaces stays on the disk while a snapshot reaches it.
- **Version 15** (`VERSION_SNAPSHOTS`) is raised by the first snapshot. Older code would free a block a snapshot still reaches the first time the live tree stopped reaching it, so it must refuse the volume.
- **The free map.** A block is free only when neither the live tree nor any snapshot reaches it:
  - An ordinary commit compares the old and new trees as before (`changed_blocks`), skipping the snapshots' directory, which is unchanged. It then keeps used every "gone" block that a snapshot reaches (`tree_changes`). The blocks the snapshots reach are walked once and kept with that directory's pointer (`pinned`); since snapshots never change, they are walked again only after one is taken or deleted.
  - A commit that takes or deletes a snapshot walks the new tree instead. A comparison would count a new snapshot's shared blocks as new, and a deleted one's shared blocks as gone. Snapshots are rare; writes are not.
  - `mark_tree` walks the live tree, then each snapshot as a tree of its own. A block shared between trees is no fault; one reached twice within a tree still is.
- **Deleting one** (`delete_snapshot`): what only it reached is free. The last one takes the directory with it, so the root is as a volume's that never had a snapshot.
- **Rolling back** (`roll_back(name)`): the live root becomes the snapshot's root with the current snapshots' directory put back. Every change since then is gone, its blocks freed. The indexes, the names map and the inode table are inside the root, so they go back with it. All the snapshots stay, so a roll back can be followed by a roll forward.
- **Reading inside one**: `snapshot_list`, `snapshot_lookup`, `snapshot_read_at` (as `list_in`, `lookup`, `read_at`). A second name of a file resolves through the snapshot's own inode table.
  - The `FileInfo` of a file in a snapshot has a path no change can name (`"\x7fsnapshots/NAME/..."`). So `read_at` given one by mistake reads it, and keeps no access time on the live file of the same path.
- **The check** (`check.rs`):
  - It walks each snapshot after the live tree, with the same checks, a block bitmap of its own for "reached twice", and data blocks already read through their checks not read again.
  - The counts of files and directories it reports are the live tree's.
  - What is wrong inside a snapshot is reported as one problem, the snapshot's. Repair deletes it ("deleted it: the snapshot "s" is damaged: ... - a snapshot cannot be mended"), since a read-only tree cannot be written to mend it.
- **`tfstool snapshot IMAGE take|delete|rollback|list|ls|get`**. `tfstool dump` shows the snapshots' directory and its entries, and says what version 15 holds.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where snapshots live | A hidden directory of the root, each a root directory | A list in the superblock: a new superblock layout and a second kind of pointer to keep checked; one more slot in a sector that has few left |
| What a snapshot's root holds | The live root less the snapshots' directory | The live root as it is: each snapshot would hold the older ones, and deleting one would free nothing they share |
| Freeing with snapshots | The comparison as before, less what a cached walk of the snapshots reaches; a walk when the snapshots change | A walk at every commit: what entry 080 removed (a write cost a walk of the whole volume). Reference counts per block: a write to every shared block's count, a new on-disk structure |
| Roll back | The snapshot's root plus the current snapshots | Copying the snapshot's files back: slow, and the indexes and inode table would have to be rebuilt |
| Damage inside a snapshot | One problem; repair deletes the snapshot | Mending it in place: it is read only, and other snapshots may share the block |
| `upgrade` (fsck --upgrade) | Rewrites the snapshots' trees too: every block checked | Skipping them: their old-layout blocks would stay unchecked |

## Bugs

1. **Found in review: a file of a snapshot given to `read_at` would set the access time of the live file of the same path.** `read_at` keeps access times through `FileInfo.path`, and a snapshot's file had the path it has inside the snapshot. Fix: such a file's path starts with the snapshots' directory's name, which no change accepts, so the access time is not kept. Proof: the test reads a snapshot's `big` through `read_at`, with access times on and the clock moved, and the live `big`'s time is unchanged. A read of the live file in the same test does change it, so the test would see the fault.
2. **Found while designing, before any code: `rebuild_free_map` set the held changes' new blocks from `changed_blocks`.** With a snapshot taken while holding, those would include committed blocks the snapshot shares. A later commit that compares rather than walks would then free them. Fix: the new blocks are those the held tree marks that the committed one did not. Proof: `snapshots_taken_and_deleted_while_changes_are_held`, with the test build's check of the map against a walk at every commit.
3. **My test's mistake, not the code's:** an INT32 attribute indexed as INT64 is in no index, and the first run found nothing.

## How I checked it

- `cargo test` in `taajfs`: 224 tests, 8 new:
  - a snapshot kept while every kind of change is made (write, truncate, rename, delete, a second name, attributes, indexes);
  - blocks freed only when no snapshot reaches them;
  - three generations with the middle one deleted;
  - roll back and forward, the indexes with them;
  - snapshots taken and deleted while changes are held;
  - a power cut at every write of take, roll back, write and delete (`check` clean after each, and the snapshot as it was);
  - a damaged snapshot found and deleted by repair;
  - a volume raised from version 7, upgraded with its snapshot;
  - the every-version check, now with 15 (files counted are the live tree's).
- The test build compares the free map with a walk of every tree at every commit (`check_against_walk`). Every snapshot test runs under it.
- `fileserver`: 92 tests; `tfstool`: its tests, and the new commands by hand (take, list, ls, get, rollback, delete; `fsck` clean at each step).
- `make coverage`: taajfs 95.6% (floor 95).

## Not done

- **On TheTaaJ:** the file service has no request for snapshots yet, and there is no `snapshot` program. Next step (snap-2): a request (take, list, delete, roll back) in the file service's protocol, a program, and a boot test (query-test's way), with J102's update taking a snapshot before it starts.
- **A writable clone** (J114's last part): a snapshot's tree as a new directory of the live tree. Its second names point into the snapshot's own inode table, and its files may be in the snapshot's indexes, so a clone must renumber them into the live table and indexes. Written down for snap-2 or later.
- **When a snapshot was taken:** not kept. A directory entry has no time of its own; `snapshot_list` of the root gives the root's times as they were.

- **J114's row** is not changed here: it was added by MaK-WSL's `spawn-1`, which this branch (stacked on own-index-1) does not have. It gets "first step done (entry NNN)" in a later branch, once both are merged.

## What I learned

- Copy-on-write makes a snapshot one pointer. The work is all in freeing: "the old tree's blocks are free once the new one is committed" is a rule every part of the free map had built in, and each place had to learn the exception.

## Testing note

- `cd taajfs && cargo test`: "224 passed".
- `tfstool snapshot v.img take before`, a change, `tfstool snapshot v.img get before a` gives the old contents; `tfstool fsck v.img` says "version 15" and "clean".
