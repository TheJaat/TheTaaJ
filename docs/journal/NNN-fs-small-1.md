# fs-small-1: an open's look in one walk, unlink and rmdir checked in their REMOVE, a close that walks nothing

*Journal entry · 2026-12-30. On fs-bulk-2 (f2f28864c; TheKernel as that commit pins it, not changed). Changed: `fileserver/src/nodes.rs` (`Nodes::opened`), `fileserver/src/lib.rs` (`Store::stat_first`, REMOVE_FILE and REMOVE_DIRECTORY), `fileserver/src/disk.rs`, `fileserver/src/changes.rs`, `taajfs/src/volume.rs` (`Volume::metadata_and_first`), `fileserver/src/locks.rs` (`Locks::release`), `fileserver/src/writeback.rs`, `fileserver/src/intent.rs`, `protocols/src/files.rs`, `user/src/files.rs`, `libc/src/descriptors.rs` (`unlinkat`), `libc/programs/clib.c`, `bench/taajbench.c` (the `small*` loops).*

## Why

The small-file rows were the furthest from Linux of the file rows: small_read 37.8 us against Linux's 1.2, small_stat 3.13 against 0.60, small_unlink 48.3 against 3.81.

## Where a small read's time goes

New loop modes in taajbench do what the rows do, a file at a time over SMALL_COUNT (500) files made with fsync: `smallstat`, `smallread`, `smallunlink` (the files made again once all are gone, that time not counted), and `smallreadsplit`, which times open, read and close apart. With the file service's step times on (etc/fs-times), on fs-bulk-2:

- One small_read is 34 us in the loop. Of it, the open takes 26 us, the read 1.9 and the close 6.6 to 7.4.
- **It is already one request.** fs-meta-1's open::FIRST brings the 4 KiB file with the OPEN's answer, and the read needs no message. The close sends nothing and waits for no answer.
- **The service's share is about 16 us:** OPEN 11.6 us (its own work, `serve`, 7.3) and CLOSE 4.7 us (serve 2.1).
- **The rest is the round trip's wakes.** Waking a halted vCPU costs 13 to 17 us (fs-pages-1). The close is 7 us of the client's time because closing the channel wakes the service's CPU. Both are the kernel's, out of this branch's reach.
- **OPEN looked at the path three times:** `stat` for the checks, then STAT's `stat_all` for the answer, then `read` for FIRST's bytes. Each walked the path.
- **Each close looked its file up again**, in `Locks::release` (`store.identity`, a walk), even with no lock held anywhere.
- **small_unlink was already one round trip.** libc's lstat before the REMOVE was answered from what the client kept, so it cost no request. The REMOVE's service time is 24.5 us, serve 20. On the host, TaajFS's `Volume::delete` alone takes 5 us per removal against 0.56 us for a stat: the copy-on-write rewrite of the directory's bucket, each directory above it and the root.
- **small_stat** is answered from kept answers (j115-rest-1, fs-meta-1) with no message: 1.84 us in the loop. What is left is the client's own code: one poll system call (is the private root's service still the one that made the table) and the path's handling.

## Design

1. **One walk for an OPEN** (`Store::stat_first`, `Volume::metadata_and_first`). `Nodes::opened` asks the store once:
   - `stat_first` with open::FIRST: the file's STAT and, for a plain file of 1 to 4096 bytes, its whole bytes, read into the reply behind where the STAT goes;
   - `stat_all` without FIRST.
   The checks take the kind from that answer, as they took it from `stat`. An open that changed nothing answers that STAT. One that made or emptied its file asks its STAT again after the change, as before. FIRST's bytes go only with a STAT of the same size, for an open only to read, not through a view, as before.
   - TaajFS's `metadata_and_first` walks the path once, takes the metadata as `metadata` does (the name cache's first), and reads with `read_at`, as `read` does.
   - `DiskStore::stat_first` goes the two-look way for any path `read` would refuse (the root, a name not valid as a file's) and for `.clones`. So its bytes are always what `read` gives.
   - Every other store, and `Marked` in front of TaajFS, keep the trait's default: `stat_all`, then `read`.
2. **unlink and rmdir checked in the REMOVE itself** (REMOVE_FILE, bit 4; REMOVE_DIRECTORY, bit 8). The service looks at what the name is, a symbolic link as itself, in the same request as the removal: IsDirectory or NotDirectory, nothing removed. libc's `unlinkat`, so unlink, rmdir and remove, sends them in place of its lstat first.
   - That is one round trip whether or not an answer was kept.
   - A directory put there between the look and the removal can no longer be removed by unlink, nor a file by rmdir.
   - The errors are as before: EISDIR, ENOTDIR, ENOENT, EBUSY for rmdir of a mount and EISDIR for unlink of one.
   - Both bits together are BadRequest. `writeback::judge_logged` holds a REMOVE with either bit as it holds a plain one (`protocol::remove_held`); with REMOVE_COMMIT or REMOVE_WIPED it is still on the disk first.
   - **Asked as a request of its own, REMOVE_KIND (op 122, idl's RemoveKind),** laid out as REMOVE. A service from before this branch would take the bits on a plain REMOVE as a plain removal. A new libc meets such a service during an update: programs are installed before the service restarts, and statically linked programs from a newer build run anywhere. There it would have removed a directory that unlink was asked to remove. Such a service refuses REMOVE_KIND as it refuses any request it does not know (BadRequest). The client (`Files::remove_kind`, `fileserver::remove_kinded`) then looks and removes as before (an lstat, then a plain REMOVE), checks the kind itself, and remembers the channel for 10 s, so later removals there skip the refused request. That memory is only tried, never waited for, since unlink may be called from a signal handler. Against a service that knows REMOVE_KIND, a removal is still one request.
   - The service turns each REMOVE_KIND into the REMOVE it asks for as soon as it receives it (`protocol::take_kind`, after `take_here`). Every check of a change (read-only channels, views, the intent log, the changes table, socket ports) therefore sees a REMOVE. One that reached `Nodes` untaken would be refused, never acted on as a plain removal.
3. **A close with no locks walks nothing.** `Locks::release` returns at once when no lock is held and none is waited for, after dropping the node's keys. The walk was only to tell which file each lock's node is open on.
4. The intent log no longer writes a REMOVE's or TRUNCATE's empty data, one memory write fewer each.

What does not change: every open is still a request to the service and is authorised there. fsync still commits. The changes table and the kept answers keep their rules.

## Before and after

`bench/run.py --what files`, fs-bulk-2 (the base, with this branch's taajbench) against this branch, alternating, under the perf lock, second runs. Two sets, 3 rounds of 3 runs each. The second set is below (host load 0.7 to 1.2); in the first set a host build overlapped two of the new image's runs. Medians with min-max; Linux from 2026-12-27:

| row | fs-bulk-2 | fs-small-1 | Linux |
|---|---|---|---|
| small_read, us | 33.1 (32.7-35.3) | 30.9 (30.3-33.2) | 1.2 |
| small_unlink, us | 40.8 (40.3-42.3) | 39.7 (38.5-41.9) | 3.81 |
| small_stat, us | 2.56 (2.32-2.73) | 2.53 (2.34-2.85) | 0.60 |
| small_create_nosync, us | 172.6 (167.6-177.4) | 175.9 (172.2-181.0) | 8.1 |

(Before this branch the table's figures were 37.8, 48.3 and 3.13, measured under more load on 2026-12-30's earlier runs.)

The loops, 10 s each, the medians of 3 rounds, with step times on:

| loop | fs-bulk-2 | fs-small-1 |
|---|---|---|
| smallread, us | 34.6 | 32.4 |
| read (one file again and again), us | 32.4 | 31.2 |
| smallunlink, us | 43.1 | 40.9 |
| smallstat, us | 1.85 | 1.84 |
| OPEN in smallread, us (service) | 11.9 | 10.6 |
| CLOSE in smallread, us (service) | 4.7 | 3.6 |

small_create_nosync: the second set's medians differ by 3 us within overlapping ranges. On the host, an OPEN that makes a file is faster on this branch than on the base (25-29 us against 31-35 us, `Nodes::open` over a cached TaajFS, 500 opens a round), as is a read-only one with FIRST (2.1-3.3 us against 3.3-4.7). It is not taken for a change.

## Not done, and why

- **The round trip's two wakes** (13 to 17 us each when the other CPU is halted) and **the close's wake of the service** (7 us of the client's time). They are the kernel's: a halt poll (k252-wake-1, off by default on this host) or a close carried with the next send. Passed to the kernel lane.
- **Open handles kept for reuse** (SMB2's handle leases, NFSv4's read delegations): a closed read-only file's channel kept by libc, and a later open of the same path while the changes table says nothing changed reusing it, with no message. Repeated opens of one file would cost no round trip. small_read opens each file only once, so this row would not move. It needs the service to break the lease: close a cached node itself when its file is removed or renamed, so that a removed file's blocks are not kept by a process that never asks again. Not started.
- **REMOVE's copy-on-write path rewrite** (5 us per removal on the host). Held removals still each write a new bucket block, a new block for each directory above and a new root. Sharing one rewrite between the removals of a held window would change blocks of the pending tree in place, which TaajFS promises never to do ("Nothing of that tree is written over either, committed or not"). Held files, views and the commit's crash order rest on that promise. Not done here.
- **The OPEN's remaining service time** (6.6 us serve in the guest). On the host, `stat_all` of a cached file takes 0.27 us and the 4 KiB read about 2.5 us, so FIRST's read is now most of it. Inside it, the block comes through the cache's checked read, which no longer sums a block it has seen. What is left is the cache's lookup and the read path's own bookkeeping: not changed.
- **The client's own costs** in small_stat (1.84 us): the poll before trusting a kept answer stays. It is what notices a file service that ended and was started again without the hold, whose old table never changes again. The 16 KiB reply buffer is still zeroed per call: a Link answer's payload is read from the buffer without its length.

- **REMOVE_WIPED with another bit** (5, 3, ...) is a plain removal, not refused, as before this branch: only exactly REMOVE_WIPED wipes. No client sends such a number. Refusing it would change what an older REMOVE_WIPED|COMMIT gets, so it is left for the wipe's own item.

## Bugs

1. **unlink and rmdir checked nothing in the running service** (found by the independent review, fixed before any boot finished). The first version put the REMOVE_FILE/REMOVE_DIRECTORY check in `answer_request`, but the service answers a REMOVE in `Nodes::dispatch` → `Nodes::remove`, which never reads the request's number. The host tests called `answer_request` directly, so they passed. With libc's lstat gone, `unlink` of an empty directory would have removed it, and `rmdir` of a file would have removed the file. The check is now `remove_checked`, called by both paths, and in `Nodes::remove` it comes before an open file is set aside. Test: `the_services_remove_checks_the_kind_asked`, through `Nodes`, on the disk and in memory. clib's new checks would have caught it on boot64-test.
2. **A new libc with an older file service would have removed directories** (found at the coordinator's review of the finished branch). The first version sent the bits on a plain REMOVE, which a service from before ignores. Fixed with REMOVE_KIND above. Test: `a_client_looks_first_on_a_service_from_before_remove_kind` simulates the older service (a request byte nobody is given gets BadRequest, and nothing is removed). It shows the look-then-remove path gives IsDirectory, NotDirectory and NotFound, removes nothing of the wrong kind, and stops asking once the service is known to be older.
   - The same round found that the first version had changed the generated `protocols/src/files.rs` by hand, not `idl/files.idl`. The protocol files are now generated from idl/ (`make idl`; `make idl-check` passes).
3. **The first profile run never ran**: it waited on the perf lock behind another lane's bench, then was stopped by hand before any boot when the host was asked quiet.
4. **A host timing test overlapped the first A/B set** (a cargo build during two of the new image's runs): that set's small_create_nosync went to 220 us. The second set, with nothing else of this lane running, is the table.

## Tests

- fileserver, `cargo test --release`: 439 lib tests and the integration tests pass. New:
  - `removes_only_the_kind_asked_in_memory` and `_on_disk`: each bit's refusal, nothing removed, BadRequest for both, NotFound, a path through a file as a look says, NotEmpty, ReadOnly, the removal with REMOVE_COMMIT, and on TaajFS a symbolic link to a directory removed by unlink and refused by rmdir;
  - `only_plain_and_kind_checked_removals_may_be_held`;
  - `stat_first_is_stat_all_then_a_whole_read`: TaajFS's one walk against two looks, for files small, a page, too big and empty, a directory, a file in one, a symbolic link, a file with two names, names not there, through a file, the root, a bad name, `.clones` and paths in a clone, with room for 4096, 5, 4 and 0 bytes;
  - `an_opens_stat_is_what_a_stat_after_it_says`: an open's STAT and FIRST's bytes against a STAT and a read after it, for opens to read, to write, to make, to empty, of a directory, on TaajFS and in memory;
  - judge_logged's asserts for both bits, with and without REMOVE_COMMIT and a log;
  - `removes_only_the_kind_asked_*` run with REMOVE_KIND as well as with the bits on REMOVE;
  - `a_remove_kind_is_served_as_its_remove` (`take_kind`: its byte, neither bit refused, other messages and short ones left alone), `a_remove_kind_is_a_remove_to_a_view_and_refused_untaken`, `a_client_looks_first_on_a_service_from_before_remove_kind`;
  - viewescape (viewescape64) now also sends REMOVE_KIND, with each kind, neither, and both;
  - `the_services_remove_checks_the_kind_asked`: the same checks through `Nodes`, and rmdir of an open file refused without setting it aside;
  - from the mutants' survivors: `an_open_reads_only_for_first_and_carries_only_a_whole_read` (no read without FIRST; a short read carries nothing, in `stat_then_read` or the open), `first_carries_nothing_through_a_view_and_a_name_too_long_is_refused`, and in locks.rs `a_close_with_nothing_held_forgets_its_keys`.
- taajfs, `cargo test --release`: 523 lib tests and the crash and integration tests pass.
- libc's clib (`unlinking_links`, boot64-test): unlink of a directory EISDIR and still there, rmdir of a file ENOTDIR and still there, ENOENT for both of nothing, ENOTDIR through a file.
- Mutants (27, each applied alone with the fileserver lib tests): the first run left 11 standing. Tests were added for 5 of them and they are now killed: `stat_then_read`'s whole-read rule, the name-too-long rule, FIRST through a view, the look only for FIRST, and the quick release's key clean-up. The other 6 are equivalent:
  - the open's own `size == all.size && size <= FIRST_MAX` and `Opened::Unchanged` on the bytes: `stat_first`'s promise already covers them, and an open only to read cannot make a file with bytes;
  - TaajFS's `kind != TYPE_FILE`: a read of anything else fails, and that gives None too;
  - TaajFS's whole-read rule: a consistent volume never reads short;
  - `DiskStore::stat_first`'s `check(path)`: one walk and two looks refuse such paths alike, as the comparison test shows;
  - `release`'s `waiting.is_empty()`: nothing waits while nothing is held.
  The review's fix: both of its mutants are killed. REMOVE_KIND's: 8, all killed. One survived until the fall-back's test covered a symbolic link and a socket under rmdir.
- Review: an independent reviewer read the whole diff. Round 1 found the REMOVE bug above, plus two of the bench's nits: files left after a failed loop, and smallreadsplit missing from the usage line. Both are fixed. Round 2 was clean, including every other REMOVE path in the service: rings, views, twins, mounts, replay and remove_wiped.
  - REMOVE_KIND was reviewed on its own (a new reviewer).
    - Round 1 found that the client's memory of older services took a lock that a signal handler's unlink could wait on forever. It is now only tried, never waited on.
    - The same round asked for an expiry, no duplicate entries, and sharing with the `Files` that libc's *at calls make. All three are done.
    - It also found that a REMOVE_KIND carrying any other bit was taken quietly; such a request is now refused.
    - It also asked for tests of the mark to answer in place, a name length past the end, the read-only root, and an untaken request through a view. These were added.
    - Round 2 was clean.

## Testing note

- Boots on the last commit (REMOVE_KIND), all passed: boot64-test (clib 966 of 966), fstools64-test, viewescape64-test (184533 probes, REMOVE_KIND among them, 0 escapes).
- Boots on the commit before REMOVE_KIND, all passed:
  - boot64-test (clib: 966 checks, all passed, the new unlink and rmdir ones among them), fstools64-test, crashrec64-test, kill64-test, diskfail64-test, fsbench64-test, pages64-test;
  - faults64 with FAULTS_KINDS=cache,lies,power,service: 20 of 20 runs recovered.
- A first boot batch ran on the commit before the review's fix and was stopped during boot64-test. None of its results are counted.
- The speed figures above were measured before the review's fix. The fix adds no work to a plain REMOVE: a REMOVE_FILE removal makes one `stat`, as `Nodes::remove` made before. The fix did not need a new A/B run.
