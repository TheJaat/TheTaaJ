# k208-zero-1 (K208, the kernel's half): a swap object's pages never stored are the kernel's zeros

*Journal entry · TheJat-WSL, 2026-12-22. On evict-race-1 (main 3eef8ec80 and the reclaim fix). TheKernel `k208-zero-1` on evict-race-1's 4778b48: abi, ipc.rs, memory_object.rs, process.rs, reclaim.rs, heapswap-test.sh. TheTaaJ: the allocator and heapswap. M5 item 3. MaK said yes to these files (MaK 497) and reviews the branch.*

## Why

K208 lets a program's heap be swapped: its heap made of swap objects whose pager is swapd (entry 1136, k208-1). Without the kernel's half, swapd answers every first touch of a heap page with zeros:
- a round trip through swapd for each new page: 27x the cost of reserved memory under KVM, 70x emulated (1136's table);
- every program's growth waits behind swapd's disk writes;
- a page freed by the heap keeps its frame: MEMORY_DISCARD took reserved memory only.

1136 wrote the kernel's half as `docs/design/k208-kernel.diff` (against TheKernel 7172015) and measured it. This entry puts it in TheKernel.

## What changed

- **`abi::pager::ZERO`** (MEMORY_PAGED's flag 2). Taken only with SWAP; alone it is refused (InvalidArgument).
- **memory_object.rs:**
  - a page state `Fresh`: a ZERO object's pages start Fresh, not Missing;
  - `fill_zero(n, account)`: a Fresh page made Present with a zeroed frame, charged to the object's maker. Over its limit: `ZeroRefused::OverLimit`; no frame: `NoFrame`;
  - `begin_discard`/`end_discard`: a page dropped for MEMORY_DISCARD. A Missing page (in swap) becomes Fresh at once: its copy is never asked for again.
- **process.rs:**
  - the fault of a Fresh page: reclaim first (`reclaim::make_room`, no lock held); while memory is still short (`reclaim::short`), a tick at a time, two seconds at most; then `fill_zero`. Over the limit, the program is ended "out of memory", as for reserved memory. With no frame, it waits as reserved memory does;
  - `discard_paged`: MEMORY_DISCARD in a writable mapping of a ZERO object. Each page there is taken out of every mapping, its frame freed and uncharged, the page Fresh again. It looks at the object's mappings again after each `begin_discard`, as an eviction does since evict-race-1 (`mappings_since`); the design diff took one look before its loop, the race evict-race-1 fixes.
- **reclaim.rs:** `short()`.
- **ipc.rs:** MEMORY_SUPPLY takes a Fresh page too.
- **TheTaaJ allocator.rs:** the heap asks for `abi::pager::SWAP | abi::pager::ZERO`; the `PAGER_ZERO` it wrote until now is gone. On a kernel that refuses ZERO it still falls back to SWAP alone (k208-1).
- **The check: `heapswap zero`** (new), with heapswap as its own pager:
  - ZERO alone must be refused;
  - a SWAP | ZERO object of 256 pages, every page read at its first touch: zeros, no FILL to the pager, 256 pages more counted against heapswap (up to 8 more for the page tables);
  - every page written, the first half discarded: exactly 128 pages given back, the discarded half zeros again, the rest as written, still no FILL.
  
  The pager thread answers any FILL with zeros, so a kernel without ZERO fails the check by its count, not by a hang. `heapswap-test.sh` runs it and checks its line.

## Bugs

1. **No check told ZERO from swapd's zeros.**
   - Evidence: every check of heapswap-test.sh passes without the kernel's half; swapd answers a first touch with zeros.
   - Fix: `heapswap zero`.
   - Proof: Tests (two mutants, each caught).
2. **The design's discard had evict-race-1's race.** Fixed as there (above).

## Tests

Boots by TheJat-WSL, 2026-12-22, one at a time:

- **heapswap64-test passed** on this branch (TheTaaJ d46ad99b6, TheKernel 272326e), 21:17-21:21. Its line: `heapswap: zero: 256 pages touched, 0 asked of the pager, 259 counted; 128 of 128 discarded given back; ZERO alone refused; every page zeros at its first touch, as written, and zeros again once discarded`.
- **aarch64-heapswap-test passed**, 20:59-21:02: the same line with 256 counted.
- **Before the rebase** (TheKernel 7a9c95b, the port without the test's step): heapswap64-test and swap64-test passed.
- **First touch of a heap page (heapswap touch 32, 8192 pages, x86_64 under KVM):**
  - reserved memory: 279-399 ns a page;
  - a swap object with ZERO: 1539-1546 ns a page;
  - through swapd, before this branch: 10.6-15.3 us (1136).
  
  So 7-10 times faster than through swapd, and still about 4 times reserved memory's cost. The rest is the paged fault's own path: the mapping looked up twice, `reclaim::make_room`, the object's lock.
- **malloc of 200000 blocks:** 3235-3298 ns a block, on swap pieces and on reserved memory alike.
- **Two mutants, each caught:**
  - **the fill** (TheKernel `k208-mut-fill` df24b5d: `if false && paged.zero ...`, a Fresh page asked of the pager): heapswap64-test FAILED. The kernel hung, "CPU 2 has had no timer interrupt for 10282 ms", in `paged_fault`. The loop asks for a page that is neither Missing nor Asked: `Paged::ask` returns Ok without asking, and the wait ends at once. The real code cannot reach that: only a ZERO object has Fresh pages, its fault zero-fills them, and MEMORY_DISCARD makes pages Fresh only in ZERO objects (`discard_paged`'s guard). Noted under Not done.
  - **the discard** (`k208-mut-discard` 40eeeab): heapswap64-test FAILED with `none (refused) of 128 discarded given back; ... 256 words WRONG`.
- Host, on d46ad99b6 (2026-12-23): servicefile's `cargo test --release`, `make idl-check`, `make libc-test` and lanes-check passed; `cargo check --release` of user/ on x86-64 and AArch64, and of the kernel on x86-64, with no warning. The kernel for AArch64 was compiled with no warning in this branch's AArch64 boot (k208z1a, aarch64-heapswap); its `cargo check` on the host needs the AArch64 programs built first. journal-check and ready-check passed with this entry in the branch.

## Not done

- **`paged_fault` spins if a page is Fresh in an object that is not ZERO** (the fill mutant's hang). Unreachable today (above), but nothing in the loop says so: a later change that made such a page would hang a CPU. A guard (a Fresh page in a non-ZERO object is a fault, NotOurs) belongs with the next change to that loop.

- **A supply refused at the toucher's limit still hangs the toucher** (a page coming back from swap; 1136's Not done). Before K208's default (M5 item 5).
- **The default switch**, "swap" for every program, swapd on a port: M5 item 5.
- **clang under TCG**: not measured (1136), with item 5.

## The goals

- **Performance:** a heap page's first touch is the kernel's, not a round trip through swapd.
- **Reliability:** a program over its limit is ended at the touch, as for reserved memory, not left waiting.
- **Security:** a discarded page is zeros at its next touch; a mapping made during a discard loses the page, as during an eviction.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `heapswap zero` | `heapswap: zero: 256 pages touched, 0 asked of the pager, N counted; 128 of 128 discarded given back; ZERO alone refused; every page zeros at its first touch, as written, and zeros again once discarded`, N from 256 to 264 |
| `heapswap touch 32` | `heapswap: touch (swap): 8192 pages, N ns a page; ...; every page as written`, N about 1500 under KVM (it was 10000-15000 through swapd) |
| `heapswap touch 32 reserve` | the same with N about 300-400 |

Automated: `make heapswap64-test`, `make aarch64-heapswap-test` (both in `make test64`).
