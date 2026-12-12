# Snapshots, clones and roll backs through the file service; the `snap` command (snap-3, J114)

*Journal entry #NNN · snap-3, written on TheJat-WSL, 2026-12-12. After snap-2 (writable clones, a roll back that keeps the live tree), on its base (`snap-2`, so the tfs-crypt and block-arena-1 chain). File requests 109–112 were given by the coordinator. TheKernel unchanged (86788af).*

## Why

snap-1 and snap-2 did everything on the volume. A program on TheTaaJ, though, could only reach it by opening the disk itself, as snap-2's boot test did with `snapcheck`, and nothing else may do that while fs serves the disk. J102's failed update and anyone at the shell need to ask the file service that already has the volume open. snap-2's Not done said so.

## What it is

**1. Three requests (`idl/files.idl`, files version 2):**
- **109 Snapshot**, by `number`: 0 take, 1 list, 2 delete. `data` is the name. List answers each name as a text8.
- **110 Clone**: 0 make (`data` the snapshot's name, then the clone's, a text8 each), 1 list, 2 delete.
- **111 Rollback**: `data` the snapshot's name, then the name to keep the live tree by (empty: one from the time, `rolled-back-SECONDS`). `number` 1 keeps none. The answer is the kept name, empty for none.
- 112 is left spare.

`make idl` regenerated protocols/src/files.rs, files.h and docs/protocols/files.md, and appended to abi.lock. `make idl-check` passes.

**2. Who may ask.** These are answered in `fileserver::serve_admin`, after `admin_allowed`, the same check RESIZE, QUOTA_GET/SET and TRIM use. Only the root channel that may change files may ask. Init gives that channel as `files`. The channel for reading (`files.look`) is refused with ReadOnly, and an opened file's or directory's own channel with NotPermitted.

**3. Serving them.** Seven new `Store` methods (`snapshot_take`, `snapshot_names`, `snapshot_delete`, `clone_make`, `clone_names`, `clone_delete`, `roll_back`) default to NotSupported, so /tmp, /dev, /proc, FAT and ext stores answer that. `DiskStore` (TaajFS) calls snap-1's and snap-2's volume operations. Anything that changes which trees there are answers Busy while a scrub or a trim runs, as `grow` does, because each walks the trees as they were when it began. mnt's `Later` store passes them on, so a TaajFS /mnt answers them too, once unlocked.

The request loop (`common/serve.rs`) drops the whole MAP cache after a successful roll back, because every file changed at once behind the changes it follows. fs logs `[fs] rolled back to the snapshot S; the tree before kept as K`.

**4. The client (`user/src/files.rs`):** `snapshot_take`, `snapshots`, `snapshot_delete`, `clone_make`, `clones`, `clone_delete` and `roll_back(path, name, keep)`, where `path` says which volume.

**5. `snap` (`user/src/bin/snap.rs`):** `take NAME`, `list`, `delete NAME`, `clone SNAPSHOT NAME`, `clones`, `delete-clone NAME`, `rollback SNAPSHOT [--keep NAME | --no-keep]`, with `-v PATH` for another volume. `--reader` asks on the channel for reading (its manifest takes `reader from files.look`) to show the refusal. Exit 0 done, 1 refused, 2 not asked.

**6. The boot test (`tools/snapshot-test.sh`)** now has a second boot, on two CPUs, that drives `snap` at the shell on the system disk:
- write app.cfg "version 1", `snap take before-update`, `snap list`;
- a bad change (app.cfg "version 2 broken", a new bad.txt);
- `snap clone before-update trial` and `snap clones`;
- three refusals: `snap --reader take sneaky` (ReadOnly), `snap -v /tmp list` (keeps none) and `snap take a/b` (a bad name);
- `snap rollback before-update`, after which `cat /app.cfg` reads version 1, `ls /bad.txt` finds nothing, and `snap list` lists the kept tree;
- `snap delete-clone trial`, `snap clones`.

The host then reads the disk with tfstool: app.cfg is version 1, bad.txt is gone, the kept `rolled-back-*` snapshot holds both bad files, no clone is left, and fsck is clean. snap-2's first boot (snapcheck on a plain and an encrypted volume) is unchanged.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Requests | Three, with an op byte in `number` (as suggested) | One request per operation: seven numbers for one feature |
| The right to ask | `admin_allowed`, as RESIZE and TRIM | A new right in the manifest: the file service only knows which channel a request came on, and the channel that may change files already means "this volume's administrator" for growfs and fstrim |
| Names in `data` | Take and delete: the bare name; two names: text8s | Names in the path (`name`): the path says which volume, as for every admin request |
| The kept tree's name | The file service makes it from the time when the request leaves it empty, and answers with it | The client making it: it doesn't know the names already taken (`rollback_name` adds -2, -3...) |
| After a roll back | The MAP cache is dropped whole | Changes per file: the roll back changes everything; a list of what changed would be a tree comparison for nothing |
| While a scrub or trim runs | Busy | Waiting: the request loop would hold the answer for minutes |
| Clone paths (`/.clones/NAME`) | Not done | Every Store method (about 40) would have to recognise the prefix and run inside `in_clone`, and nodes, watches and the MAP cache key on paths: not cheap on top of `in_clone` |

## Bugs

- **`snap -v /tmp list` failed on the first boot.** snap's manifest didn't take `tmp`, so /tmp was the system disk's directory, which keeps snapshots. The manifest now takes `uses tmp`, and the boot passes.
- **A name clash in the protocol module:** `protocol::names` already meant a path's names in the fileserver's other modules (ram.rs), so the text8 reader is `text8_list`.

Every other step held on the first boot.

## How I checked it

**Host:**
- `cd fileserver && cargo test`: 122 tests pass, 1 of them new. The new test, `snapshots_clones_and_a_roll_back_through_the_protocol`, covers ReadOnly and NotPermitted for each request, take, Exists, BadName, an unknown op, list, a bad change, clone (and NotFound, and a short text8), a roll back keeping by time, then by name, then keeping none, NotFound and a bad `number`, the list of three, deletes, RamStore answering NotSupported, and a clean check.
- `make idl-check` passes.
- `cd protocols && cargo test`: 41 pass. tfstool's pass, unchanged.
- Coverage (`tools/coverage.py fileserver`): 88.8% (floor 88).

**Boots, one at a time under the lock:**
- `make snapshot64-test` passed both boots. snap-2's snapcheck boot is as before (plain 4031 → 4030 free, encrypted 3899 → 3898, 2 seal-tree pieces sound). The new one printed:
  ```
  snap: before-update taken
  snap: 1 snapshots
  snap: trial is a writable clone of before-update
  snap: 1 clones
  snap: /: refused: only the channel that may change files may ask (this one is for reading)
  snap: /tmp: this volume keeps no snapshots (not TaajFS)
  snap: /: not a name a snapshot may have
  [fs] rolled back to the snapshot before-update; the tree before kept as rolled-back-1797077963
  snap: rolled back to before-update; what was there is the snapshot rolled-back-1797077963
  version 1
  ls: /bad.txt: no such file or directory
  snap: 2 snapshots
  snap: the clone trial deleted
  snap: 0 clones
  ```
  On the host: app.cfg is version 1, no bad.txt, the kept snapshot holds both bad files, no clone is left, and fsck is clean.
- `make aarch64-snapshot-test` passed both boots, with the same lines.
- Also passed: `scrub64-test`, `boot64-test` (with `-o smp64-test`) and `aarch64-test`. Logs in ~/.cache/snap-3.
- Merging main into this branch was tried and aborted on the coordinator's word: the chain's conflicts are resolved once, in batch 4 (~/.cache/taaj-night/batch4-conflicts.md). These results are on snap-2's base.

## Not done

- **Clone paths** (`/.clones/NAME`, read-write): see the table. On the machine a clone can be made, listed and deleted, not written: writing in one is tfstool's `snapshot IMAGE in CLONE ...`, offline, or snapcheck's `in_clone`. A clone as a file service of its own (a second DiskStore over the same volume) is the other way, and needs one volume shared by two stores.
- **Watches aren't told** of a roll back. A watcher sees nothing though every file may have changed. A `Changed` for the root, or a new `What::Replaced`, would tell them.
- **Opened files after a roll back** are kept by path, so an opened file refers to what is at its path afterwards. That's the same as after a rename over it, but nothing says so.
- **`snap -v /mnt`** (mnt's TaajFS volume) is passed on by `Later` but not exercised in a boot.
- Promote, J102's snapshot before an update, and the time a snapshot was taken: still as snap-2 said.
- **J114's row** lives on `spawn-1`'s README table (MaK-WSL's).

## Testing note

- `cd fileserver && cargo test snapshots_clones_and`: the protocol test.
- `make snapshot64-test` / `make aarch64-snapshot-test`: two boots each now, both on two CPUs.
- By hand at TheTaaJ's shell: `snap take s`, a change, `snap rollback s`, `snap list` (shows `rolled-back-...`), `snap --reader list` (refused).
