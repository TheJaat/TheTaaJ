# batch1-watch-fix: a watch hears "events lost" once for an overflow, not once per burst; libc's truncate cuts in place and never loses a file's bytes on a full disk; watch64's quiet-watch check waits for the service's let-go

*Journal entry · 2026-12-30. On `stack-batch-1` (9b3513eaf; TheKernel 456e7c65). MaK-WSL 642: stack-batch-1's test64 failed watch64 at every point from write-batch-1 on (4 of 4), and named libc's `truncate` on a full disk as pre-existing. TheTaaJ: `fileserver/src/watch.rs`, `fileserver/src/nodes.rs`, `user/src/bin/common/serve.rs` (the watchers' new fields), `user/src/bin/watchcheck.rs`, `libc/src/status.rs` (`cut_to`), `user/src/files.rs` (`Files::truncate`), `fileserver/src/disk.rs` (a test), `libc/programs/cquota.c`. TheKernel: `kernel64/scripts/watch-test.sh`.*

## Why

- **watch64:** write-batch-1 answers a write before it commits, so a program's changes reach the watchers in bursts while the watch is being drained. Every burst that found the watch's channel full owed a new "events lost" (OVERFLOWED): watchcheck heard it 50 to 105 times instead of once, and the check failed.
- **truncate:** libc's `cut_to` read the whole file, removed it and wrote back the part kept. On a full disk the write-back failed and the file was left empty: a truncate that was to keep 10000 bytes kept none.
- **The quiet-watch check:** on AArch64 under load, the service's count of handles at the `ps` straight after the second quiet watch was one more than after the first (32 then 33): about 1 run in 3 to 6, here and in MaK-WSL's earlier round ("watch64 on aarch64: a channel released late", 2026-12-27, before write-batch-1).

## Design

**1. One "events lost" for an overflow** (`Watchers::tell`, `tell_one`). The kernel's channel keeps its messages in order and has room for 32. Two new fields on a watcher:
- `full`: this tell found the channel full, or sent an OVERFLOWED. The rest of the tell skips the watcher, so no event goes after the note within one change.
- `told_overflowed`: the last message sent was OVERFLOWED. A channel full now is full of what comes before an unread note, so a lost event is covered by it: nothing more is owed.
- An event lost on a full channel with no note last owes one (`overflowed`, as before), sent first when there is room again.
- An OVERFLOWED that is itself the event (a node's own "lost" told on) counts as the note.
- Rejected: marking a watcher once its note was owed or sent until it was read (`noted`). The review found it let an event lost after the reader had already read the note go unreported: the reader rescans at the note, and an event lost after the rescan was never told.

**2. truncate in place.** `cut_to` stats the file (directories and others are refused as before), returns at once if the length is already right, and otherwise asks the file service to truncate (`Files::truncate`, the TRUNCATE request; the service's `Store::truncate` contract already cut or grew in place, a shrink from the removal spare). No copy, so nothing to lose: a shrink on a full disk is kept, a growth refused as ENOSPC or made as a hole, as the store decides.

**3. watch64's quiet watch, test-side.** The service lets a closed watch's end go when it is woken for it, an event of its own after the program has ended; `ps` may come before it. The script now takes three `ps` after each quiet watch: the first watch's count is the last of its three, and the second watch let go if any of its three shows the same. An end kept for good shows in all three, so the leak the check was made for (watch-sweep-1) still fails it. The review of the first version found three ways it could be fooled, all fixed: the service's own handles alone decide now (an equal total of channels could hide an end fs kept behind another program's let-go); each `ps` is read from its header to its totals line (the last one had read on to the log's end, where any line with "fs" second would count); and the headers are counted as well as the totals, so a header broken by a log line cannot shift which `ps` is read.

## Tests

- `fileserver`: `a_burst_told_while_draining_says_lost_once`, `a_burst_that_fills_the_channel_again_owes_nothing_more`, `an_overflowed_event_is_a_note`, `every_lost_event_is_covered_by_an_overflowed_read_after_it` (199 seeds of a model reader: every lost event is followed by an OVERFLOWED read after it, no stale event after a rescan, nothing after a note within a tell). Seven hand mutants of the rule, all killed.
- `fileserver/src/disk.rs`: `a_truncate_on_a_full_disk_never_loses_what_it_keeps`.
- `cquota`: a file on a full disk cut to 10000 bytes keeps them, then grows to 8 MiB as holes or is refused with ENOSPC, as it was.
- `watchcheck`: where the burst lost events it now hears OVERFLOWED once, then finds `wcheck/z` whole by a stat, then quiet; where none were lost, Made z and Changed z, then quiet.

## Bugs

1. **"Events lost" once per burst** (MaK-WSL 642). Fixed: the rule above.
2. **The first rule** (skip the rest of a tell once full) passed 3 of 5 in the guest: a second overflow within one drain owed a second note. Fixed by `told_overflowed`.
3. **The `noted` rule** let a lost event go untold after the rescan (the review). Replaced.
4. **A test closure** would not borrow its counter twice; a `Cell` holds it.
5. **Two mutants survived at first:** taking out the skip within a tell (the model reader kept pace; it now reads after every other send), and taking out the skip after an OVERFLOWED event (a test added).
6. **truncate emptied the file on a full disk** (pre-existing). Fixed: truncate in place.
7. **The truncate test's 4 MiB growth** was too big for the small test volume; 200 KiB.
8. **cquota's first version** read a stale `errno` and filled the disk with zeros, which a sparse store may not count; both fixed (the review).
9. **watch64's quiet-watch check** read the service's handles before its let-go (pre-existing, AArch64 under load). Fixed test-side.
10. **The first version of that fix** could pass a kept end on an equal total, read past the last `ps`, and be shifted by a broken header (the review). Fixed.

## Not done

- **Live queries' repeated OVERFLOWED.** A live query's channel (`send_on` in `user/src/bin/common/serve.rs`) still owes a new note at every burst that finds it full, as watches did before this branch. The same rule fits; no test hears it yet.
- **An owed note lost at an fs restart.** A watch kept by a hold across a restart of the service (`Watcher::restore`) comes back with `overflowed: false`: its record does not carry the flag, so an "events lost" owed but not yet sent at the restart is never sent, and the reader does not know to rescan. The record could carry it, or a restored watch could always be owed one.

## Testing note

```
cd fileserver && cargo test --release --lib     # watch::tests, disk::tests
make watch64-test                                # several times, also under load
make fstools64-test aarch64-fstools-test         # cquota: the truncate on a full disk
make boot64-test
```

Measured here (host: 8 nice busy loops through every watch64 run marked "under load", load average 7-9):
- `fileserver` lib tests: 414 pass. Seven hand mutants of the watch rule: all killed.
- watch64 with the delivery fix and the old check: 8 of 10 passed (runs 4-6 under load). The two failures were both the quiet-watch check on AArch64 (fs's handles 32 then 33): runs 1 and 7, and none of the "events lost" checks. MaK-WSL saw the same on 2026-12-27, before write-batch-1, so it is older than this branch's change.
- watch64 with the three-`ps` check, first version: 6 of 6 under load. Final version (after the review): 6 of 6 under load. In all 12, the file service's handles were already settled at the first `ps` after the second watch: the later two `ps` were not needed in these runs. The extra `ps` after the first watch may itself give fs the time it lacked; the later samples are kept as the deadline for when it does not.
- fstools64 and aarch64-fstools: passed, "cquota: truncate on a full disk: cut short kept, a growth refused (the file system is full), as it was", "cquota: 18 checks, all passed".
- boot64-test: passed (survive, ptytest, the disk check).
- Reviews: the delivery rule (after the `noted` rule was replaced): clean; truncate: no blocking bug; watch-test.sh: three findings, fixed, then clean.
