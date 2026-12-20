# fs's block cache grows with use, and gives memory back when the machine runs short (j115-9, J115)

*Design, TheJat-WSL, 2026-12-19. For J115 (small files as fast as Linux), from what fs-copy-1 measured. Point 3 revised before the first boot: memd's 50 ms grace means a once-a-second look, and halving, would be too slow.*

## What was measured

smallfiles64 on KVM, one CPU, 512 MB, µs per file read (on mak-1222 with smallfiles-test's `SIZES` and `COUNTS`):

| File size | 200 files | 1000 files |
|---|---|---|
| 4 KiB | 34 | 36 |
| 16000 B | 48 | 147 |
| 32 KiB | 107 | 411 |

At 1000 files a lookup costs 61 µs instead of 14 µs too: the directory's and inodes' blocks are let go along with the data.

The cause is fs's block cache. It is at most 16 MiB: a 32nd of fs's memory limit, here 3730 blocks (14.6 MiB). Each file takes its data blocks plus its inode's block, so 1000 files of 16000 B (5 blocks each, 20 MB) do not fit, and every read past the cache goes to the disk driver. Linux on the same machine keeps them all in its page cache, which grows into whatever memory is free and shrinks when something else needs it. That is the rule to copy.

## The design

1. **A higher ceiling, still costing only what is used.** `cache_blocks()` gives a quarter of fs's memory limit, from 1 MiB up to 1 GiB (was a 32nd, up to 16 MiB). The cache's arena is already reserved address space, whose pages get frames only when first written (block-arena-1). A ceiling that is never reached costs nothing.

2. **`Cache::shrink_to(blocks)` (taajfs/src/cache.rs).** It lets go of clean blocks until the cache holds at most `blocks`, in this order:
   - the data share's blocks read once (probation), oldest first;
   - then the data read again (protected);
   - then the metadata, oldest first.

   A block held to be written is never let go, as now. For each slot let go:
   - a hook given by the program returns its page (fs: `taaj::memory_discard`, MEMORY_DISCARD), so the frame goes back to the machine. On the host there is no hook, and the slot is only freed;
   - a discarded page is zero when next touched, so it is also wiped (as `Arena::wipe` does for an encrypted volume's plaintext).

   It returns how many were let go. While a limit is set below the arena's size, the cache takes no fresh slot past it: `set_limit`, cleared when there is room again.

3. **fs gives back at once when memory runs short (user/src/bin/common/serve.rs).** memd lets a program waiting for a page wait only GRACE (5 ticks, 50 ms) for memory to come back by itself before it ends one, and it never ends a service. So fs must not sit on clean blocks once the signal is ready, even when idle.
   - **The watcher:** the kernel's memory-pressure handle (K86) cannot be bound to a port, which takes only channels. A thread of fs waits on it (its own handle). When it is ready, the thread sends a byte on a channel bound to the port under PRESSURE, then rests 100 ms, since the signal stays ready until there is room. It costs nothing while memory is plentiful.
   - **On the wake:** every clean block past the floor (1 MiB) is let go at once, and the limit is held there. It is not halved step by step: the first cut must already be enough.
   - **The limit lifted:** while the cache is held down, the signal is looked at again every 64 batches of requests, or when idle at a deadline a second ahead. When memory is no longer short, the limit is lifted.
   - **Stores with no cache** (dev, proc, packages, and mnt's other disks for now) start no thread.

4. **The MAP budget unaffected.** `Maps::room_for` compares fs's whole memory use with a ceiling set at the start (32 MiB more than then). Block cache pages would use that up, and MAP would answer Busy. Its count leaves out the pages the block cache holds: `Store::cache_bytes()`, 0 for stores with no cache.

## What it does not change

- The order and safety of writes: nothing held to be written is let go, and flushes are untouched.
- Data share: still at most half of the cache, as cache-data-1 set.
- The kernel: no change (MEMORY_DISCARD and MEMORY_PRESSURE exist).

## Tests

- **taajfs host tests:**
  - shrink_to lets go of data before metadata and probation before protected, never a held write; afterwards the cache's invariants (`check`) hold and every block still read back is the device's;
  - the hook is called for exactly the slots let go;
  - a limit stops growth, and lifting it allows it again.
- **Mutations:** letting a held write go; letting metadata go before data; not calling the hook.
- **TheTaaJ:**
  - smallfiles64 with `COUNTS="200 1000"` and `SIZES="4096 16000 32768"`, before and after, alternating;
  - boot64, fstools, fsbench, cp-big and the encrypted volume's test (tfscrypt64), since the cache sits above `Sealed` there;
  - **under pressure:** memuser (K86's test program) fills memory while fs holds a big cache, and fs's memory must come back. If memuser does not already show that, a check is added to its test.
