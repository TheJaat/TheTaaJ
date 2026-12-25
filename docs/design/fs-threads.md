# The file service on several threads: one writer, readers on published trees (J78)

*Design note · TheJat-WSL, 2026-12-25 (`design-j78-k203-1`), agreed with MaK-WSL as design and measurements first (mail 552). Nothing in fs's request paths is built here: MaK-WSL's J115 (`j115-files-1`: the per-block read, the disk's write request, the commit's work) changes the same paths and comes first. This note is what J78's code does after it. The baseline was measured with a new program, `fsconc`, and `tools/fsconc-test.sh`.*

## What J78 asks, and what is done

J78's row: "More than one request at a time in the file service: reads served while a commit is being written, several disk requests in flight."

- **Done (entry 322, `taajfs-10`), the disk half**: writes held until a flush and written in runs, up to 4 requests in flight. A big file went from 32 MB/s to 165 MB/s.
- **Left**: "reads served while a commit is being written - the file service on several threads (K73's `taaj::pool`, entry 275)". That is this note.

## What is single-threaded today, and why

The file service is `user/src/bin/fs.rs` (mounting, the disk, the unlock), `user/src/bin/common/serve.rs` (the loop, shared with tmp, dev and proc), the `fileserver` crate (the protocol, the stores, `Nodes`, watches, locks, the map cache) and `taajfs` (the volume and its block cache).

**One loop, one port** (`serve_extra`). Every channel is bound on one port:
- the two roots, open files and directories (`NODE`), output and input streams (`STREAM`, `ROOM`);
- watches, lock waiters, the power watch, key sessions;
- the extra channels (unlock, and K109's), and the memory-pressure watcher (`PRESSURE`).

Each turn takes one key, then serves a **group**: that request and up to `GROUP_MAX` (32) already waiting, all under `store.hold()`. Their changes are committed once (`commit_held`: blocks, the free map, flush, superblock, flush), and only then are their answers sent (J71, entry 226; smallfiles-3's deferral of files made by OPEN is the one exception).

**Everything takes `&mut`.** The loop is the only owner of the `Service`, and the store is `&mut S` throughout. Reads also change state:
- **`Volume`** (taajfs/src/volume.rs):
  - the superblock, and the pending root while holding;
  - `fresh` (blocks handed out since the commit), `written` (their checks), the used bitmap and free map, the data and metadata runs, quotas;
  - holds, pinned snapshots, the clone, scrub and trim logs, discards;
  - and its read caches: names (`get`, `put`; j115-1 keeps a name's answer under the bytes it was read from) and metadata. A read can also `mend` a damaged block (a write), and keep an access time when `keep_access_times` is on (off by default).
- **`Cache`** (taajfs/src/cache.rs): the LRU index of metadata and data blocks, the held writes (write-back), and the checks already summed (J115). Every hit moves a block in the LRU, so a read changes it.
- **`DiskDevice`** (fs.rs): one channel to the driver; K10 lets a flush have up to 4 requests in flight.
- **The service's tables** (serve.rs): `Nodes`, `opened`, `streams`, the watchers and live queries, `Locks` with their waiters, the K146 hold, the map cache (`Maps`, fileserver/src/mapcache.rs), `/shm`, key sessions, the crash record, and `Times`.

There are already threads beside the loop, and none touches the store:
- the unlock's Argon2id (fs.rs `Unlocking`), which wakes the loop on a channel;
- the memory-pressure watcher (`watch_pressure`), which does the same.

**Why it was built so.** Copy-on-write with group commits made one thread enough for correctness: a group is one transaction, and nothing else runs while it is built. The changes since were made per request, not per thread: J115's lookups twice as fast, one flush a commit, a commit's blocks side by side, and answers on the client's own channel.

**What one thread costs.** A request that only reads waits for whatever is ahead of it, a commit included. A commit is a group's CPU work, then two flushes and the disk's write requests (j115-4: the disk's write request alone is 310-500 µs). While it runs, a `stat` from another program waits, though nothing it reads is changing. Clients on other CPUs wait in line for one CPU. The measurements below show how much.

## Measured: the baseline

`tools/fsconc-test.sh` (new): the PC under KVM, `TAAJ_CPU=host`, 1 GiB, a TaajFS disk of 32 MiB on virtio-blk. It ran `with files fsconc 1 2 4` twice in each boot, and **only the second run is shown**: block cache and service warm, and the VM's first touch of its memory paid by the first run. There were two boots with 4 CPUs and one with 1 CPU. Each thread of `fsconc` is a client of its own: its own `Files` on the root channel, its own reply channels.

- **read**: each thread reads 4 KiB files (64 of them, all in the block cache) 2000 times;
- **stat**: each thread looks up the same files 2000 times;
- **write**: each thread makes 100 files of 1 KiB (each a change; waiting requests share a commit);
- **read beside a writer**: the read again, while one more thread writes a 4 KiB file over and over, each a commit.

Requests a second from all threads together; one request's time as its client saw it, mean / 99th percentile / longest, in µs.

| Measurement | Clients | 4 CPUs, boot 1 | 4 CPUs, boot 2 | 1 CPU |
|---|---|---|---|---|
| read | 1 | 28,269 /s; 35 / 92 / 280 | 26,038 /s; 38 / 112 / 337 | 42,076 /s; 23.3 / 54 / 129 |
| read | 2 | 40,347 /s; 48.7 / 127 / 303 | 32,809 /s; 60.2 / 155 / 336 | 35,788 /s; 55 / 189 / 779 |
| read | 4 | 52,189 /s; 75.4 / 239 / 522 | 48,791 /s; 80.4 / 250 / 597 | 40,463 /s; 95.7 / 365 / 3124 |
| stat | 1 | 31,023 /s; 31.8 / 81 / 284 | 25,021 /s; 39.4 / 103 / 285 | 46,185 /s; 21.1 / 84 / 211 |
| stat | 2 | 46,164 /s; 42.6 / 112 / 278 | 33,576 /s; 58.6 / 159 / 371 | 48,569 /s; 40.3 / 140 / 526 |
| stat | 4 | 61,082 /s; 63.5 / 229 / 566 | 56,920 /s; 68.3 / 203 / 619 | 56,546 /s; 70.1 / 226 / 1424 |
| write | 1 | 1,626 /s; 613.5 / 6085 / 6085 | 1,479 /s; 674.2 / 6224 / 6224 | 1,919 /s; 519.3 / 4992 / 4992 |
| write | 2 | 1,799 /s; 1099.6 / 9486 / 9768 | 1,769 /s; 1094.6 / 8225 / 8231 | 1,854 /s; 1069.2 / 6627 / 6878 |
| write | 4 | 2,622 /s; 1507.8 / 15277 / 15395 | 2,215 /s; 1791.6 / 9744 / 9814 | 2,252 /s; 1630.7 / 6660 / 6917 |
| read beside a writer | 1 | 3,978 /s; 250.6 / 912 / 2418; writer 1,667 commits/s | 3,377 /s; 295.4 / 1237 / 3615; writer 1,453 commits/s | 4,160 /s; 239.6 / 576 / 1045; writer 2,292 commits/s |
| read beside a writer | 2 | 8,096 /s; 240.3 / 873 / 1514; writer 1,730 commits/s | 6,085 /s; 327.6 / 1081 / 20826; writer 1,363 commits/s | 8,964 /s; 219.4 / 601 / 12527; writer 1,990 commits/s |
| read beside a writer | 4 | 16,335 /s; 240.9 / 788 / 1069; writer 1,672 commits/s | 13,820 /s; 282.4 / 1001 / 1430; writer 1,449 commits/s | 16,073 /s; 241.8 / 666 / 1554; writer 1,695 commits/s |

The host was shared with other lanes' boots (load 12-14 on its CPUs), so the two 4-CPU boots differ by up to 20%. Their order and the conclusions agree.

What the numbers say:

1. **A read waits for a commit: about 7 times longer.** One client's read takes 35-38 µs on 4 CPUs. Beside a writer it takes 250-295 µs, and its 99th percentile is 0.9-1.2 ms. The cause is in serve.rs's group:
   - a read already waiting is pulled into a group that holds a change, and its answer goes out only after `commit_held`;
   - a read that comes during the commit waits in its channel until the loop comes back.
   The read needs none of the commit. This is the wait J78 names, and the measurement it is to be judged by.
2. **Reads with more clients rise, but not with the CPUs.** On 4 CPUs, 4 clients read 1.8-1.9 times what one does (48-52 thousand a second against 26-28), while each read's mean doubles (35 to 75-80 µs). On 1 CPU, 4 clients read about as much as on 4 (40 thousand). So the one thread serves about 50-60 thousand cached requests a second, about 17-20 µs of fs's time each, and the clients queue behind it. `stat` is the same: 57-61 thousand with 4 clients.
   - One client is *faster* on 1 CPU (23 µs a read against 35-38). Each request on 4 CPUs crosses CPUs twice: the client wakes fs on another CPU, and fs wakes the client. Threads in fs will not remove that, so per-request latency at one client is not where J78 gains.
3. **Writes share commits, and the disk's flushes are the floor.** One client makes 1,500-1,900 files a second (a commit each, about 0.5-0.7 ms). Four make 2,200-2,600 a second together: requests waiting share a group's commit (J71). Each waits longer (1.5-1.8 ms mean), with a tail to 10-15 ms. More writer threads would not change this, which is why the design keeps one.
4. **The writer is not slowed by readers.** Beside 1, 2 or 4 readers it commits 1,450-2,300 times a second, the same as alone. Readers do not need to take the writer's time away for J78 to help them.

Not measured here:
- fs's own share of a CPU during the runs: fsconc has no system handle (netbench's `uses system` would need a manifest, and this branch adds no manifest);
- files not in the block cache: every run read a warm cache, so the disk's reads are not in these numbers (step 6);
- AArch64.

## Where contention would be

Once two threads serve requests, these are shared. Each row says what touches it and how often.

| State | Touched by reads | Touched by changes | Plan |
|---|---|---|---|
| The tree (superblock, pending root) | every request: the root it starts from | every change makes a new one | **readers start from a published root; only the writer makes new ones** |
| Allocation (fresh, free map, used bitmap, runs, quotas) | never | every change | writer only |
| Blocks freed by a commit | a reader on an older root may still read them | the next commit may reuse them | **reuse waits for readers of older roots (epochs)** |
| Block cache (LRU, data share, summed checks) | every block read, every hit | held writes, the flush | **sharded: 16 locks by block number, each its own LRU** |
| Volume's name and metadata caches | every lookup | every change adds entries | keyed by block pointers, which never change their bytes (copy-on-write), so they are valid for every root. **One per reader thread** at first; shared later only if measured |
| `mend`, access times | rare (damage), off by default | | a reader never writes: it passes the mend, or the access time, to the writer as a message |
| The disk channel | a miss reads | the flush writes | the driver takes requests from several threads already (K10's queue); each thread waits on its own answer |
| `Nodes` (open files: node to path and inode) | each request on an open file | open, close, rename, remove | read lock for readers; the writer takes the write lock for the short time of a change |
| Map cache (J79) and the pager's holds (j29-paged-1) | MAP of a cached copy, the pager's FILL | a change forgets copies; MAP makes them | one lock; a FILL reads a held version, which never changes |
| Watches, live queries, locks and waiters, streams, the hold, `/shm`, sessions, power | | all of it is change-side | writer only, as today |

## The model: one writer, readers on published trees

Copy-on-write already gives most of what is needed. A committed tree is never written over, and neither is a held tree until its commit. So a reader that starts from a root can read every block under it without a lock on the volume, as LMDB's readers or btrfs's and ZFS's snapshots do.

1. **The writer** is today's loop, with what it has now: every change, the group commit, streams, watches, locks, the hold, power and the scrub. Nothing about a commit changes.
2. **Readers** are a pool of threads (`taaj::pool`, K73: threads on one port, one channel to one thread at a time). They serve the requests that change nothing:
   - READ, READ_INTO, READ_INTO_AT, STAT, LIST, READLINK, attribute reads and queries;
   - MAP of a copy already kept;
   - the pager's FILLs (j29-paged-1's held versions).
   They read through a **`View`**, a new taajfs type: a root, the shared block cache, and the reader's own name and metadata caches. All of its methods take `&self` on the volume's shared parts. It is built from today's read functions, which J115 is now changing, which is why the code waits for it.
3. **Which requests go where.** All channels stay on one port. A reader takes a key and receives the request:
   - If it changes nothing, it serves it.
   - Else it passes the message and its handles to the writer's queue (an in-process queue with a doorbell on the writer's port) and does not bind the channel again. The writer binds it once it has answered.
   One channel is therefore served by one thread at a time, in its order, as K73 promises.
   - The test for "changes nothing" is the one the read-only root already applies (`Access::ReadOnly`'s refusals in fileserver's `answer_request` and `serve_from_request`). A request that root would refuse goes to the writer.
   - Streams, watches, waiters and power stay bound on the writer's own port, not the readers'.
4. **Publishing.** After each commit, before its answers are sent, the writer publishes `Published { root, superblock, generation }` behind an `Arc` swap. Readers load it at the start of each request. A client that saw a change's answer therefore sees the change in its next read (read-your-writes).
   - Files made by OPEN and answered before their commit (smallfiles-3) are published with the held root when they are answered. That root's blocks are in the cache, held, and are not freed or written over until the commit.
5. **Epochs for freed blocks.** A reader notes the generation it read from while it serves. A commit's freed blocks go on a list with its generation. The allocator takes them only when no reader is on an older generation, and until then allocates elsewhere. Readers' requests are short (tens of µs to a few ms), so this holds a block back for about one commit. j29-paged-1's holds (`retained`, `keep_held`) are the same idea for long-lived versions, and the two share the free map's "kept in memory, free on the disk" rule: a crash leaks nothing.
6. **A full volume.** When the only free blocks are ones a reader still holds, the writer does not block in a wait for readers (see the pager below). It puts that change aside, unanswered, and goes on serving. A reader that lets go of the last old generation rings the writer's doorbell, and the change is tried again. No client sees an error: today's `Files` would pass a Busy on to the program, so Busy is not used.

What this gives:
- reads served while a commit is being written (J78's row);
- reads from several clients on several CPUs at once;
- changes exactly as today, so J115's commit work and J71's groups keep their measurements.

What it does not give: several writers. Every change rewrites its path up to the superblock, so all changes meet at the root. Group commits (up to 32 a commit) already share a commit's cost, and the disk's flushes are the floor.

### Options not chosen

| | Why not |
|---|---|
| One big lock around the store, and a pool | A commit holds the lock throughout, so reads still wait for it, which is what J78 is about. Only the IPC plumbing would run in parallel |
| A lock per file | Each change rewrites the directories above it and the superblock, so two changes to different files still meet at the root. It gives reads nothing that published roots do not, at the cost of a lock order across the tree |
| Several writers, with their trees merged at the commit | A merge of two copy-on-write trees is a new filesystem's work, and the measurements show the writer is not what limits (below) |
| A file service per directory or per user | The volume is one tree with one free map, so they would share both, and need the locks above |

## How it meets J115

MaK-WSL's `j115-files-1` changes three things this design depends on: TaajFS's read per block, the disk's write request, and the commit's own work. J78 comes after it, and the split falls along its lines:
- **The per-block read** becomes the `View`'s read. J115 makes it fast for one thread; J78 lets several threads run it. A per-block read that takes `&self` with the cache's lock taken inside would suit both. That is the one shape J78 asks of J115's code, and it goes in the mail with this note.
- **The disk's write request and the commit's work** stay in the writer, unchanged. J78 needs only one hook in the commit: the publish after the superblock's flush, and the freed list with its generation.
- J115-13's channels per client (open files', path requests through a private root) are what readers take from the port. A private root is a channel like any other.

## The pager, and deadlocks

j29-paged-1 (TheJat-WSL, not merged yet) makes fs the pager of programs' file pages: a program's first touch of a page waits for fs's FILL. A page fault served by fs while fs holds a lock could deadlock if fs itself, or something fs waits for, needs that page. The rules:

1. **No lock is held across a system call that can wait**: a disk read, a send to a full channel, `memory_supply`, `memory_read`/`memory_write` into a client's object, `port_wait`, or a heap growth that can wait for reclaim. The cache's shard lock is let go before a miss goes to the disk, and the block is put in afterwards (the cache's insert checks again). This is checked by reading every lock site, and by the `Lock` type itself, which counts holders per thread and panics in a test build if one is held at a `taaj` system call.
2. **fs's own pages are never paged.** fs is embedded in the kernel's image (`programs.rs`) and started by init, not through a paged MAP, so its code is not file pages served by itself. Its heap is not swapped either: `fs.service` says `swap no`, because swapd writes through fs. A boot test checks it: `ps`'s new column, or the kernel's FilePages count for fs, says 0.
3. **Client memory is touched only after the epoch is let go.** A client's object can be a swap object (swapd's pager), and memory_write into a page that is out waits for swapd, which writes to fs's writer. So a reader copies what it read into its own buffer, lets go of its generation, and only then writes into the client's object. The writer never waits for a reader's epoch (rule 6 above), so the cycle reader → swapd → writer → reader cannot close.
   - Paged program objects (`CLEAN`, aliases) are already refused by memory_read and memory_write (`Refused::Paged`).
4. **FILLs have a thread of their own.** The pager's channels (`PAGER` keys) are bound on a second port that one reader thread always serves first. A FILL then never waits behind readers that are themselves waiting on client memory or on the disk behind a commit.
5. **swapd and memory waits** (swap-restart-1, swap-stall-1) are the writer's, as today. A writer waiting for frames while reclaim waits for swapd's write to fs is the known hole B, and threads do not make it wider: the writer's path is unchanged, and readers hold nothing it needs.

## Steps, and how each is tested

| Step | What | Tests |
|---|---|---|
| 0 | Baseline measured: fsconc and fsconc-test.sh (this branch) | done; the numbers above |
| 1 | After J115: `taajfs::View`, reads through `&self` on a root, with the name and metadata caches its own | taajfs host tests: every read test run through `View` on the committed root gives what the volume gives; a view on root G reads G's bytes through later commits (as j29-paged-1's hold tests do); about 10 hand mutants of View |
| 2 | The block cache shared: 16 shards by block number, each its own LRU and data share; held writes the writer's alone | Cache host tests as today, plus threads on the host (std tests, 4 threads reading and one writing, for 10 s) checking every read against a model. fsbench64 must not be slower with one thread |
| 3 | Epochs: a commit's freed blocks kept from reuse while a reader is on an older generation; a change put aside on a full volume | Host: a reader on G reads G whole through 100 commits that free and reuse everything; a change on a volume full of held-back blocks waits, unanswered, and succeeds once the reader goes; the volume checks clean after a "crash" with readers out |
| 4 | serve.rs: readers (one thread first), the routing by `Access::ReadOnly`'s rule, the writer's queue, publishing | Host: every request kind sent through the router lands where the read-only root says. Boots: test64's file and disk boots (watch64, diskfail64, fs-suspend64, fstools64, tfscrypt64, trimdisk64, crashrec64), smallfiles64, fsbench64, paged64 once j29-paged-1 is in (FILLs), swap64 with fs killed under it (swapd-keep-1), and the fs restarts that test K146's hold |
| 5 | Readers from the CPU count (at most 4), a FILL thread first, `etc/fs-readers` to choose | fsconc-test.sh beside this note's numbers. The gates: "read beside a writer" with 4 clients has its 99th percentile at most twice plain read's, reads with 4 clients at least 2.5 times one client's on 4 CPUs, and one client no slower than today by more than 5%. A new `fsstress64-test`: 8 clients reading, writing, renaming and removing in one tree for 60 s, each read checked against what its own writes left, fs killed once in the middle; and smallfiles64 beside Linux (M5's manual test) |
| 6 | Several disk reads in flight from readers (K10's queue has room for 4) | fsconc with files not in the cache (a cold boot's first run) |

## Risks

- **A request kind sent to the wrong side.** A request a reader serves but that changes something would change state with no lock. The router uses the read-only root's own rule, and a host test sends every op through both.
- **Publishing order.** If an answer went out before its root was published, a client could read and not find its own change. The publish is in the commit's function, before `answers` are sent. Step 4's test reads back each write from another thread the moment its answer comes.
- **Memory.** Each reader has a 256 KiB stack and its own name and metadata caches. With 4 readers that is about 2 MiB more for fs, inside its block cache's quarter (j115-9) once counted there.
- **Fewer groups.** With reads gone to readers, the writer sees fewer requests waiting, so groups are smaller only if reads were in them. A group shares a commit among changes, and reads never needed it. "write" in the table checks that.
- **tmp, dev and proc** share serve.rs. They keep one thread: `serve_extra` takes the readers' count, 0 for them.
