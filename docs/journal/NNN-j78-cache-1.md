# j78-cache-1 (J78, step 1): TaajFS reads through `&self` - the block cache in locked shards with a generation per entry, and `taajfs::View`

*Journal entry · TheJat-WSL, 2026-12-25. Branch `j78-cache-1` in TheTaaJ, from MaK-WSL's pushed `j115-files-1` (TheTaaJ b9e466cd4, TheKernel 7e95374, `j29-paged-1` in it), with `design-j78-k203-1` (J78's design and `fsconc`) merged in. TheTaaJ only: `taajfs` (`sync.rs` new, `cache.rs`, `device.rs`, `volume.rs`, `bitmap.rs`, `lib.rs`), one line of `user/src/bin/fs.rs`, the `taajfs` fuzz target, J78's row. TheKernel unchanged. The code says `J78` where it explains itself.*

## Before starting

- **J78's row** (era-14): the disk half is done (entry 322, `taajfs-10`). Left: reads served while a commit is being written, the file service on several threads.
- **The design**, `docs/design/fs-threads.md` (`design-j78-k203-1`, TheJat-WSL, pushed, not merged): one writer (today's loop), readers on published copy-on-write roots, six steps. Step 1 is `taajfs::View`, reads through `&self` on a root; step 2 the block cache shared, 16 shards; step 3 epochs for freed blocks; step 4 fs's readers and the routing; 5 their count; 6 several disk reads in flight. It was not in this branch's base, so it is merged here (docs, `fsconc`, `tools/fsconc-test.sh`: no code of fs's).
- **J115** (`j115-files-1`, MaK-WSL, pushed, not merged): its journal's "For J78" lists what a read changes in the cache - the order of use, the counts, a block kept, a check kept after a match - and sets the rule this step must meet: a reader that sums outside the lock records a match only if the entry still holds the bytes it summed (a generation number), or a write in between leaves a "checked" mark on bytes never summed.
- **Branches**: no `j78-*` branch before this one. `j115-files-1` and `design-j78-k203-1` are not in main (`git merge-base --is-ancestor`); this branch builds on both.
- **What "step 1" is here**: the lane's brief asks for reads on `&self` with the cache's own locking (sharded or per entry), generations, and writers through `&mut` - the design's steps 1 and 2, the library half. Not fs's threads (step 4), and not epochs (step 3): with every change on `&mut Volume`, nothing frees a block while a `View` reads.

## What was built

**1. A lock for `core` alone (`taajfs/src/sync.rs`).** taajfs has no operating system under it, so `Lock<T>` is an atomic word and a spin; after 64 spins it calls a hook (`set_yield`: the host's tests yield the thread; fs gives TheTaaJ's own once it has readers). Uncontended it is one compare-and-swap and one store - which is every time while fs has one thread. `SyncCell<T>` is `Cell`'s get and set on top of it (below).

**2. The device's reads through `&self` (`device.rs`).** `BlockDevice` gains `const SHARED: bool` (false by default) and `read_block_shared`, `read_checked_block_shared`, `read_blocks_shared`, `read_checked_blocks_shared`, `read_medium_shared`, `mend_shared`. The trait's `&mut` methods stay as they were, so every device - `Sealed`, fs's `Region`, tfstool's, the tests' - is unchanged. Only `Cache` says `SHARED` (and `Look` over one): the cache is always the top of fs's stack, and it takes the device under it behind a lock of its own.

**3. The block cache (`cache.rs`).**
- **Shards.** The blocks are in 16 shards by block number (`n & 15`), each a `Lock` around what the whole cache was before: its own arena, order of use, data share, part of the limit and of the room floor. A cache below 4096 blocks has one shard (each shard's order is its own, so a small cache split would let go of what a whole one keeps; fs's least cache, 1 MiB, is one shard, its usual one - a quarter of its memory - is 16). `with_shards` makes a small one split, for tests.
- **The device** is behind its own lock, taken for a miss's read and for writes.
- **The lock order**: a shard, then the device. Never two shards at once; never a shard while the device is held. A miss lets go of its shard before it reads the device and takes it again to keep the block; finding it kept meanwhile (another reader, or a mend), it gives that copy, the newer. The one place a shard is held across the device is a shard full of blocks held to be written, which writes them to make room - as before.
- **Generations.** Each entry has one, new from the cache's counter whenever bytes are put in it (a write, a block kept, a block let go and kept again). A checked read copies the bytes and notes the generation and the kept check under the shard's lock, sums outside it, and records a match only if the entry still has that generation (`record`). A run's blocks (`read_checked_blocks`) the same. Without it, a scrub's `read_medium` (which lets a copy go) and a read again, or a reader's mend, between the sum and its record, left the old sum's mark on the new bytes - shown by the tests below, each of which fails with the check taken out (mutant M1).
- **Writes take `&mut`** (`write_block`, `flush`, `discard`...), and then no lock is taken at all (`Lock::get_mut`). A flush gathers every shard's held blocks, sorted, so neighbours in different shards are still one run (one request).
- The counts are atomic. `Cache::device()` gives a guard (the device is behind its lock).

**4. The volume's reads on `&self` (`volume.rs`).**
- **`DevCell`**, the volume's device: a device with shared reads is read through them; any other is taken as `&mut` for the one read - only ever from a call that began with `&mut Volume`, since `Volume::view` does not build for such a device (a `const` assert on `D::SHARED`). A second taking at once panics. So `Volume<MemDevice>`, tfstool's volumes and every test volume read as before.
- **The read path on `&self`**: `read`, `read_checked(_into)`, `read_all_checked`, `read_dir_block`, `read_inode`, the directory chains, `find_in`, `find`, `find_name`, `descend(_from)`, `resolve`, `table_entry`, `cached_index`, `read_index`, `data_pointer`, `read_stream`, `read_file`, `lookup_in_tree`, `list_in_tree`, the new `metadata_in_tree`, and `read_held`. The changes call them as before (`&mut` reborrows as `&`).
- **The name cache** (`NameCache`, names and metadata by block pointer) is behind a `Lock`: held for a look or a put, never across a read of the device, nothing taken while it is held. The writer reaches it with `get_mut`.
- **A read that finds a metadata block bad** mends it from its copy as before, through `mend_shared` (held in the cache as any write); `mended` is atomic.
- **The free map's memos** (`Bitmap`'s `full_below`, `runs`, `next_mark`, j115-files-1) were `Cell`s, which made `Volume` not `Sync`; they are `SyncCell`s now - one line, the `use`.
- **`View`** (new, `pub`): a volume and a root. `lookup`, `list_in`, `metadata`, `read_at` (no access time: that is a change, the writer's), `read_all`, `read_held` - all `&self`. `Volume::view()` is the tree the volume reads as now (the held one while holding), `view_at(root)` any tree whose blocks are not given out again (a committed tree while changes are held, a snapshot's).

**5. fs** is unchanged but for one line: the unlock's look at the sealed device goes through the cache's guard. The design's step split is kept: fs's readers are step 4.

**Not as the design said.** The design keeps a name and metadata cache per reader. Here there is one, behind its lock: one cache means a hit for every reader, and a cache per reader would need the cache passed through every lookup function. The lock is held for a map's look; whether readers wait on it is for step 5's measurements, with fs on several threads.

## Measured

The host was shared with other lanes' builds and boots the whole time (load average 7-20), so the boots' numbers move by 2x between runs of the same image; each comparison below is the branch and its base (`b9e466cd4`, the same images but for `taajfs/` and `fs.rs`), run in turn.

**On the host (`smallfiles`, TaajFS's code alone over a disk in memory, us per file; 8 rounds alternating, the least of each; the cache at fs's size, 29677 blocks, so 16 shards):**

| Files x size | Looked up, base | Looked up, J78 | Read, base | Read, J78 |
|---|---|---|---|---|
| 1000 x 0 B | 1.4 | 1.4 | 0.3 | 0.3 |
| 1000 x 100 B | 1.3 | 1.3 | 1.1 | 1.2 |
| 1000 x 4 KiB | 1.3 | 1.2 | 1.7 | 1.6 |
| 10000 x 0 B | 2.4 | 2.6 | 0.4 | 0.4 |
| 10000 x 100 B | 2.4 | 2.2 | 1.3 | 1.3 |
| 10000 x 4 KiB | 2.4 | 2.3 | 1.9 | 2.0 |

The same with the example's own 256-block cache (one shard), 14 rounds: the same within 0.1 us. Made and removed (writes) the same within noise. Reads through one thread do not cost more: an uncontended lock is a compare-and-swap and a store.

**fsbench on TheTaaJ (KVM, `fsbench-test.sh` with saved images, x86-64 1 CPU; small file read us, big file read into memory MB/s, 2000 names looked up us):**

| Run | Small read | Big read | Names looked up |
|---|---|---|---|
| base 1-7 | 17.6 / 19.5 / 30.7 / 23.3 / 35.2 / 17.8 / 19.0 | 3738 / 4903 / 6919 / 3537 / 3167 / 5610 / 2899 | 25.0 / 23.6 / 15.8 / 19.1 / 28.0 / 19.2 / 20.4 |
| J78 (one arena) 1 / 2 / 3 / 4 | 42.0 / 25.5 / 29.4 / 28.5 | 2175 / 4791 / 2926 / 2892 | 37.1 / 24.1 / 36.1 / 25.0 |
| J78, one shard (a test build) 1 / 2 | 22.4 / 30.7 | 4789 / 3171 | 17.0 / 32.8 |

J78's four runs average higher (small read 31 us against the base's 23, names 31 against 22), but each lies inside the base's own spread (17.6-35.2, 15.8-28.0), and the one-shard build, the same locks, is where the base is. The host measurement above, without the noise, finds no difference. Not settled here: a quiet host's fsbench, base and branch in turn, is the measurement to make before step 4 (on the list below). AArch64 (emulated) moves the same way.

**Found by measuring: the shards' arenas, one allocation each, cost fs's mount 5-40 ms.** The first boots of the branch showed "mounted in" 25-36 ms for an empty volume where the base said 8-17. Timing inside fs (a probe build, not committed) put it in making the cache: 5.4-39.8 ms for its 16 arenas of 7 MiB, each a new region from fs's heap. One allocation for the cache, split among the shards (as the single arena was before), brought making the cache back to the base's 0.3-1.9 ms (16 boots of the probe builds). The mount itself (about 10 blocks read) then measured 0.9-24 ms on both sides, its spread the host's.

**Blocks written and requests** (fsbench's own table): the same for every operation as the base - the cache's write order did not change.

## Safety

- **Crash safety is unchanged**: the same blocks written, in the same order, with the same flushes. A flush writes the held blocks of every shard sorted into runs, as one cache did; a shard full of held blocks writes its own (the order of writes between two flushes was never promised). The volume's crash and torn-write simulations ran with the change (all of taajfs's tests).
- **A check is kept only for bytes that matched it**: by the generation rule above, for a single block and for a run.
- **No new `unsafe` without a reason written beside it**: the lock (`Lock`, `Guard`), `DevCell` (its rule: no `&D` kept across a read; checked by reading every `self.device` in volume.rs), the tests' looks (`peek`).
- **No deadlock by construction**: the order above, and the name cache a leaf. A deadlock in the tests' own code during development (two `cache.device()` guards in one assert) is why the tests look at the device with `d()`, which takes no lock.

## Bugs

None found in the code before this step. The race MaK-WSL named is real once reads run at once: a reader's check summed outside the lock, recorded after a scrub's `read_medium` let the block go and another read kept it again from a disk that had gone bad underneath, would have answered the damaged block as checked from then on. The generation rule prevents it, and two tests and the stress test catch it if taken out.

## Tests

- **taajfs** (`cargo test --release`): 437 + 24 + 22 + 8 passed (426 lib tests before). New: in `sync` the lock's two (one thread at a time, a held lock not taken again); in `cache` seven: a check summed outside the lock not kept for bytes put there since (a block kept again after a scrub's look, or mended; one shard and four), the same for a run, a miss that finds the block kept meanwhile giving the kept copy, a cache in 1/2/4/16 shards reading and writing as one does (neighbours in different shards flushed as one run), a limit in shards being the whole cache's, four readers beside a mender for 2 s never seeing a torn block or keeping a stale check, readers through a read lock beside a writer through the write lock; in `volume` four: a view reading what the volume reads (every path, each read, list and metadata), a view of a committed tree reading that tree through later held changes (sizes, lists, a held file's bytes), a view's read mending a bad block from its copy, four readers through views beside a writer (`Arc<RwLock<Volume>>`) with the free map checked against a walk after.
- **MaK-WSL's requirement**: the generation check taken out (mutant M1), three tests fail - both race tests and the stress test.
- **fileserver** (`cargo test --release`): 248 + 7 + 3 passed. **tfstool-rs**: 19 + 12 passed. **clippy** on taajfs: no new warning (66 before and after).
- **`make unsafe-check`**: taajfs passes (it found two `unsafe impl`s of this branch with no safety comment of their own, added). The check then stops at `console/src/lib.rs`'s `unsafe impl Sync for DeepLink` (k270-more-1, in this branch's base, not this lane's file).
- **Fuzzing**: the `taajfs` target now also mounts a copy of each image through a cache and walks it through a view; 300 s, 383,891 runs, no crash (corpus 503).
- **Hand mutants: 19, all caught** - M1 a match recorded whatever the entry's generation (3 tests), M2 a miss finding the block kept meanwhile giving the device's bytes (2), M3 a write over a kept block keeping its generation (3), M4 every generation the same (3), M5 every block in shard 0 (5), M6 a flush's blocks not sorted across shards (1), M7 a split's remainder dropped (1), M8 a cache of SHARDED_FROM blocks not sharded (1), M9 a look at the medium keeping the old copy (5), M10 a reader's mend not held to be written (2), M11 a run's block found in memory not noted for its check (4), M12 the device never given back after a `&mut` read (286), M13 a view's lookup in the volume's tree (1), M14 a view's metadata from the volume's root (1), M15 a mend not counted (4), M16 a lock taken whether held or not (the lock test, and the run aborts), M17 a name found not kept (6), M18 a view's list in the volume's tree (1), M19 every shard's arena at the same place (6).
- **Boots** (the branch's images): `make fsbench64-test` passed (and 13 more runs of `fsbench-test.sh` for the comparison above); `make boot64-test` passed; `QUICK=1 make smallfiles64-test` passed; `make faults64 FAULTS_RUNS=6 FAULTS_KINDS=power`: 6 of 6 recovered; `make paged64-test` passed; `make aarch64-test` passed with the arena fix (the first run, at load 20, had one boot - `pages-16k-el2v3` - not finish in its 20 s, stopped in the kernel's SMP start before any service ran); `make quickboot64-test` passed with the arena fix (the shell in 6.3 s). The boots before the arena fix ran with 16 allocations; the fix changes only where the arenas' memory comes from (M19 checks it).

## Left for step 2 and after

- **Epochs** (design step 3): while readers run beside a writer, a block a commit frees must wait until no reader is on an older root. Here every change takes `&mut Volume`, so a `View` and a commit never overlap.
- **fs's readers** (step 4): `serve.rs` routing by the read-only root's rule, publishing the root after each commit, the writer's queue; `set_yield` given TheTaaJ's yield. The reader's mend should then go to the writer as a message (the design's rule), not straight into the cache: `mend_shared` is safe only while no commit runs.
- **The device lock** is held across a miss's disk read: readers of different blocks that both miss wait for each other. Step 6 (several reads in flight) replaces it with the driver's queue.
- **The name cache's lock**: one for every reader; per reader if step 5 measures waits on it.
- **A quiet host's fsbench**, base and branch in turn: this host's noise leaves the in-guest read numbers above unsettled (the host's own measurement shows no cost).
- `fsconc` (merged here) is the measurement step 4 and 5 are judged by; this step changes nothing it measures (fs has one thread).

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `fsbench` | its table, with no error |
| `smallfiles 1000` | every file made, read and removed, with no error |

Automated (run for this entry): `make fsbench64-test`, `make boot64-test`, `QUICK=1 make smallfiles64-test`, `make faults64 FAULTS_RUNS=6 FAULTS_KINDS=power`, `make paged64-test`, `make aarch64-test`, `make quickboot64-test`.
