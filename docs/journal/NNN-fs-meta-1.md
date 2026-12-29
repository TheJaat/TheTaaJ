# fs-meta-1: a writer's stat with no message

## Why

The small-file rows are where TheTaaJ is furthest from Linux: stat 0.53 us there against 21 us here, read 1.3 us against 69 us, create about 22 times faster and unlink about 80 times faster. J115's changes table (j115-rest-1) already lets a program answer a STAT from an answer it kept. Yet small_stat still sent a request for every file. This branch is step 1 of the lane: find out why, and fix it without changing what J115 promises (a kept answer that is valid is always what the service would answer).

## Why small_stat still asked

- **Nothing was kept for these files.** small_stat looks at each of 500 just-written files once. The only answers kept for a file were from its OPEN and from earlier STATs, and the file's own WRITE marked it after its OPEN. So the open's answer was never valid again, and the first STAT of each file was always a request.
- **The table was too small.** It held 256 answers, one per hash slot, and every file needs two (STAT and STAT_FOLLOW). Even answers that were kept pushed each other out across 500 files.

## Design

- **A WRITE is answered with the file's STAT after it.** The service (`fileserver::answer_request`, the WRITE arm, `put_stat`) answers the whole STAT payload, made after the write and before the next request. Its first word is still the new size, so a client that reads only the size is unchanged. The service sends the STAT only when its size is the written size.
- **The writer keeps it** (`files::Opened::write`, used by `File::write_at` and `append` for a write that fits one message). It keeps the answer as the answer to a STAT of the path, under both numbers, tagged with the table's count after the write, if all of these hold:
  - the path was unmarked since this file's last kept answer (`written`, at first the OPEN's tag), checked after `before` is read. So a rename or remove of the path, or another file made there, is seen.
  - the count moved by exactly one, the write's own mark (`changes::write_tag`, the same rule as `open_tag`).
  - the answer carries the metadata (`STAT_SIZE_META`). A service from before answers the size alone, and nothing is kept.
- **`Answers`** holds 4096 answers, each boxed (an empty slot is one word: 32 KiB per process once anything is kept). It is 4-way set-associative: a new answer replaces the path's own older answer in place, with no allocation (a writer keeps one at every write), else takes an empty way, else the way with the least tag. A directory's worth of files fits.

## Measured

`bench/run.py --what files`, base fs-pages-2 against this step, 3 rounds of 3 runs each, alternating, under the perf lock, host load about 2. Medians, with min-max:

| row | fs-pages-2 | fs-meta-1 step 1 | Linux |
|---|---|---|---|
| small_stat, us | 21.3 (20.8-21.9) | 2.37 (2.29-2.62) | 0.53 |
| small_read, us | 68.8 | 69.9 | 1.3 |
| small_create_nosync, us | 166.7 (163.6-169.3) | 170.2 (167.3-178) | |
| small_create, us | 440 | 433 | |
| small_unlink, us | 232 | 211 | |
| append_4k, us | 41.9 (40.0-70.0) | 43.4 (42.1-69.7) | |
| append_12k, us | 45.5 | 47.4 | |

- **small_stat is 9 times faster.** What is left is libc's stat, the table's check and the copy.
- **A plain write costs about 1.5 us more** (append_4k 41.9 to 43.4). That is the service's second walk of the path for the STAT (`stat_all` after the write: about 8 us on the host's test store). The first measurement, which allocated two answers per write, cost 2.5 us; updating in place took off 1.
- small_read is unchanged (step 2's work). ipc-direct-1, pushed separately, cuts a request's two cross-CPU wakes, and its gain stacks on these.

## Step 2: a small file's bytes with its OPEN

- **Open flag 2048 (`open::FIRST`).** On a read-only OPEN with this flag, the service (`Nodes::opened`) appends the file's bytes after the STAT, if the file is a plain file of 1 to 4096 bytes (`FIRST_MAX`) that is not a view. The bytes come from one `store.read` of the whole file; a short read sends none.
- **The client** (`files::PrivateRoot`, `with_made_channel_tagged`) asks with FIRST only on its private root, with the changes table present, and only for a read-only open (no WRITE, CREATE, TRUNCATE or DIRECTORY). It keeps the bytes on `Opened` only if their length is the STAT's size. `File::read_shared` copies a read from them after the same checks as the shared-object path: the table says nothing changed the path (`still`), and the file's channel is quiet. So open + read + close is one request, with no message for the read.
- **An old service** answers BadRequest for the unknown flag. The client opens again without it and stops asking (`no_first`), unless the second answer is BadRequest or Unreachable too.
- **libc's test** (`clib.c`, `meta_answers`): the writer's stat after writes, a rename while open, another writer, and files of 4095, 4096 and 4097 bytes read whole, then read again after a change through another descriptor.

### Measured

Same harness, step 1 against step 2, 3 rounds of 3 runs. The host was loaded by another lane's work (load average 11 to 13), so every row is slower than step 1's table above. Only the A/B difference is meaningful. Medians, with min-max:

| row | step 1 | step 2 |
|---|---|---|
| small_read, us | 95.5 (82.4-113) | 90.6 (70.9-112) |
| small_stat, us | 3.94 | 3.99 |
| append_4k, us | 100.6 | 108.1 |
| small_create_nosync, us | 297 | 314 |

- **small_read gains about 5 %, not the half a removed request would suggest.** The cost is elsewhere. A loop of opens and closes showed init's hold queue full: 335,484 keeps and forgets waited, and 329,606 open nodes could not be kept. Every group that commits nothing still ran `keep_all_young`, so each OPEN sent init a keep and each close a forget. That is what fs-pages-1's Young was meant to stop. It is fixed in step 3.
- The other rows did not change beyond the noise.

## Step 3: what the create and unlink loops cost, and an intent log

### Where the time went

`profile -p fs` cannot run on the bench disk: a program from a package there is not given tracing. The service's own step times (`etc/fs-times` on the bench disk, J115's `Times`) gave the answer instead. Averages per request on step 2's build, 15 s per loop:

| loop (time a round) | OPEN | WRITE | CLOSE | REMOVE |
|---|---|---|---|---|
| unlink: open-create, close, unlink (285 us) | 21.7 | | 4.5 | 212.5, of it commit 200.9 |
| create: the same with a 4 KiB write (350 us) | 22.0 | 22.2 | 4.8 | 222.7, of it commit 210.8 |
| read: open, read, close (41.5 us) | 12.7, of it "commit" 3.2 | | 4.7 | |

- **A REMOVE's commit is nearly all of an unlink.** Creates and writes are already held (smallfiles-3, write-batch-1), but REMOVE was judged Now: it committed before its answer, and with it everything held.
- **In the read loop, OPEN's "commit" step is the young nodes kept** (`keep_all_young`), and with it the hold queue full that step 2 found.

### The fixes

- **Young nodes are kept only before a real commit.** A group with nothing to commit (no change judged, nothing made or written, no held window, no held blocks) and that does not end the service no longer keeps them. The duty and idle commits keep them first, which used to be left to the next group.
- **An intent log** (`fileserver::intent`) makes held changes survive the death of the file service alone:
  - **Where it lives:** a memory object of `BYTES` (256 KiB; 2 MiB at first, Bugs 10) kept in init's hold under `fs.intents`. A new one is made at each start and kept in place of the old. Read and written with MEMORY_READ and MEMORY_WRITE, never mapped.
  - **What it holds:** `changes::Marked` marks the log dirty before every change. After WRITE, WRITE_WHOLE, TRUNCATE and REMOVE succeed, it appends a record (op, the disk's commit number, path, number, bytes). Any other change spoils the window, and so do the store taken bare (`inner_mut`), `changed_all`, and a log that is full.
  - **When it is published:** before a group's early answers go (`may_wait`'s last condition). A window it cannot publish (spoiled, or too big for 256 KiB) is answered as before this step: early, every open file owed an error if the service dies (HELD_MARK). The exception is a window holding a REMOVE, which only the log lets it hold; that one is committed first. Every commit begins it again empty; a failed commit discards it for good (LOST_HOLD tells the files, as before). Pages taken from the kernel's dirty mappings mark it dirty before the first is taken.
  - **What a new service does:** before anything touches the disk (`Nodes::new` lets go of files removed while open, each a commit), it takes the log and replays the published records of the disk's commit number, then commits. A clean log clears what HELD_MARK would owe; LOST_HOLD's errors, and a mark init did not answer for, stay owed. A dirty log (a change after the last publish), records of a later commit, a disk behind the commit the log was begun after, or a replay that fails: owed as before.
- **REMOVE is held where there is a log** (`writeback::judge_logged`), unless it wipes, and only while 64 MiB is free. A removed file's blocks are free only once committed, so on a nearly full disk a later write could be refused room the commit would give back.

What does not change:
- fsync and O_SYNC commit as before.
- A power cut takes the log with it and leaves the last commit: a prefix of the requests, as before.

### Measured

Step 2 against step 3, 3 rounds of 3 runs, host load 13 to 15 from another lane (so the absolute numbers are high; the A/B is the result). Medians, with min-max:

| row | step 2 | step 3 |
|---|---|---|
| small_unlink, us | 575.6 (491-606) | **65.6** (47-102) |
| small_read, us | 98.5 (72-131) | **77.1** (55-90) |
| small_create, us | 901 | 930 |
| small_create_nosync, us | 383 | 393 |
| small_stat, us | 4.29 | 4.50 |
| append_4k, us | 111.7 | 105.0 |

- **small_unlink is 8.8 times faster.** REMOVE's commit step went from 201 us to 1.6 us (the step times on step 3's build).
- **small_read is 22 % faster.** The young nodes are no longer kept and forgotten.
- small_create (with fsync) is unchanged: its fsync commits, as it must.

## Step 3, fixes: removals as ordering steps, a false ENOSPC, a boot that replays a removal

Three things the review of step 3 asked for, because speed must not cost durability or correctness.

- **Removals that programs order other steps after.** Holding REMOVE matches POSIX and Linux: an unlink is not durable until the directory is fsynced. Our own system programs, though, used REMOVE as a commit step. Every one goes through `Files::remove`:
  - pkg's records and its system switch (pkg::system, pkg::record, pkg::switch, through pkgdisk);
  - settingsd's and logd's old files (logd's rotation removes after a rename);
  - init's hold files, keyd's, and kernels';
  - keyring, users, install and the updater remove nothing themselves, or only through the above.

  REMOVE now has a flag, `REMOVE_COMMIT` (`number` 2). `writeback::judge_logged` leaves it Now: on the disk before its answer, as before the log. `Files::remove` sends it, so every program above is as before step 3. The new `Files::remove_held` sends 0, which is POSIX's unlink; libc's unlink, unlinkat, rmdir and remove use it. A C program that needs the order fsyncs the directory, which is a STAT_SYNC and judged Now, as on Linux. A file service from before treats the flag as a plain removal, committed at once. Other services (FAT, the RAM store, the rest) treat it as a plain removal too.
- **A held removal no longer makes a write fail on a nearly full disk.** A removed file's blocks are free only once committed. `disk::roomier` wraps every change of `DiskStore` that goes through `on` or `on_two` (names, data, attributes; not indexes, snapshots, quotas or a wipe, which call the volume directly): a change refused `Full` while changes are held has them committed (`Volume::commit_held_and_go_on`, which goes on holding), then is tried once more. A refused change does nothing, so the retry starts from the same state. If that commit fails, the request is answered with the commit's own error (`Volume::commit_held_and_go_on`): Full for a commit that does not fit, DiskError for the device's. The volume's next commit fails with it too, so the loop tells every held change it is lost, as for any failed commit. Without that commit, a write after a held removal on a full volume was ENOSPC for room the commit gives back. The 64 MiB floor stays as the default for now. Below it a removal is committed at once, as in step 3. The boot below runs the whole shell test with no floor.
- **A boot replays a held removal.** With `etc/fs-hold-removes` on its disk, the file service holds a removal however little is free, and says so. boot64-test's disk has it. survive's removal there (unlink's, `remove_held`) is made again from the intent log after the file service's crash. The replay line now counts removals, and boot64-test expects at least one.

## Bugs

1. **The first measurement measured nothing.** `make iso64` does not rebuild `libc.a`, so taajbench (linked with it) ran the old client. Then the bench disk, which carries taajbench as a package, was the earlier one. Builds now run `cprogs64` before `iso64`, and every image is measured with its own disk.
2. **J115's model test could not tell the write rule apart from no rule.** In a single-threaded model every write moves the count by exactly one. A change by another client is now injected sometimes between the answer and the reading of the count. Accepting any count then fails at once ("kept answer for d/e is stale").
3. **Found by the independent review** (no correctness bug, as traced through renames, removes, links, held writes, pins, restarts, other services and threads), fixed:
   - The keep's check compared the STAT's size with itself (the same 8 bytes). It now checks for the metadata explicitly.
   - Nothing tested the writer's path rule. Added `a_renamed_files_writes_are_not_kept_for_its_old_path`.
   - Two leftovers in a test.
4. **Mutants found an untested update in place.** If `keep` updated an answer in place without clearing its old payload, status or tag, no test noticed. Added `an_answer_kept_again_is_the_new_one_whole`, which also pins the hash rule below.

5. **Step 3, found by the independent review (two rounds, then one of the later changes), fixed:**
   - The log was replayed after `Nodes::new` had already committed (letting go of files removed while open). The disk's commit number had moved, so every record was skipped and nothing was owed: answered changes lost without a word. That was true of HELD_MARK before this branch too. The log, and HELD_MARK's comparison, now come before it.
   - A clean log cleared LOST_HOLD's errors and a mark init did not answer for; it now clears only HELD_MARK's.
   - A disk fallen back behind the log's start read as clean: the header now carries the commit it was begun after.
   - A log init would not say it held stayed in the hold, to be replayed by a later service; a new one now always replaces it.
   - Pages taken from the kernel before their write was logged; a header that claims more than the memory; a log begun again after a discard; a handle leaked per start; records of a later commit read as clean.
   - Young nodes not kept when a read-only group ends the service, or before the duty and idle commits; and fs.rs's lock channels spoiling the log on every status message.
   - A log whose memory failed a write kept its last header, which a later crash could read as clean; it is now made unreadable. A logged change that failed (and may have left part of itself) now spoils the window.
6. **Step 3's first log was 17 MiB of memory pinned in the file service.** hibernate64 failed ("did not write an image": memory short at the snapshot of a 256 MiB machine). The log is now 2 MiB, and a window too big for it falls back to the old behaviour instead of committing.
7. **Step 3: the first profile measured nothing.** taajbench on a test disk got no names (put in /bin without its package), and profile on the bench disk got no tracing. The service's step times replaced both.
8. **Step 3: our own programs lost the removal as an ordering step.** An unlink answered before its commit is POSIX's. pkg, settingsd, logd, init, keyd and kernels removed a file as the step before another, and their order then held only within one commit (a power cut keeps a prefix). Their removals now ask to be committed first (`REMOVE_COMMIT`, through `Files::remove`).
9. **Step 3: a false ENOSPC.** A write refused `Full` while a removal was held was not retried after the commit that frees the removal's blocks. The 64 MiB floor hid it on small disks, but not on a big disk filled up. A change refused `Full` with changes held now commits them and tries again once (`disk::roomier`).
10. **Step 3: hibernate64 failed 2 runs in 8 with the 2 MiB log.** It failed at the image made with two CPUs: "writing /var/hibernate failed at page 10192". A diagnostic print (not kept) showed that hibernate's own MEMORY_CREATE for a 64 KiB piece failed ("the file service cannot be reached"): memory had run out. On this branch the kernel said "memory short" at that snapshot in nearly every run, against 1 run in 10 on fs-pages-2's tip. The images were 500 to 1000 pages bigger. fs-pages-2's tip passed 10 runs of 10. The log is now 256 KiB. With it hibernate64 passed 8 runs of 8, with no "memory short" and the images back to fs-pages-2's size.
11. **Step 3: a failed commit inside a retry gave the wrong error.** The request that set it off was answered Corrupt ("the changes held before it could not be committed") instead of the commit's own error. That hid a commit that did not fit (Full) as DiskError. `Volume::commit_held_and_go_on` passes the commit's own error through and keeps it for the next commit (`Error` is now Clone).

## Known, not done

- **The count is global.** If any change anywhere lands between a write's `before` and `after`, that write is not kept. Its own mark is then past `written`, so no later write on that descriptor is kept either. Under steady load from other programs, a long writer loses the shortcut and asks, as before. That is safe, only slower. A way back (a STAT kept later, at a tag past the path's mark) is not done.
- **Every service that uses `answer_request`** (TaajFS, the RAM store, exFAT, FAT, NTFS, ext4) now pays the extra `stat_all` on every WRITE, old clients included. Making it cheaper means taking the metadata from the write's own walk in TaajFS (`Volume::write_at`), which this step does not do.
- **Memory:** at most 4096 kept answers a process (a box, a path and a 65-byte payload each: roughly 0.6-1 MiB when full), against 256 before.
- **Step 2 costs memory and a read.** Each descriptor opened this way keeps up to 4 KiB until it is closed. Every qualifying read-only open makes the service read the file, even if the program never reads it.
- **A C program's unlink becomes durable later.** It is answered before its commit: a power cut within 50 ms of it can bring the file back (the prefix rule still holds). A ported program that orders a step after an unlink without fsyncing the directory gets Linux's guarantee, not more. Our own programs ask for the commit (`REMOVE_COMMIT`).
- **Removes are still committed at once on a volume with under 64 MiB free**, unless `etc/fs-hold-removes` is there. Since a write refused `Full` is now retried after committing what is held, the floor could go. It stays until more boots run with it off than boot64-test alone. Quotas count a held removal at once, since each change recounts them against the held tree. The free count `must_commit_now` reads does not, which only makes a commit come sooner.
- **`rm` commits each removal again.** It goes through `Files::remove`, so `rm -r` of a big tree commits once per entry, as before step 3. Only C programs, through libc, get held removals. rm needs no order and could use `remove_held`; that is left for the speed work, after a boot run.
- **No guest check sees a program's REMOVE_COMMIT ordering.** The host test covers the pattern; that `Files::remove` sends the flag has no test of its own.
- **The log's memory:** 256 KiB of the service's memory from its start (MEMORY_CREATE charges every page at once), kept alive by the hold's copy. Two larger sizes made hibernate64 fail: HELD_MOST + 1 MiB always, and 2 MiB 2 runs in 8 (Bugs 10). A window over 256 KiB of records (bulk writes) is answered as before the log: early, and owed as an error if the service dies alone. A window that also holds a REMOVE is committed first. A log that grows only when a window needs it would need a memory object that can grow.
- **A young open node made in a held window** is not in the hold if the service dies: its file is made again, but its descriptor fails (as before this step).
- **A log memory that fails even the write clearing its magic** keeps its old header, which could read as clean. Replacing `fs.intents` in the hold with an empty record when the log breaks would close it. A memory object's write failing at all is not expected.
- **Step 4 of the lane is not done.**

## Testing note

- `cd fileserver && cargo test --release`: 400 lib tests and the integration tests pass. New or changed:
  - `write_tags_fs_meta_1`;
  - `a_full_set_lets_go_of_its_oldest_answer`: 500 files, both numbers each, nearly all kept; a full set lets go of its oldest; an answer kept again replaces itself;
  - `a_renamed_files_writes_are_not_kept_for_its_old_path`;
  - `a_kept_answer_that_is_valid_is_always_the_answer`: writes' answers kept by the write rule, with another client's change injected;
  - `ram::tests::write_read_append_and_stat`: the WRITE answer is the STAT after it.
  - `an_answer_kept_again_is_the_new_one_whole`: an answer kept again replaces the whole answer (tag, status and payload), and a path's two numbers never share a set.
- Hand mutants (cargo-mutants is not installed here), 14 on the new code: 12 killed (three of them only after the new test). The 2 survivors are equivalent:
  - comparing the number in `find`: a path's two numbers hash into different sets, since FNV keeps the low bit's difference;
  - the size guard in `keep`: with a real store, a STAT payload always has its metadata.
  - (`write_tag` taking any count is killed by the model test.)
- `make coverage` for fileserver: 89.8 % of lines (floor 88).
- Every fs boot on this step's build passes (22): boot64-test, faults64, faults64-kinds, imaged64-test, imaged-restart64-test, kill64-test, diskfail64-test, crypt-restart64-test, hibernate64-test, suspend64-test, fs-suspend64-test, power64-test, swap64-test, pagerrestart64-test, quickboot64-test, install64-test, update64-test, keyring64-test, keyringtpm64-test, crashrec64-test, fsbench64-test, profile64-test.
- Step 2: `first_carries_a_small_file_whole` (nodes.rs): a 100, 4096 and 4097-byte file, an empty one, a directory, an open to write, and an open that does not ask. Hand mutants, 8: the 3 survivors are equivalent (the kind check, since a directory has size 0; `size > 0`, since an empty file appends nothing; the short-read guard, since the client checks the length). The independent review is clean. Boots on step 2's build pass: boot64-test (with clib's `meta_answers`), imaged-restart64-test, kill64-test, fsbench64-test, pagerrestart64-test, faults64. `make idl-check` passes (Open's flag 2048).
- Step 3:
  - `intent` tests (8): a log published, spoiled, too full, begun again, discarded for good, a disk behind it, a lying header, records of a later commit, a memory that fails.
  - `a_service_that_dies_alone_loses_nothing_it_answered` (changes.rs): 4 seeds of 1500 rounds on a real TaajFS volume. Groups of 1-3 changes, including writes, appends, write_whole, truncates, removes, a directory removed and made, and renames. Early answers come after a publish, or, for a window the log could not hold and with no REMOVE in it, without one: the crash must then say dirty. Deadline commits come at random. The service dies at random, with the log outliving it, and every file must be as the last answers said; a power cut must leave the last commit. One seed has a 2 KiB log that fills. More than 100 replays.
  - `a_logged_store_holds_removes` (writeback.rs).
  - Hand mutants on the log, 20: all killed but 2 equivalent (a malformed one, and the header cap, whose reads past the memory fail anyway).
  - `make coverage` for fileserver: 89.8 %.
  - Boots. Step 3's first build ran the fs boots: 21 passed; hibernate64 failed (the 17 MiB log, Bugs 6); boot64-test ran without its SMP boots, which waited behind other work for all 20 boot slots. On the 2 MiB build these passed: hibernate64, boot64 (without the SMP boots), imaged-restart64, kill64, pagerrestart64, faults64, suspend64, fs-suspend64, swap64 and power64. After the last review's fixes these passed again: boot64 (without SMP), kill64, imaged-restart64, diskfail64 and hibernate64.
  - `survive` (in every boot that runs the shell's tests) now removes a file, writes another and then crashes the file service. The new service must print that it made again changes from the intent log, the file written must read back, and the removed one must be gone.
- Step 3's fixes:
  - `a_programs_removal_before_its_next_step_survives_a_power_cut` (disk.rs): requests judged as the loop judges them, with the power cut under 4 patterns of lost cached writes. A REMOVE_COMMIT is on the disk at its answer and the held write after it is lost; a lock's removal; unlink then the directory's fsync; a held removal lost together with what came after it.
  - `a_write_after_a_held_removal_on_a_full_volume_is_not_refused` and `a_rename_after_a_held_removal_on_a_full_volume_is_not_refused` (disk.rs): a full volume, a removal held, then a write (or a rename that needs a block) into the room it leaves. It succeeds by committing first. A write too big even then is still Full, the held change is committed, and holding goes on. `a_held_write_past_the_space_is_refused_at_the_write_and_the_rest_commits` now checks that the loop's `must_commit_now` steps in before the store fills.
  - `a_logged_store_holds_removes` (writeback.rs): REMOVE_COMMIT is judged Now.
  - Hand mutants on the new code, 8: 7 killed. The rename path's retry survived until the rename test was added. The survivor is equivalent: retrying with nothing held, which fails the same way.
  - `cargo test --release` in fileserver: 415 lib tests pass. Coverage 89.9 %. `make idl-check` passes (Remove's description, with the generated files).
  - boot64-test's disk has `etc/fs-hold-removes`. Its log shows "made again from the last one's intent log: 2 changes it answered, 1 of them removals", followed by survive's "one removed was gone: kept".
  - Boots on this build passed:
    - boot64-test, both without its SMP boots and the whole target with them (smp64 up to 20 CPUs);
    - crashrec64, kill64, diskfail64, install64, update64, keyring64 and power64.
  - hibernate64 with the 2 MiB log: 2 failures in 8 runs, at its fifth boot (an image with two CPUs): the script's "did not write an image", from the guest's "writing /var/hibernate failed at page N". The cause was memory (Bugs 10). fs-pages-2's tip passed 10 of 10. With the 256 KiB log: 8 of 8, each run's logs kept, no "memory short". boot64-test (without SMP), fsbench64 and kill64 passed again on that build.
  - `a_held_commit_that_fails_says_its_own_error` (taajfs volume.rs): a held commit that fails on the device gives the device's error, not Corrupt. The next commit gives it too, holding goes on, and nothing held is on the disk. taajfs: 523 lib tests pass.
  - The independent review found no bug in the code. Its four findings on the tests are fixed: two assertions that could not fail, a check of a too-big write that never ran the retry, and a power-cut test that could not see a REMOVE_COMMIT deferred. A second round found the code clean and asked for stronger checks in two tests (a commit owed before a write that fits; the rename's retry proven by the commit number), now done.
- `make idl-check` passes (Write's description in idl/files.idl, with the generated files; abi.lock unchanged).
- The files bench ran 9 times on the final build (and 9 on the build before the in-place update) with every row passing its checks.
