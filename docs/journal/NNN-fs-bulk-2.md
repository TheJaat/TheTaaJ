# fs-bulk-2: a file read again comes from the pages it had; 8 disk requests in flight; read-ahead that grows tried and taken out

*Journal entry · 2026-12-30. On fs-bulk-1 (2dcfd6f4f; TheKernel as that commit pins it, not changed). Changed: `fileserver/src/shared.rs` (parked objects, the read-ahead window), `user/src/bin/common/serve.rs` (parking and unparking, the memory-short unpark), `user/src/disk.rs` (IN_FLIGHT), `bench/taajbench.c` (the `bigread` loop).*

## Why

big_read was 559 MB/s against Linux's 15024. Linux reads a file it holds from its page cache: one copy a read. big_write was 425 MB/s against 2443.

## Where a 64 KiB read's time went

A new loop mode in taajbench, `bigread` (and `bigreadN` for a file of N MiB), reads one file in 64 KiB reads, opening it again at its end. With the file service's step times on (etc/fs-times):

- fs-bulk-1: 115 to 172 us a read. libc's read() takes the file's shared object from its second read on (fs-pages-2, MAP_SHARE_READS) and copies from it with MEMORY_READ. The service was busy nearly all the time answering the object's FILLs: about 10 us a page, 6 to 7 of them in MEMORY_SUPPLY, one page a call.
- An 8 MiB file cost the same as a 64 MiB one. The room was not the limit: 241028 pages on the 2 GiB machine. The object was let go at the file's last close, so each open filled every page again.
- The service's copy path alone (READ_INTO, the shared object turned off for the experiment): 49.5 us a read.

## Design

1. **Parked objects** (`Shared::park`). An object only ever read through is parked at its last close, through that open file's node. The service keeps the node open, as it keeps a lingering file's. The next open finds it (`find`), holds it, and reads the same pages. It stays the file's while parked: its path is followed through the node, and every request's change goes into its pages (`written`), as for a held object. A failed commit drops its pages (`drop_read_only_pages`).
   - It is unparked, its node given back to close (`take_closing`) and the object let go if no open file holds it, when:
     - its file is removed, set aside or gone (`unpark_stale`, after each `follow`), so the node never keeps a removed file's blocks;
     - a writable handle is given (`give_writable`): a writable object's dirty pages are written at its last close. It stays held for the mapping asking (`end_park`), and is let go if that mapping fails (`unheld`);
     - PARKED_MAX (16) are parked and another would be: the oldest goes;
     - a new object lacks a place that unparking gives at once (`short_of_live_places`);
     - memory runs low (the service's `may_keep`).
   - An object whose only remaining holds are PARKED is free at its open file's last close (`released`): written back and kept parked, as before.
2. **Read-ahead over pages dropped** (`fill_run`). An object never given writable reads ahead over pages dropped since they were given, up to a page there: a parked file whose pages the room or the kernel took comes back 16 pages a FILL, not one. No STORE can be on its way for it, so the file's bytes are its bytes. A writable one still stops at a page given before.
   - **Read-ahead that grows, tried and taken out.** A FILL going on from where the last stopped read twice as much, up to 256 pages, as Linux's on-demand read-ahead does. On a quiet host big_read fell to 404.7 MB/s, against 528.3 with the window at 16 and 511.6 on fs-bulk-1: each page is still one MEMORY_SUPPLY, so a bigger window saves only FILL messages, and the reader waits for the whole window to be read before its first page comes.
3. **8 disk requests in flight, not 4** (user/src/disk.rs): the drivers' own most (DEPTH_MAX). Each is a window of abi::block::SECTORS_MAX (128 KiB, the driver's protocol), made only as the driver's depth allows and memory gives: at most 1 MiB.
   - The driver's channel is every Region's and Disk's of the disk, CHANNEL_QUEUE_MAX (32) messages. Every request to it - a run, a single block, a FLUSH, a DISCARD - that finds it full is now sent again when room comes (`send_room`, woken by K64's WRITABLE wait), until ANSWER_WAIT; still full then, a run waits for the Region's oldest request (`queue_full`). Only the driver's own refusal, or a queue full that long, fails a request. Before, a full queue was a failed disk operation, and a refused FLUSH a failed commit - which more requests in flight would have made likelier. The rule is `fileserver::resend::send_until`, tested on the host with a mocked full queue.

## Measured

The loops, 20 s each, with step times on (16 in flight then, which the drivers made 8):

| loop | fs-bulk-1 | fs-bulk-2 |
|---|---|---|
| bigread (64 MiB file), us a 64 KiB read | 115-172 | 11.4 |
| bigread8, us a 64 KiB read | 97 | 12.5 |
| bigwrite, us a 64 KiB write (4 then 8 in flight) | 116.8 | 104.9 |
| bigwrite, its commit per write (us) | 37.8 | 29.7 |
| bigwrite, the fsync every 16 MiB (ms) | 3.6 | 2.7 |

The fs-bulk-1 column of bigread is fs-bulk-1's service with this branch's taajbench, under host load 7 to 10. The branch's final image, quiet host: 11.9 us. Linux on the host, the same loop: 16.3 us a read.

`bench/run.py --what files`, fs-bulk-1 (2dcfd6f4f) against this branch at d334cc32d (16 in flight, which the drivers made 8: the same requests as the final tip, whose queue-full retry changes only a send the driver refused), 3 rounds of 3 runs each, alternating, under the perf lock, second runs. Host load 0.62 to 1.05 throughout. Medians with min-max; Linux from 2026-12-27:

| row | fs-bulk-1 | fs-bulk-2 | Linux |
|---|---|---|---|
| big_read, MB/s | 564.5 (498-639) | 542.6 (513-604) | 15024 |
| big_write, MB/s | 445 (409-498) | 490.7 (406-520) | 2443 |
| big_write_1m, MB/s | 712.8 (603-815) | 853.4 (724-909) | 2540 |
| append_4k_fsync, us | 1350 (531-5016) | 1412 (620-4398) | 2247 |
| append_20k_fsync, us | 4756 (3633-6934) | 3506 (3161-4998) | - |
| small_read, us | 40.0 | 37.8 | 1.2 |
| small_stat, us | 3.11 | 3.13 | 0.60 |
| small_unlink, us | 45.9 | 48.3 | 3.81 |

big_read is a file's first read, right after it is written: unchanged (Not done). A file read again is where parking pays: the bigread loop above.

## Not done, and why

- **The first read of a file** is still the FILLs' cost, one MEMORY_SUPPLY a page. That is the big_read row: the file is read once, right after it is written. A MEMORY_SUPPLY of several pages in one call is the kernel's (the coordinator's lane now); with it, a growing read-ahead may pay after all. Until then, the service's copy path (49.5 us a read) is faster for a single pass, but libc picks the shared object at the second read, and that choice is libc's.
- **Delayed allocation.** TaajFS already gives a writer's data blocks from a stretch reserved for it (`allocate_data`'s `DataRun`, `goal_run`, `find_run`), so a file written by one writer lands in runs. Allocating at write-back instead would mean pointers to blocks not chosen yet in a copy-on-write tree whose every pointer carries its block's CRC: the index blocks, the inode and the path written again at the commit. That is a change to the commit's crash consistency, not taken here.
- **Streaming write-behind.** A commit's disk writes run inside the request loop, and the writer waits for them. Starting the held blocks' writes before the commit, while the writer goes on, needs disk requests that outlive a loop pass: the loop and Region changed together. Not done.
- **Larger disk requests.** Runs are already merged up to RUN_MAX (64 blocks) and sent in SECTORS_MAX pieces. More per request is the driver's protocol (abi::block::SECTORS_MAX). Only the number in flight went up here.

## Bugs

1. **A parked object asked for writable was let go** (found by the independent review). `give_writable` unparked it before the mapping held it; with no other holder, it was detached. The writable mapping got a detached object, whose writes are never written, and its strong handle was never closed. Fixed: the parked hold goes and the object stays held (`end_park`). If the mapping fails, it is let go (`unheld`). The test now runs in serve.rs's order.
2. **Every parked object was unparked for nothing when OBJECTS_MAX was the limit** (the review): an object let go counts there until its last mapping goes. Now only the places unparking frees at once are looked at.
3. **The read-ahead window doubled what it never read** when the room cut a FILL short (the review). Fixed, then the growing window was taken out (Design 2).
4. **16 in flight gave 8** (the review): every driver caps its depth at DEPTH_MAX. Now 8, said so.
5. **A full driver queue was a failed write** (the review; older than this branch, made likelier by it). Now waited out.
6. **The blocking paths failed on a full queue too** (the review, then the coordinator: a refused FLUSH is a failed commit). Fixed for every request (Design 3).
7. **The first resend slept a tick a try** (the review): up to 10 ms on a big write's refused send. It waits for the channel's room now.
8. **The first A/B said big_read fell** from 557 to 305 MB/s (host load 2-3): the growing window. Bisected with a build of the window at 16 (528 against 512), and taken out.
9. **The first profile runs measured nothing**: the test disk was too small for bigwrite, and the bench image was booted without `aslr=off`. Dropped; the step times and the experiments above say where the time goes.

## Testing note

- `cargo test --release` in fileserver: 427 lib tests and the integration tests (the crash models among them) pass. New: `a_read_only_object_is_parked_at_its_last_close_and_held_again`, `only_a_clean_file_held_by_nobody_may_be_parked`, `a_parked_file_given_writable_is_unparked_and_held`, `a_parked_file_removed_or_gone_is_unparked`, `the_oldest_parked_goes_first_and_a_removed_one_leaves_its_node`, `a_parked_object_takes_writes_and_a_failed_commits_drop`, `a_read_only_object_reads_ahead_over_pages_gone_a_writable_one_stops`; in fileserver/src/resend.rs, with a mocked full queue, `a_flush_and_a_block_write_go_once_the_queue_has_room`, `a_queue_never_freed_fails_only_at_the_deadline`, `a_device_error_fails_at_once_full_queue_or_not`, `a_free_queue_is_sent_to_once_and_never_waited_on`, `the_tries_so_far_are_given_to_wait`. taajfs is not changed.
- The independent review: one real bug and two smaller ones in the first round, all fixed; the second round was clean.
- Boots, all passed: on the parking commit, boot64-test, pages64, fstools64, crashrec64, fsbench64, kill64, diskfail64, faults64 (cache, lies, power, service); with the review's fixes and 16 in flight, those and hibernate64, install64, update64; on the final tip (8 in flight, the queue-full retry), boot64-test, fstools64, crashrec64, kill64, diskfail64, fsbench64, faults64 (cache, lies, power, service); with every request sent again on a full queue (the tip), boot64-test, crashrec64, diskfail64, faults64 (power, lies). The growing window's removal changes only `fill`'s window back to what fs-bulk-1 asked; its host tests pass.
