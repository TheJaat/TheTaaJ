# speed-read-2: a file's inode read once - the parsed inode kept with the lookup's answers, and an OPEN's first bytes read through it

*Journal entry · MaK-WSL, 2027-01-01. On speed-read-1 (aeeb85de1; TheKernel b9c3c93a, not changed).*

## Why

small_read - open, read 4 KiB, close, a different file each time - is 21.4 us on TheTaaJ after speed-read-1, against Linux's 1.4 us in the same KVM guest. The user's rule: be faster than the other systems, take the best of what they do, and trade no safety, security or durability for it.

## Where a small read's time goes now

Measured under the perf lock (both locks held, nothing else booting or building), the bench's machine (KVM, 2 CPUs, 2 GiB), the quick boot, `taajbench loop smallreadsplit . 10`, second and later runs. A throwaway build (never committed) read the clock around each step: in the client (`Files::with_made_channel_tagged`, libc's `open_reaching`), in fs's loop and OPEN (serve.rs, `Nodes::opened`) and in TaajFS's `metadata_and_first` and `read_file`. Each figure is the mean of 20000 groups (fs) or 100000 opens (the client), the same in every block of four runs to within 0.1 us.

One iteration is 22.3 us: open 20.4, read (from FIRST's bytes) 1.2, close 0.4.

**The client's open, 20.4 us:**

| step | us |
|---|---|
| libc around `Files::open_reached` | 1.1 |
| `Files` before the exchange: the route, the parked files' look, the name, the 16 KiB buffer (0.14) | 1.2 |
| CHANNEL_CREATE for the file's channel | 0.74 |
| the exchange: the parked file's close, the call, fs, the answer | 16.2-16.5 |
| after: the kept STAT, the kept answer, the reply's copy | 0.5 |
| not measured apart (the probes' own reads of the clock, the calls between) | about 0.6 |

**fs, from its wake to its next wait: 10.2-10.6 us** (so the kernel's part of the exchange - the call, two switches, the answer's way back - is about 5.9):

| step | us |
|---|---|
| the parked file's close, served in the same wake (receive: peer closed, PORT_UNBIND, the node let go) | 0.95 |
| the group's look at the port for the OPEN behind it, the group's end | about 0.9 |
| the OPEN's receive (the message, the file's channel end) | 1.15 |
| `Nodes::opened`: resolve and checks | 0.40 |
| `Nodes::opened`: the store's `stat_first` | 2.8-3.1 |
| `Nodes::opened`: the node | 0.08 |
| the OPEN's PORT_BIND of the new channel; its request channel bound again | 0.52 + about 0.5 |
| the rest of the OPEN's serving (decode, judge, the answer's copy) | 0.3 |
| the answer's send (4.1 KiB) | 1.4 |
| the closed channel's HANDLE_CLOSE | 0.41 |
| the top of the loop to the wait | 0.65 |

**TaajFS's `metadata_and_first`, 2.8-3.1 us** (the rest of `stat_first`, 0.4, is `DiskStore`'s own):

| step | us |
|---|---|
| the walk to the directory (two names) | 0.33 |
| the file's name in it | 0.28-0.31 |
| the entry resolved, its metadata (the name cache's) | 0.11 |
| `FileInfo` made for the read: its name and path, four strings | 0.36-0.43 |
| `read_at`: **the inode's block read and parsed again** | **0.60-0.73** |
| `read_at`: the data block, from the cache into the reply | 0.57-0.67 |
| `read_at`: the rest | 0.1 |
| not measured apart (the probes' own reads of the clock, the steps between) | about 0.4 |

On the host (`DiskStore` over a cache in memory, 500 files of 4 KiB, 200 rounds): `stat_all` 0.33 us, `stat_first` 1.17, `read` 1.08.

Other things the profile measured:
- a TICKS system call costs 60 ns; fs asks 7 a group, the client 2 an open;
- a null system call (getpid's, bench-1) 130 ns on the bench row, 60 here warm.

## What could be done next, and what each would give

| technique | from | gain on small_read | what it changes, and its risk |
|---|---|---|---|
| **the parsed inode kept, and the read taken through it** | Linux's in-core inodes (the icache: `iget`, the inode hash), BSD's vnode cache | **about 1.0-1.1 us** (the second inode read 0.6-0.7, the `FileInfo` strings 0.4); every READ of a kept file 0.6-0.7 | TaajFS only: no protocol, disk format, kernel or client change |
| the file's channel recycled: the closed file's channel handed back with the next OPEN, reused if the kernel says nobody else holds either end | SMB2 handle leases, as speed-read-1's Not done named it | about 1.5 us (2.3 with a kernel call that also moves the port key) | a new system call, a new request, the client, and a security argument about channel identity |
| TICKS read from the time page | Windows' `GetTickCount` (KUSER_SHARED_DATA), Linux's coarse vDSO clock | about 0.5 us (9 x 60 ns) | every program's clock |
| fs answering and waiting in one call (PORT_REPLY_RECEIVE) | seL4's ReplyRecv | about 0.4 us | fs's loop: the answers sent after the loop's upkeep |
| fs's page cache mapped into clients | Linux's page cache | none on this row: each file is opened once, after its writer closed it, so nothing of it is in the client | a shared index of names and pages, per permission: a project, not a branch |
| an OPEN that makes no node when the client asks only the bytes | mail 691 | the channel's costs | breaks POSIX: a file written by another and then removed after the open can no longer be read through the descriptor |

Chosen: the first. It is the largest that changes nothing outside TaajFS's memory, and it speeds every read of a file already read, not only an OPEN with FIRST. The second gives a little more, at the cost of a kernel call and a protocol change: left for the next branch, with these numbers (Not done).

## The technique: a file's parsed inode kept in memory (Linux's in-core inode)

Linux reads a file's on-disk inode once, into the in-core `struct inode` (`iget_locked`, the inode hash), and its reads go through that: `read()` never looks at the on-disk inode again while it is in memory. FreeBSD keeps its vnodes the same way.

TaajFS already keeps, in the volume's `NameCache`, what a directory's names say (`dirs`) and what an inode's metadata says (`meta`), each under the pointer - block number and CRC32 - of the block it was read from. What it did not keep was the inode itself, so every read of a file (READ, READ_INTO, an OPEN's FIRST) read the inode's block through the block cache again and parsed it, even when `metadata_at` had parsed it a moment before in the same request.

**1. The parsed inode kept (`NameCache::inodes`).** `Volume::inode_kept(pointer)` is `read_inode` with a memory:
- a hit hands out the `Arc<Inode>` kept under `pointer`, parsed with the volume's current layout version;
- a miss reads the block as `read_inode` does (checked against the pointer's CRC32, mended from its copy where the volume mends) and keeps the parse.
Used where a file's bytes or metadata are read: `read_file` - so every read of a file's bytes: READ, READ_INTO, FIRST, a view's, a snapshot's and a held file's reads, and the few changes that read a file's bytes first (a re-seal, a compression, a file's head) - and `metadata_at` (STAT, OPEN), so a miss in `metadata_at` leaves the inode for the read that follows. A change of the inode itself - a write, a truncate, a mode, a link - reads it with `read_inode` as before. (What a kept inode gives is what `read_inode` would: see below.)

**2. An OPEN's first bytes read through the pointer (`read_data`).** `read_file`'s body takes the entry's kind, pointer and size, not a `FileInfo`: `metadata_and_first` no longer builds a `FileInfo` - its name and path, four strings - for its read. It builds one only where the volume keeps access times, whose write needs the path, as `read_at` does.

### Why a kept inode is never stale

The same argument as the `NameCache`'s, whose rules it takes whole (the inodes are kept in the same structure, and dropped at the same moments):
- **Copy-on-write.** A block's bytes never change while it is in use: a change of a file - a write, a truncate, a mode, owner or time, a link count - writes its inode to a new block, whose pointer the directory's entry then names. A kept inode is kept under the exact bytes it was parsed from.
- **A block given out again.** The one way a pointer could name other bytes is a block freed and given out again with a colliding CRC32. So a kept inode goes when its block is freed: at `mark_free` (`forget_block`), and each time the free map is replaced - a commit's, a resize's, a failed change's - every inode whose block the new map does not use (`keep_used`). A rebuild, a lost group of held changes and a free map replaced wholesale forget everything (`forget`). And nothing is kept under a block not in use (`in_use`): a reader holding a pointer from before a commit - a re-seal's loop, a view of an older root, a `FileInfo` kept by a caller - reads the freed block as before, but what it parsed is not kept, since a block given out again drops nothing (Bugs).
- **A layout raised.** `Inode::parse` reads with the volume's version. A kept inode is handed out only to a reader of the version it was parsed with; after a raise it is parsed again.
- **No CRC32, no keeping.** Pointers without a check (layouts before version 8) are not kept, as the names are not.
- **Damage.** A block is parsed only after the checked read that `read_inode` does, so what is kept is what the pointer's CRC32 vouched for. An inode block damaged on the disk after that is not read from the disk again while its inode is kept - so its damage is not found, nor mended from its copy (J116), by a read. That is a real difference from today, not only the block cache's: the block cache lets a block go when it is full, and at a user's log-out (`forget_cached`), after which the next read finds the damage; a kept inode goes only when its block is freed, the volume is mounted again, or the kept inodes fill. What the reader gets is still right - the bytes the CRC32 vouched for - and a scrub reads the disk itself (`read_medium`), under both caches, so the damage is found and mended there as before.

### What it does not change

- **Keys (K184).** An inode block is never written with a user's key (`write_meta`: key 0), and an inline file's bytes are never keyed. So a kept inode holds nothing a user's key locked: a log-out, which lets the block cache forget what it read with that user's key, has nothing of it to let go here.
- **Safety and security.** The kept inodes are in fs's memory, below every check: who may open or read what (views, rights, users, the read-only channels) is decided before the store is asked, as before. A kept inode is found only by its block's pointer, which only a lookup of the tree gives. Nothing leaves fs, no channel changes, and no client sees anything it did not see.
- **Coherence with writers.** A reader always starts from the live tree's entry, whose pointer moves with every change, committed or held: it finds the new inode, never the old. A view (J78) or a snapshot reads the tree it names, whose blocks are still in use: their kept inodes are theirs.
- **Durability and crashes.** Nothing is written: the kept inodes are memory only. A crash or a restart starts with none. The disk, its format and every commit are as before.
- **Mixed versions.** No request, answer, system call or disk layout changes: an old client, an old fs, an old kernel or an old volume meet the same messages and blocks as before.
- **Memory.** At most `INODES_KEPT_BYTES` (1 MiB) of kept inodes, counted as each one's parse (its struct, its map entry, its block and check lists, its inline bytes, a link's target). Past it, all kept inodes are let go at once, as the `NameCache` lets its answers go when full (its 16384 answers are about 1.5 MB); and when the answers are let go, so are the inodes (`forget`). An inode whose parse is bigger than `INODE_KEPT_MOST` (1 KiB) is not kept: a file whose inode lists more than about 65 blocks - one of about 65 to 340 blocks (260 KiB to 1.3 MiB), whose read costs far more than its inode; a bigger file's inode lists its few index blocks, and is kept - and an inline file (version 19) of more than about 700 bytes - whose bytes are in its inode's block, which the block cache keeps already: kept here too they would be a second copy, and a few hundred would fill the 1 MiB. A file in one to four blocks costs about 250 bytes kept, so about four thousand such files; at least a thousand of any kind. DROP_CACHE (hibernate) does not let the kept inodes go, as it does not let the name answers go: at most 1 MiB more in the image (Not done).
- **Readers at once (J78).** The kept inodes are under the name cache's lock, a spin lock, taken now by every read of a file's bytes, not only by lookups: twice on a miss, once on a hit, for a map look and an `Arc` count each time - never across a read of the disk. Letting all the inodes go when full (a few thousand `Arc`s dropped) is done under it, as the name answers' are.

## What changed

All in `taajfs/src/volume.rs`; no protocol, IDL, disk format, kernel, client or fileserver change.
- `NameCache` keeps `inodes` (pointer to the layout version and the parsed `Arc<Inode>`), counted in `inode_bytes`, with its own hit and miss counts; `forget_block`, `keep_used` and `forget` drop them with the answers. `put_inode` keeps at most INODES_KEPT_BYTES (1 MiB) and nothing over INODE_KEPT_MOST (1 KiB).
- `Volume::inode_kept` (read_inode with the memory) and `in_use`; `metadata_at` keeps what it parses (and keeps metadata only under a block in use, Bugs).
- `read_file` is `read_entry(kind, pointer, size, ..)`, through `inode_kept`; `metadata_and_first` calls it without a `FileInfo`, unless access times are kept.

## Bugs

- **An inode kept under a free block** (the code review of f2d38502e). Evidence: `reseal_file` takes its `FileInfo` once, then reads and writes in turn; each write commits and frees the old inode block (its kept copy dropped by `keep_used`), and the next read, through the old pointer, parsed the freed block and kept it - under a block that, given out again, drops nothing. A later reader of a new inode there with a colliding CRC32 would have been handed the old one. Cause: `inode_kept` kept whatever it parsed. Fix: keep only under a block in use (`in_use`), which under `&self` cannot change. The name cache's `put_metadata` had the same gap since fs-meta-1 (a STAT through an old pointer: the metadata kept under a free block); fixed the same way. Proof: `a_read_through_a_pointer_from_before_a_commit_keeps_nothing`, and `kept_inodes_sound`, now also asking that each kept block on the device still has the check it is kept under, after every step of the random test.
- **Tests that proved less than their names** (both reviews): the bound's test asserted after emptying the map; the shrink's test moved no file; the failed change's kept nothing under a block the change took. Each now sets up what it names and asserts it was set up.

## The gain

`taajbench loop smallreadsplit . 10` (about 460,000 files opened, read and closed in 10 s) and `bench/run.py taaj|linux --what files --boots 1 --runs 2` (the second run of each). Base is speed-read-1 (aeeb85de1's images), new is this branch (64520fb55), and Linux is Alpine 3.25.1. They were alternated under the perf lock (both locks held) on KVM with 2 CPUs and 2 GiB, the quick boot. Set 2 ran after the machine restarted at 05:46Z, at a host load of 4.0 falling to 1.1.

**smallreadsplit** (us each):

| run | loop | open | read | close |
|---|---|---|---|---|
| base | 21.81 | 19.88 | 1.25 | 0.39 |
| base (disturbed: every step slower) | 36.85 | 32.86 | 3.06 | 0.55 |
| new | 20.32 | 18.44 | 1.22 | 0.39 |
| new | 20.41 | 18.53 | 1.21 | 0.39 |

The open is **1.4 us faster (7%)**, as the profile expected: 0.6-0.7 us for the inode's second read and parse, 0.4 for the strings, the rest in what those allocations cost the heap.

**`bench/run.py`, set 2** (us; rounds 3, 4 and 5). Round 4's "new" was disturbed: every row, the big ones included, was 3 to 5 times slower, so it is left out and marked -.

| row | base | new | Linux |
|---|---|---|---|
| **small_read** | **21.2, 23.0, 23.5** | **21.3, -, 20.9** | 1.48, 1.44, 1.40 |
| small_stat | 2.27, 2.32, 2.20 | 2.26, -, 2.23 | 0.56, 0.58, 0.58 |
| small_reopen | 3.13, 3.26, 3.16 | 3.12, -, 3.20 | 0.53, 0.56, 0.59 |
| small_unlink | 27.2, 30.4, 26.4 | 30.4, -, 27.2 | 4.27, 4.14, 4.26 |
| small_create_nosync | 150, 163, 152 | 156, -, 157 | 10.0, 10.0, 14.6 |
| append_4k | 31.0, 36.7, 32.1 | 33.4, -, 34.4 | 1.03, 0.97, 1.54 |
| big_read | 591, 604, 618 | 640, -, 630 | 11800, 12700, 14000 |
| big_write | 644, 609, 648 | 650, -, 597 | 2020, 1560, 1690 |

small_read's 1 to 1.5 us is about the size of this bench's noise from round to round (21.2 to 23.5 on the base alone). The split loop shows it more clearly, because it opens about 460,000 files per run. The other rows are within their noise.

Set 1 (before the restart, 03:25Z) was taken with the whole host about 50% slower (Linux's small_read was 1.75-2.23), at a load of 1-3. It shows the same gain on the split loop: base 33.99 and 34.44 us, new 33.01 and 33.23 (open 31.0-31.4 to 30.0-30.2). Its bench rows were too noisy to read: small_read was 32.4 and 32.2 on the base, and 30.4 and 32.3 new.

## Not done

- **The file's channel recycled** (above): about 1.5 us more on small_read, with a kernel call and a protocol change. The next branch, with this profile.
- **DROP_CACHE letting the kept inodes go**: it would mean a volume call from fileserver's disk.rs, which fs-pool-1 is changing now. At most 1 MiB, with the name cache's 1.5 MB that DROP_CACHE already leaves.
- **Forgetting in pieces**: when full, all the kept inodes go at once, as the name answers do. A reader of more than about four thousand different files in turn gets few hits, and pays for each miss a map insert and an `Arc` (well under the 0.6 us a hit saves).


## Tests

- **taajfs** (`cargo test --release`): 587 lib tests pass, 14 of them new or changed for this branch:
  - `a_file_read_again_reads_its_inode_once`: a second read, and an OPEN's first bytes after its metadata, parse nothing again;
  - `an_unchecked_volume_keeps_no_inode`: pointers without a CRC32 keep nothing;
  - `a_block_freed_forgets_its_inode`: a removal and a rewrite drop what was kept under the freed blocks, and the bytes counted are what is kept;
  - `a_read_through_a_pointer_from_before_a_commit_keeps_nothing`: an inode and metadata read through a freed block are not kept (Bugs);
  - `a_change_that_fails_forgets_the_inodes_of_what_it_took`: an inode kept inside a change that then fails goes with the blocks the change gives back;
  - `a_roll_back_reads_the_files_rolled_back_to`, `a_held_file_let_go_takes_its_kept_inode_with_it`, `a_shrunk_volume_reads_the_files_it_moved` (the shrink is checked to have moved an inode);
  - `a_raised_volume_parses_its_inodes_again`: a kept inode of the old layout is not handed out;
  - `the_inodes_kept_are_bounded`: the 1 MiB bound, an inline file's bytes and a long list not kept, one pointer counted once;
  - `an_open_s_first_bytes_keep_the_access_time_as_a_read_does`: with access times kept, FIRST still keeps them, and the old inode's block keeps nothing;
  - `random_changes_never_read_through_a_stale_inode`: 1500 steps of puts (inline, one block, several), writes, truncates, removals, modes, snapshots, held groups and remounts against a model of every file's bytes, read through `read_at`, FIRST and the snapshot; `kept_inodes_sound` after every step (each kept block in use, its bytes on the device still of the check it is kept under, the bytes counted, the bound);
  - `a_file_read_again_from_the_cache_is_not_summed_and_damage_is_still_found` (j115-files-1) now counts four sums saved on a second read, not five: the inode is not read at all.
- **fileserver** (`cargo test --release`): 461 lib tests and the integration tests pass, unchanged.
- **Coverage** (`tools/coverage.py taajfs`): 95.2% of lines, floor 95.
- No crash model: nothing is written; the kept inodes are memory, gone at a restart.
- **Boots** (KVM for x86_64), on 64520fb55:
  - Passed: boot64-test, fstools64-test, crashrec64-test, fsbench64-test, pages64-test, watch64-test, kill64-test, diskfail64-test.
  - faults64: runs 0-6 recovered. Run 7's boot panicked in the kernel's own CPU offline/online selftest ("CPU 1 ran nothing after it came back", `selftest/system.rs:295`) before fs started. This is the kernel flake TheJat-WSL reported in mails 653/660 (smp64, "CPU 19 ran nothing after it came back"). This branch does not touch the kernel. faults.py then failed on its own: `Machine` has no `qmp_file` when the start stalls, so it could not dump the registers. faults64 was not run again.
  - Not run: portrace64-test, viewescape64-test and aarch64-portrace-test. Speed work was put on hold (the user, 2027-01-01) before they could run, after the WSL restart at 05:03Z stopped the first list.
- **Reviews:**
  - Design review: round 1 had no blocker, 3 SHOULD FIX (the memory figures, the damage argument, missing tests) and 6 NIT. All were taken, and INODE_KEPT_MOST went from 8 KiB to 1 KiB. Round 2 had one SHOULD FIX (the bound test asserted after emptying the map) and 2 NIT, all taken.
  - Code review: round 1 had no blocker and 2 SHOULD FIX (Bugs 1 and 2) plus 5 NIT, all fixed in 64520fb55. Round 2 was clean.

## Testing note

- **Host:** `cd taajfs && cargo test --release` (587 pass); `python3 tools/coverage.py taajfs` (95.2%, floor 95).
- **Boots that passed on 64520fb55:** boot64-test, fstools64-test, crashrec64-test, fsbench64-test, pages64-test, watch64-test, kill64-test, diskfail64-test.
- **Still to run before a merge:**
  - portrace64-test, viewescape64-test and aarch64-portrace-test (none ran: speed work was put on hold);
  - faults64: its run 7 hit the kernel's CPU offline/online selftest flake before fs started, so no run of it has passed here.
- **aarch64-test's fault boots** need stack-batch-2's TheKernel 380971ba on this base: the AArch64 Image is past 16 MiB. This is the same as speed-read-1, and aarch64-test was not run.
- **What to look at:**
  - a file read after it changed that gives its old bytes or size. That would be a kept inode outliving its block, and the host model says it cannot happen.
  - fs's memory: at most 1 MiB more, for the kept inodes.
- **Mixed versions:** nothing changes on the disk, on the wire or in the kernel.
