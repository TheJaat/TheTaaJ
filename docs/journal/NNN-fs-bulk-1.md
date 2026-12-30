# fs-bulk-1: big writes with fewer copies, rm with one commit

*Journal entry · 2026-12-30. On fs-meta-1 step 3's fix (cd7cc147b; TheKernel as that commit pins it, not changed). Changed: `taajfs/src/device.rs` (`BlockDevice::write_block_runs`), `taajfs/src/cache.rs` (`write_held`), `user/src/disk.rs` (`Region::write_block_runs`), `user/src/bin/common/serve.rs` (`Lent`'s kept buffer; the errseq check), `user/src/bin/rm.rs`, `user/src/files.rs` (`Files::sync_following`), `fileserver/src/lib.rs`, `fileserver/src/nodes.rs` (STAT_FOLLOW as a bit), `bench/taajbench.c` (the `bigwrite` loop), `tools/taajmachine.py` (faults64's acked names).*

## Why

The big-write rows were TheTaaJ's furthest from Linux among the file rows that move data: big_write 347 MB/s against Linux's 2443 (7 times), big_write_1m 556 against 2540. And `rm -r` committed once per name: fs-meta-1 made a C program's unlink answer before its commit, but rm went through `Files::remove`, which asks for the commit (REMOVE_COMMIT).

## Where a 64 KiB write's time went

A new loop mode in taajbench, `bigwrite`, writes 64 KiB at a time, with an fsync and an emptied file every 16 MiB. The file service's step times (etc/fs-times) on it, base cd7cc147b:

- 197 us a write in all. In the service, per WRITE_FROM: receive 1.4, serve 79.6, commit 77.1, send 2.0 us. The client's part was about 36 us.
- A host test (not kept) timed the same writes on a MemDevice: 15.5 us a write and 1.8 ms of commits per 64 MiB. Through the block cache (`Cache`) the figures were 26.3 us a write and 49.1 ms of commits. The cache's write-back copied every held block into a buffer for its run (a `Vec<u8>` grown a block at a time), and the disk client (`Region`) copied it again, into its window.
- Within `Volume::write_at` on the host (rdtsc counts, not kept): 25 us a write, 15 of them in `write_data` (allocation, checksum, the cache's hold: about 0.95 us a block); the index block, inode and path about 7 us.
- On TheTaaJ the service's own `serve` was 3 times the host's. `Lent`, which takes the client's bytes, made a buffer of the request's length for every request, zeroed it and gave it back: fresh pages, each a fault.

## Design

1. **Held blocks go to the disk as they lie** (`BlockDevice::write_block_runs`). The cache hands each run as the blocks themselves (`&[&Block]`), wherever they lie in its arena. The default makes the buffers and calls `write_runs` or `write_runs_durable` as before, so every device that wraps another (Sealed, Guard, Look, Watched) does exactly what it did. `Region`, the bottom device, overrides it. It copies each block straight into its window. The requests, their order, the FUA rule, the `unflushed` flag and the UNSUPPORTED fallback are those of `write_runs` and `write_runs_durable`. Every piece is checked against the region before anything is sent, as before.
2. **The service keeps its copy buffer** (`Lent`, user/src/bin/common/serve.rs). It is kept from one request to the next, grown to the largest request (at most COPY_MAX). A write's bytes fill all of it (`memory_read_or_map` either fills the length or fails). A read zeroes it first, so a store that skips bytes can never show another client's.
3. **rm removes as unlink does.** `rm` and `rm -r` use `Files::remove_held`. Before rm exits, it syncs each directory it removed in, once. The sync is `Files::sync_following` (STAT_SYNC with STAT_FOLLOW), so a directory reached through a link to another service syncs that service. Then each name it removed is looked for again (lstat). If one is there after the sync, the removal was lost with a commit that failed: the service started again from the disk and answered the sync as any. rm says so and exits with 1. A name that is NotFound, or NotDirectory (a path through a file), is gone. rm still returns with its work on the disk.
4. **STAT_FOLLOW is a bit.** `protocol::follows_last` and the STAT answer tested `number == STAT_FOLLOW`, so a STAT of 3 would not have followed. The shared write-back error check (errseq) tested `number == STAT_SYNC`. All three now test bits. Only 0, 1 and 2 were ever sent, so nothing sent before changes meaning.

## Measured

The bigwrite loop's step times, 20 s each, under the perf lock:

| build | us a 64 KiB write | serve | commit (per request) |
|---|---|---|---|
| base cd7cc147b | 197 | 79.6 | 77.1 |
| + held blocks as they lie | 146 | 77.6 | 36.4 |
| + the kept buffer | 136 | 53.8 | 47.5 |

`bench/run.py --what files`, base cd7cc147b against this branch, 3 rounds of 3 runs each, alternating, under the perf lock. Medians with min-max. The host load was high, 5.8 to 7.4 (another lane's bench), so the small rows' ranges overlap and say little:

| row | base | fs-bulk-1 | Linux (2026-12-27) |
|---|---|---|---|
| big_write, MB/s | 289 (233-326) | 425 (295-522) | 2443 |
| big_write_1m, MB/s | 444 (384-515) | 765 (544-908) | 2540 |
| big_read, MB/s | 552 | 559 | 15024 |
| append_4k_fsync, us | 4442 | 2595 | 2247 |

`rm -r` of a tree of 1000 small files (10 directories of 100), on a test disk under KVM, 3 boots each, the shell's `time`:

| build | seconds |
|---|---|
| base cd7cc147b | 0.42, 0.46, 0.48 |
| fs-bulk-1 | 0.30, 0.20, 0.21 |

## Bugs

1. **The first rm measurement measured nothing.** The bench disk carries only the bench package, so the shell answered "unknown command: rm" in 0.00 s. A test disk with every program (profdisk) is used instead, built for both trees.
2. **Found by the independent review, first round:**
   - A kept client memory object (to spare `memory_create` on every 64 KiB write) was one per process, lent to whatever service the next write went to. Its stale tail, and a handle a service kept, would show one service's bytes to another. Dropped: write_through_memory is as before.
   - The reused service buffer was not zeroed for a read. Every store checked fills what it reports, but the dev and mnt wrappers were not verified; a read now zeroes it.
   - rm's sync stated a final symbolic link itself, and a commit that failed before rm's sync would have been answered Ok. Hence `sync_following` and the check that each name is gone.
   - taajbench's bigwrite wrote zeros (`big` was filled only by big_write).
3. **faults64 failed a power-cut run with "fe: acked, and not on the disk".** killcheck's names are a set and a number (fe91); the power cut stopped the console in the middle of the last line, and the harness's `acked()` matched "killcheck: acked fe" to the end of the text: a file that never was. Not a lost write: a name now counts only with whitespace after it (`(?=\s)`). The commit's message says the same seed's cut point was run again 12 times; in fact power-cut seeds 1 to 12 ran once each, on this branch and on the base, and every one recovered.
4. **Second round:** STAT_SYNC | STAT_FOLLOW did not follow (the `==` tests, Design 4); rm took any lstat error as gone. Both fixed. The third round was clean; its one note (NotDirectory) is taken.

## Known, not done

- **Big writes are still 5.7 times Linux** (64 KiB) and 3.3 times (1 MiB). Left:
  - each data block still costs about 0.95 us in `write_data`: allocation, the `written` map, and the cache's hold, which updates its maps a block at a time. A hold for a whole run, and allocation by extent at the commit (ext4's delayed allocation), are not done;
  - each 64 KiB write rewrites its index block, inode and path (about 7 us);
  - the client makes a memory object for every write. Keeping one safely needs one per destination service (Bugs 2);
  - Region sends 128 KiB pieces, 4 in flight;
  - no streaming write-behind: a big sequential write is held up to the 50 ms window or 16 MiB.
- **The mapping's first read (8.6 times Linux): measured, not changed.** mem-fast-1's `mem_file_touch` maps a 16 MiB file private twice and times the second mapping. Its journal guessed that the paged object goes with its mapping. On this branch it does not: a temporary `maptouch` mode (each round timed apart) and counters in `fill_pages` (both taken out again) showed it, on one boot each, the host loaded (load 10 to 14):
  - round 0, the first mapping: 11 to 27 us a page; rounds 1 to 3: 160 to 450 ns a page. With `taajbench mem` run first (memory pressure), the same: 11 us, then 300 to 360 ns;
  - the FILLs and pages read ahead together came to the file's 4096 pages plus the asks made again (below), over all the rounds. So the map cache kept the object (`insert_paged`), and the later rounds asked for nothing. Their cost is the kernel's fault for a page already there, one fault a page here; mem-fast-1's fault-around (TheKernel f039d7c9, not on this branch) is aimed at that;
  - the first mapping's cost is the pager: 4580 to 5175 `memory_supply` calls of one page each, 24 to 31 ms of the 45 to 50 ms (5 to 7 us a call), and 7.6 to 10 ms of reads. 484 to 1079 FILLs asked again for a page already given: the toucher reaches the next page while the service is still supplying the rest of the batch. A MEMORY_SUPPLY of several pages in one call (one copy-in, one `make_room`, one lock) would take most of both. That is the kernel's system call path (spawn-fast-1's), so it is not done here;
  - why mem-fast-1's second round still made FILLs is not known; it needs mem-fast-1's kernel to be measured.
  - Linux on the host, the same program: 190 ns a page in the first round, 130 to 140 ns after it.
- **Step 4 (TaajFS block reservation at fault time) is not done.**
- **rm's check after the sync** cannot tell a lost removal from a name made again by another program meanwhile; it says both.

## Testing note

- `cargo test --release` in taajfs: 523 lib tests and the integration tests pass. In fileserver: 415 lib tests and the integration tests (crash models among them) pass. `follows_last` gains asserts for 3, 2 and 0 (nodes.rs).
- The new code in user/ (Region, rm, the service's buffer) has no host tests; the boots run it. taajfs's default `write_block_runs` is what every cache test over a MemDevice now goes through.
- The independent review: three rounds; the cache and Region part was clean from the first (Bugs 2-3).
- Boots on this branch's final build, all passed: boot64-test (with its SMP boots, up to 20 CPUs), crashrec64, kill64, diskfail64, hibernate64 three times, fsbench64, install64, update64, faults64 (cache, lies, power, service).
- faults64-kinds, after the harness fix: 19 of 20. The one failure was a lying-disk seed that found no shell within 180 s. The same seed stalled on the base cd7cc147b in 1 of 3 runs and on this branch in 0 of 3: older than this branch, not looked into here. The power-cut kind alone, 12 seeds on the base and on this branch: all recovered.
- `make` builds the system with no warnings.
