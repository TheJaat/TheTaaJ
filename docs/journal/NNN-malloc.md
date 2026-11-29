# A faster malloc: size classes to 8 KiB, a cache per thread, and mistakes caught

*Journal entry #NNN · J88, covering J41 and J42 (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "A faster `malloc`: size classes and per-thread caches, a debug mode for double frees and overruns, host tests for the family".*

## What was there

`malloc` already kept blocks of 1 KiB or less apart from the heap: each size, in steps of 16, had 64 KiB pieces of its own. But every malloc and every free took one lock over all of them, and every block bigger than 1 KiB went to the heap, a first-fit list behind a lock of its own. On four threads at once the lock was the program: each malloc or free took ten times as long as on one thread.

## What it is now

- **Size classes up to 8 KiB.** After 1 KiB come four steps between each power of two: 1280, 1536, 1792, 2048, 2560 and so on to 8192. That's 76 classes, and a block above 1 KiB is at most a quarter bigger than asked for. The pieces stay 64 KiB, so a block's piece is still its address with the low bits cleared.
- **A cache per thread.** Each thread's record (`threads.rs`) has a short list of free blocks of each class: 16 KiB's worth, at least 4 blocks and at most 64. malloc takes from it, and free gives to it, with no lock. Only when the list is empty does malloc take the lock, and then it fetches half a list at once. Only when it is full does free give half back. A thread's cache goes back to the pieces when the thread ends (`pthread_exit`). A block freed by a thread that didn't make it goes into that thread's cache, and from there back to its own piece.
- **realloc within a class stays put.** A string or a vector grown a little at a time keeps its block, with no copy.
- **Mistakes caught (J41).** free reads the block's header before believing it:
  - A freed block has a mark in its header (`FREED`). Freeing it again ends the program with `malloc: free or realloc of a block already freed (the block at 0x…)` and SIGABRT, before the lists are spoiled.
  - A header that makes no sense (an alignment that isn't a power of two, or a size beyond any) is an address malloc never returned. It ends the program the same way.
  - This costs one comparison, so it is always on.
- **`TAAJ_MALLOC_CHECK=1` does more.** Every block gets 8 bytes after it holding a known value, mixed with its address. free (and realloc) end the program if they've changed: `malloc: something wrote past the end of a block`. New blocks are filled with 0xaa and freed ones with 0xdd, so a program that reads what it never wrote, or what it has freed, sees nonsense at once. The environment is read at the first malloc, and each block's header says whether it has a guard, so a block made before and freed after behaves the same either way.
- **Host tests (J42).** The classes, the pieces and the caches are now `heap::pieces`, pure logic over addresses like the heap itself, with seven tests in `heap`'s `cargo test`:
  - every size up to 8 KiB gets the smallest class that fits, and wastes a quarter at most;
  - the blocks of a piece are apart, whole and inside it;
  - a freed block is the next taken;
  - one block taken and freed a thousand times keeps one piece;
  - no memory gives null;
  - a cache fills by half and drains back;
  - two threads' caches share the pieces.
  
  libc's `memory.rs` keeps only the header, the lock and the checks.

## The numbers

`cmem bench [THREADS]` is new. Each thread has 1024 places, and 2 000 000 times picks one at random, freeing what is there or filling it. Of the sizes, 80 in 100 are 16 to 256 bytes, 15 are up to 4 KiB and 5 up to 16 KiB. Measured on x86_64 with 4 CPUs, under KVM:

| | 1 thread, 2 M rounds | 4 threads, 8 M rounds |
|---|---|---|
| Before | 34 ms | 2531 to 2821 ms |
| **Now** | **24 ms** | **227 to 232 ms** |
| Now, `TAAJ_MALLOC_CHECK=1` (under TCG) | | 796 ms against 670 |

With every size kept within 8 KiB, four threads take 100 ms. The other 130 ms is the 5 in 100 bigger blocks, which still go to the heap and its one lock.

## Checked

- **`heap`'s `cargo test`:** the seven new tests and the heap's own nine.
- **`cmem`:** 20 checks now, 5 of them new:
  - every size from 0 to 9093 bytes, written whole, apart and aligned;
  - realloc within a class stays put;
  - aligned_alloc on 64;
  - aligned_alloc refuses 3;
  - 1000 blocks made by one thread and freed by another.
  
  The same checks pass with the host's glibc. Run with `TAAJ_MALLOC_CHECK=1`, they pass as well.
- **`boot64-test` and `aarch64-keys-test`** type `cmem twice` and expect the double free to be caught and the program ended by SIGABRT.
- **`make libc-test`, `make unsafe-check`, and both conformance tests:** nothing that passed before fails.
- The full `make test64` is for the night.

## What it costs a program: 5 KiB, not 66

The first `boot64-test` failed: `"both" is not the two files, one after the other`. The command had written `both: the file system is full`. Every C program had grown by 66 KiB: chello from 92 KiB to 159 KiB. To read `TAAJ_MALLOC_CHECK`, malloc called `getenv`, which is in `unix.c`. C objects are not split per function, so the linker took the whole file and everything it calls: popen, the shell's pipelines, opendir, qsort. Thirteen programs at 66 KiB each was more than the 4 MiB test disk had spare.

Now the program's start (`lib.rs`), which already walks the environment in Rust to make `environ`, tells malloc (`memory::note_environment`). chello is 97.7 KiB: 5 KiB more than before. That is the cache in the main thread's record (1.2 KiB of data), the code above, and the write path that reports a mistake.

## Found by the night test

- **The test disk was still too small.** With every C program 5 KiB bigger, the tests that add more to the boot test's 4 MiB disk (`http64-test` and `aarch64-http-test` the web site's files, `kill64-test` a second disk) stopped at `put: no free blocks`. The disk is 8 MiB, as the test-disk-8m entry has it: 2048 blocks, and the AHCI, NVMe and USB tests (TheKernel) expect 16384 sectors.
- **`make coverage`: heap fell below its floor** (95.3%, floor 99): `pieces.rs` had code no test ran. Four tests more: `Default` for `Pieces` and `Cache`; the cache's bounds, 4 to 64 blocks (the largest class keeps 4, though 16 KiB is two of them); a piece emptied while another is in front of it on the list; a refill that stops at a full cache, giving back the block it took, or where memory ends. heap is at 99.6%.

## Not done

- **Blocks over 8 KiB are still the heap's,** O(n) and under one lock. A class for them would need bigger pieces, or a header that names the piece.
- **A double free is caught only if the block hasn't been handed out again.** One reused in between is live again, and nothing can tell.
- **An overrun is caught only with `TAAJ_MALLOC_CHECK=1`, and only at free:** not when it happens.

## Testing note

| Do | You should see |
|---|---|
| `cmem` | `memory: 20 checks, all passed` |
| `cmem twice` | `malloc: free or realloc of a block already freed (the block at 0x…)`, then `cmem was ended by signal 6 (SIGABRT)` |
| `with programs sh -c "TAAJ_MALLOC_CHECK=1 cmem past"` | `malloc: something wrote past the end of a block (…)`, and SIGABRT |
| `cmem past` (no check) | `cmem: wrote past a block, and nobody saw` |
| `cmem bench 4` | `bench: 4 threads, 8000000 rounds, …`: about 230 ms under KVM |

Automated: `heap`'s `cargo test` (in `make kernel64-test`), and `cmem` and `cmem twice` in `boot64-test` and `aarch64-keys-test` (all part of `make test64`).
