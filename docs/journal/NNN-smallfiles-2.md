# Where a file request's time goes in the file service, and a lookup six times faster (smallfiles-2)

*Journal entry #NNN · J115's second step, in the `taajfs` and `files` lanes, on branch `smallfiles-2`, stacked on `smallfiles-1`. Written on TheJat-WSL, the night of 2026-12-09 to 10, while the user slept. The file service, `fileserver` and `taajfs` (no format change); no kernel change.*

## Why

Entry NNN (smallfiles-1) measured TheTaaJ's small files beside Linux's ext4 on the same QEMU machine and disk. Its first item of the plan was this: a lookup by name took 154 µs, of which TaajFS's own code was 9.6 µs and a bare request 28.5 µs. The remaining 116 µs were spent somewhere in the file service, and nobody knew where. So the file service first had to say where its time goes, and only then could the right thing be fixed.

## What it is

- **Timing points in the file service's request loop** (`user/src/bin/common/serve.rs`, shared by `fs`, `dev`, `proc`, `mnt` and `packages`).
  - **Off by default:** each step is then one test of a bool, and no clock is read.
  - **Turned on** by a file, `etc/fs-times`, on the service's store when it starts. A service has no environment of its own to take `spawn-2`'s variable from, and a new request would change the protocol.
  - **Each request's steps** are summed under its kind (STAT, OPEN, WRITE, ...): receive, outputs (output streams emptied), serve (the request's own work: path, store, reply), after (the crash record, the channel bound again), poll (the look for more requests to share the commit), commit, send, upkeep (the map cache and the watches), and top (input streams).
  - **Every 1000 requests** it prints one line per kind: `[fs] times, STAT x1000: receive 1.5, outputs 0.4, serve 15.1, ... us each`.
  - **It states the clock's own cost** when it starts: 386-391 ns a read, a system call, about 4 µs over a request's nine steps.
- **`make smallfiles64-test TIMES=1`** (`tools/smallfiles/smallfiles-test.sh`) puts the file on the test disk and collects the lines into the summary.
- **What the times showed** (before the fixes, 1000 files under KVM, µs per request):

  | Step | STAT by name | STAT on an open file | READ | OPEN (made) | REMOVE |
  |---|---|---|---|---|---|
  | receive | 1.5 | 1.5 | 1.5 | 1.5 | 1.4 |
  | serve | **121** | **47** | 13 | 123-165 | 34-38 |
  | poll | **18** | **18** | 17.5 | 18 | 18 |
  | commit | 0.3 | 0.3 | 0.3 | 408-432 | 370-385 |
  | send | 2 | 2 | 1.8 | 2 | 1.9 |
  | everything else | 2.5 | 2.5 | 2 | 2 | 2 |

  Three things were not TaajFS's code and not the disk's commit:
  1. **A STAT walked its path four times:** `stat`, `stamp`, `time` and `metadata`, each a lookup from the root.
  2. **Each STAT by name read the disk:** STAT reads the file's inode, and the cache of 256 blocks (1 MiB) could not keep the inodes of a directory of 1000 files. The harness confirmed one read below the cache per STAT. Under KVM a read is a round trip to the disk driver.
  3. **18 µs a request looking for more requests to share a commit**, even for a read that commits nothing. That is `port_wait` with a deadline of "now": the kernel takes the waiting path even when the deadline has already passed.
- **The fixes:**
  1. **`Store::stat_all`** (`fileserver/src/lib.rs`): what STAT answers, at once.
     - Its default is the four calls in the same order, so every store answers exactly as before.
     - `DiskStore`'s walks the path once (`Volume::metadata`). A directory's stamp and time stay 0, as `stamp` and `time` said.
  2. **The cache grows with the memory** (`user/src/bin/fs.rs`): a thirty-second of what `fs` may use, at least 256 blocks and at most 4096 (16 MiB). That is 3774 blocks on the 512 MiB test machine (its ready line), and under a fifth of that on 128 MiB. It grows only as blocks are read.
  3. **The eviction no longer scans** (`taajfs/src/cache.rs`):
     - The cache found the block to evict by scanning every entry, which was fine for 256 entries but not for 4096 at every miss.
     - An index from last use to block number finds the oldest clean block at once, and evicts the same block the scan did.
  4. **No look for more requests when nothing is held** (`Store::holds_changes`, `common/serve.rs`).
     - Requests waiting are looked for only to share a commit. A group that changed nothing (STAT, READ, LIST) has none to share, so it is answered at once, and the next request is the next group's.
     - The default is "yes, look", so only `DiskStore` changes. Every change still looks, so writers still share commits (J71).
- **The promise is unchanged.** An answer to a change is still sent only after its commit is on the disk: the commit and the order of the answers are untouched. A read's answer was never held for a commit.

## The numbers

TheJat-WSL, KVM, one CPU, 512 MiB, a disk of 256 MiB (`virtio-blk-pci`, `cache=unsafe`), 1000 files in one directory. "Before" is smallfiles-1's file service; "after" is this branch's. There were three runs of each, alternating before and after, on a host loaded by other sessions' builds. The table gives µs per file as the mean of the three runs, with the range in brackets.

| Step | Size | Before | After | Linux ext4, fsync each (entry NNN) |
|---|---|---|---|---|
| Looked up (STAT by name) | 0-4 KiB | 177 (169-200) | **30** (26-37) | 1.2-1.7 |
| STAT on an open file | - | 83 (74-94) | **28** (26-33) | - |
| Read | 0 B | 84 (78-95) | **54** (49-62) | 2.4 |
| Read | 100 B | 353 (324-384) | **61** (60-62) | 3.4 |
| Read | 4 KiB | 376 (331-408) | **72** (66-82) | 3.4 |
| Removed | 0 B | 500 (478-516) | **428** (387-503) | 192 |
| Removed | 100 B | 517 (463-584) | **424** (397-449) | 208 |
| Removed | 4 KiB | 525 (461-561) | **430** (408-450) | 203 |
| Made (open, write, close) | 0 B | 642 (614-696) | **537** (527-555) | 203 |
| Made | 100 B | 1035 (978-1133) | 1012 (958-1081) | 723 |
| Made | 4 KiB | 1051 (982-1106) | 1062 (1005-1131) | 258 |
| A request to `dev` (STAT of `dev/null`) | - | 28-35 | 28-35 | - |

- **A lookup by name is six times faster.** It is now 30 µs, of which `fs`'s own work is 15-17 µs (the timed run). The rest is the request's round trip, the same 28 µs `dev` takes.
- **Reads of small files are five times faster:** they no longer read the inode from the disk.
- **Removals are about 17% faster,** from the cache.
- **Making a file is unchanged within the noise:** two commits of 300-570 µs each, which is the disk's.
- **Against Linux with the same promise:**
  - a lookup went from about 120 times slower to about 20;
  - a read of 100 B from about 100 times to about 18;
  - a removal is about 2 times;
  - making a 4 KiB file is about 4 times.

An earlier run with only the first two fixes (one walk, and no look when nothing is held), before the cache: a lookup went 182 → 128 µs and a STAT on an open file 83 → 23. Those 23 µs against the final 28 are the host's noise between runs. The cache did the rest: once the inodes stayed in memory, the lookup's disk read was gone.

**What a request costs now** (the timed run, every fix in, µs per request): a STAT by name is receive 1.5 + serve 15-17 + send 1.8 + the rest about 2.5. OPEN (making a file) is serve 90-166 + poll 18 + **commit 360-570**. REMOVE is serve 40-53 + poll 18 + **commit 290-380**.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How the times are turned on | A file on the store at the service's start (`etc/fs-times`) | `spawn-2`'s environment variable: a service has none of its own. A new request (TIMES): a protocol change, `abi.lock`, for a tool |
| What is timed | Every step of the loop, summed per kind of request, a line every 1000 | Each request on its own line: a thousand log lines a second, and the log is the console |
| STAT in one walk | A new `Store` method whose default is the old four calls | Changing `stat` to return everything: every store and every caller changed, for one request's sake |
| The cache's size | A thirty-second of the service's memory, 256 to 4096 blocks | A fixed 4096: 16 MiB is an eighth of a 128 MiB machine (aarch64-test boots one). Unbounded: the file service would hold the machine's memory |
| The eviction | An ordered index by last use | A linked list (the usual LRU): `unsafe` or an arena of indices, for the same O(log n) here |
| The look for more requests | Skipped only when nothing is held | Skipped always (one `port_wait` taking every key waiting): requests arriving while one is served would no longer share its commit, so writers would commit more often. Fixing the kernel's `port_wait` with a past deadline: the right fix, but a kernel change, out of this branch's scope (Not done) |

## Bugs

1. **The `Store` trait's documentation moved onto `StatAll`.** Evidence: `doc-check` said the book's quote of `pub trait Store` was no longer in the file. Cause: the new struct was put between the trait's `///` comment and `pub trait Store`, so the comment documented the struct. Fix: the struct moved above the comment. Proof: `doc-check`'s quote of the trait matches again.
2. **The first timing version filed a request's first step under the request before it.** Evidence: none at run time; found reading the code before the first run. Cause: output streams are emptied before the request is received, so its operation was not known yet when the step ended. Fix: each request's steps are kept apart and filed under its kind when it is done.
3. **A wrong second `port_wait` in a first draft of the loop,** which would have taken a key off the port and lost a request's wake-up. It was removed before it was built. It is noted here because it is the kind of mistake the loop's structure invites.
4. **The harness's "looked up" was not STAT's work.** Evidence: on the host it read nothing below the cache, while TheTaaJ's STAT read the disk. Cause: the example called `stat`, which reads no inode, while STAT also asked `stamp` and `time`, which do. Fix: the example calls `stat_all`, as STAT does. It now shows the one read per lookup that the cache had to absorb.

## How I checked it

- **`fileserver`: 88 host tests, 2 new:**
  - a STAT in one walk answers as the four walks did. The test covers a file, an empty file, a big file, a directory, the root, a symbolic link followed and not, a dangling link, a second name (hard link), and missing paths and paths through a file. It checks after changes (append, truncate, touch, chmod, chown) and after a remount, with a clock, so the times are real and a directory's STAT time 0 is checked against its metadata's;
  - only changes are held for a commit: nothing for a stat, a read, a `stat_all` or a refused remove, and something for every kind of change.
- **`taajfs`: 182 host tests, 1 new.** The cache's index evicts what the scan of every entry did. Over 5000 random steps (reads of one block and of runs, writes, flushes) through a cache of 5 over 24 blocks, each step is checked against a model of the old eviction: the blocks kept, the bytes read back, and the index against the entries.
- **The before/after:** the runs above, `smallfiles64-test` with `QUICK=1`, alternating.
- **Writers still share commits:** `fsbench64-test` passed. On the PC (KVM, one CPU), four writers at once made a small file in 1274 µs each, against 1817 µs for one writer alone (entry 322 had 1487 for four at once).
- **The book:** `doc-check` finds no problem in the files this branch changed (51 problems in the tree, against 57 on its base: every one left is in files it does not touch).
- **Boot tests** from `touched-parts.py`, under `/tmp/taaj-test64.lock`, one at a time: see the Testing note.

## Not done

1. **The kernel's `port_wait` with a deadline already past** (`kernel64/src/ipc.rs`): take the waiting path only when the deadline is still ahead. It costs 18 µs a request now, for every change and for every service that looks for more requests. That is a kernel change, out of this branch's scope.
2. **One commit for a file made and written** (entry NNN's item 2): OPEN with CREATE, then WRITE, is two commits of 300-570 µs each. That is now most of a small file's cost.
3. **OPEN's serve step, 90-166 µs:** a stat, a write that makes the file, the STAT reply, and the open file's handle left with the keeper (`hold.keep`, a message to it). This needs timing inside the step.
4. **The map cache's budget and the bigger block cache:** both count against `fs`'s memory. The map cache's ceiling is set at start (32 MiB over what it used then), so the block cache's growth, up to 16 MiB, comes out of it.
5. **Lookups without the service** (entry NNN's item 4): 30 µs is now mostly the round trip.

## What I learned

- **Two measured causes hid behind one number,** and neither was where I expected. The path walked four times was visible in the code once the times pointed at serve. The disk read was not: the host harness, run against the wrong call, read nothing. The harness has to ask what the request asks.
- **A look that costs nothing in theory** ("is anything else waiting?") cost more than the file system's whole lookup. Every system call on the hot path needs a reason.

## Testing note

- `QUICK=1 TIMES=1 make smallfiles64-test`: the summary ends with `[fs] times, KIND xN: receive ..., top ... us each` lines. Without `TIMES`, no such line appears in the log.
- On TheTaaJ: with `etc/fs-times` on the disk (`tfstool put DISK etc/fs-times FILE`), `fs` says `[fs] times: on (etc/fs-times is there) - ...; a clock read costs N ns` at boot, and a line per kind of request every 1000 requests.
- The `fs` ready line says the cache's size: `a cache of 3774 blocks` on the 512 MiB test machine.
- `cd fileserver && cargo test one_walk held`, `cd taajfs && cargo test cache`.
