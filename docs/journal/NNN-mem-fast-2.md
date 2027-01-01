# mem-fast-2: mmap and munmap faster than Linux's, the regions a tree, mmap.c's list indexed, dynamic programs' own memcpy

*Journal entry · TheJat-WSL, 2026-12-30. On `mem-fast-1` (42d8e1091; TheKernel f039d7c9). TheKernel: kernel64 (paging.rs, regions.rs, protections.rs, process.rs). TheTaaJ: bench (taajbench.c, report.py, README.md), libc (c/mmap.c, the new c/mmap_test.c, src/memory.rs, src/threads.rs, a check in programs/clib.c), tools/build-libc-so.sh, the Makefile (libc-test). No IDL protocol or system call changed: idl/abi.lock is as it was.*

## Why

mem-fast-1 left four gaps against Linux, and the order was to take them in turn:
- mmap + munmap of 1 MiB untouched: 3.25 us against 1.07, three times;
- dynamic programs still had the support library's memcpy family, not mem.c's;
- the first read of an untouched page: 641 ns against 456;
- malloc(64) and free: 1.9 times glibc's.

## What the profile said, and what it really was

`profile -s 8` (K140) over a new `taajbench mapspin SECONDS` (mmap and munmap of 1 MiB in a loop) put most samples in idle and in `IrqLockGuard<Threads>::drop`. Samples are taken when interrupts come back on, so time spent with interrupts off lands on the next lock to be let go, not where it was spent. The profile did not name the cost. The getpid floor was 34 ns, so the time was in the kernel's own work for the two calls.

Reading the munmap path found it. `PageTables::next_present` walked from the root again for every absent entry. A mapping that was never touched, placed in a 2 MiB stretch whose page table a neighbour had made, cost 256 four-level walks on munmap. That was most of the 3.25 us.

## What changed

### 1. next_present skips absent entries inside their table (paging.rs)

An absent entry moves the walk to the next entry of the same table. Only past the table's last entry (its index back to 0), or past `end`, does the walk start from the root again. The answers are the same for every format. At every level below the root, the index is exactly the address bits for that level, so index 0 is exactly the step out of the table. At the root, staying in the table is the same as starting again.

Host tests:
- random pages and big pages in a window of eight tables across a 1 GiB line, and random ranges over them, in ten formats (x86-64, LA57, AArch64, Sv39, Sv48, Sv57, PAE, LoongArch, s390x, Radix), against the page-by-page walk;
- an empty stretch of a present table is one answer.

Effect: mmap_munmap went from 3.25 us to 0.86 (Linux 0.76 in the same session).

### 2. Regions: a balanced tree with the biggest gap in each subtree (regions.rs, Linux's maple tree idea)

A new row, `mmap_munmap_many` (the same loop among 2000 other one-page mappings, read-only and writable in turn so that Linux does not merge them), was 4.48 us against Linux's 0.71 even with the walk fixed. The regions were a sorted Vec:
- searched from its start for room;
- shifted for each region put in or taken out.

Now the regions are an AVL tree stored in one Vec with u32 links. When a node is taken out, the last node moves into its place. Each node keeps two numbers:
- `gap`: the room below its region, from the previous region's guard (or the area's start);
- `most`: the largest gap in its subtree.

First fit skips any subtree with too little room, and any subtree wholly before where the search starts. One walk down (`around`) finds a start's region and its two neighbours. The answers (the addresses chosen, `find`, `remove`, `iter`'s order) are the old list's for every sequence.

Host tests:
- The old list is kept in the tests as `Old`. A differential test of random allocations, removals, bases and finds compares the two, and checks every rule of the tree at each step: sorted, apart with guards, balanced, each gap, most and height right. The allocations include odd sizes, alignments from a page to 8 MiB, sizes too big to fit, areas low in memory and areas ending a page below 2^64.
- The search looks at few nodes (counted under cfg(test)).
- The tree stays shallow when regions are put in rising and taken out falling.
- Hand mutants: 22 of 24 killed. The 2 survivors are equivalent: they move the "wholly before" boundary of the pruning by one, which changes how much is looked at, not any answer.
- The reviewer also ran 6000 rounds of 2000 steps of a fuzz against `Old`, with overflow checks on. Every answer matched.

### 3. Protections: short records in place (protections.rs)

A reservation's mprotect record (`changed`) is now a small vector holding 3 ranges in place, and a Vec only past that. That Vec is kept once it is made. `set` builds its list of what is kept the same way and sorts it in place (sort_unstable: no two ranges start at the same page). Before this, the first mprotect allocated the record from the kernel's general heap, and every mprotect allocated a temporary Vec as well, with the heap's lock held and interrupts off. Host tests:
- random changes against a page-by-page record: `at`, `uniform` and `any_in` give the same answers, and the record's rules hold, through the spill to a Vec;
- short records stay in place.

### 4. mmap.c's list indexed by start (libc)

munmap and mprotect walked `mappings` (about 120 bytes an entry) to find the one an address is in. Among 2000 mappings that walk was most of what was left of mmap_munmap_many.

Now an open-addressing index, at most half full, maps a start to its place in the list:
- deletion shifts later entries back into the hole, and the entry moved by the list's swap-remove is pointed to its new place;
- `index_room` grows the index before the list grows, so a failure there changes nothing;
- munmap and `find_locked` look up the start first. On a miss (an address inside a mapping) they walk the list as before, so a miss can only be slow, never wrong.

mmap_test.c tests this on the host, in the way the other host tests run:
- mmap.c is compiled with its names renamed by objcopy, and its kernel calls and lock are the test's own;
- addresses are made up, and given out again first-fit as the kernel does;
- thousands of private and shared anonymous mappings are made and unmapped in a random order, with whole unmaps, a page given back inside a mapping, unmaps of nothing, and `mprotect(PROT_EXEC)` finding shared mappings from their start or from inside;
- built with `TAAJ_MMAP_TEST`, a hook checks that every mapping is found at its own place and that nothing stale is left.

It runs in `make libc-test`. 10 hand mutants of the index, all killed.

Effect: mmap_munmap_many went from 2.29 us to 1.21.

### 5. Dynamic programs' memcpy, memmove, memset, memcmp, bcmp and strlen are mem.c's on x86-64 (build-libc-so.sh)

libc_nonshared.a now carries `mem_nonshared.o`, which is libc/c/mem.c compiled as follows:
- `-fPIC`, because build-cxx.sh links the same helpers into libc++.so and libunwind.so;
- `-fvisibility=hidden`, so nothing exports these names: a library loaded later still gets libc.so's;
- weak, as the support library's were, so a program or library with a memcpy of its own still links, and its own wins.

The support library's six copies are made local in that archive's copy, kept for its own calls. The script checks two things: each of the six is a weak hidden function in `mem_nonshared.o`, and it is the only global definition in the archive. Every program still has its own copy, as a static one does from libc.a since mem-fast-1. Nothing a program calls moves into libc.so. AArch64 is unchanged.

### 6. The fault path does one lock and one walk fewer (process.rs)

- `fault_in_now` now asks whether an address is a paged object's under the mappings lock it takes anyway. Before, `paged_fault` took the lock and looked for the mapping itself first. A paged object's fault still goes to `paged_fault`, with no lock held. If that returns None (the mapping was unmapped meanwhile), the fault takes the lock again and goes on as before.
- `fill` gets the translation its caller has just looked up under the same locks, and does not walk the tables again. Both callers pass it: `fault_in_now` with the page's address, `user_page` with the byte's. `fill` uses only the flags and the frame rounded down to a page, which are the same for both.

Effect: within noise. The zero-page read is 637 ns against Linux's 444 (Finding 1).

### 7. malloc and free read the thread's record once (memory.rs, threads.rs)

`take_small` and `give_small` read the thread pointer's record once, and pass it to `signals_wait_on`, `malloc_cache_of` and `signals_go_noting_on`. Before, each of the three read it again, because the compiler fences forbid merging the reads. The steps, the signal deferral and J41's checks are as they were. A thread that is not the C library's is no longer given the main thread's cache: see "Fixed here".

Effect: within noise (6.21 ns against 6.73; Finding 2).

### 8. Bench

- `taajbench mapspin SECONDS`: the mmap_munmap loop for SECONDS, for `profile`. It prints no result.
- The new row `mmap_munmap_many`, in report.py and bench/README.md.

## Measured

TheJat-WSL, nested KVM, `bench/run.py --what mem` (quick image, 2 CPUs, 2 GiB, `-cpu host`), under the perf lock, with no other QEMU in any counted step. Each figure is the median of 5 runs in one boot, after one run not counted (min-max in brackets).
- "before" is mem-fast-1's final build.
- "after" is this branch: the kernel and static libc that the tests below ran. The review's one fix (item 5's weak symbols) is in libc_nonshared.a, which taajbench, a static program, does not use; the journal's other later changes are tests.
- "Linux" was measured in the same session as "after". Linux's own numbers moved between sessions: mprotect_touched was 21.1 in mem-fast-1's session and 12.2 here; mem_file_touch 24.2 and 13.5.

The last column is TheTaaJ's time over Linux's (for GB/s, Linux's over TheTaaJ's). Above 1, TheTaaJ is slower.

| Measurement | Unit | before | after | Linux | after over Linux |
|---|---|---|---|---|---|
| anonymous first write of a 4 KiB page | ns | 1080 (1060-1160) | 1120 (1100-1140) | 961 (952-1030) | 1.16 |
| the same, read (zero page) | ns | 641 (635-672) | 637 (636-844) | 444 (406-588) | 1.44 |
| the same per 4 KiB, 256 MiB, big pages allowed | ns | 368 (326-931) | 396 (380-869) | 463 (367-685) | 0.85 |
| a cached 16 MiB file mapped private, first read of each page | ns | 208 (197-228) | 247 (205-295) | 13.5 (13.5-13.8) | 18.3 |
| **mmap + munmap of 1 MiB, untouched** | us | **3.25** (3.2-3.26) | **1.02** (1-1.59) | 0.748 (0.67-0.813) | 1.36 |
| **the same among 2000 other mappings** (new) | us | not measured | **1.21** (1.12-2.26) | 0.723 (0.713-0.742) | 1.68 |
| munmap of 1 MiB touched, a second thread running | us | 19 (18.7-20.8) | 20.8 (19.1-27.2) | 23.1 (22.7-24.1) | 0.90 |
| mprotect of the same, each way | us | 23.7 (21.9-27.5) | 24.2 (22.5-31.2) | 12.2 (11.9-13) | 1.98 |
| malloc(64) + free | ns | 6.73 (6.09-13) | 6.21 (5.97-8.17) | 3.39 (3.32-3.82) | 1.83 |
| the same, two threads at once | ns | 6.4 (6.21-9.1) | 6.8 (6.02-8.62) | 3.52 (3.33-3.6) | 1.93 |
| 2000 mixed blocks, then all freed | ns | 15.1 (13.7-15.2) | 15.1 (13.7-20.8) | 24.5 (23.8-26.2) | 0.62 |
| memcpy 4 KiB, in the cache | GB/s | 261 | 264 | 265 | 1.00 |
| memcpy 16 MiB | GB/s | 30.5 | 28.3 | 32.3 | 1.14 |
| memset 16 MiB | GB/s | 65.2 | 66.8 | 64.6 | 0.97 |
| strlen of 4095 bytes | ns | 17.8 | 19.9 | 18.2 | 1.09 |

Steps measured in between, in the same way:
- **mmap_munmap:** with the walk fixed alone, 0.86 us against Linux's 0.76 in that session (0.90 and 0.76 in the next).
- **mmap_munmap_many:**
  - 4.48 us with the walk fixed and the regions still a list;
  - 2.29 us with the tree and the inline Protections;
  - 1.21 us with mmap.c's index as well.

Rows not touched here (first touches, the file row, the string rows) moved within this session's noise: other lanes' builds were running on the host.

## Bugs

### Fixed here

- The review of this branch found one: `mem_nonshared.o`'s six functions were strong. A dynamic program or library that defined its own memcpy and called strlen would then have failed to link with "duplicate symbol"; before, the support library's weak copy simply lost. They are made weak now (`--weaken-symbol`), and the script checks for it. Checked by linking such a program, with its own memcpy and a call of strlen, against the new libc_nonshared.a and libc.so.
- **malloc on a thread that is not the C library's used the main thread's cache, unlocked.**
  - **What it was:** such a thread is a taaj-crate thread (`taaj::thread::spawn_with`); its thread pointer names no record, so `current_or_null` is null. `current()` gave it MAIN's record, so its small mallocs and frees went through MAIN's per-thread cache with plain stores, while the main thread (or a second such thread) used the same cache. That is heap corruption.
  - **The test showed it:** clib's new `foreign_mallocs` has two such threads and the main thread malloc and free 200000 times each at once, each block filled with its thread's mark and checked before it is freed (`__taaj_test_foreign_malloc`). On the old code, dclib was killed by a page fault inside it ("user read at 0x94"). Fixed, it passes.
  - **No program reached it, and why:**
    - Inside a C-library program, the only thread of that kind is posix_spawn's forwarding thread (spawn.rs `forwarded`). It allocates only through Rust's allocator, the taaj crate's locked heap (user/src/allocator.rs), never through malloc.
    - pthread_create, C11 `thrd_create` (threads.c) and timers' SIGEV_THREAD thread (timers.rs) all make C-library threads.
    - Rust's std on TheTaaJ is a unix target, and std::thread uses pthread_create.
    - The Rust crates linked into C programs (taajui, image, ttf, tls, crypto) start no taaj-crate threads outside their host tests.
    - The taaj crate's own threaded parts (`pool`, `speaker`, the Wi-Fi and Bluetooth keepers) are used by its own services, which have no libc.
  - **The fix:** `take_small` and `give_small` send a thread with no record to the pieces themselves, under their lock (`take_foreign` and `give_foreign`, cold and out of line). Nothing is counted for it, as before: such a thread has no slot in signal.c's table, so no handler runs on it. `malloc_cache_of` no longer turns null into MAIN, and has a debug assertion that it is never given null. The fast path for a C-library thread is the same apart from one test of a register it already had.
  - **errno too (the third review):** `__errno_location` still turned null into MAIN, so a malloc failing on such a thread set the main thread's errno, and posix_memalign, which reads errno and writes it back on every call, could undo a value the main thread had just set (Rust std's allocator uses posix_memalign for over-aligned layouts). Such threads now share one errno of their own (`FOREIGN_ERRNO`). `init` gives the main thread its record before anything runs, so the main thread never uses it. The test's marks are now unique to each thread too: the old formula gave thread 2 some of the main thread's marks.
- None in what was there before, besides the one above.

### Noted, not changed

- `next_present` with an `end` past the lower half (2^47 on x86-64) wraps round to the root's first entry, as it always did: callers pass a region's end, so it is never reached. The new test stops at the lower half's end.
- Other uses of `current()` on such a thread (errno, signal masks) still name MAIN's record. Only its mallocs were in question here; it calls nothing else of the C library today.

### Finding 1 (memory): the zero-page read fault is still 1.44 times Linux's

Reading an untouched page already maps the shared zero page read-only, as Linux does. What is left is the fault path's own work:
- the exception's way in and out;
- `current()`'s Arc;
- the file-pages look;
- the mappings and tables locks (each IrqLock turns interrupts off and on);
- the find, the map and `on_return`'s checks.

Taking out one lock with a find, and one walk (item 6), made no difference that could be measured. Linux does the same work with no mappings lock (its VMA lookup is RCU) and no page-table lock until the PTE. The next step there would be a per-CPU lockless lookup of the region; that is not cheap, so it is not done here.

### Finding 2 (libc): malloc(64) and free, still 1.8 times glibc's

The fast paths are already short: about 45 instructions for malloc, 60 for free, against tcache's 20. What makes up the difference:
- J41's header checks;
- the FREED mark;
- the guard check's flag;
- the signal-deferral count;
- four callee-saved registers pushed, because the out-of-line refill and run_waiting calls sit in the same function.

Making the fast path a leaf, with the slow path in a function of its own, could save the pushes. Nothing else can go without losing J41's checks or the deferral.

### Finding 3 (memory): mprotect of 1 MiB touched, 2 times Linux's this session

In this session Linux's mprotect_touched was 12.2 us (21.1 in mem-fast-1's). TheTaaJ retags 256 pages one walk at a time (`in_chunks`: `next_present`, then the page's own walk), where Linux walks each PTE table once. Walking a table once (a range walk) would help both munmap and mprotect.

### Finding 4 (files): the file row is still 18 times Linux's

As mem-fast-1's Finding 1 said, this is the files lane's (serve.rs was left alone).

## Tests (only what ran)

- Host:
  - kernel64 lib tests: 1409 passed (new: paging's two, regions' four, protections' two);
  - `make libc-test`, mmap-test included: passed;
  - hand mutants: 22 of 24 killed for regions.rs (the 2 survivors equivalent, see above), and 10 of 10 for mmap.c's index;
  - the reviewer's regions fuzz against `Old`: matched.
- Boots, on the build with the first review's fix (before the malloc fix):
  - thread64-test, paged64-test, bigmem64-test, swap64-test, heapswap64-test, jit64-test (mprotect to code);
  - imaged64-test (clib static and dynamic), dynpaged64-test;
  - tlbstress64-test, pages64-test, aarch64-paged-test;
  - cxx64-test (libc++.so and libunwind.so linked with the new helpers).

  All passed. dynpaged64-test's first run stopped in its build: two lanes' makes rebuilt build/iso64 at once (mmd's "Error 1", not a test failure). Run again alone, it passed.
- libc-build-host-test (the self-build byte for byte): passed.
- After the malloc fix (the final build):
  - imaged64-test with clib's new `foreign_mallocs`: passed (on the code before the fix, the same test killed dclib, as "Fixed here" says);
  - thread64-test, jit64-test, cxx64-test, libc-test: passed;
  - std64-test (a Rust std program's threads through pthread_create; std's libraries late-loaded): passed.
- A third independent review, of the malloc fix: correct (pieces taking any block back, the piece's release, the lock order, the fast path read in the disassembly); errno and the test's marks, fixed as said in "Fixed here", then imaged64-test, thread64-test and libc-test again: passed.
- A second independent review of the whole branch, after the first review's fix: no bugs. Its one small point, taajbench dividing by the whole round count when an mmap failed partway through `mmap_munmap_many`, is fixed: the row is then not given.
- Not run: rustc64-test. This tree has no stage-2 rustc for TheTaaJ, and building one takes hours and many GB of disk.

## Testing note

To check the speed: `make bench64 BENCH_ARGS="--what mem"` (or run.py's `--what mem` against both systems) and read `mmap_munmap` and the new `mmap_munmap_many`. To check the pieces: the kernel64 lib tests (regions, protections, paging) and `make libc-test` (mmap-test). A dynamic program's memcpy is mem.c's on x86-64: `llvm-nm -A build/c/libc_nonshared.a | grep ' W memcpy'` names mem_nonshared.o. Boots: paged64-test, bigmem64-test, imaged64-test (clib's `foreign_mallocs` among its checks), dynpaged64-test and cxx64-test. Nothing on the screen changes.
