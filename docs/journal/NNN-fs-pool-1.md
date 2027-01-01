# fs-pool-1: TaajFS pools - mirrors, stripes and stripes of mirrors, from the library to the running system

*Journal entry · 2026-12-31. On fs-big-1 (version 26, the JAMA free map). TheKernel as that commit pins it, not changed. Phases 2a, 2b and 3 of `docs/design/taajfs-pools.md`. Changed: `taajfs/src/pool.rs` (new) and `pool/tests.rs`, `taajfs/src/volume.rs`, `cache.rs`, `device.rs`, `check.rs`, `partition.rs`; `tools/tfstool-rs/`; `fileserver/src/pool.rs` (new) and `pool/tests.rs`, `fileserver/src/lib.rs`, `disk.rs`, `mounts.rs`; `user/src/bin/mnt.rs`, `user/src/bin/common/mnt_pools.rs` (new), `user/src/bin/common/serve.rs`, `user/src/bin/pool.rs` (new), `user/src/files.rs`, `user/manifests/pool.manifest`; `idl/files.idl` (POOL, 123) and what `make idl` made from it; `tools/pool-test.sh` (new), the Makefile's `pool64-test`; the design and the book's 10.43.*

## Why

A TaajFS volume lived on one disk: lost with it, as big and as fast as it. The design (fourteen review rounds before any code) puts one volume on several disks: mirrors of n sides, stripes, and stripes of mirrors, with self-healing reads, scrub, degraded mounts, replace and resilver, the members' membership committed in the same slot block as the tree. Phase 2a built the pool device, phase 2b the walks and the changes of members, and phase 3 makes pools something the running system mounts and an administrator manages.

## What changed

**Phase 2a: the pool device** (`taajfs/src/pool.rs`):
- The label, in each member's slot block after the superblock's sector: magic `TFPL`, version 1, the generation, the previous one, pool id, member id and place, a lineage of 8 epochs, the groups at 712, the members at 1480, a CRC at 4092. Every damage rule makes the slot invalid. FEATURE_POOL (512) is for version 26 only; it needs VOLUME_ID and refuses records, copies and encryption.
- `Pool<M>`:
  - the mapping: K columns of n sides, a stripe unit S, from block 256;
  - the commit across members: the step rules, durable runs, a failed member never touched again, a failed commit ending the mount, the generation floor, epochs on membership changes;
  - assembly and mount: G and P_G, split brain by the lineage, the slot rule restored before any write;
  - reads rotating over a mirror's sides with failover; checked reads trying good sides, then sides being rebuilt;
  - mends only to good sides, after the mount.
- The volume refuses to mount a member alone. Reads through a pointer heal from `&mut` entry points and never from a `View`'s (`HealMode`), under the guard the copies' mend uses. The cache carries checks down to a pool. fsck reads through the device's checked reads.
- tfstool: `mkpool`; `pool:a,b` or a pool file wherever an image goes; `pool status`; `--degraded`.

**Phase 2b: the walks and the members' changes:**
- The scrub walks every block the tree reaches and reads each block on every side (`scrub_block`), mending under the volume's guard. A device's error is never damage.
- The resilver is the same walk. It starts with no marks after the commit that made its last target RESILVERING. A whole walk ends with a commit of the tree unchanged, which marks the targets ONLINE.
- The member changes: `replace`, `attach`, `detach`, `offline`, `online [--discard]`, `add`/`finish_add` (a group in commits A and B), `convert` (a volume on one device made a pool), `import_only` (a split brain settled) and `inspect`.
- tfstool's `pool replace|attach|detach|offline|online|add|scrub|import`. A pool file is kept naming every image that may hold a slot.

**Phase 3: pools in the running system:**
- **A refused change changes nothing** (phase 2b's leftover). `replace`, `attach`, `detach`, `offline`, `online`, `add` and `finish_add` now only check and stage (`Staged`, `check_*`, `plan_add`, `plan_finish`). `Volume::pool_change` and `pool_add` then commit the held changes (`commit_held_first`) and only then apply the staged change (`BlockDevice::pool_staged`, `Pool::apply_staged`, which checks again). A refusal drops the staged change before any commit. The one change left is a change that the held commit itself makes impossible (a member failing in that commit): it is refused after that commit, which is said in `pool_change`'s doc.
- **A disk already holding something is not written over.** `Pool::foreign_contents` names what a device given as new holds: another pool's member, a TaajFS volume, a GPT, an MBR or boot sector (FAT, exFAT, NTFS), or ext2/3/4. `Pool::create`, `vet_device` (replace, attach, add) and `finish_add` refuse it unless `Options::overwrite` is set. tfstool takes `--force` before the command and checks NEW in `pool attach IMAGE NEW` before anything is written.
- **mnt mounts pools.** At its start, before it chooses the volume at `/mnt`, it reads every disk beside the system's, whole and each TaajFS GPT partition on it, for pool slots (`mnt_pools::start`). It groups the slots by pool id and assembles each pool (`Pool::assemble`) on `Region`s. The stack is `Volume<Cache<Pool<Region>>>`.
  - Each pool is mounted at `/mnt/NAME`. NAME and `degraded` come from `/etc/mnt/pools` (`ID NAME [degraded]`); without a line the pool is `pool`, `pool.2` and so on (a name no line gives) and never degraded.
  - A refused pool (a member missing, a split brain) is said in the log and kept. `pool import NAME --only MEMBER...` assembles it at run time.
  - A shared claims table keeps owners apart. A disk a pool holds, or a refused pool waits on, is never mounted alone. A disk mounted alone, `/mnt` itself included, is given to no pool. Two pools never share sectors. A disk with TaajFS partitions is never a whole-disk member.
  - The root stays a volume on one device.
- **The POOL request** (123, `idl/files.idl`). Its kind is in `number`'s low byte: STATUS, SCRUB, REPLACE, ATTACH, DETACH, OFFLINE, ONLINE, ADD, IMPORT, plus the FORCE and DISCARD bits. One request rather than seven means a service from before refuses all of them alike.
  - It is served through `serve_admin` after `admin_allowed`, as TRIM and QUOTA_SET are. A user who is not an administrator gets mnt only to read and is refused ReadOnly.
  - `fileserver::pool::PoolAdmin` answers it on a `DiskStore` over a pool. `Mounts` routes it by the pool's name. A change is answered done or refused with the words. A change that was made but whose commit failed is answered done and says so.
  - A long answer is cut to the message.
- **The walks run in the background.** A scrub asked for, and the resilver of a member being rebuilt, step 32 blocks at a time when no request waits (`serve.rs`'s idle branch).
  - The log says the progress by tenths, the end with its counts, and whether the members rebuilt are ONLINE.
  - A walk stopped by a read error is tried again a minute later.
  - The pool's events are drained into mnt's log at each step: a block mended as it was read, a block mended by a scrub, a read error (said at a member's 1st, 2nd, 4th ... error, and never counted as damage or mended), a member failed. A resilver's blocks are counted, not each said.
  - A pool whose commit failed and whose mount is over is dropped from `/mnt`; one whose commit failed for room stays mounted.
- **The `pool` program**: `pool status|scrub [PATH]`, `replace PATH OLD NEW`, `attach PATH MEMBER NEW`, `detach|offline PATH MEMBER`, `online PATH MEMBER [--discard]`, `add PATH DISK | --mirror A B ... | --stripe A B ... [--unit N]`, `add PATH --finish DISK...`, `import PATH --only MEMBER...`, `--force`. A member is named by its id or its disk (`disk`, `disk.2`, `disk.3`, a partition `disk.2:1`).

## Not done, and why

- **The lost-writes epoch in STAT_SYNC** (swap-restart-1) is not on this branch, so phase 3 does not touch STAT_SYNC. When the two meet, the epoch has to cover every member of a pool.
- **A root on a pool:** the boot loader and init would have to know pools. That needs a lane of its own, as the design says.
- **Phase 2b's other leftovers:**
  - a write-intent bitmap that shortens a returning member's resilver;
  - growing a group whose members all grew;
  - removing a group;
  - several volumes in one pool;
  - parity (designed only);
  - the members' flushes sent together.
- **Phase 3's own leftovers:**
  - A walk is stepped only when no request waits, so a service that is never idle starves it. The scrub of a single volume has the same limit.
  - A pool's owed wipes are not stepped, so a removal promised wiped is refused on a pool (NotSupported).
  - pool64-test does not boot a split brain, a disk claimed by two owners, a transient read error, or `--force` taking a disk. The host tests in `taajfs` and `fileserver` cover these.
  - A user's session gives the `pool` program no mnt channel at all. Their POOL request goes to the file service (NotSupported); `admin_allowed` on mnt is proved by the host tests.
  - A removed member's disk stays claimed until mnt restarts. The pool clears its slots commits later, and nothing tells mnt when that is done.
  - A pool refused for a missing member says "volume is damaged:" before the reason (the volume's error kind for a pool's refusal).
  - `foreign_contents` does not know a GPT on a 4Kn disk or a ZFS label (16 KiB to 256 KiB in), which may pass as blank when blocks 0, 1, 8 and 16 are zero.
  - A disk on which a pool holds one partition is not mounted alone, even for its other partitions. This is said once in the log.
  - `pool import` mounts degraded whether or not `/etc/mnt/pools` asks (importing a chosen side is degraded by nature).
  - A member named by its disk is found by reading the disk's slot, so a block-for-block clone named by its disk would stand for the real member.
  - `pool` gives up after 60 seconds and exits 2, even if the change went through.
  - SCRUB answers "started" on a pool whose mount is over.
  - POOL's number (123) may meet another lane's at merge.
- **Hot removal at run time** (a disk unplugged while mounted) is tested only as a disk missing at the next boot, and as a member failing in the host tests.

## Bugs

The design's review: fourteen rounds before any code, listed in its header (round 1: 3 blocking; rounds 2 to 5: 1 blocking each; none after).

Phase 2a's code review:
- **An epoch started at its first commit's own number.** The floor can raise that number past a generation a left-out member holds (a commit this pool never got). That member was then judged as being from before the branch and resilvered over, not refused. Fix: an epoch starts one past the generation its first commit is built on (3fd8fd169).
- **A member being rebuilt was judged by its slot that says RESILVERING.** A member brought back whose first commit landed on it alone was refused. Fix: such a slot is never judged.
- **A member whose slot block did not read was assembled.** Its generation could escape the floor. Fix: assembly refuses it. Also fixed: a slot naming another member than the device's newest is dropped.
- **A member whose newest slot says RESILVERING was a source for its own older slot.** That member had taken writes over its older trees, so a degraded mount of it alone mounted a tree partly written over. Fix: it is never G or P_G (3abd34d49).
- **The floor counted slots after slots naming another member were dropped.** Fix: it counts every valid slot of the pool first.

Phase 3's review, round 1 (an independent reviewer given the code and the design):
- **(blocking) `/mnt`'s own disk could be given to a pool.** `OtherDisks::arrive` set the plain claim from what it mounted. For the disk at `/mnt` itself it mounts nothing (that disk is mounted elsewhere), so any look at its slot cleared the claim. `pool attach ... disk.N --force` would then have written over the mounted volume. Fix: the base's claim is never cleared there.
- **(blocking) A long POOL answer panicked `serve_admin`.** A payload was copied into the reply without a bound; a pool status with many members passes 16 KiB. Fix: the payload is cut to the message, its end marked. A test sends a 48 KiB answer.
- **Any failed commit dropped the pool's mount**, including one refused for room. Fix: the mount is dropped only when the pool has ended (`Store::pool_ended`). A test fails a commit both ways.
- **A change that was made but whose commit failed was answered "refused"**, though it lands with the next commit. Fix: it is answered done and says so.
- **A removed member's disk was let go before the pool cleared its slots**, so another owner could take the disk and later have it wiped. Fix: a disk the pool ever listed stays claimed.
- **A disk partitioned after it was a whole-disk member kept an old slot in block 1.** Two pools could then own the same sectors. Fix: a disk with TaajFS partitions is never a whole-disk member, and a mount refuses a place another pool holds.
- **Read errors flooded the log**, and a side that gave a read error was rewritten and said as "mended". Fix: only a side whose bytes differ is mended, and read errors are said at a member's 1st, 2nd, 4th ... error.
- **An unnamed pool's default name could be one that `/etc/mnt/pools` gives another pool.** That pool then went unmounted. Fix: the default skips names the file gives, and a name or id given twice in the file is skipped.

Phase 3's review, round 2:
- **(blocking) A disk not known was taken as blank.** `foreign_contents` knew only pool slots, TaajFS, GPT, MBR and ext, so a whole-disk XFS or LUKS disk passed as blank and was wiped without `--force`. Fix: XFS, LUKS, swap, ISO 9660 and btrfs are named, and any non-zero byte in blocks 0, 1, 8 or 16 that nothing explains is refused as data of a kind not known. Tests cover each kind.
- **"Made" was judged by comparing configurations.** An offline or online is pending until its commit, and the held commit can change the configuration itself, so the answer could be wrong either way. Fix: the pool counts the changes it applied (`Pool::applied`).
- **A device whose slot blocks could not be read was silently left out at mnt's start.** A degraded mount could then choose the side because of a passing read error. Fix: such a device is said in the log, and no pool is mounted degraded while one exists.
- **A removal promised wiped on a pool was never wiped** (a pool's owed wipe is not stepped). Fix: such a removal is refused on a pool.

Phase 3's review, round 3 (nothing blocking; the should-fix items were taken):
- **Only one kind of passing error was guarded.** A disk whose driver did not say its size, or a place that could not be reached, was skipped without a word, so a degraded mount could still choose the side. Fix: both are said in the log and count as unreadable.
- **A device the pool assembled could go unclaimed** when its slot did not read at mnt's own look but did for the pool. Fix: every place given to a pool is claimed, a member not known included.
- **`OtherDisks::left` cleared the claim on the disk at `/mnt`.** Fix: the base's claim is kept there too.
- **A resilver could walk again and again** while a change stood made but its commit had failed for room (the stamp is `u64::MAX`, so no walk could end with its targets ONLINE). The fix taken then (no automatic walk until that commit lands) was wrong, and the final review took it back (below).
- **The scrub writes a good side that gave a read error** from the good side, and counts it mended. This was not taken: phase 2b chose it so that the disk remaps a sector it could not read (as ZFS does), and `a_device_error_in_a_scrub_is_never_damage` holds it. It is never counted as lost or as damage. A read leaves such a side to the scrub.

Found by pool64-test's boots:
- **The resilver said every block it wrote** ("mended by the scrub", 648 lines for a 2.5 MiB volume). Fix: blocks written to a side being rebuilt are counted, not said.
- **Round 3's "unreadable" guard refused a degraded pool because of a third disk that was not there.** A disk name with nobody behind it has its channel closed from the start, and its `info` failed, so it counted as a disk whose slots could not be read. Fix: a closed channel and "no medium" mean nobody is there, and count as no member.
- **The host tests' lock on the cache's device:** a test helper held `Cache::device()`'s guard while calling into the store and spun forever. Fix: status and the walk's checks reach the pool through `&mut`, never the lock a reader may hold.

Phase 3's final review (three rounds; the last with nothing blocking):
- **(blocking) A member being rebuilt was never rebuilt on an idle pool.** Round 3's fix made a resilver due only once the member's RESILVERING was committed. That is not yet so after the mount finds a MISSING member back, or a stale one, or an `import --only` takes a device back, and only `scrub_start` made that first commit; `commit_held` makes none when nothing is held. On an idle or read-only pool the only good copy stayed single. Fix: a walk is owed whenever a member is being rebuilt; `scrub_start` commits first, and a start whose commit fails waits a minute. Tests: a member back at the mount, a stale member and an import's device, each rebuilt on a pool that stays idle; a change whose commit failed retried after the pause, never at once; pool64-test boot 3b.
- **A walk paused for a minute was never woken on an idle mnt.** The serve loop's wait had no deadline for it, so "again in a minute" waited for the next request. Fix: `Store::pool_due_ms` is a deadline of the wait, and that wake commits the files made first, as any step owed does.
- **A walk under way when a change's commit failed walked whole** to an end that could not mark the member ONLINE. Fix: it is stopped and started again through `scrub_start`, a scrub asked for kept. A scrub asked for whose walk stopped for an error is asked for again after the pause, as the log says.
- **A disk whose channel is closed counted as nobody there without a word.** Fix: each such disk is said in the log ("nobody behind it", "no medium"). Nothing mnt can see proves more: the registry proves only that the name exists, init closes a missing disk's channel as a driver that ended would, and mnt's look is its first ask (`fileserver::pool::disk_seen` says why; init answering "no disk" instead of closing would prove it).
- **`pool detach` of a device claimed UNKNOWN answered "member 000...0 is not in the pool"**, and `pool add --finish` could have taken that id. Fix: such a claim is no member; the slot is read again, else the disk is named as no member.
- Smaller: mnt's start read the disks' places twice; `parse_id` lost its doc; "again in a minute" said when the pool's mount was over; "members still being rebuilt" said when none were; the degraded veto named only slot blocks; `pool_owed` ignored a resting store; mounts.rs's comment on a dropped import said nothing was changed, though the import had written its devices.

## Tests

- **taajfs** (`cargo test --release`): 675 unit tests, 25 sealed, 26 slots, 12 user keys, 1 yield hook, 4 more; `pool` 100. The pool cut tests:
  - phase 2a: cuts at every request of seven commits under five landing models, on a mirror of 2 (1100 cuts) and of 3 (1650), a stripe of 2 (630) and of 3 (750), and a 2x2 stripe of mirrors (1310);
  - the volume straight on the pool: mirror 1100, 2x2 1260, one device 550;
  - degraded mirrors: 550 and 1100;
  - a member failing at every request: mirror 220, 2x2 252, stripe 126 runs;
  - phase 2b: cuts at every request of a replace and its resilver, an attach, offline/online/detach, both commits of `pool add`, and a conversion.

  Phase 3's new tests: a refused change commits nothing the volume held; a new device holding something is refused unless forced; a mend as read and a side that cannot be read are told for the log.
- **fileserver** (`cargo test --release`): 455 unit tests, plus 7, 6 and 6. Among them:
  - only a root channel that may change files is answered;
  - a replace by disk names is rebuilt in the background and said, and OLD's disk is kept;
  - a refused change says why, commits nothing and lets the disk go;
  - a disk holding a volume is taken only with FORCE;
  - a background scrub mends a rotted side and says so;
  - a member back at the mount, a stale member and a device an import took back, each rebuilt on a pool left idle (no request, no write), their RESILVERING not yet committed when the walk is owed;
  - a change whose commit failed (reads refused by the test) retried after the pause, never at once, the service's wait told when; a walk under way when such a commit fails started again through that commit, the scrub asked for kept;
  - a disk with nobody behind it is absent, one that did not say its size unreadable (`disk_seen`);
  - Mounts routes a pool by name, cuts a long answer, keeps a pool whose commit failed for room and drops one that ended.
- **tfstool**: 22 library tests and 26 binary tests, among them: mkpool refuses reused images unless `--force`, and a new image holding a volume is refused unless forced.
- **servicefile**: 74 and 9 tests, after the manifest change.
- **make idl, make idl-check**: clean.
- **pool64-test**: seven boots, all passed (see the testing note). Boot 3b: C away for a commit (tfstool writes A alone), then both given and nothing typed until the resilver is done - C rebuilt on the idle pool, ONLINE.

## Testing note

- **Boots, all passed, on the last code commit (b26f95ec8, after the final review):**
  - pool64-test (seven boots), boot64-test, fstools64-test and crashrec64-test;
  - faults64 with the service kind: 20 of 20 runs recovered.
  - Before the final review, users64-test and swap64-test passed on phase 3 with round 3's fixes; the final review changed the serve loop only where a pool owes a step (no store but a pool's does), so they were not run again.
- **What to look at:**
  - mnt's log at start: each pool, the disks its members are on, its status;
  - `pool status /mnt/pool`;
  - the `[mnt] pool NAME:` lines while a scrub or resilver walks.

  A pool is made on the host with `tfstool mkpool OUT --mirror a.img b.img`, the images then given to QEMU as extra virtio disks, and `/etc/mnt/pools` naming it (`ID NAME [degraded]`).
- **Disk images** for a test by hand: sparse, in build/, deleted after.
- **Merged with main** (at fab70a843, stack-batch-1):
  - Three files conflicted:
    - the serve loop's deadline (`serve.rs`): both kept - the pool's due step and keeper-leak-1's owed keeps and forgets of the hold;
    - `Unlocked`'s hold (`fs.rs`): main's `taaj::hold::Hold` with this branch's u64 generation;
    - `idl/abi.lock`: made again with `make idl`; `make idl-check` passes.
  - The kernel is main's (dfa23ac); fs-big-1's kernel commit was already in it.
  - Main's `Answers` test asked for the slot that fs-big-1's sets replaced. It now fills the set with newer answers until the oldest gives way (the fix from the speed-read merge, cherry-picked).
  - Host tests pass: taajfs, fileserver, tfstool-rs, users and servicefile.
  - Boots on the merged code, all passed:
    - pool64-test (seven boots), boot64-test, fstools64-test, crashrec64-test, users64-test, swap64-test and watch64-test;
    - for keeper-leak-1's hold, which both conflicts touch: crypt-restart64-test and quickboot64-test;
    - faults64 with the service kind: 20 of 20 runs recovered.
