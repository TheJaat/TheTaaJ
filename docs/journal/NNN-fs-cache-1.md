# fs-cache-1: a small file closed after a read kept open by its program, and an open of it again taken back with no message

*Journal entry · 2026-12-30. On fs-small-1 (e83b88e82; TheKernel as that commit pins it, not changed). Changed: `fileserver/src/changes.rs` (`Parked`, `parks`, `reopens_as`), `fileserver/src/here.rs` (`Line::idle`), `user/src/files.rs` (`File`'s drop, `park`, `take_parked`, `before_wait`, `call_reaching_in`), `user/src/lib.rs` (`waits`), `libc/src/descriptors.rs` (`__taaj_test_parked`), `libc/programs/clib.c` (`parked_files`), `bench/taajbench.c` (`small_reopen`), `bench/report.py`, `bench/README.md`.*

## Why

A program that opens, reads and closes one small file again and again (a configuration file, a locale or time-zone file, a `/proc` file read in a loop, a build tool's own inputs) paid the whole round trip each time: about 31 us for a 4 KiB file, against Linux's 1.2. fs-small-1 named the remedy, handles kept for reuse (SMB2's handle leases, NFSv4's read delegations), and left it.

## Design

What is kept, where, and why it stays right. No protocol change: the client alone.

1. **What is parked.** At a File's drop, its channel is kept open in a list of the process (`PARKED`, at most `PARKED_MAX` = 4, the oldest closed first) and not closed, only when all of these hold:
   - its OPEN asked only to read (`reopens_as`: READ, with nothing beside it but HERE, FIRST and NOFOLLOW);
   - its whole bytes came with that OPEN (fs-meta-1's FIRST: a plain file of 1 to 4096 bytes);
   - it is a plain file with one name (`shares_reads`, the rule answers in place already keep);
   - its line (answers in place, j115-13) is idle: in place, nothing under way, no copy of the channel ever given away (`Line::idle`: not exposed, FREE);
   - no lock was asked through it (`locked`; libc's flock and fcntl locks go through `channel()`, which exposes the line, so those never park either);
   - it was opened on the program's private root (`kept_on`), so the changes table of that root is there to ask.
2. **Taking one back.** An OPEN of the same path, asked only to read, on the same private root (`Arc::ptr_eq`), with no payload, looks at the list before it makes a channel. A parked file is taken back only if the changes table (j115-rest-1) says nothing under that path changed since the file's own OPEN tag (`Table::valid(path, tag)`), and a poll of its channel says the service is still there. Then the open costs no message: the File gets the channel, the kept OPEN answer (STAT, size, FIRST's bytes) and a line in place. Otherwise it is closed and the OPEN goes to the service as before.
   - The table is the same object answers in place and kept STATs already trust. The service marks it before every change: a write, truncate, rename of the file or onto it, unlink, link, a mode, owner or time change of it or of any directory above it, a shared mapping (`pin_changes`), a commit or rollback, a new service that adopts the table (marks all). A changed file is never taken back; a hash collision or wrap only costs a miss.
   - Rights cannot cross: only an OPEN that asked READ (± the three bits above) takes one back, and only on the same root, so the same user and the same channel to the service. A parked file never leaves the process: exec closes every handle, spawn hands over only what it names, and an exposed channel never parks.
   - No timeout is trusted: a kept file is valid while the table says so, and not one moment after.
3. **Retention bounded to the running burst.** Every parked channel is closed before the program next waits (`before_wait`, called from `syscall`, `syscall5` and the `_regs` calls for each call that may block, `waits`, and before THREAD_EXIT). So:
   - a program that waits holds no parked file; one that computes holds at most 4;
   - the close shares its wake with the request that follows it (a close carried with the next send, as fs-small-1 asked), and costs no wake of its own when the program waits;
   - a REMOVE_WIPED, unlink or rename-over of the program's own just-closed file sees it closed: the close is posted on the service's port ahead of the request (FIFO keys), and the service serves one key at a time.
   - The hook allocates and frees nothing (it may run inside the allocator, in a signal handler, or with any lock held): only a `try_lock`, the closes, and the slot marked closed in place. Those are freed at the next park or take, outside the hook.
4. **STAT answered from what is kept** no longer clears its 16 KiB reply buffer first (`call_reaching_in`, `MessageBuffer::uncleared`): it is cleared only before an exchange that really goes to the service.
5. **Mixed versions.** No new request, no new bit. A new client with an older service parks nothing: without the table, FIRST or answers in place there is no `Opened` with whole bytes. An old client with this service is not touched.

## Before and after

`bench/run.py --what files`, fs-small-1 (the base, with this branch's taajbench) against this branch, alternating, under the perf lock, second runs, 3 rounds of 3 runs. Other lanes' builds ran on the host throughout (load 2.4 to 4.0), so the rows other than small_reopen are within their noise. Medians with min-max; Linux from 2026-12-27:

| row | fs-small-1 | fs-cache-1 | Linux |
|---|---|---|---|
| small_reopen, us | 33.4 (27.9-35.3) | 3.78 (3.51-4.66) | - |
| small_read, us | 36.9 (31.0-47.8) | 36.0 (33.4-39.9) | 1.2 |
| small_stat, us | 2.78 (2.36-4.18) | 2.42 (2.29-2.88) | 0.60 |
| small_unlink, us | 43.1 (40.3-46.0) | 42.1 (39.5-45.5) | 3.81 |
| small_create_nosync, us | 198.8 (184.7-2565) | 217.5 (170.5-246.3) | 8.1 |

small_reopen, one file opened, read and closed again and again, is 8.8 times faster: no message to the service for the open, none for the close (the parked file is the next open's), the read from FIRST's bytes as before. What is left is the client's own: the table's look, the channel's poll, the list's lock and the File's making. small_stat's 0.36 us is the 16 KiB no longer cleared; the other rows' differences are inside their ranges (append_4k_fsync, not in the table, varied from 0.35 to 5 ms on both).

small_reopen has no Linux figure from the Linux VM. Natively on this host (WSL's ext4, taajbench built with gcc, three runs, other lanes' builds going): small_reopen 0.99 to 1.59 us, small_read 2.2 to 3.5 us.

## Not done, and why

- **small_read itself** (a different file each time) does not move: each of its files is opened once. Its cost is the round trip's two wakes and the service's OPEN, as fs-small-1 found; they are the kernel's and the service's.
- **A lease the service breaks.** The service does not know which nodes are parked, so it cannot close one when its file is removed. That is why parked files are closed before every wait: a removed file's blocks (at most 4 KiB, set aside) are kept only while the program that parked it computes without a wait.
- **Larger files.** Only files read whole with their OPEN are parked: a bigger file's reads go to the service anyway, and a kept channel would save only the OPEN.
- **Opens through `Files::beside`, mounts, views** use no private root and keep no table: never parked.

## Behaviour changes

- A program that has just closed a small file it only read, and computes without waiting, keeps that file open in the service until it next waits or makes a request: at most 4 files a process. Meanwhile another program's REMOVE_WIPED of that file is refused Busy, and another program's unlink or rename-over of it sets the old file aside (4 KiB at most) until then, as for any open file. The program's own requests always see it closed first.
- The open-files table (OPEN_MAX 768, shared by every client) may hold up to 4 more nodes for each process that is computing.
- `fstat` of a file taken back answers the STAT its OPEN was answered: the file has not changed since, by the table's word.

## Bugs

1. **A forever wait was not counted as a wait** (found by the independent review, round 1). `waits` took OBJECT_WAIT_FOR_NS's deadline 0 as a poll, but it means no deadline. A program blocked on a lock (`exchange_waiting`) or in a window's event loop would have kept its parked files open. Now OBJECT_WAIT_FOR_NS always counts.
2. **Closed slots kept their private root** (review round 1). A slot closed in place by a wait kept its `Opened`, and with it an `Arc` of its private root (the twin channel) and up to 4 KiB, until the next park. A program that parked through short-lived `Files` and never parked again kept up to 8 twins open. They are now freed at the next take as well.
3. **The boot test missed a wrong take-back** (review round 1). Every change made in clib's first checks is a request of the same program, which closes the parked files before it goes, and the other program's change (a write in place) was hidden by the read path's own check. The other program now also renames another file onto it and removes it; a file taken back wrongly would read the old bytes or open at all.
4. Smaller ones from the review, done: at most 4 parked (was 8: the shared open-files table), one allocation in `park` (the path moved, not copied), the STAT kept only for a file that may park, a counter so that a program that never parks does not touch the list's lock on each open, and a comment on why libc's locks never park.

## Tests

- fileserver, `cargo test --release`: 443 lib tests and the integration tests pass. New:
  - `only_a_small_file_read_whole_opened_to_read_is_parked_and_taken_back` (`parks`, `reopens_as`: each right, kind, link count and whole read);
  - `parked_files_are_taken_back_fresh_by_their_owner_or_found_stale` (room, the oldest closed first, the newest of one path first, the owner's only, stale after a mark of the file, of its directory, and of all);
  - `a_parked_file_taken_back_is_always_what_an_open_would_answer`, a model: a `Marked` TaajFS store and its table, four seeds of 12000 steps of writes, truncates, renames of files and directories, links, unlinks, mode, owner and time changes, shared mappings, holds and commits, opens, closes (parking what may park) and waits (closing all). Each take-back's STAT (the file's id among it), bytes and every directory above (kind, owner, group, mode) are checked against a fresh open of the path. It takes back hundreds of files and finds dozens stale each seed.
  - here.rs: `only_a_free_unexposed_line_in_place_is_idle`.
- Mutants on the rules (13, each applied alone with the `changes::` tests): all killed. Among them: rights ignored, NOFOLLOW taken as a right, parked without a whole read, take always fresh, any path, anyone's, the oldest first, eviction of the newest.
- taajfs, `cargo test --release`: 523 lib tests and the crash and integration tests pass.
- libc's clib (`parked_files`, boot64-test): a file read twice is parked (one), taken back, let go by a sleep and by a request; a write, truncate, rename onto, rename away (ENOENT), chmod (fstat sees it) and unlink (ENOENT) through other descriptors are all seen; two opens and a dup park nothing until all are closed, then two; a file locked with flock is not parked. Then another program writes the file in place, renames another file onto it and removes it, while this one goes on taking the file back without a wait: each is seen by the next open (154 take-backs on the boot).
- Review: an independent reviewer read the whole diff, given the code and the questions (stale access after a change or revoke, rename races, a handle reused across rights, signal and allocator safety, the waits' classification, tests). Round 1 found bug 1 to 4 above. Round 2, on the fixed diff, was clean, and confirmed that a program's own close is served before its next request (the port's FIFO keys); it gave two nits: the counter (done) and a check that some take-back happened during the other program's changes (not made a check: the count is printed, 154 on the boot).

## Testing note

- Boots on the last commit, all passed: boot64-test (clib's parked_files among it), fstools64-test, crashrec64-test, kill64-test, diskfail64-test, fsbench64-test, pages64-test, viewescape64-test (184533 probes, 0 escapes; no new request to probe); faults64 with FAULTS_KINDS=cache,lies,power,service: 20 of 20 runs recovered.
- **watch64-test fails, on the base too**: watchcheck's "events lost heard 84 (89, 92) times while draining, not once". Three runs on this branch and one on fs-small-1 (e83b88e82, built from that commit's sources) all fail the same way, so it is not this branch's. Left for the watch lane.
