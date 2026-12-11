# A big copy in few commits (cp-big-1)

*Journal entry #NNN · cp-big-1, written on TheJat-WSL, 2026-12-11. write-whole-1's Not done, in the `taajfs` lane; on write-whole-1.*

## Why

write-whole-1 left `cp` of a file past a megabyte at a commit a megabyte. The data goes as WRITE_FROM requests, a megabyte each, from a memory object. The client sent one, waited for its answer, then sent the next. The file service commits every group of requests it serves, and found one waiting each time.

It was worse than that. Measured inside TheTaaJ, a 16 MiB `cp` made **37 commits**, not 17. The pieces `cp` reads are a message each, so what it gathered went a few bytes past the megabyte. Those few bytes were one more request, a commit of their own: two commits a megabyte.

## What it is

- **Several requests in flight** (`user/src/files.rs`, `write_through_memory`). A write of more than a message sends its megabyte WRITE_FROMs in batches of `WRITES_IN_FLIGHT` (8): the whole batch is sent, then its answers are taken in order.
  - The file service's request loop (J71) serves every request already waiting as one group, with the store holding. It commits once and only then answers each request. So the batch is one commit, and an answer still means the change is on the disk.
  - No protocol change, and nothing changed in the file service.
  - `exchange_for` is split into its two halves, `send_request` and `receive_answer`, so a batch can be sent before any answer is taken.
  - Within a channel, requests are served in the order sent, so pieces at increasing offsets, or appended, land in order.
  - A refusal in a batch: the pieces after it were already sent, and may be written all the same, as when any write fails part way. The first refusal is the answer, and no batch after it is sent.
- **`cp`** (`user/src/bin/cp.rs`) gathers `WRITES_IN_FLIGHT` megabytes (8 MiB) before it writes, and writes exactly that much, keeping the bytes past it for the next write.
- **`cpbig64-test`** (`tools/cpbig/cpbig-test.sh`): a 16 MiB `cp` on a PC.
  - The copy is compared byte for byte with the file, on the host.
  - The commits between two files written before and after the copy are counted from their stamps (`tfstool dump`): a commit raises the volume's stamp by one, and a file keeps the stamp of the commit that last wrote it.
  - It fails above 10 commits between the marks, and prints the time.
- Every big write gets the same, not only `cp`'s: `Files::write`, `append` and `write_from` of more than a message, an open file's `write_at` and `append`, and so a C program's single `write()` of more than a message (libc's `write` is `File::write_at`).

## Measured

`cpbig64-test`'s steps inside TheTaaJ: a PC under KVM, one CPU, 512 MiB, a 256 MiB disk with cache=unsafe. "Before" is write-whole-1's `cp` on the same image (only the client changed), alternated twice:

| | Before | After |
|---|---|---|
| Commits between the marks | **37**, 37 | **8**, 8 (7 in an earlier run) |
| The copy's own, by its requests | 33 (an empty write, then 16 appends of 1 MiB and a few bytes, each 2 requests) | 3 (a TRUNCATE, then 2 batches of 8) |
| `time cp` | 0.29 s, 0.28 s | 0.27 s, 0.27 s |
| The copy | the file, byte for byte | the file, byte for byte |

- **The others' commits:** between the marks, others commit too.
  - The audit log appends one line for each program started with files: the copy's and the second mark's, 2 commits. Its log on the disk shows them.
  - The system log appends what the log service gathers, on a timer: the rest.
  - These are counted, not taken away: the system log's depend on time, not on `cp`. A span with a small copy in place of the big one was tried as a baseline, and its count of others differed from the big span's for that reason.
- **The time does not change here.** On KVM with cache=unsafe a flush costs next to nothing, and most of the copy's time is its reads: 16 MiB in pieces of one message, about 4,000 requests. On a real disk each commit's two flushes are the cost this removes; that was not measured.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to commit a big write less often | (a) several requests in flight, grouped by the loop that already groups waiting requests | (b) a "hold until close" open flag with one commit at close or fsync: a protocol change, and a weaker promise - an answered write would no longer be on the disk |
| How the requests go | Batches: all sent, then all answers taken | A window that sends one more as each answer comes: after the first group the service would find one waiting at a time, and the groups would be of one again |
| How many in flight | 8, a commit for every 8 MiB | 32, the service's group and a channel's queue: no room left for anyone else's request on that channel, and a group four times as long to serve |
| Where | `write_through_memory`, under every big write | In `cp` alone: `Files::write` and `append` of big data are the same pattern |
| `cp`'s gathering | Exactly 8 MiB a write, the rest kept | Up to "at least 8 MiB": a few bytes over, one more request and one more commit |

## Why it keeps the promise

- **An answer means on the disk.** The loop sends no answer until the group's commit has landed (`commit_held`), as before. A batch only puts more requests in the same group.
- **A power cut leaves the file as answered, or as before.** A group is one commit: copy-on-write, the new blocks written elsewhere, the superblock last. A cut before the superblock leaves the tree of the commit before, so the file as its last answered group left it, or the old file. Never part of a group, never a block half one and half the other.
- **What a client may not assume** is unchanged: requests on different channels are not ordered, and a refused write may have written some of its bytes.

## Bugs

1. **`cp` made two commits a megabyte, not one.** Evidence: the first measurement, 37 commits for a 16 MiB copy where 17 were expected. Cause: `cp` wrote when it held "at least" a megabyte, and its pieces are a message each (`READ_MAX`, 1 byte less than a message), so each write was a megabyte and a few bytes: two WRITE_FROMs. My first version of this branch had the same flaw: 8 MiB and a few bytes, nine requests, two batches. Fix: exactly `GATHER` bytes a write, the rest kept.
2. **The first count of commits was the volume's, not the copy's.** Evidence: 9 commits between the marks where 3 were expected. A listing of every file written in between showed the audit log, and a dump of the whole disk showed the system log, stamped after the second mark. Cause: other services commit while `cp` runs. Fix: the test lists the files written in between, and the journal says what the count holds.
3. **A baseline span did not take the others away exactly.** Evidence: it gave 2 commits for the copy, where its requests make 3. Cause: the system log's appends depend on time. Fix: the baseline was dropped. The count between the marks is reported as it is, with what else is in it.

## How I checked it

- `fileserver`: 109 tests, 2 new.
  - 16 pieces written one at a time are 16 commits; in groups of 8, held, they are 2, and the file is the same bytes after a remount.
  - A power cut after every possible number of writes, over an old file: after a remount the file is the old one or the file after a whole group, a group that was committed is never lost, and the cut comes before, between and after the groups.
  - Both fail without the hold: the cut leaves part of a group ("after 8 writes: not the old file nor a group's end"), and the count is 16.
- The measurement above: `cpbig64-test`, four runs.
- Boot tests, one at a time under the lock: boot64 and aarch64 (the `touched-parts` names), tools64 (`cp -r` on both machines) and cpbig64.

## Not done

- **`cp`'s reads** are a message each, about 4,000 requests for 16 MiB: most of its time. READ_INTO, a megabyte into a memory object, would read the same in 16.
- **The service's groups have no bound in time**, only in count (32). Eight 1 MiB writes are one group. On a slow machine a group of many big writes could come near init's 4-second watchdog. That was so before, for requests from several programs at once.
- **A C program that writes a big file in small `write()` calls** still makes a request, and a commit, of each call. Only one call's own bytes are batched.

## What I learned

- Count before believing a model. "A commit a megabyte" was the model; the count was two. The few bytes past a mark were a request of their own.
- A count of commits on a live system includes everyone's. A file's stamp says who wrote last, so listing the files written in between says who else was writing.

## Testing note

- `cd fileserver && cargo test`: "109 passed".
- cpbig64: "cp of 16 MiB: 8 commits between the marks …; the copy is the file", "passed".
- boot64, aarch64, tools64: each "passed".
