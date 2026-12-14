# Big disks: mounted in time, and a commit's work is what it changed (big-mount-1: K259, J118)

*Journal entry #NNN · MaK-WSL, 2026-12-14. On `sata-disks-1`. Milestone 1 part A: what a real PC needs, built and tested in the simulated one.*

## Why

`boot-stick-1` let the installer use a whole disk, and mounting a 500 GiB one took 2.6 s. A PC's disk is 256 GiB to 2 TiB. The watchdog stops a service that has said nothing for its limit, 4 s for the file service, counted from its start. So a disk of about 1 TiB would have been mounted, stopped, and mounted again, for ever: an installed PC that never reaches its files.

Measuring that showed two more costs that grow with the disk, not with the work.

## Measured

A `Volume` on a sparse disk in memory, on this laptop; a commit is a one-byte file written again. Nothing here waits for a disk.

| Volume | Commit, before | Commit, after | Mount, after | Reads to mount, before | After |
|---|---|---|---|---|---|
| 32 GiB | 0.52 ms | 0.05 ms | 1.1 ms | about 260 | 7 |
| 512 GiB | 11.7 ms | 0.24 ms | 20 ms | about 4,100 | 80 |
| 1 TiB | 42 ms | 0.55 ms | 40 ms | about 8,200 | 156 |
| 2 TiB | 86 ms | 1.0 ms | 80 ms | about 16,500 | 308 |
| 4 TiB | 173 ms | 2.0 ms | 162 ms | about 33,000 | 612 |

## Bugs

1. **A big disk took too long to mount.**
   - Evidence: 2.56 s for 500 GiB in QEMU: about 4,000 requests, one after another. At that rate 1 TiB takes about 5 s (not tried).
   - Cause: the free map's chunks were read a block at a time, though a map written in one go lies in one run on the disk.
   - Fix: `read_all_checked` reads blocks that follow each other in one request, 64 at most. A block that is not what its pointer says is read again by itself, then from its copy, as before.
   - Proof: `stickinstall64-test` installs on a 1 TiB disk and starts from it, with a limit on the mount's time.
2. **Every commit copied and compared the whole free map, several times.** 12 ms of processor time for each small file written on a 512 GiB disk.
   - Cause: the map was one `Vec` of bytes. A commit works out the next map beside the current one, so it copied it all, then compared each chunk with the disk's twice, then copied each again to keep.
   - Fix: "What it is", below.
3. **Every block given out was searched for from the start of the disk.** On a half-full 1 TiB disk that is 16 MiB of "in use" bits looked at for each 4 KiB written.
   - Cause: `first_free` began at the first block each time.
   - Fix: the map remembers a block that everything below is in use (`full_below`), moved back when a lower one is freed.

## What it is

`taajfs/src/bitmap.rs`. The map is in pages of 4 KiB, each behind an `Arc`, cut exactly where the format cuts the map into chunks. So the page in use, the one the last commit left and the block written to the disk are one piece of memory while they are the same:

- a copy of the map is a pointer for each page;
- a change copies the one page it is in;
- two pages that are the same memory are the same without being compared;
- pages with nothing in use are all one page, so an empty 1 TiB disk costs no memory for its map. A full one costs 32 MiB, where the two copies kept were 64.

The format on the disk is unchanged. The layout of before version 8, whose chunks are cut elsewhere, is compared byte by byte as it was; such a volume has at most 4 GiB.

## Alternatives

| | Taken | Not taken |
|---|---|---|
| A commit's work | Shared pages: what is the same is known by where it is | A list of changed chunks: faster still, but every place that changes the map has to keep it right, and a miss would be written to the disk as a wrong map |
| The watchdog | Mount fast | A longer limit for fs: a hung disk driver would then hold the whole system that long |

## Not done

- **A volume whose map cannot be read** is still walked, file by file. That is after damage only, but on a full disk it can take longer than the watchdog allows.
- Scrub's own two maps are as big as before (they share blank pages).

## Testing note

- Automated: `cd taajfs && cargo test --release` (the test builds compare the map with a walk of the whole tree at every commit). `bitmap::tests` holds the new map to a plain list of blocks, at every size where a byte or a page ends. `make stickinstall64-test` has the 1 TiB disk (a sparse file; about 300 MiB really written).
- By hand: `[fs] ready: ... mounted in N ms` at each start. On a real PC, note it (`docs/milestones/real-pc-list.md`).
