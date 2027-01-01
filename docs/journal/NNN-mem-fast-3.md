# mem-fast-3: a file mapping's first read twice as fast (a run of pages in one MEMORY_SUPPLY), reclaim's livelock guard (refault distance), mprotect and munmap one walk a table - both now faster than Linux's

*Journal entry · TheJat-WSL, 2026-12-30. On `mem-fast-2` (46062140e; TheKernel 51ff9f5e).*
- *TheKernel:*
  - abi: `pager::SUPPLY_RUN`, `SUPPLY_THERE`, `RUN_PAGES_MAX`, `run_encode`/`run_decode`, and a test;
  - kernel64: ipc.rs, memory_object.rs, reclaim.rs, the new memory/workingset.rs, paging.rs (`rewrite_leaves`, `Leaf`), process.rs, selftest/system.rs;
  - scripts/heapswap-test.sh.
- *TheTaaJ:*
  - user/src/lib.rs (`memory_supply_run`, `memory_there`);
  - user/src/bin/common/serve.rs (`fill_pages` and READ_AHEAD only);
  - user/src/bin/heapswap.rs (`thrash`);
  - bench (taajbench.c, report.py, README.md: the row mem_file_first_touch).

*One system call op is new: MEMORY_SUPPLY's SUPPLY_RUN (5) and SUPPLY_THERE (6). A kernel before this one answers InvalidArgument to both, and the file service then gives pages one at a time, as before.*

## Why

Four items, in the order given:
1. fs-bulk-1's finding. A file mapping's first touch cost 11 to 27 us a page, because the file service gave each page of its read-ahead in a MEMORY_SUPPLY of its own (5 to 7 us each, 24 to 31 ms of 45 to 50). 484 to 1079 FILLs also asked again for pages already on their way.
2. batch1-hib-fix's Not done 1. When one program's own pages are the only ones reclaim can take, reclaim and that program swap the same pages hundreds of thousands of times. A general guard was wanted, along the lines of Linux's workingset refault detection.
3. smp64-test at 20 CPUs once said "CPU 19 ran nothing after it came back" on the crypto lane's loaded host.
4. mprotect_touched was twice Linux's: mprotect and munmap walked the tables from the root for each page.

## What changed

### 1. A run of pages in one MEMORY_SUPPLY (Linux: readahead fills many pages per I/O)

- **SUPPLY_RUN** (MEMORY_SUPPLY's op 5) gives up to RUN_PAGES_MAX (64) pages from `offset` on in one call.
  - Each page is placed exactly as an answer to a FILL (op 0) places it: `Paged::supply` became `place`, the same work without the wake, and `supply` calls it.
  - The run calls `make_room` once and wakes the waiters once, at the end.
  - It is copied in a page at a time (Bugs 1), so no allocation of the whole run is made.
  - It stops at the first page that cannot be copied or placed, and answers the pages handled (placed or there already) and how many were placed. If the first page fails, its refusal is the answer.
- **SUPPLY_THERE** (op 6) says whether a page has a frame.
- **The file service** (`fill_pages`):
  - It gives its read-ahead as one run.
  - A FILL for a page it gave already is skipped if the kernel says the page is there. Such a FILL is the toucher reaching a page while its run was being read.
  - It falls back to page by page on a kernel that has no SUPPLY_RUN.
  - READ_AHEAD is now 32 pages (128 KiB, Linux's VM_READAHEAD_PAGES), up from 16.
- Measured, the first of two mappings of a cached 16 MiB file (the new row mem_file_first_touch), ns a page:

  | | first mapping | pages asked for (of 4096) |
  |---|---|---|
  | before (16 pages, one call each) | 5026 | 1262 to 2551 |
  | 16 in one call | 2615 | |
  | 64 in one call (tried) | 1848 | 64 |
  | 32 in one call (this branch) | 2230 and 2508 (two runs) | 128 |
  | Linux | 16 to 23 | |

  The asked-for counts come from the file service's own line when the object is let go. The 1262 to 2551 FILLs for 256 runs were the asks made again. With the run in one call there are none: 128 FILLs for 128 runs.
- What is left: about 2 us a page is now the file service's read of 128 KiB from its cache. fs-bulk-1 measured that read at 7.6 to 10 ms for the file, and it is that lane's (fs-bulk-2), not this one's.

### 2. Reclaim's livelock guard (Linux: workingset refault distance)

kernel64::memory::workingset, host-tested:
- **Shadows.** Every page reclaim takes leaves a shadow: its key (object and page) and the count of pages taken so far. It goes in a fixed table of 1024 slots, found by hash; nothing is allocated.
- **Back soon means active.** When a toucher's page is given back to it (an Asked page placed), the pages taken in between are its refault distance. A page back within `soon` (1/64 of memory, at least 1 MiB) was in use: taking it freed nothing. It becomes active.
- **Active pages stay a while.** Reclaim does not take an active page until another 1/64 of memory has been taken elsewhere. After that it is an ordinary page again.
  - A second chance alone was tried first and was not enough. In the livelock the toucher's own faults drive the hand, which then comes by twice between two touches of a page. heapswap thrash thrashed just as before with it: 899231 stores, 12289 refaults seen, 487 us a page.
  - At most 1/32 of memory is active at once: each active page was taken within the last two such distances.
  - Cold pages of a program holding most of memory still go in turn (`clock::in_turn`).
- **No spinning when there is nothing to take.** A reclaim that took nothing, with nothing holding it up, does not run again in the same tick (`EMPTY_AT`). Memory short is then said by the toucher's wait (`stalled`, then memd), not by every system call sweeping the whole ring.
- **Said on the log:** `[memory] reclaim: N pages asked for again soon after they were taken - in use: each kept a while (mem-fast-3)`, at the first such page and every 4096 after.
- **The test: `heapswap thrash`**, a step of heapswap64-test.
  - A 1 MiB block of heap (a swap piece) is touched in rounds, with one system call each.
  - Meanwhile plain memory objects, counted against the program, hold the 192 MiB machine at the swap level. It tops them up a MiB at a time whenever pressure lifts, as hibernate's image held it. So this program's pages go in turn, as hibernate's did.
  - It passes if, in at least 90% of 3000 rounds, memory was short, the first rounds were slow (its pages were taken), and the rest cost at most 8 times a round before pressure (at least 2 us a page).
  - Results:
    - guard off: THRASHED; the step never ended, with 65567 stores by the boot's end (heapswap64-test "the steps did not all run");
    - guard on: 2 ns a page before, 1047 in the first rounds, 3 after them: "its pages kept".

### 3. smp64-test: CPU 19 back after offline

- **Not reproduced in 25 runs at 20 CPUs:**
  - 15 emulated (TCG, qemu-boot's default), under 0, 8 and 20 busy host loops;
  - 10 under KVM with 8 busy host loops.
- **The scheduler's side holds:**
  - `bring_online` asks the CPU to choose at once when work waits anywhere.
  - Each spinner's slice end requeues it and offers it to an idle CPU.
- **So it was the test's 200 ticks (2 s).** With 20 vCPUs on a loaded host, vCPU 19 can go unrun that long.
- **Fixed test-side:**
  - The wait is up to 1000 ticks. It ends as soon as the CPU runs a thread, so a passing run costs nothing more.
  - A failure now says how long it waited, whether the CPU was online, and which CPUs ran.

### 4. mprotect and munmap: one walk for a table's entries (Linux: a range walk per PTE table)

- **`PageTables::rewrite_leaves`** takes a range within one last-level table. It walks from the root once, then gives each present page (address, frame, flags) to a closure. The closure says what the entry becomes (`Leaf`): kept, emptied, or the same frame with new flags.
  - New flags are made into the entry as `map` makes them, no_global included.
  - Flags `map` would refuse (W^X, or past the machine's addresses) leave the entry empty, as the old unmap and refused map did.
  - None where a big page or no table holds the entry: the caller then goes page by page as before.
- **Used by:**
  - `retag` (mprotect);
  - `unmap_at` (munmap, and every undo through `unmap_range`);
  - munmap's read of a private mapping's own frames.
- Each takes at most RUN (64) pages a step.
- `in_chunks` counts pages, not steps, so a lock hold is still CHUNK (512) pages. A big page is still one step.
- Pages are forgotten after their entries are written (Bugs 2).
- Before, each page cost four walks from the root: next_present, translate, unmap and map.

## Measured

`make bench64 BENCH_ARGS="--what mem"` under the perf lock, KVM, 5 boots each side, medians.
- "Before" is mem-fast-2 as pushed (the row mem_file_first_touch from the same build with the file service's old `fill_pages`).
- "After" is this branch's final build.
- Linux is the same session's.

| Row | Before | After | Linux | After / Linux |
|---|---|---|---|---|
| mem_file_first_touch (ns a page) | 5026 | 2508 (2230 in an earlier run) | 24.5 | 102 |
| mem_file_touch (ns, the second mapping) | 253 | 253 | 14.3 | 17.7 |
| mprotect_touched (us) | 23.6 | 7.72 | 13.8 | 0.56 |
| munmap_touched (us) | 19.8 | 12.9 | 25.0 | 0.52 |
| mmap_munmap (us) | 1.01 | 1.14 | 0.82 | 1.38 |
| mmap_munmap_many (us) | 1.14 | 1.43 | 0.75 | 1.90 |
| mem_touch (ns) | 1120 | 1166 | 1089 | 1.07 |
| malloc_small (ns) | 5.97 | 7.00 | 3.63 | 1.93 |

- mprotect and munmap of a touched 1 MiB are now faster than Linux's: 0.56 and 0.52 times.
- The two mmap_munmap rows and malloc_small looked slower in that run; they run no code this branch changed (an untouched range's munmap finds no present page, `next_page`, and never reaches a table of entries; malloc is the library's alone). A quiet A/B settled it, below.

### A quiet A/B

mem-fast-2's and this branch's final bench images, alternated a boot each, 5 boots a side, 5 runs a boot, `bench/run.py --what mem` under the perf lock, KVM, the host's load under 0.6 throughout (the other lanes' boots paused). Medians of the 4 runs after each boot's first (20 a side), with min and max:

| Row | mem-fast-2 | mem-fast-3 | Change |
|---|---|---|---|
| mmap_munmap (us) | 0.999 (0.966-1.098) | 0.986 (0.970-1.048) | -1% |
| mmap_munmap_many (us) | 1.141 (1.108-1.241) | 1.187 (1.110-1.237) | +4%, the same range |
| munmap_touched (us) | 19.29 (18.70-20.38) | 11.66 (11.17-13.19) | -40% |
| mprotect_touched (us) | 22.57 (21.94-22.99) | 6.96 (6.32-8.24) | -69% |
| mem_touch (ns) | 1061 | 1064 | 0 |
| malloc_small (ns) | 5.94 | 5.97 | 0 |
| mem_file_touch (ns) | 208 | 204 | -2% |
| mem_file_first_touch (ns) | (no row) | 2228 (2068-2534) | |

- The bench's 13% and 25% for the mmap_munmap rows were the loaded host: on a quiet one they are -1% and +4%, inside each other's ranges (the minimums 1.108 and 1.110).
- The file service asked for exactly 128 pages of 4096 in each of mem-fast-3's boots, against 1308 to 2170 in mem-fast-2's.
- bench/run.py links its work directory's system.iso only when there is none: an A/B must use a work directory a boot (a first try in one directory ran mem-fast-2's image every time).

## Bugs

Found by the independent review, fixed here:
1. **SUPPLY_RUN copied the whole run in at once.**
   - The kernel heap was asked for up to 64 pages (128 KiB here, 2 MiB on 64 KiB pages), and a refusal answered OutOfMemory before any page was placed.
   - The FILL's page stayed Asked, and its toucher waited for an answer that never came: `wait_while_waited` has no time-out, and no new FILL is sent.
   - Now copied and placed a page at a time. OutOfMemory comes only from placing, which makes the page Refused or Missing and wakes its waiter, as before.
2. **munmap's undo path flushed before the clear.**
   - unmap_at's closure forgot each page before rewrite_leaves wrote the empty entry.
   - With in_chunks's batched Forget that was harmless. `unmap_range`'s `Forget::at_once` flushes at once, though, so a CPU's walk between the flush and the clear could keep a translation of a frame then given back.
   - The pages are now noted and forgotten after the run, in unmap_at and in retag alike. rewrite_leaves's doc says so.
3. **The active bound was in pages.** SOON_MIN of 256 pages was 16 MiB of 64 KiB pages, 1/12 of a 192 MiB machine. It is now 1 MiB of pages.
4. **SHADOWS was a plain SpinLock** taken by reclaim on one CPU and pagers' answers on others. A holder switched away at an interrupt left the others spinning. It is now an IrqLock, as PAGED is.
5. **A refault could be missed.** The shadow was written after the page went Missing, so a quick pager could place it first. It is now written before `end_eviction`.
6. **The thrash test could pass without testing.** It now also needs one of its first rounds to have been slow (some of its pages taken). The second review: the first rounds' average, which this checked at first, is under the limit when only the first few rounds pay; it is the slowest round now.
7. **A failed copy of a run's page (no kernel heap) left its asked page Asked** (the second review; a single answer has had the same gap since K88). It is now made Missing and its toucher woken to ask again, as a frame not had already does.
8. Smaller points: the dead `Counts`, docs still saying 16 pages of read-ahead, a big page counted as 512 of a chunk's budget, and the key's uniqueness stated too strongly.

The reviewer also compared `rewrite_leaves`'s entries with unmap plus map, raw, in all 14 formats and five flag sets each way. Every entry was the same.

## Not done

- **A page given once, then dropped (clean, by reclaim), is read back one page a FILL.** The file service's read-ahead stops at pages it gave once, and its `given` marks are never cleared. It was so before; a FILL for such a page now also costs a SUPPLY_THERE.
- **i686 PAE: a 64-bit entry is written as two 32-bit stores.** A walker on another CPU could see a torn entry in mid-change. The old clear-then-map wrote the same way, so this is not a regression. An atomic 64-bit store for wide entries on 32-bit x86 would close it.
- **The file mapping's first read is still 100 times Linux's.** The rest is the file service's read path (fs-bulk-2), and a fault a page where Linux maps the page cache's pages.

## Tests (only what ran)

- Host:
  - kernel64 lib: 1418 passed, among them workingset's 9, and paging's new `a_tables_entries_are_rewritten_in_one_walk` (X86_64, AArch64, PAE);
  - abi: `run_tests`;
  - the reviewer's 14-format comparison and fuzz of rewrite_leaves.
- Boots on the final build: the Testing note.
- heapswap thrash with the guard switched off (a temporary build): THRASHED, as said above.
- smp loops: 25 runs, as said above.
- Bench: the tables above (the run, and the quiet A/B).
- An independent review in two rounds: the bugs above, all fixed; the second round's kernel fixes checked correct.

## Testing note

This branch's final build, on TheJat-WSL, 2026-12-30, all passed:
- heapswap64-test (thrash: 3 ns a page before, the slowest first round 456604, 3 after: its pages kept), aarch64-heapswap-test (15, 2454520, 14);
- paged64-test, swap64-test (swapchecks 3955 and 3445 ticks on a quiet host, as mem-fast-2's 3903 and 3553);
- on the build before the second review's two small fixes (the thrash test's slowest round, a failed copy's page made Missing): aarch64-paged-test, imaged64-test, thread64-test, cxx64-test, libc-test, tlbstress64-test, pages64-test, dynpaged64-test, jit64-test, bigmem64-test, smp64-test, hibernate64-test. dynpaged64, jit64, bigmem64 and smp64 first failed while two makes of this tree ran at once (smp64: "starting the first process: Elf(NotElf)", the image rebuilt under the boot); run again one at a time, each passed.

For the full test: heapswap64-test's thrash step is the livelock guard - "THRASHED" or a step that never ends would be the livelock back. smp64-test at 20 CPUs on a loaded host: a failure now says how long CPU 19 was waited for. The bench's mem_file_first_touch, mprotect_touched and munmap_touched rows show the speed.
