# Several disk requests in flight, and a page cache shared with programs

*Journal entry #322 · J78 (its disk half) and J79, in a branch (`taajfs-10`) stacked on `taajfs-9`. Written on TheJat-WSL/ci, the night of 2026-12-03 (the user asleep, building the planned items while MaK-WSL's night test ran).*

## Why

- **J78.** The file service wrote every block the moment TaajFS asked, one request to the disk's driver at a time, and waited for each. A big file was written at 32 MB/s on a disk the driver can fill ten times faster, and a small change - a few blocks, then the superblock - paid a round trip to the driver for every block. The driver has had a queue since K10 (entry 287); nothing gave it more than one request.
- **J79.** A program mapping a file privately got a copy of its own since K201: the file read into a memory object it made, counted against it, shared only with its own other mappings of the same bytes. Ten programs mapping one data file held ten copies. Entry 103 named the fix: the file service's pages, mapped by everyone.

## What it is

### J78: writes held, and written in runs

- **The block cache holds writes** (`taajfs/src/cache.rs`) until the volume flushes, and then writes them in order of block number, each run of neighbouring blocks in one request (at most 64 blocks, `RUN_MAX`).
- **The order TaajFS needs is kept.** The volume flushes before it writes the superblock and again after it. So every block of a commit is on the disk before the superblock that points at them, and the superblock is on the disk before the next commit's blocks are written.
- **A full cache of held blocks** writes them all to make room, then goes on.
- **A failed write** forgets what was held: the commit fails, as it always did. The blocks it wrote were in places nothing pointed at yet, because of copy-on-write.
- **The disk window does several requests at once** (`user/src/disk.rs`, `Region`). A run, or a long read, is split across up to four windows of shared memory, `IN_FLIGHT`, and never more than the driver's depth. All four are sent before the first answer is awaited. `BlockDevice` gains `write_blocks` and `write_runs`; their defaults write one block at a time, so every other device is unchanged.

### J79: MAP, the file service's sealed copies

- **A new request, MAP** (25; `idl/files.idl`): some bytes of a file, from a page-aligned offset, at most 4 MiB. The answer is a sealed memory object holding those bytes, zeros past the file's end, and how many of its bytes are the file's. The object's handle may read, be duplicated and be passed on. It cannot write, and no handle can (J58).
- **The same object for everyone.** The service (`common/serve.rs`) keeps the copies it made (`fileserver/src/mapcache.rs`). Anyone who asks for the same bytes of the same file, unchanged since, gets a handle to the one already there, so its pages are in memory once. The cache's bounds:
  - 16 MiB and 64 copies at most;
  - the least recently given copy goes first;
  - a copy that goes is only no longer given out: whoever has it keeps it.
- **A copy goes stale at the first change that touches it.** The service tells the cache of every change it makes, from the same list a watch is told from (J69):
  - a write, truncation or removal of the file;
  - a rename from or onto its path;
  - a removal or rename of a directory it is in.

  The cache forgets each such copy before the next MAP is served, even within a group of requests sharing one commit. The change stamp and the size are part of the key besides.
- **What is never kept:**
  - a file with two names (J109), since a write through the other name changes it with no change to this path;
  - a removed file still open, whose place in `.taaj-removed` another file may take later;
  - anything from a store that someone else could change. Only the disk's store says yes (`Store::shares_maps`). FAT under `/mnt`, memory, `/dev` and `/proc` answer NotPermitted.
- **Who pays.** Every memory object is counted against the program that made it, while it lives, wherever its handles went: here, the file service.
  - Unbounded, a program could make the service hold any amount for it, by mapping many files and holding on. So the service makes a copy only while its own count stays within 32 MiB of what it held at the start, and 16 MiB below its limit.
  - Past that, it first lets go of every copy it keeps. If it is still over, MAP is answered Busy, and the program reads the file itself into its own memory, as before J79.
  - While the machine's memory runs low (K86), the service keeps nothing.
- **libc** (`mmap.c`, `__taaj_file_map`) asks for MAP first for every private mapping of a file. It maps the answer read-only, or copy-on-write if writable (K201), so a written page becomes the writer's own. On any refusal it reads the file itself, as before. `taaj::files::File::map` is the same for Rust.
- **The last page.** A mapping now holds the file's bytes to the end of its last page, as on Unix. The K201 copy used to hold only the length asked for, with zeros after it, and the next mapping of the same pages, longer but within them, was given that copy: zeros where the file had bytes. Found by J79's test of the same case.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When held writes go | At the volume's flushes, which already come before and after each superblock | A write-back thread or timer: the order a commit needs would be the cache's to know; the flushes already say it |
| How many requests at once | Up to 4 windows, never more than the driver's depth | One big window: one request is still one request; the driver's queue is what was idle |
| Who makes the shared copy | The file service | The client making the object and the service filling and sealing it: the client still has its handle, and could write between the fill and the seal (a map, a write, an unmap). The copy given to everyone would hold its bytes |
| Filled when | Whole, before the answer (a sealed object) | Page by page through a pager (K88): the file can change while pages are still missing, and an evicted clean page must be filled again with the old bytes. A pager that ends (a restarted service) leaves every mapping faulting. A later step, with versions of a file kept |
| When a copy goes stale | At every change the service makes to its path or a directory above it, from the watches' list | By the change stamp alone: every change in one commit has one stamp, and a file renamed over another can share it and its size |
| Who pays | The service, within a budget; past it, the program as before | The first program to map it (as Linux's memory groups do): that program would pay while others use it, and its limit would fail it for their mappings |
| How big | 4 MiB a request (READ_INTO_MAX), 16 MiB kept | Bigger: the service reads it all before answering anyone else |

## Bugs

- **The K201 copy of a short mapping held zeros after its length**, and was given to a longer mapping of the same pages (see above). It was there since K201, and found by the first test that mapped 100 bytes and then 200.
- **A file given a second name** told watches only of the new name. A copy kept of the first name would not have been forgotten, and the next write through the second name would not have changed it. LINK now tells of a change to the first name too, as Linux tells of the file's attributes.
- **The child's mapping cost 12 KiB** - the bookkeeping, not the file. The first test allowed 16 KiB for a 64 KiB file; it now maps 256 KiB and allows 64.

## How I checked it

- **Host:**
  - `taajfs` 162 tests, among them the cache tests rewritten for held writes: runs, a full cache, a failed write forgotten. A power cut at every request, with the requests reordered, through a small cache: the volume mounts and checks clean each time, holding the old state or the new.
  - `fileserver` 76 tests: the MAP cache's tests (found, forgotten by each kind of change, least recently given first, what may be kept), and MAP through the node layer: offsets, lengths, a directory, a link, a file with two names, a removed file still open.
  - Coverage: `taajfs` 95.2%, `fileserver` 88.8%, both above their floors.
- **Boot:**
  - `pages64-test` and `aarch64-pages-test`: 118 checks. New: a mapping of a 256 KiB file cost the program 0 KiB; another program's mapping of the same bytes cost it 12 KiB, with the file's bytes; after a change, a new mapping saw it and the old one did not; a copy-on-write page written was the writer's own; mappings of 100 and 200 bytes held the file's bytes to the end of the page.
  - `watch64-test`, `boot64-test`.
  - The whole of `make test64` on J78.
- **fsbench**, `taajfs-9` against `taajfs-10`, the PC on 1 CPU:

| | taajfs-9 | taajfs-10 |
|---|---|---|
| A small file made | 2803 µs | 1840 µs |
| A small file removed | 1115 µs | 854 µs |
| Four writers, a write each | 2246 µs | 1487 µs |
| A big file written | 32 MB/s | 165 MB/s |
| A big file read | ~395 MB/s | ~395 MB/s |
| A name made | 1367 µs | 1015 µs |

On AArch64 the big file is written at 47 MB/s, up from 8.

## Not done

- **Reads served while a commit is being written** (J78's other half). This needs a service with more than one thread (`ipc`'s K73). Until then, a request waits for the commit before it.
- **Pages filled as they are touched** (J79 through K88's pager), and **mappings bigger than 4 MiB** shared. A bigger mapping is the program's own copy, as before.
- **Shared writable mappings** (MAP_SHARED with PROT_WRITE) are still a copy written back at msync, munmap and exit (entry 103).
- **A program's own file**: `posix_spawn` reads it with READ_INTO and seals it (J29). Two programs started from one file do not yet share it through MAP.

## What I learned

The obvious design for J79 was a pager, because K88 had just been built for it. Its hard part was the case nobody would test: a file that changes while some of its pages are still missing. A sealed copy has no such case. The cost is reading the bytes before anyone asks, which the K201 copy paid already. Every program now pays it once between them, instead of once each.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| (nothing new to type: every `mmap` of a file by a C program uses it) | |

Automated: `cargo test` in `taajfs/` and `fileserver/`; `make pages64-test`, `make fsbench64-test`.
