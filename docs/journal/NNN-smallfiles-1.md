# Small files measured beside Linux's ext4, and TaajFS's block check made four times faster (smallfiles-1)

*Journal entry #NNN · J115's first step (measure first), in the `taajfs` lane, on branch `smallfiles-1` from `lanes-1`. Written on TheJat-WSL, the night of 2026-12-09, while the user slept and every planned item got its next real step. No format change: J116-J118 change the format on `copies-1`, `names255-1` and `trim-1` tonight.*

## Why

J115 asks for small files as fast as Linux, "measured against a Linux guest's ext4 on the same QEMU disk first". Entry 190 counted the blocks and flushes a small file costs, but nobody had put TheTaaJ beside Linux on the same machine, or split TheTaaJ's time into its parts: the file system's own code, the requests, and the disk. Without that, any fix is a guess.

## What it is

- **`fsbench small SIZE COUNT`** (`user/src/bin/fsbench.rs`). It runs COUNT files of SIZE bytes in one new directory, each step a mean:
  - **made** as a C program makes them: OPEN with CREATE and TRUNCATE, WRITE, close;
  - **looked up**: STAT, in a mixed order (n × 7919 mod COUNT);
  - **read**: whole;
  - **removed**;
  - **made by name**, for comparison: `Files::write`, which sends TRUNCATE and then WRITE.

  It also reports:
  - **a request's floor**: STAT of `dev/null`, the same protocol to a service with no disk; and STAT on an already-open file, `fs` with no path to resolve;
  - **TaajFS's code here**: a volume on a disk in fsbench's own memory, under the same `DiskStore` and `Cache` as `fs`, with no messages and no disk, built as every program is (`opt-level = "s"`). It times a block's check, an empty file made, and a lookup.
- **The same steps on Linux** (`tools/smallfiles/smallfiles.c`): open/write/close, stat, read, unlink, timed alike. It runs in two modes:
  - **"no fsync"**, Linux's normal promise, where the data reaches the disk later;
  - **"fsync each"**, TaajFS's promise: every change is on the disk before the call returns. That means `fsync` of the file after the write, and of the directory after an unlink.
- **A Linux guest on the same QEMU machine and disk** (`tools/smallfiles/linux-guest.sh`):
  - the program is the guest's `/init`, static, in an initramfs that `cpio.py` makes, since the host has no `cpio`;
  - the kernel is the host's own WSL kernel, whose `virtio_blk` is a module, so `/init` loads it;
  - the machine matches TheTaaJ's: KVM, one CPU, 512 MiB, a raw disk of 256 MiB as `virtio-blk-pci` with `cache=unsafe`;
  - the disk is ext4 with 4 KiB blocks there, and TaajFS (65536 blocks) on TheTaaJ.
- **TaajFS's code on the host** (`fileserver/examples/smallfiles.rs`): the same steps sent to `DiskStore` the way `fs` sends them, over a disk in memory that counts blocks and flushes.
- **`make smallfiles64-test`** (`tools/smallfiles/smallfiles-test.sh`) runs all of it and prints the table:
  - TheTaaJ x86-64 (1000 and 10000 files) and AArch64 emulated (1000);
  - the Linux guest, where `SMALLFILES_LINUX` names a bzImage (the WSL kernel by default);
  - the host.

  It checks that every run finished, never how fast. `QUICK=1` runs only the PC with 1000 files. The 256 MiB disks are deleted when it ends.
- **`tools/smallfiles/profile-run.sh`** runs `profile` (K140) while fsbench works in the background.
- **The fix the numbers pointed to: `block_check`** (`taajfs/src/format.rs`), the CRC32 every block read through a pointer is checked against and every block written is summed with.
  - **The problem:** a byte at a time, it took 6.3 µs per 4 KiB block on the host, and a lookup of a cached name checks 4 blocks: 25 of its 28 µs.
  - **The change:** it now takes sixteen bytes at a time through sixteen tables ("slicing by 16"; 16 KiB of tables worked out by the compiler). It is the same CRC32 with the same sums.
  - **The result:** 1.4 µs per block on the host (eight at a time was 1.9), and 1.1 µs inside TheTaaJ.

## The numbers

TheJat-WSL, KVM, one CPU. Microseconds per file.
- **TheTaaJ rows:** the new check, run late at night on a quieter host.
- **Linux rows:** one run on a busier host. They did not change with this branch.
- **The host rows:** TaajFS's code alone, new check.

| System | Files | Size | Made | Looked up | Read | Removed |
|---|---|---|---|---|---|---|
| TheTaaJ, TaajFS | 1000 | 0 | 603 | 154 | 79 | 442 |
| Linux, ext4, fsync each | 1000 | 0 | 203 | 1.2 | 2.4 | 192 |
| Linux, ext4, no fsync | 1000 | 0 | 9.7 | 0.9 | 2.3 | 6.5 |
| TaajFS's code alone (host) | 1000 | 0 | 75 | 7.1 | 6.9 | 44 |
| TheTaaJ, TaajFS | 1000 | 100 | 943 | 148 | 303 | 420 |
| Linux, ext4, fsync each | 1000 | 100 | 723 | 1.7 | 3.4 | 208 |
| Linux, ext4, no fsync | 1000 | 100 | 12.5 | 1.1 | 3.0 | 7.3 |
| TaajFS's code alone (host) | 1000 | 100 | 145 | 6.8 | 19 | 44 |
| TheTaaJ, TaajFS | 1000 | 4 KiB | 914 | 158 | 321 | 442 |
| Linux, ext4, fsync each | 1000 | 4 KiB | 258 | 1.6 | 3.4 | 203 |
| Linux, ext4, no fsync | 1000 | 4 KiB | 11.5 | 0.9 | 3.0 | 7.2 |
| TaajFS's code alone (host) | 1000 | 4 KiB | 155 | 7.4 | 20 | 46 |

With 10000 files in one directory (a busier host, so the TheTaaJ times are higher than the 1000-file row above):

| System | Size | Made | Looked up | Read | Removed |
|---|---|---|---|---|---|
| TheTaaJ, TaajFS | 0 | 945 | 338 | 137 | 941 |
| Linux, ext4, fsync each | 0 | 192 | 1.3 | 2.6 | 206 |
| TheTaaJ, TaajFS | 4 KiB | 1507 | 321 | 599 | 842 |
| Linux, ext4, fsync each | 4 KiB | 252 | 1.3 | 3.1 | 202 |

**Gap to Linux with the same promise (fsync each), 1000 files:**
- a file made: 1.3 to 3.5 times;
- removed: 2.0 to 2.3 times;
- looked up and read: 30 to 130 times. Linux answers these from its caches inside the kernel, in a system call; TheTaaJ asks a service.

**AArch64, emulated (TCG), 1000 files:** made 5651-7785 µs, looked up 1193-1225 µs, read 762-1997 µs, removed 2797-3188 µs. An emulated CPU, not to be compared with Linux under KVM.

**The check, before and after** (the host, the same steps; TaajFS's code alone, 1000 files):

| | A block's check | Made (empty) | Made (100 B) | Looked up | Removed |
|---|---|---|---|---|---|
| A byte at a time | 6.3 | 229 | 473 | 25 | 158 |
| Sixteen at a time | 1.4 | 75 | 145 | 7.1 | 44 |

On TheTaaJ itself the same change is hidden by the host's noise. Two runs of the old and the new check on a loaded host differed more from each other than the check's share of a request: a lookup took 230-310 µs with the old check and 250-340 µs with the new. The quieter run late at night gave 154 µs. The check is now 1.1 µs per block inside TheTaaJ, and TaajFS's lookup there is 9.6 µs.

**What a request costs on TheTaaJ, taken apart** (the quiet run, means):

| Part | µs | From |
|---|---|---|
| A request to a service that looks nothing up (STAT of `dev/null`) | 28.5 | fsbench's floor |
| `fs` answering a request about a file already open | 74 | fsbench's floor |
| TaajFS's code for a lookup by name, inside TheTaaJ | 9.6 | fsbench, a volume in memory |
| A whole lookup by name | 154 | fsbench |
| TaajFS's code to make an empty file, inside TheTaaJ | 100 | fsbench, a volume in memory |
| An empty file made (OPEN with CREATE, then close) | 603 | fsbench |
| What reaches the disk for it | 6.2 blocks, 2 flushes | the host's count |

## What dominates TheTaaJ's time

1. **The file service's own handling of a request, outside TaajFS:**
   - A lookup by name is 154 µs, of which TaajFS's code is 9.6 µs and a bare request about 28.5 µs. The other 116 µs are spent in `fs` (`common/serve.rs` and `fileserver/src/nodes.rs`): resolving the path and the namespace, the group-commit loop around each request (a port poll, `hold`, `commit_held` even for a read), the answer kept and sent, and the map cache's and the watches' upkeep. That is 75% of a lookup.
   - A request about an open file still costs 74 µs, against 28.5 for `dev`'s.
   - This is the biggest share of every row, read requests most.
2. **Commits, for every change:**
   - A file made in C's way is two commits: the OPEN that makes it, and the WRITE. That is 4 flushes and 13-14 blocks written for 100 bytes, against Linux's one journal commit per `fsync`. With TaajFS's code at 145 µs and two requests at about 150, the disk's part of the 943 µs is about 650 µs.
   - A file removed is 2 flushes and 5 blocks: 442 µs, against Linux's 192 µs with the same promise.
3. **TaajFS's own code:**
   - it was 25 of 28 µs of a lookup, and about 80% of a file made, on the host: the block check;
   - after this branch, it is 7-10 µs for a lookup and 75-155 µs for a file made, about a tenth to a fifth of TheTaaJ's time.
4. **Not the optimization level:** `opt-level = "s"` against 3 made no difference on the host (83-89 µs against 82-96 for a file made).

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Linux to compare with | The host's own WSL kernel in a guest on the same QEMU machine and disk, with a static `/init` | Linux on the host: a different disk, and the host's `fsync` is a Windows VHD's flush, 2-26 ms and noisy (measured, then set aside). A downloaded distribution image: the night's rule, nothing big downloaded |
| Linux's promise | Both: "fsync each", the same promise as TaajFS's, and "no fsync", what Linux programs get | Only one: either hides the gap that matters |
| The steps on TheTaaJ | What C does (OPEN with CREATE and TRUNCATE, WRITE, close); `Files::write` also, for comparison | Only `Files::write`: no C program sends TRUNCATE by name |
| The fix tonight | A faster CRC32: the same sums, no format change, no promise changed | Answering before the commit, or one commit for OPEN and WRITE: a change in what an answer promises, for its own branch. Hardware CRC (PCLMULQDQ, ARMv8's CRC32 instructions): `unsafe` and per architecture, for later |
| How many tables | Sixteen (16 KiB) | Eight: 1.9 µs against 1.4. A table per byte: 6.3 |
| Splitting the time | Measured parts inside the guest (a request's floor, TaajFS's code in memory) | The profiler alone: see Bugs, 3 |

## Bugs

1. **fsbench read its arguments twice, and the second read was empty.** Evidence: the first boot answered every `fsbench small 0 1000` with "usage". Cause: `taaj::arguments()` receives them from a channel, so a second call finds nothing. Fix: they are read once. Proof: the runs after it.
2. **A QEMU monitor socket path too long.** Evidence: boots from a work directory under the session's scratch directory never started, and the logs were empty. Cause: a UNIX socket path must be under 108 bytes. Fix: the work directories are under `build/`. Not a code change; noted for whoever runs the scripts from a deep directory.
3. **The profile could not say where the time went.** Evidence: 97.6% of samples in `wait_any_until_ns`, 0.4% in `fs`, and 4,089,556 samples lost in ten seconds. Cause: that function keeps interrupts off from its look to the switch, so the timer's sample lands where they come back on: the waiting is counted there. The ring was also too small for the rate. Not fixed. The parts were measured another way (the table above).
4. **My mistake, caught before it cost a run:** the first Linux-guest run shared a work directory with another session's files. It was moved to a directory of its own.

## How I checked it

- `taajfs`: 181 host tests, 1 new: the check equals the bitwise CRC32 for every length from 0 to 300 bytes and every start from 0 to 8, the tail of fewer than sixteen bytes included. The old test (the standard check value, a whole block) is kept.
- `fileserver`: 86 host tests.
- The C program builds with `-Wall -Wextra` clean.
- `make smallfiles64-test`'s runs as above, and `QUICK=1`. Every run finished; the fsbench lines matched their patterns.
- Boot tests from `touched-parts.py`, under `/tmp/taaj-test64.lock`, one at a time: see the Testing note.

## Not done (the plan, ranked by what it would save)

1. **Time `fs`'s handling of one request, step by step** (`common/serve.rs`): timing points behind a switch, as `spawn-2` does for starts. Then make the steps a read request does not need cost nothing: no commit when nothing changed, no port poll for a group of one, and the bookkeeping only when there is any. This is the biggest share of every row, 75% of a lookup. Files: mine (`files` and `taajfs`).
2. **One commit for a file made and written:**
   - for example, OPEN with CREATE answered from the held changes and committed with the WRITE that follows, or after a few milliseconds;
   - or a WRITE that may create, for libc's `open`-then-`write` of a new file.

   This changes what an OPEN's answer promises, so it is a design note and a branch of its own. It would save about a third of a file made.
3. **Fewer blocks per commit:** small files inside their inode, and the free map's changes logged in front of the commit instead of written whole (J115's row; a format change, after J116-J118 land).
4. **Lookups without the service** (with K251's fast path and the page cache, J79): a name's answer cached in the client while the directory's stamp is unchanged. Further off.
5. **The check in hardware:** `crc32` on AArch64 (ARMv8's CRC32 instructions compute this polynomial), PCLMULQDQ folding on x86-64. About 1 µs a block now, so it is small beside 1-4.
6. **A cached block checked once:** the cache could keep the check it was verified against until it lets the block go. It would save 4 of TaajFS's 7-10 µs for a lookup. It needs the cache to say when a block was read again from the disk, so the protection is not weakened.
7. **A profile that can attribute waiting time** (`sched`/K140, MaK-WSL's): samples taken where interrupts were turned off, not where they came back on, and a bigger ring.

## What I learned

- The block check had been "on the path of every read and write" since entry 282, and it was most of TaajFS's own time. It took a host harness with a counter above the cache to see it: 4 checked reads per lookup, at 6 µs each.
- On TheTaaJ, a file system's code is now the small part of a small-file request. The request around it is the big part.

## Testing note

- `make smallfiles64-test`: the table, with `smallfiles64-test passed`. `QUICK=1 make smallfiles64-test` runs only the PC with 1000 files. It takes 10-30 minutes, with a Linux guest when the WSL kernel is there.
- `cd fileserver && cargo run --release --example smallfiles`: TaajFS's code alone on the host, with the blocks and flushes per file.
- On TheTaaJ, with `fsbench` on the disk: `with files fsbench small 100 1000`. It prints two `fsbench: small 100 B x 1000:` lines (the steps, and a request's floor) and `fsbench: TaajFS's code here, ...`.
- `cd taajfs && cargo test block_check`: 3 tests.
