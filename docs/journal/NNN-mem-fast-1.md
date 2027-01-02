# mem-fast-1: memory rows in the bench, fault-around, fewer shootdowns, malloc's fast path inlined, x86-64's own memcpy, memset and strlen

*Journal entry · TheJat-WSL, 2026-12-29. On `ipc-direct-1` (6eeabbb0b; TheKernel 99c27a0e), with main (662eef33e; TheKernel 96ce7222) merged in first, so the numbers are main's plus this. TheKernel: kernel64 (process.rs, memory/paged.rs). TheTaaJ: bench (taajbench.c, run.py, report.py, README.md), libc (c/mem.c, c/mem_test.c, src/memory.rs, a line of src/lib.rs's notes), heap (src/pieces.rs), the Makefile (libc64, the self-build spec), tools (selfbuild-libc.py, a comment in build-libc-so.sh). No IDL protocol or system call changed: idl/abi.lock is as it was.*

## Why

The user's order is to be faster than the other systems, taking the best of what they do. bench-1's table had only first touches for memory. So this step first adds rows for the rest of what programs do with memory, measures TheTaaJ against Linux, and then works on the gaps the rows show.

## The bench rows (taajbench.c `mem`)

New rows, on both systems (bench/README.md says each):
- `mem_touch_read`: mem_touch read instead of written (the zero page).
- `mem_file_touch`: a 16 MiB file, written, fsynced and read whole, mapped private read-only; a byte read in each page of the second of two mappings.
- `mmap_munmap`: 1 MiB anonymous, never touched.
- `munmap_touched`, `mprotect_touched`: 1 MiB all touched, a second thread spinning on the other CPU (its TLB to be told).
- `malloc_small`, `malloc_small_2t`, `malloc_mixed`.
- `memcpy_4k`, `memcpy_big`, `memset_big` (16 MiB), `strlen_4k`.

`taajbench mem DIR` takes a directory for the file row; `all` passes its own. `bench/run.py --what mem` runs only these rows (no desktop bench), so a memory change is measured in minutes.

The Linux side is the bench's: Alpine's kernel, and taajbench built by the host's `gcc -static`, so its C library is the host's glibc (tcache malloc, AVX2 string functions), not Alpine's musl.

## What changed

### 1. Fault-around (Linux's `do_fault_around`, `fault_around_bytes`)

A read fault that maps a page of a paged object's mapping (`paged_fault`) or of a program's file pages (`file_page_now`) now also maps the pages of the aligned 16-page (64 KiB) window around it that are already in memory:
- Only Present pages (`Pages::around`, host-tested): nothing is asked of a pager, no zero page is shown, nothing is charged.
- Each mapped as its own read's touch would map it: a tracked (FILE) object's clean page read-only, so its first write still faults and marks it; a private mapping's never writable; a file page runnable only if its segment is, the instruction caches told first.
- Under the same locks as the faulting page (mappings, tables, the object's pages), so eviction cannot take a frame between the look and the map, and `unmap_paged` and `Young::used` find these entries as any other.
- No page table is made for a neighbour (`NoNewTable`): an aligned window is inside the one table the faulting page was just mapped into.
- A write fault maps no neighbours.

### 2. mprotect without a shootdown when nothing is taken away (Linux's x86 `pte_flags_need_flush`)

`retag` reads each page's old flags. If no page lost anything (WRITABLE kept or gained, runnable, user and owned the same), the PC skips the shootdown. A CPU still holding the old read-only entry takes one write fault: the fault drops that entry (Intel SDM 4.10.4.1), and `fault_in_now` finds the page writable and says Filled. This is only on x86 and i686. AArch64 may keep an entry that faulted, so it still shoots down.

### 3. munmap of memory never touched: no shootdown

`unmap_memory_of` now uses `in_chunks`'s answer, which says whether any entry was taken out. If none was, nothing can be in any TLB, and the shootdown is skipped, along with its new PCID generation and its look at every CPU.

### 4. malloc's fast path inlined

libc is built for size (`opt-level = "s"`), and malloc(64) plus free made eight calls:
- `class_of`, the cache's `pop` and `push`, `header`, `release`, `allocate`;
- `without_handlers`, and its closure.

Now the cache path is inline: `#[inline(always)]` on those, and on heap::pieces' few. The slow paths are out of line (`refill`, `drain`, `allocate_big`, `release_big`). `without_handlers` is split into `handlers_wait` and `handlers_go` in memory.rs: the same steps, and the same signal deferral.

### 5. x86-64's own memcpy, memmove, memset and strlen (glibc's and the Linux kernel's ways)

Before this, libc.a's copies came from Rust's compiler_builtins:
- memcpy and memset were three `rep` string instructions whatever the length, so a 16-byte copy paid three start-ups;
- strlen went a byte at a time.

libc/c/mem.c, which was libc.so's word loops, now has on x86-64:
- **Up to 64 bytes:** overlapping loads, all made before any store. There is no loop, and memmove's overlaps are handled by the same code.
- **Longer:** 64 bytes a turn in SSE2 registers, or AVX2's where CPUID and XCR0 say the CPU has them and the kernel saves them. The last 64 bytes are loaded first and stored last.
- **From 2 KiB:** `rep movsb` and `rep stosb` where the CPU has ERMS, for regions that do not overlap.
- **From 4 MiB:** non-temporal stores to 64-byte-aligned lines, then `sfence`, for regions that do not overlap.
- **memmove** with the destination inside the source copies backwards, the first 64 bytes held in registers.
- **strlen** reads aligned blocks: 16 bytes, then 64 at a time with SSE2 (`pminub`), or 128 with AVX2 from a 128-byte boundary. A read never crosses into a page the string does not reach.

x86-64's libc.a gets mem.o (the Makefile's `LIBC_MEM_X86`, compiled `-fno-builtin`). The support library's six names are made local (`LIBC_RUST_PRIVATE_X86`), as the maths names already are, so the Rust half's own copies use mem.c's. The self-build's spec says the same (selfbuild-libc.py adds `-fno-builtin` for `mem`), so the self-build still matches the host's. The other CPUs, and i686 and ARMv7, which share `LIBC_C_X86`, keep what they had. mem_test.c now tests every way the host can run (`__taaj_mem_ways`, hidden):
- lengths around 64, 2048 and 4 MiB, memmove included;
- strlen at every start in a line, and to a page's end.

## Measured

TheJat-WSL, nested KVM, `bench/run.py --what mem` (quick image, 2 CPUs, 2 GiB, `-cpu host`), under the perf lock with no other QEMU in any counted step. Median of 5 runs in one boot after one not counted (min-max). "before" is ipc-direct-1 with main merged; "after" is this branch (the build that the tests below ran). Factor: for times, TheTaaJ's over Linux's; for GB/s, Linux's over TheTaaJ's. Above 1, TheTaaJ is slower.

| Measurement | Unit | before | after | Linux | after over Linux |
|---|---|---|---|---|---|
| anonymous first write of a 4 KiB page | ns | 1.21e+03 (1.14e+03-1.33e+03) | 1.08e+03 (1.06e+03-1.16e+03) | 996 (976-1.56e+03) | 1.08 |
| the same, read (zero page) | ns | 735 (646-873) | 641 (635-672) | 456 (430-539) | 1.40 |
| the same per 4 KiB, 256 MiB, big pages allowed | ns | 452 (429-1.01e+03) | 368 (326-931) | 406 (369-1.04e+03) | 0.91 |
| a cached 16 MiB file mapped private, first read of each page | ns | 258 (242-280) | 208 (197-228) | 24.2 (14.2-30.5) | 8.57 |
| mmap + munmap of 1 MiB, untouched | us | 4.61 (4.28-4.72) | 3.25 (3.2-3.26) | 1.07 (0.747-3.46) | 3.04 |
| munmap of 1 MiB touched, a second thread running | us | 22.4 (21.9-23.8) | 19 (18.7-20.8) | 34.4 (30.3-37.5) | 0.55 |
| mprotect of the same, each way | us | 25.8 (25.2-32.4) | 23.7 (21.9-27.5) | 21.1 (18.5-21.5) | 1.12 |
| malloc(64) + free | ns | 9.73 (8.49-13.6) | 6.73 (6.09-13) | 3.58 (2.77-6.55) | 1.88 |
| the same, two threads (each) | ns | 10.2 (9.01-11.8) | 6.4 (6.21-9.1) | 4.69 (3.07-6.11) | 1.36 |
| 2000 blocks of 16-1024 bytes, a block | ns | 22.5 (21.2-33.5) | 15.1 (13.7-15.2) | 35.3 (31.3-38) | 0.43 |
| memcpy of 4 KiB | GB/s | 195 (143-209) | 261 (248-268) | 251 (193-267) | 0.96 |
| memcpy of 16 MiB | GB/s | 15.6 (13.7-17) | 30.5 (28.2-34.2) | 24.6 (21.8-29.6) | 0.81 |
| memset of 16 MiB | GB/s | 43.8 (42.6-44.6) | 65.2 (60.8-68.6) | 58 (51.4-59.5) | 0.89 |
| strlen of 4095 bytes | ns | 76 (69.2-97.3) | 17.8 (17.3-19.1) | 21.9 (18.2-42.8) | 0.81 |

### Reading it

- **Beaten or matched now:** memcpy and memset of 16 MiB (non-temporal stores; glibc does the same past its threshold), memcpy of 4 KiB, strlen (4.3 times faster than before), big-page first touches, munmap of touched memory, and the mixed malloc rows (TheTaaJ's size classes against glibc's bins).
- **Closer:** a 4 KiB first write is within 10% of Linux's. mmap plus munmap went from 4.3 times Linux's to about 3.
- **Still behind:**
  - malloc(64) and free: see below.
  - The zero-page read fault (1.4 times).
  - mprotect: 23.7 against 25.8 us before, 1.12 times Linux's, within the noise. Most of its cost is the walk, not the shootdown: a look, an unmap and a map of each of 256 pages.
  - The file mapping's first reads: see Finding 1.

## Bugs

### Fixed here

- None in what was there before. The first review found that a page fault-around mapped was later touched as Done by `user_pages`, which did not mark it accessed (stack-night-5's protection against reclaim between the look and the copy). Done is now marked too.

### Finding 1 (files): a private mapping of a big file reads it again through FILLs every time

`mem_file_touch` is about 200 ns a page against Linux's 24. The 16 MiB file is mapped through the file service's MAP_PAGED (a clean paged object, J29 part 2). The object goes when its mapping does, so the second mapping starts with every page Missing. Each FILL brings 16 pages (serve.rs `READ_AHEAD`), about 3.3 us a FILL. Fault-around removed the 15 cheap faults after each FILL (about 20%). The FILL round trips remain. Linux answers from its page cache. Keeping the paged object (as mapcache keeps copies) or a bigger read-ahead is the files lane's decision. Neither is done here: fs-meta-1 owns those files.

### Finding 2 (memory): mmap plus munmap of untouched memory is still 3 times Linux's

Two system calls plus libc's list (mmap.c) cost 3.25 us against 1.07 (4.6 before; the skipped shootdown is most of the change). Region placement (`Regions::fit`) and removal are linear in the process's regions, and the reservation's `Protections` are allocated on the kernel heap. A profile (`profile`, K140) of an mmap loop is the next step. mmap.c is a libc file outside this lane's scope.

### Finding 3 (libc): malloc(64) and free, 1.9 times glibc

What is left on the path that glibc's tcache does not do:
- the signal-deferral counter, touched twice;
- the `TAAJ_MALLOC_CHECK` load;
- the header's checks (double free, a pointer never malloc's);
- the FREED mark.

Those checks catch real bugs (J41), so they stay.

## Tests (only what ran)

- Host:
  - kernel64 lib tests: 1402 passed, the new `fault_around_maps_only_pages_there_as_a_read_would_and_changes_nothing` among them;
  - heap: 30 passed;
  - mem-test under ASan and UBSan, every way: passed. The reviewer also ran an extra check: memmove from 4 MiB−1 to 4 MiB+130 bytes, overlapping and apart, and strlen ending at a page with an unreadable page after it. All passed.
- Boots, on the final build: thread64-test, paged64-test (mmap through a paged object, a program's file pages), bigmem64-test (shootdowns, mprotect), imaged64-test (clib static and dynamic: libc's own checks), swap64-test, heapswap64-test, jit64-test (mprotect to code), aarch64-paged-test (fault-around on AArch64): all passed. libc-test (mem-test included) passed.
- libc-build-host-test: the self-build's 377 files the same as libc64's and cprogs64's, byte for byte (mem.o among the 307 C objects).

## Testing note

To check the speed: `make bench64 BENCH_ARGS="--what mem"` (or run.py's `--what mem` against both systems) and read the memory rows; a static C program's memcpy, memset and strlen are mem.c's on x86-64 (`llvm-nm build/c/libc.a | grep ' T memcpy'` names mem.o). To check fault-around and the skipped shootdowns: paged64-test, bigmem64-test, jit64-test and swap64-test. Nothing on the screen changes.
