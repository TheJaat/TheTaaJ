# K10: several disk requests at once; K?-watchdog-under-load closed

*Journal entry #NNN · MaK-WSL/sched, 2026-12-02. K10, the design the user agreed to on 2026-12-02 (a queue depth of 8; a request's own reply channel tells the answers apart; `blk` and `nvme` now, AHCI's NCQ later as K9); K8's last part with it. And K?-watchdog-under-load's two leftovers, measured and closed.*

## K?-watchdog-under-load: the leftovers, measured

Entry 286 left two things open: the timing self-tests that failed under load, and a 390 ms tick gap seen once at bigmem's end. The plan was to harden the self-tests. Measured first, across all 10 night tests kept (`~/.cache/taaj-night/logs`, 2026-12-01 to 2026-12-02):

| What | Failed in |
|---|---|
| `yield did not hand over the CPU` | 0 night tests: only in entry 286's own runs beside 12 busy loops, a load `make test64` never makes |
| `aarch64-test`'s 35 ms tick checks | only 2026-12-01's overnight branches; every night test since passed them |
| `[clock] CPU 0 had no tick` | 0 lines in entry 286's full test |

None of them costs test time now, so nothing was changed. K?-watchdog-under-load is closed; a failure of any of the three in a night test reopens it, with that log.

## K10: why

`fs` sends a disk request, waits for the answer, then sends the next, and every driver answered one request before it looked at the next. A real disk is much faster with several: an NVMe SSD works on many commands at once, and SATA's NCQ lets the disk choose the order. `taajfs`' J78 (several file requests at once) waits for this.

## The design (the user's choice)

**The protocol: the messages are unchanged.** Every request already carried the end of a new reply channel, so the client can already tell answers apart. Only the rules around it changed (`abi::block::INFO`):
- a driver may answer requests in any order;
- requests in flight together are not ordered: a client that writes a sector and then reads or writes it again waits for the first answer (the disk may do them the other way round);
- FLUSH and SHUT_DOWN are answered only when every write before them is done;
- INFO's answer has one byte more: how many requests the driver takes at once. A client reading only the first nine bytes still works (`Disk::info`), and `Disk::info_depth` reads the tenth.

**The service** (`user/src/block_service.rs`): `serve_queued`, beside `serve`, for a driver with a `Queued` disk.
- A request is checked and started in a free slot, then answered when its command finishes.
- Each slot has its own 128 KiB data buffer in the DMA memory: the device needs physical addresses, so it cannot use the client's memory (K80).
- A READ_MANY keeps the client's memory mapped until its answer.
- A FLUSH that comes while writes are in flight waits for them, and nothing new is taken meanwhile.
- INFO, STALL, CRASH and CRASH_AT are answered at once, as before. INFO matters most here: init's watchdog asks it every second, and it is not held behind the disk.
- The crash tests die with nothing else in flight, as they did.
- While anything is in flight the service wakes at least once a second, so that a command the disk never finishes is found.

**The drivers:**
- **`blk`:** each slot has a header, a status byte and a data buffer; a request is three descriptors chained in the one virtqueue.
- **`nvme`:** the crate's DMA memory is laid out in slots of 34 pages (128 KiB and room for a 4 KiB block's edges). Every slot's pages are in the one PRP list, which never changes, so commands in flight share it read-only.
  - `begin` sends a command and returns; `poll` takes answers in whatever order they come.
  - A command past its time limit fails, with every other in flight, and the controller is reset.
  - A write of part of a 4 KiB block still goes start to finish (it reads the block first); the answers of the commands in flight meanwhile are kept, not lost.
- **`ahci` and `usb`** stay on `serve`: one at a time.

**Depth 8:** `DEPTH_MAX`. The device table gives `blk` 265 pages (1060 KiB) and `nvme` 278 (1112 KiB), up from 48 and 40; a driver given less has fewer slots, at least one.

## What was measured

`blkcheck`, in `aarch64-test`'s disk test (QEMU, AArch64, the image in the host's page cache), 8 runs: the same 8 reads of 32 sectors, one at a time and all sent together.

| | median | range |
|---|---|---|
| sent together | 8.8 ms | 6.6-10.5 ms |
| one at a time | 10.7 ms | 9.4-13.7 ms |

About 18% faster, as expected under QEMU: the image is in the host's memory and QEMU answered them in the order sent (0 out of order in every run). The gain is meant for real disks, where many commands at once is how an NVMe disk reaches its speed. Nothing on TheTaaJ uses it yet: `fs` sends one at a time until J78.

## How I checked it

- `nvme` crate, `cargo test`: 21 tests (5 new), against the simulated controller, which can now hold the I/O queue's commands and finish them last first:
  - the DMA memory decides how many slots;
  - 8 reads answered in reverse order, each landing in its own slot, and writes from two slots at once;
  - a transfer done start to finish keeps the answers of two commands in flight;
  - commands in flight that never end fail after COMMAND_WAIT, and the controller is reset and works again;
  - which 4 KiB-block transfers go in flight.
- `blkcheck`, run twice by the AArch64 self-test against one device, now given room for 8:
  - 8 reads sent together, waited for in any order, each holding its own sectors;
  - 4 writes in flight, then a FLUSH: every write's answer was there before the FLUSH's;
  - 390 checks with a writable disk (was 348) and 365 read-only (was 340), all passed.
- `make aarch64-test` (twice) and `make nvme64-test`: passed. The NVMe test drives a PC's controller (512-byte blocks, 128 KiB a command) and a q35's (4 KiB blocks, 16 KiB a command), each "8 at once".
- This branch's night test (`make test64` with main merged in, 2026-12-02): all passed, in 30 min 3 s.

## Bugs

No bug was found in the running system. Three mistakes were caught before anything ran:

**1. An old client would have refused the new INFO.** `Disk::info` accepted an answer of exactly 9 bytes, so a tenth byte would have made every client fail, init's watchdog included.
- **Fix:** it accepts 9 or more; `info_depth` reads the depth when it is there.
- **Proof:** every boot test since, all of which ask INFO.

**2. The self-test would have tested nothing new.** The AArch64 self-test gave `blk` its own 48 pages, room for one slot, so `blkcheck`'s 8 reads would have queued in the channel, one in flight at a time.
- **Fix:** it gives the device table's 265.
- **Proof:** `the driver takes 8 at a time` in its log, which the test now requires.

**3. My first `blkcheck` wrote 64 sectors through windows of 32.** It would have failed on "a write can be sent".
- **Fix:** windows of 64.
- **Proof:** 390 checks passed.

## What is still missing

- **J78 (`taajfs`):** `fs` sending several requests at once, which is where the speed shows. `Disk::send_read_many` and `Pending` are what it will use.
- **K9:** AHCI's NCQ, on `serve_queued`.
- Out-of-order answers from a real device: QEMU's virtio and NVMe answered in order every time here. The simulated controller tests the other order.

## Testing note

`[blk] virtio disk ... queue of N, 8 at once` and `[nvme] ... KiB a command, 8 at once` say how many requests the driver takes at once. `blkcheck`'s line `in flight at once: 8 reads, N answered before one sent earlier; the driver takes 8 at a time; A us together, B us one at a time` gives the measurement: B against A is what several at once gains on that machine. The disk test's counts are now 390 checks (writable) and 365 (read-only).
