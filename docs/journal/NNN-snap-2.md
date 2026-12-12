# Writable clones, and a roll back that keeps what it undoes (snap-2, J114)

*Journal entry #NNN · snap-2, written on TheJat-WSL, 2026-12-12. J114's remaining half, after snap-1 (snapshots, roll back) and copies-1/-2 (copies, the scrub). Based on `tfs-crypt-4`, so encrypted volumes (version 21) are covered too. TheKernel unchanged.*

## Why

snap-1 made snapshots and a roll back, and said what was left: a snapshot is read only, so an update can't be tried on a copy of the tree without touching the live one. And snap-1's roll back threw away the tree it replaced: whatever the update did was gone, including anything worth looking at afterwards. J102's failed update wants both: try it on a clone, or roll back and keep the failed tree to look at.

## What snap-1 had, and what this adds

snap-1 kept each snapshot as a root directory in a hidden directory of the root (`\x7fsnapshots`). A block is free only when neither the live tree nor a snapshot reaches it: an ordinary commit compares trees and keeps what a cached walk of the snapshots (`pinned`) reaches; a commit that changes the snapshots' directory walks everything. snap-1 had `roll_back(name)` (the snapshot's root with the snapshots put back) and no file-service request.

**1. Writable clones (`taajfs/src/volume.rs`).**
- **A clone is a tree in the snapshots' directory,** under its name with the DEL byte first (`CLONE_MARK`), which no snapshot's name can hold. `clone_snapshot(snapshot, name)` adds the entry pointing at the snapshot's root: every block is shared.
- **Freeing is snap-1's, extended, not replaced.** Because a clone's entry is in the snapshots' directory, every place that keeps a snapshot's blocks keeps a clone's with no change: the walk (`mark_tree`), the cached `pinned`, the check, the scrub, grow, and old code that knows nothing of clones. So a block is free only when neither the live tree, a snapshot nor a clone reaches it.
- **`in_clone(name, work)`** runs any of the volume's operations on the clone, as if it were the live tree. `root()` reads the clone's root. `commit()` puts the clone's new root in its entry and commits the whole volume's root: one superblock write, as for any change. Held changes (`hold`) work inside a clone too.
- **A commit inside a clone walks the free map,** as one that takes a snapshot does. The snapshots' directory changed, so snap-1's rule already said "walk". It has to: a block the clone stopped reaching may still be the live tree's or another clone's, and only a walk knows.
- **Not inside a clone:** snapshots, roll backs, clones and a second `in_clone` (`Error::InClone`, NotSupported at the file service). **Quotas:** a clone is charged to no one, like a snapshot.
- `clones()` and `delete_clone(name)`. `snapshots()` no longer lists clones. The check names a damaged clone as one ("the clone "c" is damaged"), and repair deletes it as it deletes a snapshot.

**2. A roll back that keeps the live tree.** `roll_back_keeping(name, keep)`: in the one commit that makes the snapshot's root live, the live tree (less the snapshots) goes into the snapshots' directory as `keep`. A cut leaves the tree before, or the snapshot's with the old one kept, never one without the other. `rollback_name()` gives the default name: `rolled-back-SECONDS`, with `-2`, `-3`... if taken. `roll_back(name)` is `roll_back_keeping(name, None)`, as before.

**3. tfstool:**
- `snapshot IMAGE rollback NAME [--keep NAME | --no-keep]` now keeps the live tree by default, named by the time.
- `snapshot IMAGE clone SNAPSHOT NAME`, `clones` and `delete-clone NAME`.
- `snapshot IMAGE in CLONE put|get|ls|rm|mkdir ...` works in a clone.

**4. On TheTaaJ (`user/src/bin/snapcheck.rs`, `tools/snapshot-test.sh`).** snap-1 added no file-service request, so the boot test's program opens the volumes itself, as tfscrypt does. It works on a plain volume on the second disk and an encrypted one on the third: a snapshot, an update, a clone written in, a roll back keeping the update; then mounted again, checked, and the seal tree scrubbed. Two CPUs. The host then reads both with tfstool.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where a clone lives | An entry in the snapshots' directory, its name DEL first | A directory of its own (`\x7fclones`): every place that keeps snapshots' blocks (walk, pinned, check, scrub, grow, dump) would need a second case, and older code would free a clone's blocks |
| How a clone is written | `in_clone`: the volume's own operations, with root and commit pointed at the clone | A clone as a directory of the live tree (snap-1's note): its second names and indexes would have to be renumbered into the live tree's |
| Freeing after a change in a clone | Walk, as a snapshot's commit does | Comparing, less a cached walk of "everything else": the live tree changes between clone writes, so the cache would be keyed on its whole root, and a stale one frees a live block. A walk is right by construction; clone writes are rare next to live ones |
| The kept tree on a roll back | In the same commit, named by the time unless told | A snapshot first, then the roll back: two commits, and a cut between leaves an extra snapshot nobody asked for |
| Quotas in a clone | Charged to no one | Charged to the files' owners: the same files counted twice, once live and once in the clone |
| A new format version | None | 22: older code already keeps a clone's blocks (it walks it as a snapshot), and never writes into it |
| File-service requests | None (Not done) | New request numbers: the coordinator asked to be asked first |

## Bugs

- **My test's mistake: `Exists` from a snapshot named "s".** The scrub test's volume (`with_copies`) had taken a snapshot "s" already; the test now uses it.
- **Two borrows in one line** in the encrypted test (`v.read_all(&v.lookup(..))`): split.

No fault was found in the volume's code: each test passed on its first run, under the test build's check of the free map against a walk at every commit.

## How I checked it

**Host, `cd taajfs && cargo test`:** 297 unit tests and 13 encrypted ones pass. New:
- **a clone is a tree of its own:** every kind of change in a clone (write, overwrite a block, new file, rename, a second name removed, a directory), with the live tree and the snapshot unchanged. The clone's index is its own, the live tree changes on alone, every refusal inside a clone is checked, and a clone may share a snapshot's name. Clean before and after a delete.
- **changes held in a clone** commit with the live tree's in one superblock.
- **free space, every order:** a snapshot and two clones (one rewrites a 20-block file and adds 10 blocks, one deletes it and adds 4), deleted in all six orders. Each delete frees at least what only that tree reached; the volume is clean after each; at the end the free count equals the same live change made with no snapshot at all.
- **a cut at every write** of clone, two writes in the clone, roll back keeping, delete clone. After each cut the check is clean, the snapshot reads as before, and the live tree is the changed one, or the snapshot's with the changed one kept, never one without the other. The clone, if there, holds the snapshot's file or its own.
- **a roll back keeps the live tree** named by the time (`rolled-back-0`, then `rolled-back-0-2`), and can be rolled forward to.
- **the scrub over shared blocks:** a metadata block every tree shares, damaged, is mended once, and a second scrub finds nothing.
- **a damaged clone** is reported as a clone and deleted alone by repair.
- **encrypted** (`tests/sealed.rs`): clone, write in it, roll back keeping, with a cut at every write. Each cut reads as before or after and checks clean. Whole, each tree reads back after a remount, and deleting the clone frees its blocks. The seal tree's scrub finds nothing wrong, nothing is in the clear, and no block key is used twice.

**tfstool:** 14 tests; the new one runs every new command and fsck.

**Coverage** (`tools/coverage.py`): taajfs 95.2% (floor 95), fileserver 88.9% (floor 88).

**Boots, one at a time under the lock, two CPUs for the new one:**
- `make snapshot64-test` passed:
  ```
  [snapcheck] plain: a snapshot, an update, a clone written in, rolled back; the update kept as rolled-back-1797075781; 4031 blocks free before, 4030 after
  [snapcheck] plain: mounted again, rolled back, the kept tree and the clone as left, clean
  [snapcheck] encrypted: a snapshot, an update, a clone written in, rolled back; the update kept as rolled-back-1797075781; 3899 blocks free before, 3898 after
  [snapcheck] encrypted: mounted again, rolled back, the kept tree and the clone as left, clean, 2 seal-tree pieces sound
  [snapcheck] every check held
  ```
  The update's blocks stay used after the roll back because the kept snapshot holds them. On the host, for both volumes: app.cfg is version 1, update.bin is gone from the live tree, the kept snapshot holds the update, and the clone holds trial.txt and its own app.cfg. fsck is clean, and none of it is in the clear on the encrypted disk.
- `make aarch64-snapshot-test` passed, the same lines.
- Also passed: `scrub64-test` (the scrub's walk is snap-1's, now over clones), `boot64-test` (with `-o smp64-test`) and `aarch64-test`. Logs in ~/.cache/snap-2.

## Not done

- **File-service requests** for snapshots and clones (take, list, delete, roll back, clone, and reaching a clone's files). snap-1 added none, so none here. A clone could be served as its own file service, or as a path. The request numbers are the coordinator's to give.
- **A clone's writes walk the free map,** one walk of every tree per commit. Fine for trying an update; a clone used as a second working tree for long would want the comparison, with a cache of everything but the clone keyed safely.
- **Promoting a clone** (making it the live tree): `roll_back` takes snapshots only, and no snapshot can be taken inside a clone. A `promote` (the clone's root made live in one commit, as a roll back does) is small, and not asked for.
- **J102's update** still doesn't take a snapshot before it starts.
- **When a snapshot was taken** is still not kept, except in a roll back's default name.
- **J114's row** lives on `spawn-1`'s README table (MaK-WSL's), as snap-1 said.

## Testing note

- `cd taajfs && cargo test clone roll_back free_space scrub_reads`: the new tests; `cargo test --test sealed snapshots_clones`: the encrypted one.
- `make snapshot64-test` / `make aarch64-snapshot-test`: one boot each, two CPUs, a few minutes.
- By hand: `tfstool snapshot v.img take s`, a change, `tfstool snapshot v.img clone s c`, `tfstool snapshot v.img in c put f file`, `tfstool snapshot v.img rollback s`, `tfstool snapshot v.img list` shows `rolled-back-...`.
