# k92-objects-1 (K92): the shared zero page for memory objects' unwritten pages, built

*Journal entry · MaK-WSL, 2026-12-24 (M6). On m6-1 (42959ce44, which holds k92-objects-design-1), TheKernel k92-objects-1 (9c5e7ca5) on m6-1's 1d317068. TheKernel: `kernel64/src/memory/paged.rs` (new, in the host-tested library: `Page`, `Pages`, `Entry`, `Touch`, `Fill`, `takes_out`), `kernel64/src/memory/mod.rs`, `kernel64/src/memory_object.rs` (`Paged` on `Pages`; `fill_zero` returns a `Fill`; `end_fill`), `kernel64/src/process.rs` (`paged_fault` takes `write`; `zero_page_out`; `take_out_paged`; the counters), `kernel64/scripts/heapswap-test.sh`. TheTaaJ: `user/src/bin/heapswap.rs` (`heapswap zero`). Built from TheJat-WSL's design, `1292-k92-objects-design-1.md`, with one change to it (Bugs, 1).*

## Why

Entry 273 gave reserved memory the shared zero page: a read of a page never written maps one read-only frame of zeros, uncharged. Memory objects never had it. Since k289-1 a heap with swap on is a ZERO paged object (K208), and a Fresh page of one got a frame of its own and a charge at its first touch, read or write. So with swap on, a heap read before it is written - a calloc'd table partly filled, a sparse array - cost a frame a page again. The design said how to give such reads the zero page. This builds it, with the design's held-back conditions met in the following ways:

- **"Until a boot counts read-first touches":** the kernel now counts them and says so (`[memory] K92: N reads of unwritten pages of memory objects shown the zero page, M first writes after one`, at the first and then every 65536th). The full test's logs give the count. The gain is not claimed before then.
- **"Until a two-process coherence test exists":** a host model that plays every order of the steps (Tests), and a boot step in `heapswap zero`. In that step, a second mapping is read first by another thread and must then see every word written through the first. It is one process with two mappings and two threads, not two processes (Not done).

## Design

As the design, with Filling added (Bugs, 1). `kernel64::memory::paged`'s comment is the full statement.

1. **A read of a Fresh page of a ZERO object maps the zero frame**, read-only and not OWNED, and the page stays Fresh. This is `Pages::touch` → `Touch::MapZero`, under the pages lock in `paged_fault`. Nothing is charged and no frame is taken. Unmap, discard and teardown already pass over the zero frame (it is not OWNED; `unmap_at` never frees it).
2. **The object's first write** is a write fault in a writable shared mapping, or the kernel's write into one (`user_pages` → `paged_fault(.., write)`). It goes through `fill_zero` in three steps:
   - **Step 1, under the lock:** Fresh → **Filling(frame)** (`Pages::begin_fill`). The frame is zeroed and charged first, as before.
   - **Step 2:** the object's mappings are looked at *after* step 1 (`Paged::mappings`). In each, the entry for the page is taken out if it names the zero frame and is not OWNED (`takes_out`). Each process's CPUs are told (`take_out_paged`, eviction's `unmap_paged` with another test).
   - **Step 3, under the lock:** Filling → Present (`end_fill`), and the waiters are woken.
   - While the page is Filling, nobody maps it. A toucher waits (`Page::waited`), and so do a discard and reclaim (reclaim takes only Present pages). Every zero entry was made while the page was Fresh, under the lock, by a mapping noted before it mapped anything (`mapped_at`), so the look in step 2 finds them all. `mappings_since` is not needed: eviction looks before its change, this looks after.
3. **Read-first or not.** If no zero entry was ever made for the object (`Pages::shown`, set with the first `MapZero`, under the lock), step 1 goes straight to Present and steps 2-3 are skipped. A heap written before it is read pays nothing for K92: no look at the mappings, no allocation.
4. **A private mapping (K201)** reads the zero page too. Its write is a copy of what it reads (`copy_on_write`, before `paged_fault`): a copy of zeros, its own (OWNED), charged to its process. Step 2 leaves OWNED entries. The object's page stays Fresh: a private write is not the object's (`writes` is false for it).
5. **Discard, reclaim and pagers are as the design said.** Discard leaves a Fresh page's zero entries; they are right. Reclaim never sees a Fresh page, so a page only read is never sent to swap. Only a ZERO object's Fresh pages take the zero page, so a pager's Missing page is asked for as before.
6. **Things that never hand out or write the zero frame:**
   - DMA and pinning refuse paged objects (device.rs, ipc.rs; unchanged).
   - `user_page` gives a writer only a WRITABLE entry; a zero entry goes to `fill`, which says NotOurs for an object mapping. So `copy_between` falls back to queueing, and `writable_now` says not now.
   - `debug_memory` refuses a write to a read-only, not-owned page in the mapping area.
   - `Drop` of an object frees only `Page::frame()`s, Present, Evicting or Filling, never a Fresh page's.
   - Resizing: paged objects have no resize.
7. **`Touch::Replace`, a guard.** A zero entry found for a Present page is replaced at that mapping's next write fault (every CPU told), rather than faulting for ever. The order above never leaves one; the host model counts them, and finds none.

## What changed

- `kernel/kernel64/src/memory/paged.rs` (new): the page states (Filling added) and the decisions above, with their host tests.
- `kernel/kernel64/src/memory_object.rs`: `Page` comes from the library; `Paged.pages` is a `Pages`; `supply` and `Drop` use `Page::frame()`; `fill_zero` returns a `Fill`; `end_fill`; `begin_discard`'s comment.
- `kernel/kernel64/src/process.rs`:
  - `paged_fault(.., write)`: the decision under the lock is `Pages::touch`. A write in a READ_ONLY mapping is NotOurs (Bugs, 2).
  - `zero_page_out`.
  - `unmap_paged` is now `take_out_paged` with a test.
  - `discard_paged` waits out Filling.
  - `fault_in_now` and `user_pages` pass `write`.
  - The two counters and their line.
- `kernel/kernel64/scripts/heapswap-test.sh`: the zero step's line.
- `user/src/bin/heapswap.rs`: `heapswap zero` measures reads and writes apart, and adds the second mapping read first by another thread.

## Bugs

1. **The design's order lost writes if an eviction came between the fill and the zero page's going.**
   - Evidence: by reading. The design made the page Present at step 1, then took the zero page out. Reclaim's clock takes any Present page (`begin_eviction`), so on another CPU it could do the following in step 2's window:
     - evict the page: its frame stored, the page Missing;
     - a toucher then brings it back from the pager and writes it.
   - A mapping that step 2 had not reached yet kept the zero page and read zeros with no fault, which is the silent loss the design named as its risk.
   - The host test `an_eviction_cannot_come_between_the_fill_and_the_zero_pages_going` plays that order. With the design's order as a mutant ("Present at once"), it and three other tests fail.
   - Cause: eviction's protocol was borrowed without its Evicting state. Nothing stopped the page from changing again while it was taken out of the mappings.
   - Fix: the Filling state. While it lasts nobody maps the page, reclaim does not take it, and a discard waits.
   - Proof: the host tests below, and the mutant.
2. **A write to a READ_ONLY mapping of a paged object faulted for ever.**
   - Evidence: by reading `paged_fault` on m6-1. For a page that was there, the look found an entry and said `Filled`, whatever the access. A write fault on a read-only entry (x86's `written`, AArch64's `NotAllowed`, RISC-V's store fault, LoongArch's PAGE_MODIFIED all call `fault_in`) ran the instruction again, faulted again, and so on: the program never stopped and was never told. It was there before this branch, for any paged object.
   - With K92 it would be met more often, since a read now leaves a read-only entry in a writable mapping too.
   - Cause: the access was never passed in.
   - Fix: `paged_fault` takes `write`, and a write where the mapping allows none (neither writable nor private) is NotOurs, the program's fault.
   - Proof: by reading. No host test: the check is in the kernel's glue, not the library. The boot has no step for it yet.

## Tests

Host, on this branch (TheKernel k92-objects-1), every command capped (`systemd-run --user --scope -p CPUQuota=100% -p IOWeight=10 -p MemoryMax=3G nice -n 19`, `-j 1`): a full test was running on this machine.

- `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu memory::paged`: **8 passed**. `memory::`: 41 passed. The model in `paged.rs`'s tests has:
  - one ZERO object, mappings that come and go (shared writable, read-only, private), frames, the maker's account and each mapping's copies, and the pager's copies;
  - driven only through the library's decisions, in the kernel's order: `paged_fault`, `fill_zero`'s three steps, `take_out_paged`, reclaim's and MEMORY_DISCARD's order;
  - after every step, these checks:
    - the zero page never written, never writable, never owned, and shown only for a Fresh or Filling page;
    - every mapping that is not a private copy reads what the object holds;
    - every frame counted once: the maker charged exactly the pages' frames, each mapping exactly its copies, and every frame taken held by someone.
- The tests:
  - **Uncharged reads.** A read of an untouched page maps the zero page and is not charged. The first write is charged one page.
  - **Coherence.** Four mappings (two writable, one read-only, one private) read every page first. One writes, and all four read the writes. Then the other way round after a discard.
  - **Write-first costs nothing.** An object written first never looks at its mappings (`Fill::Taken`).
  - **Bug 1's order:** reclaim, a new mapping's touch and a discard, all inside the fill's window.
  - **Discard and swap.** A page only read is never sent to the pager, and reads zeros after a discard.
  - **Private copies.** A private copy of the zero page is the process's own and stays when the object is written.
  - **The decisions one by one.**
  - **Random orders.** 64 seeds × 3000 steps of reads, writes, fills stopped after step 1 or 2 and ended later, evictions, discards, maps and unmaps. None replaced a zero entry (`Touch::Replace`).
- **Hand mutations of `memory/paged.rs`: 8 of 8 caught** (each compiled and run; the file restored after):
  - `takes_out` never true (the design's "only entries naming the zero frame", inverted): 4 tests fail.
  - The design's order, Present at once (`if shown && false`): 4 fail, among them the eviction test.
  - The zero page for the object's writes too: 5 fail.
  - `shown` never set: 5 fail.
  - A Filling page's frame not the object's (`Page::frame`): 3 fail, through the accounting checks.
  - Filling not waited: 2 fail.
  - `takes_out` taking private copies: 1 fails (`the_decisions`). In the model a private copy never names the zero frame, so the rule's OWNED half is proved only by the unit test.
  - `Touch::Replace` as Done: 1 fails (`the_decisions`). The guard is never reached in the model, as intended.
- **Not mutated: the kernel's glue in `process.rs`** (`zero_page_out` called, its look after step 1). It is not in the library. A mutant of it needs the boot (Testing note).
- `cd kernel/kernel64 && cargo build --release --target x86_64-unknown-none`: built, no warnings. `cargo check --release --target aarch64-unknown-none-softfloat`: no warnings. Both used an empty stand-in for the `wlan` program, which this tree's `user/target` lacked; the stand-in was removed after.
- Clippy, kernel64 for x86_64-unknown-none: 117 warnings before and after, none in the new code. `--lib --tests` on the host: none in `memory/paged.rs`.
- `user/`: `cargo check` and clippy of `heapswap`, for x86-64 (`RUSTC_BOOTSTRAP=1`, its JSON target) and `aarch64-unknown-none`: no warnings. The one `let_unit_value` in `zero()`, there before, is gone.
- `sh -n heapswap-test.sh`: OK. The new `has` pattern was matched against a sample line.
- **Not booted.**

## Not done

- **Two processes.** The boot's coherence step is one process with two mappings and two threads (other CPUs' TLBs, the same takedown code). The design's test 1 asked for two processes on 1, 2 and 4 CPUs, and a `receive` into the pages. `take_out_paged` is per (process, start), so a second process goes through the same code, but no boot shows it yet.
- **Isolation in a boot** (the design's test 2: a third process reading reserved memory never written after many rounds). The host model checks it after every step, but no boot does.
- **The kernel glue's mutants** (above): a boot with `zero_page_out` left out must fail heapswap's zero step on its last clause.
- **A debugger's write to a page only read** in a writable shared mapping is now refused (AccessDenied: a read-only, not-owned page in the mapping area). Before, the read had made the page Present and writable, and the write went in. A debugger could fill the page first, as the program's write would. Not done; rare.
- **`shown` is per object, not per page.** Once any page of an object was read first, every later first write of that object looks at its mappings: one `Vec` and one locked look per mapping. A per-page mark would need a second Fresh state through every match on Fresh. Left until the counter shows it matters.

## The goals

| Goal | Kept? How |
|---|---|
| Secure | The zero frame is mapped only read-only and not owned, and no kernel path writes it (6 above); the model checks after every step that it was never written or writable |
| Fast | A heap read before it is written costs no frame with swap on; a heap written first pays nothing for it (`shown`); the counter measures the reads |
| Reliable | A shared object stays coherent: the zero page leaves every mapping before the frame is shown, with no eviction or discard in between (Filling); bug 2's endless fault is gone |
| Small kernel | One state, one flag, the existing mapping list and takedown; the decisions in the library |

## Testing note

**Not booted.** For the full test:

1. `make heapswap64-test` and `make aarch64-heapswap-test`: pass, with `heapswap: zero: 256 pages touched, 0 asked of the pager, N counted when read first, M once written; 128 of 128 discarded given back; ZERO alone refused; every page zeros at its first touch, as written, and zeros again once discarded; a second mapping read first saw every write`, where N is 0-8 (page tables only) and M is 256-264. Both logs should also have the `[memory] K92: ...` line.
2. `make swap64-test` and `make aarch64-swap-test` (pagecheck, reclaim and the mapping list under pressure): pass as before.
3. `make test64` as usual. With swap on by default, every program's heap goes through this path, so the whole boot set exercises it. Each log's `[memory] K92:` lines give the count of reads shown the zero page: the measurement the design asked for.

Start: `make run64`.

| Type | You should see |
|---|---|
| `with programs heapswap zero` | the line in 1, ending `a second mapping read first saw every write` |

Automated: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu memory::paged`; `make heapswap64-test`.
