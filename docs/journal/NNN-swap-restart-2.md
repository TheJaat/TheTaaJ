# swap-restart-2: writes made durable across a restart of the file service - swapd through an open file the next service owes an error, writers by path by a lost-writes epoch

## Why

write-batch-1's journal (1584, "Fix after stack-batch-2's test") left one hole in swapd's durability open. swapd writes the pages it was sent to /var/swap in rounds (`swapkeep::pending::Waiting::write_and_sync`): the writes, answered before the file service commits them, then one sync, then the pages leave. The writes and the sync went by path, `Files::write_from("var/swap", ...)` and `Files::sync("var/swap")`. If the file service restarted inside a round with no write failing, the later writes and the sync reached the new service and succeeded, and the earlier writes, answered by the old one and never committed, were lost without a word. A Busy from the new service while it started led to the same, since a refusal is followed by a sync. Nothing told swapd that two services had answered.

## Design (written before the code, reviewed)

### What the file service already does across a restart

- **Open files live through it** (K146, `serve.rs`'s take-back): each open node's channel and record are in init's hold, and the next service serves the same channel. A node not in the hold (young, opened under `YOUNG_TICKS` ago and never asked past plain requests; or its keep still owed while init's queue was full) has its channel closed with the old process: every later request on it fails `Unreachable(PeerClosed)`.
- **Errseq for open files** (write-batch-1, round 2): a service that ends with answered writes not committed leaves `HELD_MARK` (crashed or killed: every open node owed) or `LOST_HOLD` (a commit that failed: the nodes that wrote, and those open on a path written). The next service puts each owed node's id in `service.lost`, and that node's next fsync (`STAT` with `STAT_SYNC` on its channel or its ring) is answered DiskError, once (`lost_write_told`). The owed list is kept again by the new numbers before the mark is let go, so a second crash before the telling owes the same.
- **The intent log** (fs-meta-1): what a window it can hold answered is made again by the next service before it answers anything, and then nothing is owed. A window too big for it (256 KiB, `intent::BYTES`) or with a change it does not take is answered early as before, under the mark.
- **A path sync has no errseq.** A path request goes on the root's channel, which every program shares, or, after a `Files`' third request, on its private root (a twin, j115-13). A twin is an open node, so it is owed like one; but a twin found closed is retired and its requests go to the root's shared channel from then on (`PrivateRoot::get`), and writes made before the twin opened went there too. Neither channel says which service answered.

So swapd's hole is the path, not the mechanism: the file service has said for months which open files lost a write.

### The two ways, judged

- **(a) A generation in the answers.** In full: every answer to a write that may be held (WRITE, WRITE_FROM, WRITE_WHOLE, TRUNCATE, a made OPEN, STREAM_OUT's bytes) and to STAT_SYNC carries the service's start number, and each client compares its first unsynced write's with the sync's. The review pointed out a smaller form: only STAT_SYNC's answer (and a STAT's) carries it, and a client compares a STAT taken before its first write with its sync's answer (numbers only grow, so no restart between them goes unseen). That is one answer changed, with mixed versions to handle (an old service sends no number), one message more per round, and a "restarted" where the intent log had made everything again and nothing was lost. It would also serve the path callers below without making each open a file.
- **(b) Writes and the sync through one open file.** No protocol change: the service's errseq for open files already answers this, for every client that uses a handle. A restart inside a round either keeps the handle (in the hold), and then the old service's uncommitted writes are owed to it and its sync fails; or closes it, and then the next request on it fails `Unreachable`. Either way the round is kept and written again. Where the intent log made the writes again, nothing is owed and the sync passes, which is right.

Chosen: **(b)**. It is correct for every client that writes and fsyncs through an open file - libc's `fsync`, `fdatasync` and O_SYNC writes, msync's shared channel, `taaj::files::File::sync`, and the rings - with no protocol change and none to them. Path-based write-then-sync is not made correct by it: a path request carries nothing that says who sent it. (Linux's syncfs reports a file system's writeback error since the fd given to it was opened, sampled per open file, so it too needs an open file.) Those callers are listed below; each is either a small change to use an open file, or the smaller (a) above, as its own item.

### swapd (the change)

- swapd opens /var/swap once at its start, after making it (`open::READ | open::WRITE`), and keeps the `File`. Each round's writes go through `File::write_at` and its sync through `File::sync`. Reads (FILL, read-ahead) and `space` stay by path: they make nothing durable.
- **A round uses one handle from its first write to its sync.** `swapkeep` gets `Waiting::write_through(file: &mut Option<F>, open, go_on, write, sync, gone, closed)`: with pages waiting, it opens a file if none is kept (an open that fails is the round's error, nothing written), then runs `write_and_sync` with that one handle. `gone` (swapd: any `FileError::Unreachable`) at a write means no sync, as before. `closed` (swapd: `Unreachable(PeerClosed)`, the channel closed), from a write or the sync, drops the handle, and the next round opens a new one. Not a timeout (review, finding 2): the service may still serve the late write, and a newer write of the same place on another channel could pass it; nor a memory object for a long write that could not be made, which `write_through_memory` also says as Unreachable (finding 3). Rounds are all-or-nothing per handle, so a fresh handle opened on a new service never covers an old service's writes.
- **The owed error is not a failing disk.** `swapkeep::disk` judges a sync's DiskError, after every write of the round was answered, as passing the first time (the pages wait, tried again in a second), and lasting only if the next round's sync is refused too (or a write is). Without this, one restart would have given every waiting page back to its program and refused new swap (K288) for a disk that is fine. A failing disk fails again at once: its commit fails, the service ends, the next one owes the node again or cannot mount (DiskError at the write).
- The handle is opened at swapd's start, before boot64's first `ps`, so the channel count check sees it at both ends; a reopen after a restart replaces it.

### Other clients checked

| Client | Writes, syncs | Same hole? |
|---|---|---|
| libc `write` + `fsync`/`fdatasync` | the descriptor's open node (or its ring) | No: errseq already. |
| `File::write_at` + `File::sync` (taaj) | open node | No. |
| `fileserver::resend::send_until` | fs to the disk driver: a send refused QueueFull is sent again | No: a send refused QueueFull never reached the queue, so sending it again cannot repeat or skip a write. A driver restart is another layer (the disk's own write cache and FLUSH), not this hole. |
| keyd (`keyring.*` records), `self.0.write(path) + sync(path)` | path | **Yes**, when the window misses the intent log. |
| auditd: `append(FILE) + sync(FILE)` | path | **Yes**, as keyd. |
| shell/login.rs: /etc/users written, then `sync` | path | **Yes**. |
| logd: `sync(path)` after its writes | path | **Yes** (a log line lost; logd does not count on it). |
| libc `syncfs(fd)` | path (`root.sync("")`), not the fd's node | **Yes**: EIO only if its own commit fails. |
| rm: `sync_following(dir)` after removing | path | Yes in shape (removes are committed at once unless the intent log holds them). |
| hibernate: `sync(FILE)` after the image | path | Yes in shape (not examined further: a file service restart during hibernation is its own failure path). |
| killcheck (a test), pkgboot's `sync("")`, libc `sync()` | path | Yes in shape; `sync()` returns nothing on POSIX either. |
| Any write-then-rename by path (atomic save) | path; the rename commits | The writes lost before the rename leave the old file or a short new one renamed over it. Same root cause; listed, not changed. |

### The design's review, and what it changed

An independent reviewer was given the code and the note. It found the design sound for swapd, and:
1. **The take-back could lose what was owed** (medium; in the file service, so every errseq client). The next service forgets each node's old hold name and keeps it under a new number before `keep_lost` keeps the owed list by the new numbers. A death in between left LOST_HOLD with old numbers no one has any more, and a mark that the start's own commits (the intent log's replay, files removed while open) had made stale. Fixed: before the first node is taken back, LOST_HOLD is kept as "every open file" (`LOST_ALL`) whenever anything is owed; `keep_lost` then narrows it. A death in that window now owes too many, never too few.
2. **A timeout dropped the handle** (low-medium): fixed, `closed` apart from `gone` (above).
3. **Local failures dropped it too** (low): fixed by the same.
4. **Writes by handle, reads by path**: if /var/swap were removed or replaced under swapd, the writes go to the old node and FILLs read the new path. Left: removing swap's file under it was already wrong before (the old path write made a new empty file); in Not done.
5. **The note's errors**: Linux's syncfs, libc's `syncfs` and rm missing from the table, (a) overstated. Fixed above.

## What changed

- **swapkeep** (`pending.rs`): `Waiting::write_through(page_size, &mut Option<F>, open, go_on, write, sync, gone, closed)`. Nothing waiting: nothing opened or asked. Else the file kept, or one opened now (an open that fails is the round's error), and `write_and_sync` through that one file. The file is put back unless the round's error is one `closed` says of.
- **swapkeep** (`disk.rs`): `Disk::sync_refused()`: Passing the first time, Lasting if again before a round is written whole or before nothing waits (`wrote(All)` and `nothing_waits` forget it).
- **swapd**: opens /var/swap (`open::READ | open::WRITE`) after making it at its start and keeps the `File` (`Keeper::swap`); `write` goes through `write_through` with `File::write_at` and `File::sync`. `gone` stays every `Unreachable` (no sync after such a write); `closed` is `Unreachable(PeerClosed)` only. A DiskError from the sync, with every write of the round taken, goes to `sync_refused`, and its first time is said: `[swapd] a sync was refused after its writes were taken - a file service started again says so of writes it lost: N pages kept, written again`. FILL, read-ahead and the volume's room still go by path.
- **The file service's start** (`user/src/bin/common/serve.rs`): when anything is owed (the mark owes, a LOST_HOLD was found, or init did not say), LOST_HOLD is kept as `LOST_ALL` before the first open node is taken back under its new number; `keep_lost` narrows it afterwards, as before.

### Part 2: writes by path (the second commit)

Asked for after part 1's design: the smaller form of (a), so that callers writing by path can tell too.

- **The lost-writes epoch.** Every answer to a STAT_SYNC carries, after its Described, the service's epoch (u64; `writeback::SYNC_EPOCH`, `put_sync_epoch`; fileserver's STAT in `lib.rs`). It is the same across restarts that lost nothing, and new - the starting process's number, which only grows in a boot - when a start finds writes answered and lost (`writeback::start_owes`: a HELD_MARK that owes by the disk's number, any LOST_HOLD, or init not saying). It is kept in init's hold (`EPOCH_HOLD`).
- **Decided before the start commits anything** (`epoch_at_start` in serve.rs, before the intent log's replay and `Nodes::new`): those commits move the disk past the mark's number, and a start that died after them left the next one nothing to go by (the review, round 1). A mark that owes with no LOST_HOLD is also kept as LOST_ALL there, which the take-back does not read as the last one's and narrows (or lets go) once it knows (round 2).
- **An epoch that cannot be kept** (init's queue full): writes are answered after their commit (`defer` off), syncs say no epoch, LOST_HOLD is never let go (kept empty instead) and the mark is not let go; the loop tries the keeps again each turn, then holds writes again (`EPOCH_UNKEPT`).
- **A failed commit with only path writes** now leaves LOST_HOLD, empty (`leave_lost_writes`): before, nothing told the next service writes were lost when no open file had them.
- **A service with no hold** says its own process number: each start a new epoch.
- **Mixed versions.** An old client reads the Described and stops (every STAT parser reads by offsets). A new client of an old service gets no epoch on either side and does what it did. One side with an epoch and the other without counts as a change.
- **The client**: `Files::sync_epoch(path)`, `Files::sync_stat(path)` (STAT_SYNC with STAT_FOLLOW: the service that holds what a link names), and `Files::durably(path, write)` over `writeback::durably`: a sync of the file's directory, the writes, a sync again; the writes made again if the epochs differ, or if a request was cut off (Unreachable), up to three tries, then DiskError.
- **Adopted**: keyd's records; the login code's /etc/users, users.old and users.made (read first, the same on every try); auditd (each record written at the trail's end as a STAT_SYNC said it at the first try - an append made twice would repeat a record); logd's crash reports and `latest`.
- **libc `syncfs`**: EIO if the root service's epoch moved since the program's last sync or syncfs (Linux's syncfs reports a file system's write-back error the same way, once a file). `sync()` only notes the first epoch.
- **idl**: `Stat`'s comment says it (an addition to version 3); `make idl` regenerated `protocols/src/files.rs`, `protocols/include/taaj/files.h` and `docs/protocols/files.md` (comments only); `make idl-check` passes.
- **Write-then-rename saves** are not covered by the rename's commit across a restart: the rename is committed with the writes only when one service does both. A service that dies holding the new file's writes, with an intent log that cannot make them again, leaves the next one to rename whatever the disk has (the old temporary file, a short one, or none: NotFound). Against a power cut the rename's commit covers them, as before. They are listed below, not changed.

## Not done

- **Path-based write-then-sync callers**: taken on by the second commit (Part 2, below).
- **Reads by path, writes by handle.** If /var/swap were removed or replaced while swapd runs, its writes go to the old file and FILLs read the new path. Nothing removes it today; before this branch a path write would have made a new empty file there, which was as wrong. Reading through the same handle would close it.
- **Two restarts in a row** that each owe swapd's file are judged a failing disk at the second: the waiting pages go back to their programs and new swap is refused until a write succeeds or the volume says it has room (K288). No page is lost. Telling the two apart needs a status of its own for the owed error, which libc would still have to say as EIO.
- **swapd's sorting of a round's error** (the `write_failed` and `sync_failed` cells, `may_pass` first) has no host test: swapd is a program, not a library. Read by both reviewers.
- **`Unreachable(PeerClosed)` is also what `wait_here` says** when a kept channel's request died with the old process. swapd then lets go of a file the next service still had. Its round is kept and written again through a new file: costs a reopen, loses nothing.

- **Part 2 left**:
  - Write-then-rename saves by path (settingsd, edit and paint saves, pkg's records, init's enabled list; `rename` from 61 sources): each would wrap its write and rename in `Files::durably`. Not changed here.
  - logd's system log lines are appended between its syncs and not kept to be written again: a restart that loses them loses those lines (the crash reports are durable).
  - libc `syncfs` notes the epoch at a program's first sync or syncfs, not at each open (Linux samples per open file): a program whose only syncfs comes after a loss is not told. The epoch is also one per program, not per descriptor.
  - rm's `sync_following` of a directory and pkgboot's `sync("")` still go as before.
  - The start's epoch logic in serve.rs has no host test (the request loop is a program's); `start_owes`, `epoch_from` and `durably` have.
  - An epoch moves on some restarts that lost nothing (a LOST_HOLD left by a lost node closed without an fsync; a crash whose intent log then makes everything again): one write made again, or a syncfs EIO too many, never one too few.

## Bugs

1. **Found by the design's review: the take-back's window** (in the file service, before this branch). A file service that died between taking back the open nodes and keeping the owed list by their new numbers left the next one owing nothing: LOST_HOLD named numbers nobody had any more, and the start's own commits (the intent log's replay, files removed while open) had made the mark stale. Every client of errseq was exposed, swapd now among them. Fixed: `LOST_ALL` kept first (What changed).
2. **Found by the design's review: a timeout dropped the file**, and the next round's writes went on a new channel while the old one might still serve a late write of the same place. Fixed: only a closed channel lets the file go.
3. **Found by the code review: `sync_refused` outlived its pages.** Set by one restart, never cleared if the pages it kept were dropped or given back before a round was written whole; a later, unrelated restart was then judged a failing disk. Fixed: `nothing_waits` clears it.
4. Mine, in the first test run: the late-answer test expected a new file where the round had kept the old one (the test's error, not the code's).

Part 2, all found by the independent review (three rounds) and fixed before the commit:

5. **The epoch was decided after the start's own commits** (the intent log's replay, `Nodes::new`): a start that died after them left a stale mark and no record, and the next start said the old epoch - a client's write lost with the same epoch before and after. Now decided and kept first.
6. **An epoch that could not be kept left the old one in the hold**, while LOST_HOLD was narrowed or forgotten at the next told fsync and the mark went stale: the start after said the old epoch again. Now: writes through, no epoch said, LOST_HOLD never let go, the mark kept, the keeps tried again each turn.
7. **`durably` probed the directory without following a link it ends in**: a parent that is a link to another service synced the wrong one, and Ok came back with nothing committed. Now STAT_SYNC with STAT_FOLLOW.
8. **auditd took the trail's end before the first sync**: a record held and lost in between left a gap of zeros. Now taken from a STAT_SYNC at the first try.
9. **A request cut off by the restart** (Unreachable) ended `durably` at once - in the very case it is for. Now a try spent.
10. **Round 2: the start's own LOST_ALL was read back by the take-back** as the last one's: every open file was owed an error after a crash whose intent log made everything again, and again at every later start. Now the take-back knows it is this start's, and narrows or lets it go.
11. **Round 2: the mark was let go while the epoch was not kept**, and **the retry wrote LOST_ALL over the exact list**. Round 3: **the retry could leave a LOST_ALL nothing narrowed**, and **the empty record outlived a late keep**. All fixed: the retry keeps the exact list, and `keep_lost` tidies once the epoch is kept.

## Tests

Host (`cd swapkeep && cargo test --release`, under `systemd-run ... MemoryMax=3G`): 36 pass, 5 new.
- `a_restart_at_any_point_of_a_round_loses_no_page`: six pages (one place kept twice), runs of one and two pages, a restart before each request of the first round (the open, each write, the sync, and between rounds) of each kind - died holding with the open file kept and owed, died with it closed, died with the intent log making all again - with 0, 1 or 3 Busy answers after it, and the first round whole or cut after one or two writes: 486 cases. After every round, each place's latest bytes are waiting or committed; at the end all are committed and a death loses nothing.
- `by_path_the_model_loses_pages_across_a_restart`: the same model by path loses pages - the model sees the hole this closes.
- `a_round_keeps_its_file_and_lets_it_go_only_when_gone`: nothing opened with nothing waiting; one file kept across rounds; an open refused is the round's error; a refusal, the owed error (told once) and a late answer keep the file; a closed channel at a write or at the sync lets it go, and the next round opens another.
- `against_restarting_file_services_no_page_is_lost`: 300 runs of 200 random steps - pushes, drops, restarts of each kind between rounds and at random requests inside them, Busy, disk refusals, late answers, rounds cut short - with the invariant after every step and no memory taken; at the end everything is written.
- `a_refused_sync_passes_once_until_a_round_is_written_whole`.

Hand mutants, 9, all killed: the file kept on a closed channel; let go on any error; opened with nothing waiting; a new file every round; `write_and_sync`'s gone check removed; a failed sync letting pages go; `sync_refused` always passing, always lasting, not cleared by a whole round. (`cargo mutants` is not installed here.) An equivalent one, noted: `gone` given to `write_and_sync` as never - a write on a closed channel is followed by a sync on the same closed channel, which fails too, so nothing is let go.

Part 2, host (`cd fileserver && cargo test --release`): 460 lib tests pass, 5 new in `writeback`:
- `written_durably_it_is_on_the_disk_or_said_lost_whatever_restarts`: file services one after another, written by path, a restart before each request of `durably` (and a second one after it, one or three requests later) that loses what was held with a new epoch, or whose intent log makes it all again with the same; services with an epoch and from before. Every Ok is on the disk (a death after it loses nothing); one restart, or two in successive tries, always ends in Ok; restarts without end give up after DURABLY_TRIES; a cut-off request is a try spent.
- `an_epoch_on_one_side_only_is_a_change`, `the_epoch_follows_a_sync_answer_only`, `a_start_keeps_the_epoch_unless_it_found_writes_lost` (with `start_owes`: a current mark, one committed past, a LOST_HOLD even empty, init not saying).
- `python3 tools/coverage.py fileserver swapkeep`: 90.9% (floor 88) and 99.1%.
- `make idl-check` passes.

## Testing note

Boots, x86_64, on the final build of part 1, one at a time: `swap64-test` (fs killed under `swapcheck 160`: `taken back from the last one: 9 open files ...`, every page as written), `pagerrestart64-test`, `heapswap64-test`, `swaplimit64-test`, `faults64 FAULTS_KINDS=service FAULTS_RUNS=10` (10 of 10 recovered; the services it chose did not include fs), `fstools64-test`. All passed.

Part 2, x86_64, on the final build of both parts, one at a time, all passed: `swap64-test`, `pagerrestart64-test`, `heapswap64-test`, `swaplimit64-test`, `faults64 FAULTS_KINDS=service FAULTS_RUNS=20 SOAK_SEED=2` (20 of 20 recovered; run 15 killed fs after 77 acked writes), `fstools64-test`, `users64-test` (the users file written through `durably`), `user-keys64-test`, `keyring64-test` (keyd's records), `log64-test`. `users64-test` also passed on the build before the review's round-2 fixes.

By hand, on a disk from `make run64`:

| Type | You should see |
|---|---|
| `useradd bob` (as the administrator), then `service kill fs` at once, then `users` | bob is listed: the users file was written again if the killed service had lost it |
| `swapcheck 160 &`, then while it runs `service kill fs` | `[init] fs ended ... restarting it`, maybe `[swapd] a sync was refused after its writes were taken ...` once, then `swapcheck: ... every page as written` |
