# ipc-fast-2: pipes between threads copied once, a read fault 16% faster, malloc and free with nothing called

*Journal entry · TheJat-WSL, 2026-12-30. On `mem-fast-3` (078792ff5; TheKernel b694989c).*
- *TheKernel:* kernel64: process.rs (`copy_between`, `fault_in_now`, `FoundMapping`, `fill_access`, `zero_page_read`, `fill`), paging.rs (`map_or_find`), signals.rs (`on_return_filled`), threads.rs (`fault_way_back_quiet`), debug.rs (`quiet_here`), ipc.rs (a comment), arch/x86_64/idt.rs and arch/aarch64/vectors.rs (one call each).
- *TheTaaJ:* libc/src/memory.rs (`malloc`, `free`); bench (taajbench.c: readspin, pingspin, latencyspin; run.py: `--what switch`).

*No system call changes.*

## Why

Three items, in the order given:
1. pipe_latency was 1.5 to 2 times Linux's.
2. The anonymous memory read fault (mem_touch_read) was 637 ns against Linux's 426 to 444.
3. malloc_small was 6 ns against Linux's 3.4.

## Measured first

### Where a read fault's time goes

A temporary build counted TSC cycles (3.07 GHz) at each step of a zero-page read fault:

| step | cycles |
|---|---|
| the process found, the write check | 51 |
| `file_fault` | 41 |
| the mappings lock | 67 |
| finding the mapping (three searches of the Regions tree) | 42 |
| the tables lock | 68 |
| `translate` | 68 |
| `fill` (a second walk to map the zero page) | 249 |
| the rest | 46 |
| `fault_in` in all | 709 (about 231 ns) |
| `signals::on_return` | 304 (about 99 ns) |

The rest of the 637 ns, about 300 ns, is the CPU's exception entry and exit and the assembly stub.

So the mappings lock costs about 22 ns of a fault. Linux takes the VMA without mmap_lock (per-VMA locks, RCU) so that faults on many CPUs do not contend. A fault on one CPU with no contention gains at most those 22 ns. A seqlock-validated lookup of the Regions tree, with every munmap and mprotect race it brings, is not worth it for that. It was not built. What a fault really spent was elsewhere: the way back (99 ns), the second walk, and two extra searches.

### Where a pipe's latency goes

- `taajbench latencyspin` (new) gives the distribution of pipe_latency's chunks:

  | | average | median | 90% | 99% |
  |---|---|---|---|---|
  | TheTaaJ | 17.6 to 18.4 us | 10.7 to 11.0 | 23.5 to 26.7 | 132 to 134 |
  | Linux | 13.7 to 14.9 | 7.0 to 7.2 | 18.9 to 21.6 | 95 to 156 |

  So the gap is about 4 us at the median; the tails are much the same.
- `trace -w` during it, the medians of a wake onto an idle CPU:
  - the writer's call to the IPI: 2.0 us;
  - the IPI taken on the halted CPU: 4.6 us (99%: 108 us);
  - into the scheduler: 0.1 us;
  - the thread chosen: 0.47 us;
  - the switch: 0.2 us;
  - back in the program: 2.06 us;
  - 9.6 us in all.
- **The finding:** `copy_between`, K62's single copy into a waiting receiver, refused two threads of one process. So every pipe between threads (pipe_latency, pipe_thread, pipe_compute) took the queued path: a kernel buffer allocated and charged, the bytes copied in, then copied out by the reader.

## What changed

### 1. A pipe between threads: one copy (K62's, now for one process too)

- `copy_between` now handles the case where sender and receiver are the same process.
  - It takes that process's mappings and tables locks once.
  - It resolves both ranges in the same tables, then copies as before.
  - Between two processes nothing changed: both processes' locks are taken in pid order.
- The guards are held in tuples, innermost first, so they are let go in reverse order (Bugs 1).
- `send_carrying` (a message with handles) still queues within one process. The handles would move within one table, and its two-table locking cannot take one lock twice.

### 2. A read fault: one search, one walk (Linux: one VMA lookup and one PTE walk)

- **One search:** `FoundMapping::at` searches the Regions tree once a fault. The result (paged, walked, reserved with its access, or other) goes to `fill` through `fill_access`. Before, the tree was searched three times: paged, walked, and `fill`'s protections. `user_page` searches once for itself.
- **One walk:** a read of memory never written maps the shared zero page (K92) with `PageTables::map_or_find`.
  - It is the same mapping and the same flags `fill` used.
  - If an entry is there already (another thread's fault), the translation that walk found is used as the usual path's `found`, and the tables are not walked again.
  - Code (ReadExecute), no access, and file pages go the usual way.

### 3. The way back from a fault: nothing to do, nothing done (Linux: exit_to_user_mode's work flags)

- After a filled fault, `signals::on_return` used to run every check itself:
  - the debugger's checkpoint, which clones the process `Arc` and takes the debug lock;
  - job control's stop;
  - the scheduling context's budget;
  - a kill;
  - a signal;
  - the debug registers.
- `on_return_filled` first asks `threads::fault_way_back_quiet`. With interrupts off, it looks once at:
  - `debug::quiet_here`: no process debugged, no step, no slot armed, nothing loaded in this CPU's debug registers;
  - `way_back_work`: a sync wake, a preemption asked, a scheduling context, a kill or an exec;
  - job control's stop;
  - a signal this thread may take.

  With none of these, it goes straight back. That is what the system call path already does (`way_back_work`, `quick_call`).
- What is asked after this look comes with an interrupt, whose own way back runs `on_return`. That was also so for anything asked after `on_return`'s own looks.

### 4. malloc and free: nothing called on the common path (musl's mallocng and glibc's tcache: a leaf fast path)

- `malloc` takes a small block from this thread's cache inline. It falls through to `allocate` for:
  - TAAJ_MALLOC_CHECK;
  - a big block;
  - a thread that is not the C library's;
  - an empty class (`refill_and_take`, cold).

  Delivering a signal that came while it was held off is a cold tail (`deliver_then`). The function now saves one register where it saved four.
- `free` takes the quick way only for a header word of exactly ALIGNMENT (16), with a size within bounds. That is never FREED and never a guarded block's. Everything else goes through `header` and `release` as before:
  - J41's double-free and bad-pointer checks;
  - the guard check;
  - a full cache (`drain_and_give`, cold).

  The quick way saves no register at all.
- Signals are held off around the cache exactly as in `take_small` and `give_small` (`handlers_wait`, `signals_go_noting_on`, `run_waiting`).

## Measured

The quiet A/B. The perf lock was held and the other lanes started no boots. Each round booted before then after, once each for `--what switch` and `--what mem`, two rounds, each boot with a fresh work dir. The values are medians of 10 runs. Linux is the baseline run of this branch's start (Alpine on the same machine).

| row | before (mem-fast-3) | after | change | Linux |
|---|---|---|---|---|
| mem_touch_read | 637 ns | 534 ns | -16% | 426 ns |
| mem_touch | 1065 ns | 967 ns | -9% | 978 ns |
| mem_touch_rate | 939020/s | 1034286/s | +10% | 1022842/s |
| malloc_small | 6.31 ns | 4.03 ns | -36% | 3.46 ns |
| malloc_small_2t | 6.13 ns | 4.07 ns | -34% | |
| malloc_mixed | 14.8 ns | 13.0 ns | -12% | |
| pipe_thread | 4.17 us | 3.31 us | -21% | 8.62 us |
| pipe_twowrite | 6.37 us | 5.97 us | -6% | 10.2 us |
| pipe_proc | 8.90 us | 8.66 us | -3% | 9.15 us |
| pipe_latency | 21.5 us | 19.9 us | -7% | 10.5 us |
| pipe_latency_slow | 120 us | 116 us | -3% | 80.9 us |
| pipe_compute | 53.6 us | 53.4 us | 0% | 52.2 us |
| yield | 57.8 ns | 57.6 ns | 0% | 102 ns |
| mmap_munmap, munmap_touched, mprotect_touched, memcpy, memset | | | -0% to +4% | |

The last row is within the runs' spread.

A probe boot of latencyspin on the after build: average 12.7 us, median 8.5, 90% 18.0, 99% 99. The before build gave a median of 11.0 and Linux 7.0.

## What is left: the wake from HLT

pipe_latency is still twice Linux's. Of the 9.6 us wake, 4.6 us is the IPI reaching a halted CPU. The host is nested (WSL2's Hyper-V under KVM), and each exit costs 3 to 5 us. A guest saves that only by not halting: poll for a while before HLT, with a polling flag the waker reads so it skips the IPI (Linux's TIF_POLLING_NRFLAG with cpuidle-haltpoll).
- k252-wake-1's halt polling is off here: it follows Linux's haltpoll rule, which needs the KVM dedicated hint. So Linux's haltpoll is likely off on this host too. Linux's lower median then comes from elsewhere, not yet traced: the waker's 2.0 us before the IPI and the woken thread's 2.06 us back in the program are the two other big steps.
- This lane did not trace Linux's side (perf or ftrace in the Alpine guest), so the cause is not proven.
- A next lane:
  - trace Linux's wake in the same guest;
  - try a bounded poll-before-halt with a polling flag, off on battery and in power-save, measuring its CPU cost;
  - cut the waker's 2 us (the channel's locks and `wake_all_placed`).

## Bugs

1. **The IrqLock guards in `copy_between` were let go in the order taken (the review's round 1).**
   - The first version moved the guards into tuples in the order taken, and a tuple drops its first field first.
   - So the outermost IrqLock, the one that restores interrupts, was let go first, while the tables lock was still held. A pending tick could then preempt the thread with a page-table spinlock held.
   - This was so for the cross-process path too, which the old code (plain locals) had right.
   - Fixed: the tuples hold the guards innermost first.
2. Smaller points from the same review, fixed:
   - a doc comment left on the wrong function;
   - a duplicate `allow`;
   - a fault with an entry already there walked the tables three times (now one).

## Not done

- The seqlock or per-VMA lookup of the Regions tree, for the reason above (22 ns, one CPU). The race stress test it would have needed (faults racing munmap and mprotect) was not written. tlbstress64-test, pages64-test, thread64-test and jit64-test ran on the changed fault path.
- The wake from HLT: the section above.

## Tests (only what ran)

- Host: kernel64 lib, 1418 passed; clippy, no new warnings.
- Boots on the final build: the Testing note.
- Bench: the A/B above.
- An independent review in two rounds: round 1 found Bugs 1 and the smaller points, all fixed; round 2 found nothing.

## Testing note

This branch's final build, on TheJat-WSL, 2026-12-30, one at a time, all passed:
- tlbstress64-test (TAAJ_ACCEL=kvm TAAJ_CPU=host), paged64-test, pages64-test, thread64-test, jit64-test, debug64-test, pipe64-test, ipcbench64-test, bigmem64-test, dynpaged64-test, swap64-test, heapswap64-test, smp64-test, libc-test, aarch64-thread-test, aarch64-paged-test;
- cmem by hand in a boot of the final image: `cmem` (memory: 23 checks, all passed) and `cmem twice` (malloc: free or realloc of a block already freed; SIGABRT): J41's check through free's quick way. test64 itself was not run: it builds LLVM with 12 jobs, more than this host's lanes allow; the full test runs it.

For the full test:
- debug64-test checks the fault's way back with a debugger attached;
- pipe64-test and ipcbench64-test check the one-copy path;
- test64's cmem step checks free's checks.
- The bench rows mem_touch_read, malloc_small and pipe_thread show the speed.
