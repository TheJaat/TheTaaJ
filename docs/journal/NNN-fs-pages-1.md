# fs-pages-1: a profiler for a file request, and what it found

## Why

write-batch-1 left a held 4 KiB append at about 55 us in the guest (8 us of TaajFS work on the host), and stat, read and unlink between 20 and 300 us against Linux's 0.6 to 4 us. Its round 2 said where the time went was unknown, since the guest had no profiler that did not slow down what it measured. This branch builds that profiler, measures a request, and removes the costs it found that could go safely. The bigger designs the task asked for (shared file pages, a metadata cache for stat after a write, an intent log for unlink and rename) are written down below with what they would gain and why they were not built in this branch.

## The profiler

K140's `profile` already sampled the timer interrupt into K139's trace rings. But the trace handle turns on every kind of event: with all kinds on, a 4 KiB append went from 55 to 200 us and 670 thousand events were lost. Three changes:

- **Only the kinds asked for** (kernel, `abi::trace`): word 32 of the trace header is a mask of event kinds; `Trace::wants(kind)` is checked next to `on()` before an event is written, and 0 means every kind (what `trace` asks for, and what `create` sets). `profile` asks for SAMPLE only. With that, an append measured under the profiler costs 75 us instead of 200, and nothing is lost.
- **`profile -p PROGRAM`** lists only that program's places, plus the kernel's own time **by the program it served** (the thread current when the sample was taken). **`-r`** prints every sample's raw address (`raw PID u ADDR NS SAMPLES`), the kernel's functions (`raw - k NAME ...`) and every program's name (`raw name PID NAME`).
- **`tools/profile-names.py`** names those addresses on the host from an lld linker map (`-C link-arg=-Map=...`; the binary is byte-identical to the one in the image, unlike an unstripped build, which lld lays out differently). Run the image with `aslr=off` so programs sit at their linked address.
- **`taajbench loop WHAT DIR SECONDS`** repeats one file operation (append, create, stat, read, unlink) for a while, so a profile has something steady to measure.

The trace handle is still admin-only: it is not among the names a user's or remote login's shell is given (`USER_NAMES`, `REMOTE_NAMES`), and a packaged program is refused it. On a test disk `profile` and `trace` go in the signed `/bin`. documentation/18 shows how.

## Where a request's time goes

The base is write-batch-1 with the profiler. This is a KVM guest with 2 CPUs, `aslr=off`, taajbench looping on one CPU and fs on the other, profiled for 20 s with `-p fs -r`.

| loop | one request (no profiler) | under the profiler | fs, user | the kernel, for fs | the kernel, for taajbench |
|---|---|---|---|---|---|
| append 4 KiB | 55 us | 75.8 us | 23.8% of the samples | 9.3% | 10.6% |
| open, read, close | - | 91.3 us | 16.0% | 23.3% | 17.2% |
| create, write, close | - | 650 us | 11.4% | 9.1% | 4.6% (blk 6.1% + 8.1%) |

The rest of the samples are idle CPUs. For each request:

- **The two wake-ups cost about 30 us.** Each request wakes fs on its idle CPU and then wakes the client on the other. `trace -w` measures a cross-CPU wake onto a halted CPU at a median of 13-17 us, of which 7.8-9.6 us is the interrupt reaching the halted vCPU, which is the host's cost of waking a vCPU. The pipe ping-pong in bench-1 shows the same thing: 14.5 us against Linux's 9.7. This is about half of an append and a third of a read. It is the largest single cost, and it is what shared pages would remove (below).
- **The kernel's IPC path** is `receive_serving`, `copy_to_user`/`copy_from_user`/`copy_between`, `port_bind`, `wake_all_answering`, `dispatch_returning_args`, and the kernel heap's `dealloc`. Each is 0.5-1% of all samples, about 10-15% of a request together. `wait_any_until_ns` looks busy (2-8%), but that is tickless idle: the first tick after a wake lands there and carries the whole idle span. This is not real work, and it is said here so that nobody chases it.
- **In fs itself**, these are the costs found, and what was done with each:
  - **The crash record hashed every request one byte at a time** (`servicefile::crashes::hash`, FNV-1a over all of it) before serving it. That is 4 KiB a byte at a time for every append: 3.8% of all samples, about 14% of fs's user time. **Removed.** Past the first 64 bytes the hash now goes a word at a time. The first 64 bytes, and so every short request and the watchdog's ping, hash exactly as before.
  - **Every open sent init a keep of its node** (a message with a copy of the channel) and every close sent a forget: two messages to init per file opened. **Removed for files closed within two ticks** (below).
  - **`flush_keeps` built a map of every owed keep** (up to 4096) at every flush. While init lagged, that ran every tick. In the read and create loops it was **fs's busiest code**: 6.9% and 5.4% of all samples, about 45% of fs's user time. **Removed:** only the keeps actually tried are looked up now.
  - Left, each 1-5%: memcpy and memmove of the request and its blocks (the 4 KiB copy in and the cache's block copies), alloc/dealloc, the bitmap and the index walk. These are the cost of a copy-through-messages design. Shared pages are the way past them.

## Design: young open files

Linux's `open` costs no message to anyone. In TheTaaJ, fs keeps each open file's node in init's hold (K146) so that a restarted fs takes open files back (hold-rekeep-1). That cost two messages for every open file: the keep and the forget.

**Now a node is kept once it has been open two ticks** (`fileserver::held::Young`, 10-20 ms). A file closed sooner sends nothing. A young node is kept at once when:
- its channel asks for anything other than plain reads, writes, truncates and status (`held::plain`): a lock, a map, a ring, a stream, an fsync's STAT_SYNC, a rename, an open through it;
- before any commit that answers requests, so an fsync's file is in the hold before its answer;
- before a failed commit leaves its lost-writes list (review round 1);
- before a clean stop. A keep that init's queue has no room for is sent again a tick apart for up to half a second (review round 1).

The loop's wait includes the oldest young node's deadline, so a young node is kept on time even when fs is idle.

**What it changes:** if fs *dies* (not a clean stop), nodes opened in the last two ticks are not taken back. Their clients get EBADF on their next request, the error a file closed by a dead service always gives. This was already true of any keep owed while init's queue was full (hold-rekeep-1's `Owed`). No write is lost silently: a young file's writes are held like any other, and on a death the crash mark fails every taken-back file's next fsync; a young file's client sees EBADF instead. A clean stop, suspend and hibernate keep every node, as before.

Sources: Linux's open path keeps a file's state in the process only (struct file, no message); seL4- and Fuchsia-style servers keep per-open state in the server and lose it with the server. This design keeps that state in the server and copies only files that live long enough for a restart to matter.

## Measured

`bench/run.py taaj --what files --boots 0 --runs 3`, under the perf lock, base (write-batch-1 7f1481cc3 plus this branch's profiler) and new (b51ea9231) alternating, 3 rounds each, `--no-wait` (other lanes' QEMUs ran all evening). The values are median (low-high) of 9. **The host's load average was 5 to 7 on 8 cores**, so only differences whose ranges do not overlap mean anything. Linux is bench-1's (Alpine 3.25.1 on ext4, the same machine).

| Row | Base | New | Linux |
|---|---|---|---|
| append_4k, us a write | 74.2 (41.3-85.0) | 41.3 (35.9-81.3) | 0.96 |
| **append_12k, us a write** | **60.4 (55.1-71.5)** | **45.8 (40.6-50.9)** | 2.54 |
| append_20k, us a write | 62.6 (50.2-69.9) | 56.3 (50.7-65.9) | 3.35 |
| append_4k_fsync, us | 3453 (470-38750) | 31530 (449-38180) | 2247 |
| append_12k_fsync, us | 9512 (7111-11010) | 9848 (8548-11000) | 2307 |
| append_20k_fsync, us | 10210 (8595-14040) | 10790 (9442-11710) | 2064 |
| small_create (with fsync), us | 525 (481-549) | 538 (488-550) | 408 |
| small_create_nosync, us | 215 (201-249) | 244 (178-258) | 8.09 |
| small_stat, us | 22.4 (21.0-23.9) | 21.2 (19.7-23.3) | 0.60 |
| small_read, us | 69.0 (65.1-85.6) | 69.4 (66.0-73.0) | 1.20 |
| small_unlink, us | 309 (288-321) | 304 (284-348) | 3.81 |
| big_write (64 KiB + fsync), MB/s | 326 (301-343) | 333 (322-341) | 2443 |
| big_write_1m, MB/s | 519 (460-542) | 525 (511-535) | 2540 |
| big_read, MB/s | 851 (795-931) | 916 (826-977) | 15024 |

What it comes to:
- **Appends are faster:** 12 KiB by 24% (ranges apart), 4 KiB and 20 KiB by 44% and 10% in the medians, with overlapping ranges. The hash was the cost removed. TheTaaJ's append is now 17 to 43 times Linux's, down from 19 to 77.
- The fsync rows depend on where the last 50 ms deadline fell (write-batch-1 round 2). append_4k_fsync's range is 0.45-38 ms in both builds, and its median moves with how many runs landed on each side.
- small_create_nosync's median is higher but within the base's range. small_read, small_stat and small_unlink did not change. The bench opens one file at a time, so the young-file and flush changes do not show in these rows. They show under load (the profiler's loops), when init's queue fills.

## The designs not built, and why

The task asked for these. Each was weighed against "no bugs, no rework", and each would change fs's correctness rules more than one branch with this review budget can carry. Here they are, so the next branch starts from them.

**Shared file pages (the gain: about 30 us of every small read and write).** The base is J79's `MAP_SHARE`/`MAP_SHARE_WRITE` (`fileserver/src/shared.rs`): one paged object per file with a SWAP|FILE pager, dirty pages taken with SUPPLY_TAKE_DIRTY and written back before any request about the file, and STORE guards.
- **Design:** at open, a TaajFS file under a size bound gets its paged object mapped RO (O_RDONLY) or RW, plus a header page: a seqlock word, then size and mtime.
  - libc's read and pread copy from the mapping under the seqlock, and fall back to a request on a fault or a retry.
  - write and pwrite inside the current size copy into the mapping and bump a dirty word. Growing a file, O_APPEND, truncate and every other change stay requests.
  - fs writes the dirty pages back on fsync, the 50 ms deadline, close, and before any request about the file, as J79 does.
  - Quotas and ENOSPC: writes inside the size need no new blocks except under copy-on-write. TaajFS is copy-on-write, so a page's first write after a commit needs a block, and that must be reserved at the first fault on a clean page (`SUPPLY` refusing when the reserve is short, libc falling back to a request that gets ENOSPC).
  - Revocation on truncate, unlink of the last name, or a lost disk: the paged object's pages are taken and the header's seqlock is left odd forever, so clients fall back.
- **Why not now:**
  - The write side needs fault-time block reservation, which TaajFS does not have.
  - The commit rules (held window, crash mark, LOST_HOLD) need a client's mapped writes to count as held writes, which the crash mark does not cover. A death would lose mapped writes without an error unless the mark is extended to "mapped RW" files.
  - Stores without `shares_maps` answer MAP NotPermitted. RamStore and the lost-disk stores hold no pages a pager could hand out, and FAT/ext4 have no paged object.
  - It is a libc, fs and kernel-pager change across three lanes' files.
- **The read side alone** (RO mappings plus the seqlock header, every write still a request that bumps the seqlock) is safe and the next step. It gives small_read about 30 us of its 69.

**A stat cache after writes.** J115's client cache (`user/src/files.rs`, `Kept` and the CHANGES table) already answers a repeated stat in 1.6 us. The bench's small_stat (21 us) is a first stat of a file just written, which a write invalidates by design. Making it hit needs the write's answer to carry the new size and mtime into the client's cache: the tag after==before+1 rule from j115-files-1 extended to writes from the same client. That changes the CHANGES table's meaning, so it is a J115 item, not done here.

**Cheaper open and close.** Done in part: young files above. The open itself is still a request (the path walk lives in fs). Close was already one-way (the channel's close).

**An intent log for unlink, rename and mkdir.** write-batch-1 holds writes but commits removes and renames at once (`writeback::judge` Now), because a held remove lost in an fs-alone crash would bring a file back. Holding them safely needs a log written before the answer and replayed at mount, plus an audit of the 61 call sites that read the tree between a change and its commit. Held creates and truncates already vanish on an fs-alone crash (write-batch-1 accepted that). The task said "only if fully safe". It is not small enough to be fully safe in this branch, so it is not done. unlink stays about 300 us, one commit each.

## Design decisions

- The profiler records timer samples only (no per-syscall events), so the loop it measures runs at the speed it runs without it (75 us under the profiler, against 200 us with every kind on). The remaining 20 us difference comes from the profiler's reader on a CPU.
- Linker maps instead of unstripped builds, because lld lays out a `strip=false` build differently.
- Young files: two ticks, the smallest value that still catches a short open, read, close loop. A longer value widens what a death forgets. A shorter one catches nothing.
- The crash hash keeps its first 64 bytes byte-wise so that init's watchdog ping and every record already on a disk keep their values.

## Bugs

- **fixed** The profiler with every event kind on made the request it measured 3.6 times slower and lost events. Fixed with the kind mask.
- **fixed** (review 1) profile-names.py dropped kernel function names that held spaces; only the top 8 programs were named; taajbench loop's failure paths left files open and named.
- **fixed** (review 2) A clean stop sent every young node's keep in one burst while init was busy. Those init had no room for were owed and dropped at the stop. They are now sent again for up to half a second.
- **fixed** (review 2) A failed commit that answered nothing (deferred, lingering) left young nodes out of the hold, so their clients saw EBADF instead of the owed fsync error. `leave_lost_writes` now keeps them first.
- **known** There is a start race between `trace.on()` and the kind mask: a program that turns tracing on as `profile` starts may see SAMPLE only for a moment. The same race already existed for `on` itself. `profile -p -r` takes `-r` as the program name. `name_of` has no size bound.
- **known** On a CANNOT_WRITE return and a failed suspend, a young node's keep that init's queue refuses is dropped, as owed keeps always were on those paths (review 2's note). The service dies or carries on with the error already owed.

## Testing note

- Host tests: fileserver `cargo test --release` 393 + 19 passed (4 new held:: tests for `Young` and `plain`); servicefile 74 + 9 (a new test that a long request hashes by every byte and its length, the ping hash pinned); abi `trace` 9 (a new one for the kind mask).
- Hand mutants: 9, 8 killed. The survivor is the shift-xor in the hash's word mix (`product ^ (product >> 32)` replaced by `product`). It changes no test's result because a multiply alone still separates the test's inputs. It is kept for the low bits' spread, which only matters for collisions between near-identical long requests.
- Coverage: fileserver 89.8% (floor 88), servicefile 100% (100), kernel/abi 91.2% (87).
- bench: see Measured. bench/taajbench.c builds with gcc -Werror.
- Boots, on 431a25afc, one at a time, each in a boot slot:
  - passed: faults64 (20 runs), faults64 with FAULTS_KINDS=cache,lies,power,service, boot64, kill64, diskfail64, crypt-restart64, hibernate64, suspend64, fs-suspend64, power64, swap64, pagerrestart64, quickboot64, install64, update64, keyring64, keyringtpm64, crashrec64, fsbench64, profile64.
  - **failed: imaged64 and imaged-restart64, both for lack of room on their test disks.** imaged-restart64 stops before booting: the host's `put` of libc-next.pkg onto its 8192-block disk says "no free blocks". No code this branch changes takes part in that step. In imaged64, fs mounts its disk with 605 of 2048 blocks free (2.4 MiB), and three of clib's 919 checks fail: truncating its big file, then mapping the shrunk file, and a private mapping over 4 MiB. Those are the checks that need a file of several MiB on the disk. Neither test was rerun on the base image, so "not this branch" is inferred, not measured. The disks need the room other tests' disks got (the TEST_DISK_BLOCKS notes in the Makefile).
