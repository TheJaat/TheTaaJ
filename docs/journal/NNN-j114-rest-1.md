# A clone written in on the machine, watches told of a roll back, and when a snapshot was taken (j114-rest-1, J114)

*TheJat-WSL, 2026-12-19. On `mak-1222` (TheTaaJ 4ff06cb1b, TheKernel 7172015). J114's three leftovers after snap-1 (entry 472), snap-2 (805), snap-3 (806) and update-2. TheKernel unchanged.*

## Why

J114's row said what was left:

1. **Writing in a clone on the machine.** snap-2 made writable clones and snap-3 made, listed and deleted them through the file service, but a program on TheTaaJ could not reach a clone's files: writing in one was tfstool's `snapshot IMAGE in CLONE ...`, offline. A clone is for trying an update on a copy of the tree, which has to happen on the machine.
2. **Watches told of a roll back.** A roll back changes every file at once, behind the requests watches follow (J69). A watcher on a directory heard nothing although its files went back. The same holds for a clone made or deleted under a watched path, and for live queries (J113).
3. **When a snapshot was taken.** Not kept, except in a roll back's default name (`rolled-back-SECONDS`). `snap list` showed bare names.

## Design (written before the code)

### 1. A clone's files at `/.clones/NAME` (fileserver's DiskStore)

- **Where:** a directory named `.clones` at the root of every TaajFS volume the file service serves, like ZFS's `.zfs`. It's virtual: the DiskStore makes it, not the volume. `.clones` holds one directory per clone, and `.clones/NAME/...` is the clone's tree.
- **How:** every DiskStore method takes its path through one router, `DiskStore::on`. For `.clones/NAME/REST` it runs the volume's own operation on `REST` inside `Volume::in_clone(NAME, ...)`, snap-2's. Otherwise it runs on the live tree as before. No Store method changes its contract, and nothing above the store (nodes, the MAP cache, watches, locks, views) needs to know. They key on paths, and a clone's paths are distinct from the live tree's.
- **`.clones` itself:** listed (each clone a directory), stat'd and described as a read-only directory owned by root (mode 0o555). Anything that would change it is refused with NotPermitted. Clones are made and deleted with `snap clone` / `snap delete-clone`, so `mkdir /.clones/x` and `rm /.clones/x` are refused. Making `.clones` in the root is refused with Exists.
- **Hidden from the root's listing,** as ZFS hides `.zfs` by default: `ls /`, `find /` and copies of the whole tree don't walk into every clone. It is reachable by name. A file or directory called `.clones` that a volume already had (written offline) is shadowed while served, and still reachable with tfstool.
- **Across the boundary:** a rename or a hard link between the live tree and a clone, or between two clones, is refused with CrossMount (EXDEV). They are different trees, and `mv` copies across EXDEV as it does across mounts.
- **What a clone refuses:** volume-wide requests stay the live tree's: indexes made or removed, quotas, resize, scrub, trim, snapshots, roll backs and user keys. The per-file ones all work: read, write, truncate, make, remove, rename, link, symlink, attributes, query, times, owner and mode.
- **A file's identity (locks):** a clone's inode-table numbers are its own and may equal the live tree's. So `identity` in a clone is the number with the clone's place in a per-service table in the upper 32 bits. Two names of one clone file share their locks, and a clone file never shares a live file's.
- **Freeing:** a commit in a clone walks the trees for the free map (snap-2's rule, unchanged), one walk per committed request group. That's fine for trying an update. The boot test measures it.

### 2. Watches told of a roll back (and of a clone made or deleted)

Rejected: one OVERFLOWED to every watch. It's always correct ("anything may have changed"), but it tells a watcher of an unrelated directory to rescan for nothing, and most watchers would see no change at all. Also rejected: a new event code, which no client knows yet.

Chosen: **compare what each watch can see, before and after.** A watch sees one level (J69): a directory's names, or a file itself. So before ROLLBACK and CLONE make/delete, if anyone watches, the request loop takes a `Look` (fileserver's watch module) at each distinct watched path:
- for a file: its kind, size, change stamp, time, owner, group and mode;
- for a directory: the same for each name in it.

After the request succeeds it looks again and makes ordinary `Change`s:
- a name only before: Removed;
- a name only after: Made;
- a file whose kind differs: Removed then Made;
- one whose size, stamp, time or metadata differs: Changed;
- the watched path itself appearing or going: Made or Removed.

The changes are deduplicated and told through `Watchers::tell`, so views (K108) and full channels (OVERFLOWED) behave as for any request. A directory too big to compare cheaply (more than `LOOK_MAX` names) is not compared: its watchers hear OVERFLOWED, which already means "anything may have changed, look again". Live queries get `Change::new(Changed, "")`, which concerns every one of them (`Live::concerns`), so each runs its query again and sends only the differences.

*Changed while coding:* `Changed ""` would also have told a watch on the root "the root itself changed". Instead there is a new `What::Replaced`, which no watch is ever told as it is (`watch::event` gives None). It concerns every live query, as `""` does, and makes the MAP cache forget everything under its path. Since several watches can find one change, the changes are put in one order whichever watch found them: removals deepest first (a directory's names before the directory), then changes, then what was made, shallowest first. The changes are noted with the request's (`Nodes::note`), so they're told once the commit is on the disk, as any request's changes are.

### 3. When a snapshot was taken

- **Where:** in the snapshot's own entry in the snapshots' directory, in its `size` field. The field is u64 in every version-8 slot, and snapshots need version 15. A directory's entry has no other use for it, and no code reads it. The value is nanoseconds since 1970, from the volume's clock, with 0 meaning not known: a snapshot taken by older code, or with no clock. (Not `time_seen`, which files' times use: with no clock it falls back on the newest file's time, which would be a wrong "taken" time, not an unknown one. `Volume::clock_now`.)
- **No new version:** older code reads the entry as before. It writes 0 only when it rewrites the entry itself, which happens on a commit in a clone; then the time reads as not known, never as wrong.
- A clone's entry keeps when it was made, through every commit in it. A roll back's kept tree is stamped with the roll back's time.
- **Volume API:** `snapshot_times()` and `clone_times()` return (name, ns).
- **Protocol:** SNAPSHOT and CLONE get a new op 3, `SNAP_LIST_TIMED`: each record is the time (u64 LE) then the name as a text8. Op 1 is unchanged, so an older client still works, and the new client falls back to op 1 on BadRequest from an older service. No new request number.
- **Shown by:** `snap list` / `snap clones` (`  NAME  taken YYYY-MM-DD HH:MM:SS UTC`), and tfstool's `snapshot IMAGE list` / `clones` (same column).

## What changed

**taajfs (`volume.rs`).**
- `snapshot`, `clone_snapshot` and `roll_back_keeping` put the clock's time in the entry they write (the kept tree's for a roll back).
- A commit inside a clone writes the clone's entry with the time it was made: `Volume::clone` now carries it.
- `snapshot_times()` and `clone_times()` return names with times. `snapshots()` and `clones()` are as before.

**fileserver.**
- `disk.rs`: `Place`, `place()`, `CLONES`, and the routers `on`, `on_changed`, `on_named` and `on_two`. Every path method of `DiskStore` goes through them. `.clones` is listed, stat'd and described by the store itself. The root's listing leaves it out. `identity` in a clone carries the clone's id (`clone_ids`). `user_key_set` stays the live tree's.
- `watch.rs`: `What::Replaced`, `LOOK_MAX`, `Look`, `Watchers::look` and `Watchers::replaced`. `tell_one` with no bytes sends only an owed OVERFLOWED.
- `mapcache.rs`: Replaced makes everything under its path stale.
- `view.rs`: a user's view never shows `.clones`. See Bugs, 1.
- `lib.rs`: `protocol::SNAP_LIST_TIMED`, `timed` and `timed_list`. `Store::snapshot_names` and `clone_names` became `snapshot_list` and `clone_list` with times (`mounts.rs` and mnt's `Later` pass them on). `serve_admin` answers op 3.
- `idl/files.idl`: the ops written into Snapshot's and Clone's comments. `make idl` regenerated `protocols/src/files.rs`, `files.h` and `docs/protocols/files.md`. No layout changed, so `abi.lock` is unchanged.

**On TheTaaJ.**
- `common/serve.rs` (fs): before ROLLBACK and CLONE make/delete it takes a look if anyone watches. After success it clears the MAP cache (for clones too now, not only roll backs), notes the watches' changes and `Replaced ""` with the request's, and they're told after the commit.
- `files.rs`: `snapshots_timed` and `clones_timed`, falling back to names alone (times 0) on BadRequest.
- `snap list` and `snap clones` show the times.
- `snapcheck service` is the new boot check through the file service. Its manifest gains `uses writer from files`.

**tfstool.** `snapshot IMAGE list` and `clones` show the times (`when`, `date`).

**tools/snapshot-test.sh.**
- First boot: `snapcheck service` runs after `snapcheck /snap.key`, and its three lines are checked. The host checks the times of the volumes' snapshots and clones.
- Second boot: the shell makes two clones and writes in both at `/.clones/...`, reads one back, checks the live `app.cfg` is unchanged, lists `/.clones`, and is refused `mkdir /.clones/sneaky`. `snap list` and `snap clones` must show times.
- On the host: the clone `keep` holds what was written in it on the machine, its file isn't in the live tree, and `before-update` has its time.

## Bugs

1. **Found in review, before any boot: a user's view would have shown every home through a clone.** A view (K108) hides other users' homes and the private paths by their paths from the root (`home/bob`, `etc/users`). Under `.clones/trial/` the same files have other paths (`.clones/trial/home/bob`), which no rule caught: any logged-in user could have read another's files in a clone. Fix: `View::visible` hides `.clones` and all under it, as it hides REMOVED. Clones are the administrator's, made only on the root channel. Proof: the view test lists `.clones`, `.clones/c`, `.clones/c/home/bob/notes` and even `.clones/c/home/ann/x` (the user's own, but in a clone) as hidden, and `.clones2` as shown. A mutation removing the check fails it.
2. **My first design for watches told a root watch of itself.** Live queries were to be told by `Changed ""`, but `watch::event` would turn that into CHANGED for a watch on the root. Found while writing `replaced`, before a test: hence `What::Replaced`, never told to a watch.
3. **The first order of the changes depended on which watch found them first.** A watch on `.clones` and one on `.clones/c` both find `.clones/c` removed. Deduplicating kept the first, so the watch on `.clones/c` heard "removed" for itself before "removed f" for its file. Caught by `a_clone_made_and_deleted_is_told` on its first run. Fix: one order for all, whichever watch found a change (see Design 2).
4. **Boot setup, not code:** with `kernel` a symlink to a worktree elsewhere, the kernel's `path = "../../heap"` dependencies resolved beside the worktree, and `make iso64` failed. The kernel and bootloader worktrees were moved (`git worktree move`) into the branch's own `kernel/` and `bootloader/`.

Every other test passed on its first run. Both snapshot boots passed on their first run.

## How I checked it

**Host.**
- `cd taajfs && cargo test`: 385 unit tests (1 new: `a_snapshot_keeps_when_it_was_taken`), plus the integration tests (23, 15 and 8), all pass. The new test covers:
  - times through writes in a clone, held and not;
  - other snapshots taken and deleted;
  - a roll back keeping the tree;
  - a remount, and a clean check;
  - 0 with no clock;
  - a clone deleted.
- `cd fileserver && cargo test`: 220 pass, 8 new.
  - `a_clone_is_read_and_written_at_its_path`: every kind of request in a clone (write, append, whole, truncate both ways, mkdir, rename, mode, owner, times, touch, attributes, query from the clone's index, symlink and `find_link` through it, remove, hard link), the live tree unchanged, identities, every refusal, held commits, a remount, a clone deleted, a clean check.
  - `a_clone_through_the_protocol_and_a_volume_s_own_clones_shadowed`.
  - `a_roll_back_is_told_as_the_changes_it_made`: changed, removed, made, a changed kind, a file's own mode, a directory gone and come back, one level only, two watches on one path, a quiet directory.
  - `a_directory_too_big_to_compare_is_told_overflowed`.
  - `a_clone_made_and_deleted_is_told`.
  - `replaced_is_never_told_as_it_is`.
  - `a_roll_back_runs_every_live_query_again`.
  - `snapshots_and_clones_are_listed_with_their_times`: the protocol, the records' decoding, refusals, a full message.
  - The view and MAP cache tests were extended.
- `cd tools/tfstool-rs && cargo test`: 19 pass. `a_time_is_said_as_a_utc_date` is new (leap days of 2000 and 2100). The clone test now checks the times against the host's clock.
- `make idl-check` passes.

**Mutations** (a scratch script, not committed: each applied, its test filter run, the file restored): 10 deliberate bugs, each caught by a failing test:
- the clone's commit writing time 0;
- the snapshot's entry written with 0;
- the clone id dropped from `identity`;
- a rename from the live tree into a clone let through;
- the root's listing showing `.clones`;
- a changed file told only if its size changed;
- removals not deepest first;
- the view's `.clones` rule removed;
- the timed list answering names only;
- Replaced told to watches.

**Boots** (each under `flock /tmp/taaj-test64.lock`):
- `make snapshot64-test` passed both boots on two CPUs (KVM). The first boot's new lines:
  ```
  [snapcheck] service: a clone written in at /.clones/svc-trial, the live tree untouched; the first write took 3 ms
  [snapcheck] service: rolled back; /snapw heard [Removed("new"), Changed("a"), Made("b")], /snapw/a heard [Changed]
  [snapcheck] service: /.clones heard the clone made and deleted; svc-before taken at 1797702650 s; every check held
  ```
  The second, at the shell:
  ```
    before-update  taken 2026-12-19 17:51:05 UTC
  snap: 1 snapshots
    keep  made 2026-12-19 17:51:13 UTC
    trial  made 2026-12-19 17:51:11 UTC
  snap: 2 clones
  version 1 patched in the clone        (cat /.clones/trial/app.cfg)
  version 2 broken                      (cat /app.cfg: the live one, untouched)
  mkdir: /.clones/sneaky: not possible on this file system
  ...
    rolled-back-1797702690  taken 2026-12-19 17:51:30 UTC
  ```
  snap-2's lines are as before (plain 4031 → 4030 free, encrypted 3899 → 3898, 2 seal-tree pieces sound). The host read back the clone `keep`'s `kept.txt` and the times, and fsck was clean. A clone's write, with its walk of every tree, took 3 ms on the system disk.
- `make boot64-test` passed (with `smp64-test`).
- `make aarch64-snapshot-test` passed both boots (two CPUs, TCG), with the same lines. The clone's first write took 16 ms there.

## Not done

- **Promoting a clone** to the live tree: not asked for, as snap-2 said.
- **A file open in a clone and removed** is removed at once: its open nodes then find nothing. It isn't set aside until closed, as in the live tree, because the file service's REMOVED directory is the live tree's, and a rename from a clone into it is refused (CrossMount). Nodes already fall back to removing, so nothing is left behind. A REMOVED per clone would need `Nodes::new`'s clean-up to walk every clone.
- **A clone's writes walk every tree** for the free map, one walk per commit (snap-2's rule). That's 3 ms on the test's system disk (16 ms on AArch64 under TCG), more on a full one.
- **A snapshot's files** aren't reachable by path (a read-only `.snapshots/NAME`): `tfstool snapshot IMAGE ls|get`, or a clone of it.
- **Symbolic links in a clone** that point to an absolute path lead into the live tree, as links in ZFS's `.zfs` do: a client resolves them from its root.
- **tfstool dump** doesn't show a snapshot's time: its walk tells a snapshot's entry as any directory's, without knowing its parent.

## Testing note

- `cd taajfs && cargo test a_snapshot_keeps_when`; `cd fileserver && cargo test clone`, `cargo test watch::`, `cargo test live::`, `cargo test listed_with_their_times`; `cd tools/tfstool-rs && cargo test`.
- `make snapshot64-test` / `make aarch64-snapshot-test`: two boots each, on two CPUs. The first runs `snapcheck service` too.
- By hand at TheTaaJ's shell: `snap take s`, `snap list` (shows `taken ... UTC`), `snap clone s c`, `write /.clones/c/f hello`, `cat /.clones/c/f`, `ls /.clones`; `ls /` doesn't list `.clones`; `mkdir /.clones/x` is refused. A program watching a directory (`watchcheck`'s kind) hears what a `snap rollback s` changed in it.
