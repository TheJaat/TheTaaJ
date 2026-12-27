# j115-rest-1 (J115): what was left of J115 - a lookup asked again answered by the client, the disk's waits and fs's OPEN measured

*Journal entry · TheJat-WSL, 2026-12-27. Branch `j115-rest-1`, from `stack-night-2` (9171fd579). TheTaaJ: `fileserver` (`changes.rs`, new; `lib.rs`), fs (`user/src/bin/fs.rs`, `user/src/bin/common/serve.rs`), the client library (`user/src/files.rs`), the files protocol (`idl/files.idl` and what it generates), `fsbench`. The kernel unchanged.*

## Why

J115's row named four things left after `j115-commit-2`: virtio-blk's write and flush, fs's OPEN to make a file, the round trip of a lookup, and J78's steps 3-6 (`docs/design/fs-threads.md`). This step checked each against the code and the journals first, measured the base, and built what the numbers said was worth it.

## Step 0: what was really left

Every `j115-*`, `j78-*` and `fs-cache-2` branch, and `design-j78-k203-1`, is already in the base (`j115-commit-3` and `j115-measure-1` too).

- **virtio-blk's write and flush.** Still two waits a commit: the WRITE_MANY of the commit's runs (blocks, record and superblock together, j115-3/j115-12) and then a FLUSH. That is the floor virtio allows: virtio-blk has no FUA, so durability needs the FLUSH after the writes are answered. `j115-files-1` already tried sending the FLUSH right behind the writes: no gain. The block service already keeps up to 8 requests in flight (`serve_queued`), with a FLUSH as a barrier. Inside `blk`, a FLUSH takes 40-60 us even on a host cache that ignores it: an interrupt and its VM exits.
- **fs's OPEN.** 33-41 us of fs's serve time a file made, steady; 87-124 us in some runs (about 13 blocks read: the directory's tree).
- **The round trip of a lookup.** fs's serve time of a lookup's STAT is 1.7-2.7 us, with no block read; the rest of the 13-15 us is the IPC there and back. On the host, `Nodes::serve` of a STAT takes 0.4-0.7 us warm.
- **J78.** Step 1 is built (the View, the sharded cache). Steps 3 (epochs), 4 (readers and routing), 5 (how many readers) and 6 (disk reads in flight) are not.

## Measured first

`fsbench small SIZE 1000` on a 256 MiB TaajFS disk, under KVM on this machine (TheJat-WSL), `TAAJ_CPU=host`, 1 CPU, 512 MiB. Each boot alone under one lock, base and branch images in turn (A B A B A B). Each boot ran four rounds (0 B, 0 B, 4 KiB, 0 B). The table takes the second and fourth 0 B rounds of each boot (6 a side), so the VM's first touch of its memory is not counted. Medians, with the lowest and highest. us a file.

| | made | looked up | read | removed | 64 names looked up again |
|---|---|---|---|---|---|
| base (`stack-night-2`) | 280.6 (268.3-301.8) | 13.8 (13.3-14.8) | 14.0 (13.6-14.8) | 282.5 (263.9-335.1) | 12.65 (12.1-14.3) |
| this branch, before the review's fixes | 270.4 (264.9-295.7) | 13.6 (12.8-15.8) | 13.5 (13.2-14.8) | 276.5 (263.7-287.5) | **1.6 (1.5-1.7)** |
| *again, final code (the machine busier: dev/null's STAT 13.2 / 15.8 against 11-13):* | | | | | |
| base | 350.3 (288.8-424.4) | 17.3 (13.9-25.2) | 17.4 (14.7-27.9) | 359.0 (292.4-480.0) | 17.6 (13.2-19.4) |
| this branch, final | 383.6 (332.2-430.4) | 17.9 (17.0-29.4) | 17.9 (17.2-26.4) | 354.4 (339.4-449.7) | **2.1 (2.0-3.1)** |
| Linux guest, ext4, fsync each (once) | 263-367 | 1.4-4.2 | 3.0-4.6 | 269-363 | - |
| Linux guest, ext4, no fsync (once) | 14-21 | 1.5-2.2 | 3-5 | 9-13 | - |

The two sets were run 6 boots each, alternating. In the second, files made are within the spread of each other (the ranges overlap, and the first set, on a quiet machine, had the branch faster). One boot of the final code on the quiet machine: made 330 and 290, looked up 12.8 and 12.9, looked up again 1.6 and 1.6. The base's column for the new measure is the same `fsbench` on the base image: its fs answers the new request BadRequest, so that client keeps nothing.

fs's own timings (`etc/fs-times`, base, TIMES=1), us a request:

| Request | fs's serve | commit | the disk: write | flush |
|---|---|---|---|---|
| STAT (lookup) | 1.7-2.7 | - | - | - |
| OPEN, CREATE | 33-41 (87-124 some runs) | - | - | - |
| REMOVE | 60-70 | ~250 | 125-135 | 60-77 |
| CLOSE of a file made | ~4 | 240-260 | 125-135 | 60-77 |

A STAT of dev/null (the floor: the same protocol, `dev` looks nothing up) is 11-13 us on both.

## What was done

### 1. A lookup asked again: answered from what the client kept (kept)

A lookup is a STAT sent to fs and its answer. Now a client keeps the answers to the STATs it sends on its private root (j115-13), and answers the same STAT again with no message, as long as fs says nothing the answer depends on has changed. To say it, fs keeps a **table of changes** in a memory object that its clients map read-only (`fileserver::changes`):

- a count of changes (`seq`); the number of the last change that may have changed anything (`all`);
- per hash of a path (32768 slots, 512 KiB in all): `own`, the number of the last change of that path or of a name in it (a directory's answer, its times and size, change with its names); and `under`, the number of the last change that may change what is *under* it (a rename of a directory, a link made where a directory was, a mode changed).
- **Marking** a path P, before the change is made: `seq` moved on by one (one atomic step), and the new number written to `own[P]`, `own[parent(P)]` and `under[P]`, then a fence before the change itself.
- **Valid**: an answer for P tagged `t` is still the answer if `all`, `own[P]` and `under[A]` for each A from the root to P are all at most `t`.
- **The tag**: the client reads `seq` before it sends the STAT. fs serves one request at a time, so every change marked after that read comes after the answer was made, or makes the answer stale. Every change made before the answer was marked before it.

**What marks.** `Marked<S>` wraps every store fs serves - TaajFS on the disk, the encrypted one, memory, and the lost and locked ones - and marks before every change. That covers: made, written, cut, touched, a mode, owner or times set, removed, renamed (both paths), linked (both), a symbolic link or socket made, attributes set or removed, and a wiped file removed. Everything is marked when the store's view of the whole volume may change: a snapshot taken or deleted, a clone made or deleted, a roll back, a user's key added, removed or set (their home's files open or close), a re-seal step, and a commit or sync that fails (the changes held are lost). So does any change that fails while changes are held (`holds_changes`, asked before it). TaajFS commits what it holds first inside many of them (`commit_held_first`: a quota set, a trim or wipe started, the volume grown or shrunk, a socket made, a wiped file removed, the superblock written), and a failure there drops held changes to any path. A new `Marked` marks everything too: a table kept from an fs before was marked by a process that may have died between a mark and its change.

**A file mapped shared.** Its mappings write it with no request; what they wrote reaches the store when a request names the file (`shared_before`), which a kept answer never sends. So while a file is mapped shared, its path's own number is held past every tag (`Store::pin_changes`, from the MAP that makes its object, before that answer goes). It is pinned again before every request, at the path the file has then, and after every mark. Once the file is no longer mapped, its path is marked afresh.

**What a client keeps.** Only answers to plain STAT and STAT_FOLLOW, asked with no handle, on its private root. It keeps an Ok answer for a directory, or for a file with one name - a change through a file's other name marks that name, not this one - and NotFound. Never Link (the client follows links itself; a link's target is another path, marked on its own), never anything else. At most 256 answers, one per slot by hash. An OPEN's answer is the file's STAT (`Nodes::opened`), so it is kept too, as the answer to STAT and STAT_FOLLOW: OPEN fails on a link at the end (Link or IsLink), so the two are the same. For an OPEN that may make or empty its file (CREATE or TRUNCATE), the count before it is not a tag that works: the open changes the file. So fs marks that path once, ahead (`Store::mark_ahead`), before serving the open, and the open's own changes of it are not marked again. If the count after the open is exactly one more than before, nothing else changed in between, and the answer is tagged with the count after. Otherwise it is not kept.

**Who gets the table.** The new request CHANGES (121) is answered only in place, on a twin of the root - a client's private root - with no other handle, and not through a user's view (K108). The table tells of changes anywhere on the volume; a view may not even show that a name exists. Other channels are answered BadRequest, and a view's root NotSupported. An fs from before answers BadRequest too, and the client keeps nothing. The memory is handed out read-only. (With TRANSFER: the kernel will not move a handle in an answer without it, and moves a handle with the rights it has - it cannot drop TRANSFER on the way, and a client's own copy without it would bind only an honest client. So a client with the whole root could pass the table to a program that has only a view. What it tells - that a path with a given hash changed, and when - that client could learn by asking and pass on as well. Closing it needs a kernel change: a right dropped as a handle moves.) Asking for it commits nothing.

**Where the client keeps nothing.** On 32-bit machines (i686, RV32): the table's numbers are 64-bit atomics, which i686 reads with a write (`cmpxchg8b`, a fault on a page mapped read-only) and RV32 behind a lock of its own process. Inside a signal handler that came while its thread held the answers' lock: the lock is only tried, and the STAT is asked. The table's mapping goes with the private root (the last clone of the `Files`).

**Restarts.** A client's private root outlives its fs through fs's hold (K146: the next fs serves the same twin). So the table is kept in the hold as `changes` and taken back by the next fs, which marks everything first (above). A table is handed out only if the hold says it has it. A new one is made only when the hold has said, in so many words, that it keeps none. The hold's TAKE and LIST now tell "nothing kept" (keeper's NONE) apart from no answer: `Hold::take_answered` and `list_answered`, and init passes keeper's failure on as FAILED (TheKernel's `abi::keeper::FAILED`, new: 2), not as NONE. If no answer comes (asked three times), or the table kept cannot be mapped, that fs ends, to be started again, rather than serve private roots whose kept answers nobody would mark. The other callers of `take` and `list` keep the old meaning (`take` and `list` now wrap the new ones). With no hold, a private root dies with its fs, and the client stops using it (`PrivateRoot::get` retires a twin whose channel is closed); a new table is safe. The process keeps one table for all the stores it serves in turn (locked, then unlocked: K109), so a client given it while one was served still sees the next one's marks.

### 2. virtio-blk: a short spin on the answer (tried, no gain, taken out)

The FLUSH's 40-60 us is mostly the interrupt and the VM exits around it. The idea: spin briefly on the used ring before waiting for the interrupt, in `blk`'s `Disk::request` and in the block service's queued loop. The first version spun before taking the second WRITE_MANY and serialised the writes: fs's write wait went from 126 to 175 us. Fixed by stopping the spin as soon as a request channel is ready. Then a single probe showed the write wait at 92-96 us. But with TIMES on, A/B over three pairs found no gain: commit medians 205/195/212 us before, 227/306/180 after. Without TIMES the runs were too noisy to show any gain either. Taken out. Durability was never at stake: the same requests in the same order, only the way the answer is waited for.

### 3. fs's OPEN (not changed)

33-41 us steady is half of what j115-commit-2 measured (70-130). What is left is the directory's tree read through the cache (~13 blocks) and the node's insertion. No change here was measured to gain enough to be worth its risk in this step.

## Bugs

No bug was found in code that was already there. Found in this step's own code before it was committed - the first by its own test, the rest by an independent review of the whole diff:

1. **The model test kept too few answers to test anything.** *Evidence:* the first run of `a_kept_answer_that_is_valid_is_always_the_answer` failed its own guard: 72 kept answers checked of 958 lookups. *Cause:* 9 of 12 random steps were changes, so almost every kept answer was stale by the time it was asked again. *Fix:* a lookup in 20 of 30 steps; every seed now checks hundreds of kept answers against a fresh STAT.
2. **A 32-bit client would fault, or read a torn number.** *Cause:* i686's 64-bit atomic load is `lock cmpxchg8b`, a write, on a page mapped read-only; RV32's goes through a lock of its own process. *Fix:* the client keeps nothing on a 32-bit machine.
3. **A table that the next fs could not take back left old clients trusting it.** *Cause:* a hold answer that did not come made the next fs start a new table, while the clients' private roots, served again, kept reading the old one, which nobody marked. *Fix:* asked three times; if the hold still says it has one, fs ends, to be started again.
4. **A file written through a shared mapping was answered stale.** *Cause:* the mappings' writes reach the store only when a request names the file, and a kept answer sends none. *Fix:* see bug 11; test `while_a_file_is_mapped_shared_nothing_kept_of_it_is_the_answer`.
5. **A STAT from a signal handler could spin forever** on the answers' lock held by its own thread. *Fix:* the lock is only tried.
6. **The table's mapping was never unmapped** (512 KiB of address space for each `Files` made and dropped, and one that was not a table). *Fix:* unmapped with the private root, or at once if not a table.
7. **A user slot change that failed in its commit lost held changes unmarked.** *Fix:* `changed_all` after any slot change that did not succeed.
8. **Two marks could take one number** if two processes ever wrote one table; the marks were not fenced before the change's own stores. *Fix:* `seq` moved with `fetch_add`; a fence after the marks, and before a client's check.
9. **Every CHANGES request committed** (a request with no name on a twin is judged as one on the directory itself). *Fix:* CHANGES is exempt.
10. **A fix that broke the cache, caught by measuring it.** The review also proposed handing the table out without TRANSFER, so it could not be passed on. *Evidence:* "64 names looked up again" went back to 15.6 us (6 runs). *Cause:* the kernel checks TRANSFER when it moves a handle in an answer, so the answer could not carry the table and no client got it. *Fix:* TRANSFER restored (the side channel is noted above).
11. **The first fix for bug 4 turned the cache off for the whole system.** It held `all` past every tag while *any* file was mapped shared, and some file always is on a running system. *Fix:* only the mapped files' own paths are pinned past every tag (`Store::pin_changes`). They are pinned again before every request, at the path each has then (a rename), and after every mark that may write over their slot. When a file is no longer mapped, its path is marked afresh.

12. **A restarted fs could take "no answer" for "no table kept"** (a second independent review). *Evidence:* `Hold::take` returned None, and `Hold::list` an empty list, on any failure (init's queue full, the wait's end), and init answered a TAKE NONE when keeper did not answer. *Cause:* a restarted fs under load would make a new table and keep it over the old one while the old clients' private roots were served again, their table never marked: kept answers valid for ever. *Fix:* `take_answered` and `list_answered` (and init's `Keeper::take_answered` and `list_answered`): Ok(None) only on keeper's NONE; no answer is an Err. fs makes a new table only on Ok(None), and ends on anything else. No host test can fake the hold (its calls are the kernel's); the boots that restart fs with a hold, crypt-restart64, still pass.
13. **A failure inside a change dropped held changes unmarked** (the same review). *Cause:* TaajFS commits what it holds first inside a quota set, a trim or wipe started, the volume grown or shrunk, a socket made, a wiped file removed and the superblock written. A failure there drops the changes held, which may concern any path, but only the changed path was marked. *Fix:* every changing method's failure, while changes were held, marks all, and so does an owed wipe step's failure. Test: the failing store's quota, socket, trim, grow and wiped-remove each mark all; the model test now holds changes too.

14. **Fix 12 left a TAKE unanswered when keeper failed** (the re-review). *Cause:* init sent nothing; the registry pairs each hold answer with its oldest waiting request (`asked.pop_front()`, no timeout), so one silent failure shifted every later answer: one program's namespace restored under another's number, and a later FORGET dropping the wrong entry. *Fix:* init answers `abi::keeper::FAILED`, which every reader takes as a failure: `abi::keeper::taken` maps only NONE to "nothing kept" (`Hold::take_answered`, init's `Keeper::take_answered`), the registry's catch-all arm pops the request and closes what came, and display, net, and the file services' take-backs use `Hold::take`, which waits for its own answer and treats it as none. A failed LIST answers FAILED too. Test: TheKernel's `abi` `keeper::tests::only_none_says_nothing_is_kept`; mutant K1 (an unknown status taken for "nothing kept") caught. Boots: `make crypt-restart64-test` passed; `make boot64-test` failed once and passed when run again. The failure: 285 channels at the end against 284 at the start, with every process's handle count the same in both lists - a channel in flight as `ps` counted - and nothing in this fix makes a channel. Not done here: init's TAKE to keeper could wait for room in keeper's queue as `send_kept` does on `hold-rekeep-1`, once the two meet.

## Tests

- Host: `fileserver` `cargo test --release`: 365 passed, and 7, 6, 6; `protocols`: 54; `make idl-check`. New, in `changes.rs`: a change reaches its path, its parent's own answer and everything under it, and nothing else (sibling, cousin, grandparent, root); a path is its names however written; a change of the root reaches everything; marking everything reaches everything; a reader takes only a table (magic, size), and a table adopted goes on counting from where it was; a new `Marked` marks everything, with no table hands none out; every change through the store is marked before it is seen (write, cut, touch, mode, owner, times, write whole, rename, remove, a directory renamed, a link made); a failed commit or sync marks everything; a change marked ahead is one number, a path other than the one marked ahead still gets its own, and once let go the path is marked again; while a file is mapped shared nothing kept of it is the answer (through its own marks, marks ahead, 2000 others' marks and a rename), and once it is not it is kept again; the table of changes goes only to the whole root (a twin of it or the root opened; not a directory below or a twin of one, not a view or its twin, not a file: `Nodes::hands_changes`); a client keeps what it may and answers only while valid (`Answers`: Ok of a directory or a one-name file, NotFound; not two names, Link, a refusal, a bad payload; a later answer not to keep lets the older go), at most its slots; an open is tagged as its changes allow (`open_tag`); kept answers held are asked for, not waited for (`tests/sync_lock.rs`: the client's try of the lock); and the model test: a real TaajFS on a memory disk through `Marked`, 4000 random steps (made, written, cut, removed, renamed, directories made, symbolic and hard links made, modes and owners set, attributes set and removed, snapshots taken and deleted, changes held, commits) with a client keeping answers as the rule says, four seeds - every kept answer still valid equals a fresh STAT.
- `make user64`, `make iso64`: no warnings. `make idl`: the generated protocol files, and `abi.lock` with the new request.
- Mutations, each by hand alone on the tree, each caught by a failing host test: M1 a parent's own not marked; M2 a path's under not marked; M3 the prefixes' under not checked; M4 `all` checked one short; M5 a rename marking its old name only; M6 a mode set unmarked; M7 a link marking its old name only; M8 a path marked ahead keeping every other path unmarked; M9 a failed commit not marking all; M10 the root not a prefix; M11 a pin let go without marking; M12 a mark not pinning again; M13 the pinned paths compared by count only; N1 a failure while changes are held not marked; N2 a quota set's failure unmarked; N3 a file with two names kept; N4 an older answer kept past a refusal; N5 an open tagged before whatever it changed; N6 a kept answer given without the table's check; N7 a view given the table; N8 a directory below given it; N9 an owed wipe step's failure unmarked (missed at first; caught after the failing store's wipe step was added to the test).
- Boots, on the final code, one at a time: `make fsbench64-test` passed (PC, 1 and 2 CPUs; AArch64, 1 and 2 CPUs); `make faults64 FAULTS_KINDS=power FAULTS_RUNS=6`: 6 of 6 power cuts recovered; `make crypt-restart64-test` passed (fs restarted and killed with the encrypted disk: the table taken back from the hold); `make users64-test` passed (views); `make quickboot64-test`, `make boot64-test`, `QUICK=1 make smallfiles64-test`, `make aarch64-test` passed. `make hibernate64-test` failed, and not because of this step: see below.
- After the second review's fixes (bugs 12-13 and the tests above), one at a time: `make crypt-restart64-test` (fs restarted and killed with a hold: the table taken back, no fs ended), `make users64-test`, `make boot64-test`, `make quickboot64-test`, `make fsbench64-test` passed; `protocols` 54.
- The measurements above: 6 boots, every run finished.

## Found, not this step's

- **`hibernate64-test` fails, for a cause in the base (not run on the base image here).** Its third boot wants a wrong passphrase refused at resume, but finds no image: on the second boot `hibernate resume` on 2 CPUs now puts an image made on 1 aside as `/var/hibernate.failed` (the review of k220-k245-1, bug 5: "a resume that can never succeed ... puts the image aside"), and the test (TheKernel's `scripts/hibernate-test.sh`) still expects it in `/var/hibernate` on the third boot. Neither `hibernate.rs` nor the test is touched here. The test's second boot should stop before the 2-CPU resume, or the third should make a new image first. For MaK: a fix in the test, not in this branch.

## Not done

- **J78 steps 3-6** (`docs/design/fs-threads.md`: epochs, readers and routing, the reader count, disk reads in flight). Too big for this step. The changes table assumes fs serves one request at a time (the tag rule above). With readers in parallel, a mark must come before the change becomes visible to any reader, and an answer must be made after the client's tag read. Step 3's epochs are where to make that rule hold.
- **A first lookup** is still the round trip, 13-14 us against Linux's 1.5-2; only lookups asked again are faster. A whole-path batch (the ring, `j115-measure-1`'s `fsbench` "through a ring", 2-4 us) is there for programs that ask many at once.
- **A file's other names**: answers for files with more than one link are not kept.
- **Answers asked through a view, through `requests` before the private root opens (PRIVATE_ROOT_AFTER), or on other services (tmp, dev)** are not kept.
- **virtio-blk's write and flush** stay two waits: the spec's floor (no FUA); the spin did not help.
- **fs's OPEN to make a file** (33-41 us) unchanged.

## The goals

Speed without trading correctness: an answer kept is given again only if every change that could have changed it has not happened since. Marking comes before every change and covers every store fs serves. What cannot be told exactly marks everything. A view never sees the table. Durability is untouched: no write, flush or commit changed.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `fsbench small 0 1000` | its lines, with no error; "64 names looked up again" about 1.5-2 us, where "looked up" is 12-15 |
| `smallfiles 1000` | every file made, read and removed, with no error |
| `mkdir /tmp/x` then `ls -l /` twice, then `touch /a1` and `ls -l /` | the second listing as the first; `a1` in the third |
| `echo one > f1`, `cat f1`, `mv f1 f2`, `cat f1`, `cat f2` | `one`; then `cat f1` says no such file; `cat f2` says `one` |

Automated (run for this entry): `make fsbench64-test`, `make faults64 FAULTS_KINDS=power FAULTS_RUNS=6`, `make crypt-restart64-test`, `make users64-test`, `make quickboot64-test`, `make boot64-test`, `QUICK=1 make smallfiles64-test`, `make aarch64-test` (`make hibernate64-test` fails for a cause in the base: above).

Reviewed: an independent review of the whole diff before commit found bugs 2-10 above, each fixed; a second independent review of the commit found bugs 12-13 and the TRANSFER question (answered above), fixed in the next commit; the mutations and boots run again on the fixed code each time.
