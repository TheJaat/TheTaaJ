# A file made by OPEN, answered before its commit - built, measured, and left off (smallfiles-3)

*Journal entry #NNN · J115's third step, in the `taajfs` and `files` lanes, on branch `smallfiles-3`, stacked on `smallfiles-2`. Written on TheJat-WSL, 2026-12-10. The file service, `fileserver`, `taajfs` (no format change) and libc; no kernel change.*

## Why

Entry NNN (smallfiles-2) left one cost bigger than the rest: a small file made the way C makes it costs two commits of 300-570 µs each. The first is the OPEN that makes the empty file, and the second is the WRITE of its bytes. Linux makes it in one journal commit, at `fsync` or later. Item 2 of the plan was a file made by OPEN, answered before its commit and committed with what comes next.

## Design decisions

**What OPEN with CREATE promises today.** Every request that changes the disk is answered only after its commit is on the disk (`common/serve.rs`: the group's commit, then the answers). So when OPEN answers, the new name is durable, and so is every other change.

**What POSIX requires.**
- Nothing of a file made, until `fsync` of the file (and of its directory, for the name), or `sync`.
- `close` does not promise durability.
- Linux's ext4, without `fsync`, keeps a new file in memory until its journal commits, by default up to 5 seconds later.

**What programs here rely on.** I searched the tree:
- libc's `fsync` did nothing, because every answer was durable already (`descriptors.rs`).
- Nothing else asks for durability by name: there is no `sync` or `fdatasync` in this libc.
- The shell's redirections, the compilers' outputs and the package tools write their files, so their bytes are committed with the write, under either design.
- A lock file made with O_EXCL relies on the name existing for others, not on it surviving a crash. A stale lock left by a crash is a nuisance, not a promise.

**The choice.**
- An OPEN that only made an empty file (`Nodes::last_opened`: `Made`) is answered at once, and the file stays held.
- It is committed with whichever comes first:
  1. the next group that changes anything;
  2. the next request on any open file's channel, including its close;
  3. two ticks (10-20 ms).
- An OPEN that emptied a file (TRUNCATE) is a change to what was there, so it is committed first, as before.

**The promises kept, each tested:**

| Promise | How | Test |
|---|---|---|
| Every change but a file made is on the disk when it is answered | The group commits before its answers (unchanged); `must_commit` is set by every request on a root that is not a read, and by every request on an open file | the old tests; `an_open_says_what_it_changed` |
| A file written is there, with its bytes, when the WRITE is answered | A WRITE is on an open file's channel: the group commits what is held - the file made with it - before the answer | `a_power_cut_loses_only_what_was_never_promised` (2) |
| `fsync(fd)` returns only when the file and its name are on the disk | libc's `fsync` asks the file's status on its own channel (`fstat`'s request), and any request there commits what is held first | the same test (3); `basics64-test` (`fsync` on TheTaaJ) |
| A file made and not committed is there for everyone | The volume reads its held tree: lookups, lists, a second OPEN of the name (EXCLUSIVE refused, otherwise the same file) | `a_file_made_and_not_yet_committed_is_there_for_everyone` |
| A rename or removal before the commit | Both are changes: their group commits with the file made, and the open file follows its name | `a_file_made_then_renamed_or_removed_before_its_commit` |
| A power cut loses only what was never answered after a commit, and leaves the volume clean | Copy-on-write, unchanged: the held tree is not the committed one until its superblock | the power-cut test: four cases, each checked clean by `taajfs::check` |
| `close` | Nothing to promise: no answer comes to a close. It commits anyway, which bounds the wait | - |

**What a crash loses that it did not before:** an empty file whose OPEN was answered within the last 20 ms, if nothing was written to it. That is POSIX-legal, and it is what Linux does without `fsync`.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What may be answered early | Only an OPEN that made an empty file | A TRUNCATE (emptying a file): a crash would bring back bytes the program saw removed. Every change, as Linux does: a promise of this file service (each answer durable) dropped for all programs |
| How `fsync` asks | A STAT on the file's own channel, and a rule: any request on an open file commits what is held | A new SYNC request: a protocol change for what an existing request can carry |
| The longest wait | Two ticks | Linux's 5 s: too long for a system whose programs were promised every answer was on the disk |
| Who may defer | Only where a file was made, now or still held | Every store whose `holds_changes` says yes: memory and `/dev` say yes by default, and took the deferred path for every read (Bugs, 1) |
| **On by default?** | **No: only where `etc/fs-defer` is on the store when the service starts** | On: the measurements below show every later request slower in the guest, and the cause is not found. A change that is faster at one thing and slower at all the rest is not shipped as the default until it is understood |

## What it is

- **`Nodes::last_opened`** (`fileserver/src/nodes.rs`): what the last OPEN changed, one of `Unchanged`, `Made` or `Emptied`.
- **The service's loop** (`user/src/bin/common/serve.rs`):
  - `must_commit` and `made` are kept per group, and the deferred commit has its deadline;
  - when the wait for a request times out, the held files are committed on their own;
  - the watches are told only once they are on the disk;
  - everything is behind `etc/fs-defer`.
- **The look for more requests** to share a commit now happens only for a group with something to commit (`must_commit`, or a file made while deferral is off). A group of reads never looks, whatever its store says it may hold. Before, `/dev` and the memory stores said "maybe" by default, and every read on them looked: 18 µs.
- **libc's `fsync`** asks its file's status, and returns once it is answered.
- **The times (`etc/fs-times`)** now also say, per kind of request:
  - how many were answered before a commit of what was held;
  - how many block-cache reads went to the disk (`BlockDevice::cache_counts`, `Store::cache_counts`, `Volume::device`).

  And every 1000 requests: the service's memory, the length of its heap's free list (`taaj::heap_free_blocks`), and its open files, streams, watches and kept copies.
- **`smallfiles-test.sh DEFER=1`** puts `etc/fs-defer` on its disks.

## The numbers

TheJat-WSL, KVM, one CPU, 512 MiB, a disk of 256 MiB, 1000 files in one directory, µs per file. Each set is alternated runs, before and after one after the other.

**With deferral on** (the first set, three runs each, a quiet host; smallfiles-2's service against this branch's with deferral always on):

| Step | Size | smallfiles-2 | Deferral on |
|---|---|---|---|
| Made (open, write, close) | 0 B | 558-656 | 531-574 |
| Made | 100 B | 954-1006 | **773-784** |
| Made | 4 KiB | 1019-1071 | 1001-1050 |
| Looked up, afterwards | 100 B, 4 KiB | 27-30 | **40-44** |
| Read, afterwards | 100 B, 4 KiB | 60-68 | **91-108** |
| Removed, afterwards | 100 B, 4 KiB | 385-467 | **510-551** |

- **One commit instead of two** for a 100 B file: 22% faster to make. For a 0 B file there is no gain: its close commits it, so it is one commit, as before.
- **A 4 KiB file was not faster.** Its one commit carries the create, the data block and the inode at once: 532-785 µs in the timed runs, against two commits of about 300 and 380.
- **Every request after the made phase was 13-16 µs slower**, removals 100 µs. A second set of three runs gave the same (lookups 42-46 against 29-34).

**What the slowdown is not** (each a run of its own, or a host reproduction):
- Not the timed wait: deferral with no deadline was as slow.
- Not disk reads: the times counted none, either way.
- Not the heap: its free list was about 410 blocks either way.
- Not memory: 9.7 MiB either way, levelling off as the cache filled.
- Not open files, streams, watches or kept copies: 0 or 1 at every count.
- Not looking for more requests: 0.0 µs on the open-file STATs.
- **Not answering early in itself:** answering early and committing at once was as fast as smallfiles-2 (lookups 27.6-32.6, removals 442-467).
- **Not TaajFS or `fileserver`:**
  - on the host, the same steps, through `Nodes`, with a clock and the test's own disk made by `tfstool`;
  - and the whole of fsbench's sequence (0 B, then 100 B, then 4 KiB, each made, looked up, removed and made again by name);
  - gave the same lookups both ways: 5 blocks read, 11.5-15.4 µs.

  So it is the guest, after a file is made and written in one commit, and it costs CPU in the store's own work ("serve" 35-38 µs against 15-20). Where, I have not found.

**As shipped (deferral off)**, against smallfiles-2, three runs each, alternated:

| Step | smallfiles-2 | As shipped |
|---|---|---|
| Made: 0 B, 100 B, 4 KiB | 575-706, 1013-1247, 1006-1244 | 541-957, 970-1490, 1026-1565 |
| Looked up | 26-44 | 26-53 |
| Removed | 411-532 | 396-636 |
| **A request to `dev` (STAT of `dev/null`)** | **28.5-34.8** | **11.4-12.7** |

The second pair ran on a loaded host and is high both ways. Without it, the two are the same within a few µs (for example lookups 26.3-31.2 against 26.1-30.2). The one difference is `dev`'s, by design (Bugs, 1): a group of reads does not look for more requests. That holds for `tmp`, `proc` and `mnt` too, which use the same loop. In `fsbench64-test`, four writers at once still share commits: 1213 µs a file, against 1422 µs for one writer alone.

## Bugs

1. **Every read on `/dev` and the memory stores took the deferred path.** Evidence: the request floor to `dev` dropped from 28 to 12 µs in every run of the first build, and a timer was set for each read. Cause: "nothing must be committed, and the store may hold changes" was true for a read on a store whose `holds_changes` says "maybe" by default. Fix: deferral only where a file was made, now or still held. The 12 µs stayed, now by design: a group of reads does not look for more requests.
2. **With deferral off, a group that made a file no longer looked for more requests,** so programs making files at once would have stopped sharing commits. Evidence: found reviewing the default before shipping it; no run showed it, since fsbench's four writers use TRUNCATE. Cause: the look was tied to `must_commit`, which a file made does not set. Fix: the look is tied to whether the group commits.
3. **The deferral slows every later request in the guest, cause not found:** above. It is not fixed, and it is not on by default.
4. **A test file of mine failed to append:** the script expected the file to end in "}\n", and it ended with a blank line. Fixed in the script, not the code.

## How I checked it

- **`fileserver`: 92 host tests, 4 new:**
  - what an OPEN says it changed;
  - a file made and not committed found by name and through the file, listed, made again exclusively (refused) and not (the same file), written by a second client and read by the first;
  - renamed and removed before its commit;
  - a power cut losing only what was never answered, with the volume checked clean each time.
- **`taajfs`: 182 host tests.**
- **The measurements:** as above. Every run under `/tmp/taaj-test64.lock`, its disk deleted after it.
- **Boot tests,** one at a time under the lock: `boot64-test` and `aarch64-test` (from `touched-parts.py`), `fsbench64-test` (four writers sharing commits) and `basics64-test` (a C program's `fsync` on TheTaaJ). All passed.

## Not done

1. **Find what makes the guest slower after a file is made and written in one commit.** Ruled out: the timed wait, disk reads, the heap, memory, open files, the look for more requests, answering early, and TaajFS's logic on the host. Next: a profile of `fs` with its symbols (`strip = false` once), or the CPU's counters, during the lookups after the made phase.
2. **Then decide the default**, with `etc/fs-defer` on, through `smallfiles64-test DEFER=1`.
3. **A 4 KiB file gained nothing:** its one commit costs nearly what the two did. Fewer blocks per commit (J115's row: small files in their inode, a log before the commit) is the next lever. That is a format change.

## What I learned

- **A change can be faster where it is aimed and slower everywhere else.** Only a benchmark that measures what comes after the change, and not just the change, shows that.
- **A host reproduction that does not reproduce is a result too:** it rules out a whole layer, here TaajFS and `fileserver`.

## Testing note

- `cd fileserver && cargo test made committed power_cut last_opened`: the four new tests.
- `QUICK=1 DEFER=1 TIMES=1 make smallfiles64-test`:
  - `[fs] files made by OPEN answered before their commit (etc/fs-defer is there)` at boot;
  - `OPEN xN: ...; N answered before a commit of what was held` in the times.
- Without `DEFER`, no such line appears, and every OPEN is answered after its commit, as before.
- On TheTaaJ: a C program's `fsync` returns after one request on its file (`basics64-test`).
