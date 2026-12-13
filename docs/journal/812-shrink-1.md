# Shrinking a TaajFS volume over blocks in use, offline and online (shrink-1, J118)

*Journal entry #812 · shrink-1, written on TheJat-WSL, 2026-12-12. J118's remaining half, after names255-1 (grow, and shrink over free blocks only) and fstools-1 (growfs online). Based on `snap-3`, so snapshots and clones (J114) are covered. TaajFS version unchanged; TheKernel unchanged (86788af).*

## Why

names255-1 made `Volume::resize`, but a shrink only worked over free blocks: if any block at or past the new end was in use, it failed with `Error::InUse(n)` and changed nothing. Its design table said why: "Moving them: every pointer to a moved block changes, up to the root. Its own step." On a copy-on-write volume whose allocator hands out the lowest free block, the tail is usually free, but not after a volume has been nearly full, been grown, or kept snapshots. There was also no way to shrink a mounted volume: RESIZE refused anything smaller, so a shrink meant tfstool on an unmounted image.

## What it is

**1. Moving what is past the end (`taajfs/src/volume.rs`, `move_below`).** Before the shrink's own commit, every block at or past the new end is copied below it, and every block that points to a moved one is written again, up to the root. It is a copy-on-write change like any other, so it is one commit: a power cut leaves the tree before it or the tree after it.
- **Every tree:** the live tree, each snapshot and each clone, walked the way `mark_tree` walks them. The whole volume's snapshots' directory holds trees. A snapshot's own snapshots' directory, if it had one, is only blocks.
- **Every kind of block:** directory chains and hashed directories' indexes (versions 7 and 8), inodes, attribute blocks, version-8 index blocks at one or two levels, version-1 index blocks (numbers alone), data blocks, holes and compressed clusters' markers (left alone), inline files and symbolic links (no blocks). Names in the inode table (`TYPE_LINKED`) are numbers, so they are skipped. B-tree indexes and the names map address their nodes as file blocks, so moving their data blocks is enough.
- **Shared stays shared.** `Moves` maps each old block number to its new pointer. A block that two trees reach is moved, or written again, once, and both get the new pointer. This includes the blocks after the first one in a directory's chain, which two versions of that directory share.
- **A ceiling on allocation.** While the move runs, nothing at or past the new end is handed out (`ceiling`, checked by `allocate`, `first_free` and `allocate_meta`). That includes the commit's free map.
- **If it does not fit:** `Error::InUse(n)` (n being how many blocks in use were past the end), and nothing changed. `change` gives back what the attempt took, and the generation is the same.

**2. What a shrink leaves free.** A shrink is refused unless what the volume holds, plus what any change must leave free (`reserve` with `Spending::Change`: the free map's worst case and the spare that lets a full volume be made emptier), fits in the new size. Before this, a shrink over free blocks could leave a volume with no room to delete anything.

**3. Copies (version 16).** As before, `resize` drops the copies, shrinks, and makes them again. The move runs without copies. If the copies don't fit at the new size, the old size and the copies are given back (names255-1), and what moved stays moved.

**4. `allow_copies` writes a block shared by trees once (`upgrade_directory`, `done`).** It recursed into the snapshots' directory as a plain directory, so every snapshot and clone got its own copy of all the metadata it shared with the live tree. On the test volume (a live tree, a snapshot and a clone) that took 1299 blocks without copies instead of 623. It now keeps each old directory and file's new pointer, as the move does. This matters to the shrink because the copies are made again after it, and it matters to any volume with snapshots that turns copies on. `upgrade` (fsck `--upgrade`) goes through the same function.

**5. tfstool:** `shrink IMAGE BLOCKS` is unchanged in form. It now moves what is past the end; the image is cut after, and left as it was if refused.

**6. Online (`fileserver`, `user`).**
- **RESIZE** makes the volume smaller only when its `data` is `[1]` (`RESIZE_SMALLER`). Without it, smaller is BadRequest as before, so `growfs` stays never-smaller. With it: `Store::shrink(blocks)`. A size of 0 is BadRequest, bigger than the volume is BadRequest, and a shrink that doesn't fit is Full. It answers Busy while a scrub or trim runs. It is the same admin request, so the same right: ReadOnly on a channel for reading. Other stores answer NotSupported, and so does an encrypted TaajFS volume. mnt passes it on. fs logs `[fs] the volume shrunk: OLD -> NEW blocks`. The idl comment changed; the layout didn't, so abi.lock is unchanged.
- **`taaj::files::Files::shrink(path, blocks, patience)`**, and **`shrinkfs [PATH] BLOCKS`** (exit 0 shrunk, 1 doesn't fit, 2 otherwise).
- `Volume::resize` refuses inside a clone (`Error::InClone`), which no caller did, but nothing stopped it.

**7. The boot test (`tools/shrink-test.sh`, `make shrink64-test` / `aarch64-shrink-test`).** Two CPUs.
- **Here:** the system disk is grown by 1024 blocks; a filler takes the free blocks below the old end, less 12; `high` (2000 lines) is put, so it reaches past the old end; the filler is removed; a snapshot `before` and a clone `trial` with a file of its own.
- **There:** `shrinkfs /tmp 10` and `shrinkfs 100` refused; `shrinkfs OLD`; `wc /high`; a file written after; `snap list`, `snap clones`.
- **Here again:** the live superblock says OLD blocks; high in the live tree and in the snapshot are byte for byte what was put; the clone's file and the new file are there; fsck is clean.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How blocks move | One walk of every tree, copying what is past the end and writing again what points to it, memoized by old block | Rewriting each file through the normal write path: per tree, so a block shared by a snapshot would be copied once per tree, and file times would change |
| Commits | The move, then the shrink (two) | One commit for both: needs the move to know the new size's free map, and gains nothing - a cut between leaves a sound volume of the old size, its tail free |
| The move's format handling | Parse and write back each block in its own layout (DirBlock, Inode); index and hash blocks patched in place | Raising old layouts first (`upgrade`): writes every block of the volume, not only what moved |
| Copies | Dropped, the move, made again (as names255-1) | Moving with copies at the new size's places: every metadata block's copy moves with a new size anyway (`copy_of` depends on it), so it is `allow_copies` either way |
| Online shrink | RESIZE with `data` [1]; `shrinkfs` | RESIZE smaller with no flag: `growfs 100` typed by mistake would shrink a volume |
| The room a shrink leaves | What any change leaves (`Spending::Change`) | None: a volume shrunk to exactly what it holds cannot delete a file |
| Encrypted volumes | Refused, with a clear message (Not done) | Moving the seal tree: see Not done |

## Bugs

1. **Shrinking un-shared what snapshots shared.** Evidence: after the move, the live tree and the snapshot each reached 600 blocks as before, but together 635 instead of 620. Cause: two versions of a directory share the blocks after the first changed one in their chain, and `moved_chain` wrote each block again for each version; version-1 index blocks had the same gap. Fix: the memo is looked up for every block of a chain and every old index block. Proof: `a_shrink_moves_every_tree_past_the_new_end_below_it` asserts the volume uses no more blocks after the move than before.
2. **`allow_copies` copied snapshots' metadata once per tree** (copies-1's, found here). Evidence: a volume with a snapshot and a clone used 1299 blocks after its copies were dropped, against 623 before they were made. A shrink with copies then found no room to make them again, gave back the old size, and failed to make them there too: the volume was left without copies. Fix: `upgrade_directory` memoizes, as the move does. Proof: `a_shrink_with_copies_moves_them_too`, including a shrink too small for the copies that gives back the old size with them.
3. **A shrink could leave no room to change anything.** Evidence: a shrink to what the volume held plus one block succeeded. Fix: a shrink keeps what any change leaves free. Proof: `a_shrink_that_does_not_fit_changes_nothing`.

## How I checked it

**Host:**
- `cd taajfs && cargo test`: 302 unit tests and 13 encrypted ones pass. New:
  - **every tree moved:** a volume with everything given out past block 3000 of 4096 (directories three deep, a hashed directory of 300 files, files of no, one and two levels of index, a hole, a compressed file, inline files, a symbolic link, a second name, an attribute and its index, quotas, a snapshot and a clone with a change), shrunk to 2400. Nothing is used past the end, the volume uses no more blocks than before, every file of every tree reads as written (before and after a remount), the check is clean, and changes in the live tree, the clone and a snapshot delete work after.
  - **doesn't fit:** too small for the data, and too small for what a change leaves free: both InUse, with the size, free count and generation unchanged; then one that fits.
  - **with copies:** a shrink too small for the copies gives back the old size with them; one that fits makes them again at their new places, and a scrub finds nothing to mend.
  - **a power cut at every write** of a shrink that moves everything above: after each cut the check is clean, the size is old or new, and every file of every tree reads as written.
  - **version 1's and 7's layouts:** a file of 1100 blocks in index blocks of numbers alone, and a hashed directory of 600 names whose index holds numbers alone, moved and shrunk, clean.
  - The tests before it (grow and shrink over free blocks, copies, the map past the end, cuts while growing and shrinking) pass unchanged.
- `cd fileserver && cargo test`: 122 pass. `a_volume_grows_online_to_its_disk_and_shrinks_only_when_asked_to`: smaller without the flag is BadRequest; with it, too small is Full, bigger or 0 is BadRequest, and a channel for reading is refused. A shrink from 1024 to 300 moves a file from past block 560, and it reads back after a remount; RamStore says NotSupported; clean.
- `cd tools/tfstool-rs && cargo test`: 15 pass. The new test: a file past the end with a snapshot holding a big one is refused, the image left as it was; with the snapshot deleted, it is shrunk, the image cut to the new size, and the file reads back. fsck is clean.
- `make idl-check` passes.
- Coverage (`tools/coverage.py`): taajfs 95.1% (floor 95; the first run was 94.8%, so the version-1 test's file was made big enough to have index blocks, and the version-7 hashed directory was added), fileserver 88.9% (floor 88).
- `make unsafe-check`: every unsafe block, impl and public unsafe fn says why. Its first run caught one of mine from fstools-1, in `libc/src/quota.rs`: a SAFETY comment above a match arm instead of on the line above the `unsafe` block. Moved here.

**Boots, one at a time under the lock:**
- `make shrink64-test` passed:
  ```
  shrinkfs: /tmp: this volume is not made smaller (not TaajFS, or encrypted)
  shrinkfs: /: what the volume holds does not fit in 100 blocks
  [fs] the volume shrunk: 5120 -> 4096 blocks
  shrinkfs: /: 5120 -> 4096 blocks
  /high: 2000 lines, 16000 words, 68893 bytes
  written after the shrink
  snap: 1 snapshots
  snap: 1 clones
  ```
  `high` is 17 blocks, and the filler left 12 below the old end, so at least 5 were past it, in the live tree and the snapshot. On the host: the live superblock says 4096, high in the live tree and in the snapshot is byte for byte what was put, the clone's file and after.txt are there, and fsck is clean.
- `make aarch64-shrink-test` passed, the same lines.
- Also passed: `fstools64-test` (growfs and RESIZE as before), `scrub64-test` (copies, made by the memoized `allow_copies`), `snapshot64-test`, `boot64-test` (with `-o smp64-test`) and `aarch64-test`. Logs in ~/.cache/shrink-1.

## Not done

- **Encrypted volumes (K184) are still refused,** now with "its seal tree is past its last block, and moving it is not done". A shrink must move the seal region to the new end. Its pieces have two places and two copies, and a cut at any write must leave either the old region, intact and named by the old superblock, or the new one. The new region can be written into blocks the move freed below the old end, but only if it fits there (shrinking by less than the region's size would overlap the old region), and every leaf for the blocks that remain must be copied with its seals. That is its own step: `Sealed` would need to re-place its region, which today it only places at mkfs.
- **A volume with copies shrinks only as far as the copies' pairs fit.** A metadata block's copy is half the volume away (`copy_of`). After the move packs everything low, the pairs left at a small new size are few, so such a shrink gives back the old size (with its copies). Spreading data, or placing copies differently, would let it go further.
- **The move reads every metadata block of every tree,** as a walk does, even if little is past the end. A shrink is rare. A walk that skipped subtrees with nothing past the end would need to know which those are, and that takes the walk.
- **The disk or partition isn't made smaller online.** The volume no longer reaches its end, and growfs can take it back. Shrinking a partition belongs to the partition tools.
- **J118's row** lives on `spawn-1`'s README table (MaK-WSL's), as names255-1 said.

## Testing note

- `cd taajfs && cargo test shrink`: the new volume tests (and names255-1's); `cargo test copies` for the copies.
- `make shrink64-test` / `make aarch64-shrink-test`: one boot each, two CPUs, a few minutes.
- By hand: `tfstool grow v.img N`, fill it, put a file, delete the filler, `tfstool shrink v.img OLD`, `tfstool fsck v.img`. On TheTaaJ: `shrinkfs / BLOCKS`, then `df`.
