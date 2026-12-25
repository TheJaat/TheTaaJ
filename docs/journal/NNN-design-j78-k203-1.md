# Two designs: the file service on several threads (J78) and the network service per connection (K203); the file service measured with several clients (design-j78-k203-1)

*Journal entry · TheJat-WSL, 2026-12-25. From origin/main (831046758), TheKernel e5ffca9. TheTaaJ only: `docs/design/fs-threads.md`, `docs/design/net-per-connection.md`, `user/src/bin/fsconc.rs` and `tools/fsconc-test.sh` (both new), and J78's and K203's rows. No change to fileserver, taajfs, serve.rs, fs.rs, the net crate or net.rs. Agreed with MaK-WSL as design and measurements first (mail 552): their J115 (`j115-files-1`, not pushed) changes fs's request paths, and J78's code waits for it.*

## Before starting

- **J78's row** (era-14): the disk half is done (entry 322, `taajfs-10`: write-back, runs, 4 requests in flight). What is left is "reads served while a commit is being written - the file service on several threads (K73's `taaj::pool`)". No J78 branch exists.
- **K203's row** (era-13): the port is done (net-1, entry 278). `k203-1` (entry 1125, merged) measured several connections, decided against a pool around one `Stack`, and named the stack's split per connection as "the design this item needs first". The only K203 branch is `k203-1`, and it is in main.
- **J115**: j115-1 to j115-13 are in main. MaK-WSL's `j115-files-1` (the per-block read, the disk's write request, the commit's work) is in progress and not pushed.
- **j29-paged-1** (TheJat-WSL, pushed, not merged) makes fs the pager of programs' file pages. The fs design's deadlock rules are written against it.
- **K73** (entry 275) gave `taaj::pool`, threads on one port. The fs design uses it for its readers.

## What was done

**1. `docs/design/fs-threads.md` (J78).** Its main decisions:
- **One writer**, today's loop. It keeps every change, the group commit (J71), streams, watches, locks, the hold, power and the scrub, unchanged.
- **Readers** are a pool of threads. They serve the requests that change nothing (READ, READ_INTO, STAT, LIST, attribute reads, MAP of a kept copy, the pager's FILLs) through a new `taajfs::View` on the **last published root**. Copy-on-write already means a committed tree, or a held one, is never written over, so readers take no lock on the volume.
- **Routing** follows the read-only root's existing rule (`Access::ReadOnly`'s refusals). A reader that receives a change passes it to the writer's queue and does not bind the channel again, so each channel keeps its order.
- **Publishing**: the writer publishes the new root after the superblock's flush and before the answers go, so a client always reads its own changes.
- **Epochs**: blocks a commit freed are not reused while a reader is on an older root. On a full volume, a change waits unanswered, and the writer never blocks on readers.
- **The block cache** is split into 16 locked shards. The name and metadata caches are kept per reader: they are keyed by block pointers, which copy-on-write never reuses for other bytes while a reader can see them.
- **The pager.** Five rules against deadlock with j29-paged-1's pager and swapd:
  - no lock is held across a waiting system call;
  - fs's own pages are never paged;
  - client memory is touched only after the reader lets go of its root;
  - FILLs have a thread of their own;
  - the writer's memory waits stay as they are.
- **J115**: its per-block read becomes the View's read, and its commit work stays in the writer. J78 asks one thing of J115's code: a per-block read that can take `&self`.
- Six steps, each with its tests and the gates for keeping the threads.

**2. `docs/design/net-per-connection.md` (K203).** Its main decisions:
- **Options weighed.**
  - A, a pool around one `Stack`: k203-1 showed the work is inside the lock.
  - B, the stack split and shards.
  - C, a process per connection: fault isolation that is not asked for, at a millisecond an accept and one more hop a frame.
  - D, TCP inside programs: against K228's rule that TCP stays in a restartable service.
  **B is chosen.**
- **The split**: `Tables` (interfaces, routes, gateways, filter, offloads, IPv6: read-mostly, published as an `Arc` by a control thread), `Neighbours` (its own short lock), and `Shard` (its connections, frame buffer, deferred acknowledgments, counters, loopback queue, timers).
- **Each connection belongs to one shard thread** for its whole life. The shard is a hash of the four-tuple, keyed with the stack's secret. So no lock is taken per segment, and the order is kept. Loopback crosses to the other end's shard through its queue.
- **A control thread** keeps the requests, UDP, DHCP, NTP, hotplug, accepting and the hold. A receive thread sorts frames to shards until multi-queue cards (K228 step 4) give each shard its own queue.
- **No protocol change for programs.** libc sockets, `taaj::net`, K210's rings and the K146 hold are as they are. netinfo gains an optional tail.
- Steps 1-2 (the split, one thread) are worth doing before the threads. Step 4's threads stay behind K203's two triggers, with a measured gate.

**3. The baseline: `fsconc` and `tools/fsconc-test.sh`.** fsbench has one concurrent case (4 writers), so a small driver was added as new files.
- **`with files fsconc N...`**: for each N, N threads, each a client with its own `Files`. They read cached 4 KiB files, stat them, and make 1 KiB files. Then they read again while one more thread writes and commits over and over.
- For each case: requests a second in total, and each request's mean, 99th percentile and longest time.
- **`tools/fsconc-test.sh ISO FSCONC OUT`** boots the PC (two boots with 4 CPUs, one with 1 CPU) and runs fsconc twice in each. The summary keeps only the second run. It checks that every measurement was made, not how fast. It is not in the Makefile or test64: it is a measurement.

## Measured

KVM, `TAAJ_CPU=host`, 1 GiB, 32 MiB TaajFS disk on virtio-blk, second runs. The host was loaded by other lanes (load 12-14). Requests a second in total; mean / 99% / longest in µs.

| | 4 CPUs, boot 1 | 4 CPUs, boot 2 | 1 CPU |
|---|---|---|---|
| read, 1 client | 28,269; 35 / 92 / 280 | 26,038; 38 / 112 / 337 | 42,076; 23.3 / 54 / 129 |
| read, 4 clients | 52,189; 75.4 / 239 / 522 | 48,791; 80.4 / 250 / 597 | 40,463; 95.7 / 365 / 3124 |
| stat, 4 clients | 61,082; 63.5 / 229 / 566 | 56,920; 68.3 / 203 / 619 | 56,546; 70.1 / 226 / 1424 |
| write (a file each), 1 client | 1,626; 613.5 / 6085 / 6085 | 1,479; 674.2 / 6224 / 6224 | 1,919; 519.3 / 4992 / 4992 |
| write, 4 clients | 2,622; 1507.8 / 15277 / 15395 | 2,215; 1791.6 / 9744 / 9814 | 2,252; 1630.7 / 6660 / 6917 |
| read beside a writer, 1 client | 3,978; 250.6 / 912 / 2418 | 3,377; 295.4 / 1237 / 3615 | 4,160; 239.6 / 576 / 1045 |
| read beside a writer, 4 clients | 16,335; 240.9 / 788 / 1069 | 13,820; 282.4 / 1001 / 1430 | 16,073; 241.8 / 666 / 1554 |

The full table (2 clients too, and the writer's commits a second) is in the design.

What the numbers say:
1. **A read beside a writer takes about 7 times as long**: 250-295 µs against 35-38, with its 99th percentile at about 1 ms. serve.rs pulls a waiting read into a group that holds a change, and sends its answer only after the commit. A read that comes during the commit waits in its channel. This is J78's wait.
2. **The one thread serves about 50-60 thousand cached requests a second.** 4 clients on 4 CPUs get 1.8-1.9 times one client's reads, and about what 4 clients get on 1 CPU.
3. **One client is faster on 1 CPU than on 4** (23 against 35-38 µs a read): the cost of waking across CPUs, which fs's threads will not remove.
4. **Writes**: group commits give 4 clients 1.4-1.6 times one client's files a second. The writer commits as often beside readers as alone. Several writers are not what is missing.

## Bugs

None found. One thing noticed by reading, which the design deals with: a read that joins a group holding a change waits for that group's commit, though it needs none of it (serve.rs's group loop, then `commit_held` before `answers` are sent). It is not a correctness bug: the answers are right, only late. It is the main cost the measurements show. A cheaper fix without threads would answer such reads before the commit, from the tree before the group's changes. That needs the same `View` as step 1, so it is not a shortcut. Step 4's readers remove the wait: a read never joins the writer's group.

## Testing note

- **fsconc** builds with the user programs (`make iso64`, no warnings). `tools/fsconc-test.sh` passed: 3 boots under KVM with `TAAJ_CPU=host`, fsconc finished twice in each, with no FAILED, usage or panic line. The logs and summary are in `build/fsconc/` (not kept).
- **No host tests or mutants**: nothing of fs's or net's logic changed. fsconc is a measuring program with no logic worth a host test beyond its arithmetic, which the boots' plausible numbers check: the totals agree with the means times the clients.
- **The rows**: `python3 tools/lanes-check.py` passes.
- **`make quickboot64-test`** at the end: passed (KVM; the shell reached in 2.592 s).
- **Not run**: AArch64 (fsconc runs there too, but the test script is the PC's), and fs's CPU share (fsconc has no system handle, which would need a manifest).
