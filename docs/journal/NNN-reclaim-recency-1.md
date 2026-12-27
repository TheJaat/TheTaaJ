# reclaim-recency-1: reclaim keeps a page that was used since its clock's hand last came by - one hand round all paged objects, the accessed bits read and cleared in every mapping, one shootdown per process and turn of the hand; NAMES_AT_HEAPS still off

*Journal entry · TheJat-WSL, 2026-12-27. On stack-night-3 (767bf285d; TheKernel 6149e92d). init-watchdog-1's "Not done": reclaim with recency, so that the services' heaps may be swapped again (`taaj::NAMES_AT_HEAPS`). TheKernel: `kernel64/src/memory/clock.rs` (new), `kernel64/src/memory/mod.rs`, `kernel64/src/reclaim.rs`, `kernel64/src/process.rs` (`Young`, `accessed_in`, `maps_paged_at`), `kernel64/src/paging.rs` (`Format::accessed_bit`, `take_accessed`, `mark_accessed`), `kernel64/src/arch/aarch64/vectors.rs`, `kernel64/src/arch/riscv64/traps.rs`. TheTaaJ: `user/src/lib.rs` (`NAMES_AT_HEAPS`'s comment only).*

## Before starting

- **Rows:** K89 (pages given back under pressure) is done (entry 307, memory-8). No row names recency in reclaim; init-watchdog-1's "Not done" is where it is asked for.
- **Journals read:**
  - init-watchdog-1: the thrash (services' heaps taken again a moment after each use), NAMES_AT_HEAPS turned off, and a global clock without recency tried and taken out (26878 ticks, "within the runs' spread");
  - k286-2: every service not marked `swap no` has its heap swapped;
  - 1244-evict-race-1 (mappings looked at again after `begin_eviction`), 1327-swap-stall-1 (the channel looked at before a page is taken).
- **Branches:** none other touches reclaim.rs. process.rs's fill path and the pager (k88-restart-1, j29-paged-2) and the ARMv7 code (k175-armv7-1) are other lanes': this branch only adds functions to process.rs and moves one match into `maps_paged_at`, and leaves arch/arm alone.

## Why

Reclaim took each paged object's pages from its own hand, beginning every reclaim at the oldest object: the services' heaps, made at boot. A page a service had just used went again a moment later, its next request waited for swapd, and init's watchdog found the service silent (init-watchdog-1). That branch turned NAMES_AT_HEAPS off: the services' heaps are not swapped at all.

## Design

**1. A clock** (`kernel64::memory::clock`, in the library so that it is host-tested):
- The paged objects form one ring, in the order they were made. One hand goes round it, from where the last reclaim stopped; each object keeps its own hand (`Paged::hand`) for where in it the hand is.
- At each page reclaim reads and clears the page's accessed bits: used since the hand last came by, it is kept for another turn (its second chance); not used, it is taken.
- A sweep goes at most once round the whole ring (its budget, the pages counted at its start, and the objects: each once, and the first again up to its hand), so a reclaim with every page in use ends; the next one takes the pages not used again.
- Clean pages and swap pages have a hand each (`CLEAN`, `SWAP` in reclaim.rs): each kind is its own pass, as before. The hand remembers its object by address and, if that object died meanwhile, by its place in the list.
- **A pager's full channel** (`Found::Full`): the page is left for the next round, the object for the rest of this sweep, and the hand goes on to the next object. The first version stopped the whole sweep there; the review found that any program may make a swap object on a channel it never reads (`memory_paged`), and every other object's swap pages would then have waited for it.

**2. A program holding most of memory goes in turn** (`clock::in_turn`: more than a quarter of the machine's frames): its pages get no second chance. swapcheck writes 160 MiB on a 192 MiB machine and reads it back in order; a second chance for its pages only costs a look, a clear and a shootdown more, and makes the turn slower for the services' pages. Measured with the services' heaps in swap: swapcheck 160 took 7217 and 11841 ticks with this, 8837 without.

**3. The accessed bits** (`process::Young`, `paging::PageTables::take_accessed`):
- A page shared by several processes was used if any of them used it: every mapping's bit is read and cleared. A mapping that no longer maps the page there (gone, a private copy, `OWNED`) says nothing.
- Locks: each process's mappings, then its tables - the order `unmap_paged` takes them in - and no other. No new lock order.
- The bits are cleared atomically (`Table::update_bits`), since a CPU may set A or D at any moment.
- Every CPU must forget a cleared entry before the next look at that page relies on it. Between two looks at a page the hand goes once round, so it passes the end of the list once (`Ring::round`): the cleared pages are kept per process (`Young`, kept in `At` between reclaims, holding each process weakly) and forgotten there - one shootdown per process and turn of the hand (`Forget`'s batching on AArch64, `tlb::shootdown` elsewhere), not one per page or per reclaim, which runs after every system call while memory is short. A start past the end of a list that lost objects counts as passing it. Until the shootdown a page can only look unused when it was used (taken a turn early), never the other way round.

**4. Per architecture** (`paging::Format::accessed_bit`):
- **x86-64:** the A bit; the CPU sets it.
- **AArch64:** the access flag. The CPUs QEMU's `cortex-a72` gives set it in no hardware (no FEAT_HAFDBS), so a use of a page whose flag reclaim cleared is an access flag fault: `process::accessed_in` sets it again and the instruction runs again (vectors.rs). If another CPU set it first, the fault goes on as a page not there, and `fault_in` finds the page present.
- **RISC-V (Sv39/48/57, Sv32):** the A bit. A hart with Svadu sets it; one without faults, and `accessed_in` sets it, before the spurious-fault judge (rv-fill-fence-1), which would otherwise take the fault for a stale translation.
- **ARMv7 (LPAE), and the ports whose TLB the kernel fills (LoongArch, MIPS, SPARC, s390x, POWER radix):** no bit read. No page counts as used, and pages go in turn as they did before - with the one hand round the ring.

**5. NAMES_AT_HEAPS stays off.** With it on, swap64-test still fails (see Measured): during the second swapcheck, the services that had been idle through the first had their heaps in swap, and their page-ins waited behind swapcheck's STOREs to swapd for minutes - term among them, so the shell read no keys. Their pages were not taken while in use; they were taken because nothing used them for minutes. That is not a question of which page reclaim takes.

## What changed

- TheKernel `kernel64/src/memory/clock.rs` (new): `sweep`, `Ring`, `Found`, `Swept`, `in_turn`, and 14 host tests (a simulation of objects and accessed bits).
- TheKernel `kernel64/src/reclaim.rs`: `reclaim` sweeps with the clock; `At` (`CLEAN`, `SWAP`); `Hand` (the ring as reclaim sees it); `take_pages` gone, its eviction steps in `Hand::look`.
- TheKernel `kernel64/src/process.rs`: `Young`, `accessed_in`, `maps_paged_at` (out of `take_out_paged`).
- TheKernel `kernel64/src/paging.rs`: `Format::accessed_bit`, `Format::is_user_leaf`, `Table::update_bits`, `PageTables::last_level`, `take_accessed`, `mark_accessed`, and two tests over eight formats.
- TheKernel `kernel64/src/arch/aarch64/vectors.rs`, `kernel64/src/arch/riscv64/traps.rs`: the access fault set right.
- TheTaaJ `user/src/lib.rs`: why NAMES_AT_HEAPS is still off.

## Bugs

1. **The services' pages were taken a moment after each use** (init-watchdog-1's thrash): reclaim began at the oldest object every time, and read no accessed bit. Fixed: the clock.
2. **The first version stopped the sweep at a full channel** (found by the review): one program's swap object on a channel it never reads could hold up every other object's swap pages. Fixed: only that object is left for the sweep.
3. **A test of the sequential reader was wrong:** it expected pages in turn to serve a program reading more than memory in order. In the simulation, as in LRU, they do not (a cyclic scan longer than memory misses every time). Taken out; the in-turn rule is kept for its cost, which the boots measured, not for a hit rate.
4. **A hand mutant that counted a used page as taken survived**, because the match's first arm caught `Used` already (an equivalent mutant). Rewritten, it is killed. **One that started past the ring's end at its last object survived**: a test of a start that wraps round was added.
5. **Going on past a full channel, the sweep went round the small objects again and again** (found by the next swap64 boot: swapcheck 160 in 16124 ticks, and the second not read back). An object left for the sweep took its pages out of the count, while the budget still counted them: the hand went round the shell's heap until the big object's pages were made up, taking every page of it - and with no other object, it would have gone round for ever, RUNNING held. Fixed: each object comes once in a sweep (and the first again, up to its hand), whatever the budget; two tests, one killed by taking that out.

## Tests

- **Host:** `cargo test --release --lib` of kernel64: 1375 passed (memory::clock 14, paging's accessed-bit tests 2). Twice, under load, `waitnote::tests::a_reader_never_sees_a_note_whose_objects_are_gone` failed; it passed three times alone, and waitnote.rs is not changed here.
- **Hand mutants** (15, all killed): clock.rs - a used page counted as taken; the hand not kept where the sweep stopped; no budget; the hand left at a refused page; the sweep going on inside a refused object; in_turn at half of memory; a start not taken round the ring; no limit of one visit per object; no `round` at the ring's end; none for a start past it. paging.rs - `take_accessed` never clearing; always saying used; `mark_accessed` setting nothing; x86's bit wrong; the atomic clear keeping the bit.
- **Not killed by any test:** "always take" (`Young::used` skipped) and "no shootdown" (`Young::forget` empty) in the kernel-only code. Neither is a correctness bug - a page whose bit was missed is only taken too early, and an evicted page is always unmapped and flushed by `unmap_paged` - so only a timing would show them.
- **Builds:** x86_64, AArch64 and riscv64, no warnings. ARMv7 not built (its user programs are not built in this tree).
- **Boots:** in the Testing note.

## Measured

swap64-test and aarch64-swap-test, `MEMORY=192M`, one run at a time under the measurement lock, the same disk and user build for each pair, base and branch taken in turn. swapcheck 160's read back, in ticks.

**x86-64 under KVM, the services' heaps not in swap (as on main):**

| Kernel | First swapcheck | Second | Result |
|---|---|---|---|
| stack-night-3 | 6732, 5804, 4225, 4212, 3262 | 4386, 4669, 3516, 3287, 3113 | passed, five times |
| this branch | 3381, 4218 | 3277, 3309 | passed, twice |
| earlier versions of it (sweep stopping at a full channel; flushed after each sweep) | 4054; 5221, 4037, 4047 | 5790; 3776, 3429, 3142 | passed, four times |

No change beyond the runs' spread.

**x86-64 under KVM, the services' heaps in swap (NAMES_AT_HEAPS on), the version whose sweep stopped at a full channel:**

| Kernel | First swapcheck | Result |
|---|---|---|
| stack-night-3 | 24506, 40699 | failed (986 s, 859 s): 190 and 142 "slow to answer", one service stopped |
| clock, every page a second chance | 8837 | failed (588 s), 407 "slow to answer", none stopped |
| clock, in-turn rule | 7217, 11841 | failed (601 s, 654 s), 421 and 507 "slow to answer", none stopped |

The clock makes swapcheck three to four times faster than the base there and stops no service, but the second swapcheck does not finish (design point 5). Not measured again with the final sweep: NAMES_AT_HEAPS stays off either way.

**AArch64 under TCG (`cortex-a72`, access flag faults), heaps not in swap:**

| Kernel | First swapcheck | Result |
|---|---|---|
| stack-night-3 | 21682, 21372, 19628 | passed once (790 s); failed twice, the second swapcheck ended by memd or not done in the script's time |
| this branch | 31502, 29023; 25576 (with counters) | failed three times: the second swapcheck not done in the script's time |
| earlier versions (flushed after each sweep) | 23754; 25054, 25405 | failed three times, the same way |

So on AArch64 the first swapcheck is 15-45% slower than the base, and the test, which fails on the base too (init-watchdog-1: "aarch64-swap is slow on its own"), fails each time. The counters of one run, by the end of the first swapcheck: 2.17 million reclaims, 839 million pages looked at (386 a reclaim: nearly the whole ring, since the swap pass finds swapcheck's channel full and goes on round, and the clean pass finds nothing it may take), 105381 pages kept as used, 11743 access flag faults, 120 shootdowns. The recency's own work - the faults and the shootdowns - is small; where the rest goes is not found (Not done). The x86 runs, the same code under KVM, show none of it.

aarch64-swaplimit-test: passed on this branch (the version flushed after each sweep) and on the base, once each.

An earlier series ran by mistake under TCG on x86; there the base with the heaps in swap never finished its swapcheck, and the base's reclaim was CPU-bound: 2.42 billion pages looked at in 430000 reclaims by 12356 STOREs (counters in a throwaway build).

## Not done

- **AArch64 under TCG is slower with this branch** (Measured): 15-45% on swapcheck's first pass, though the access flag faults and shootdowns are few. Next to look at: the per-reclaim cost (`Hand::new` builds two vectors over every paged object, twice a reclaim, and each look takes the object's pages lock), and a profile of a run (K168's `profile` on AArch64).
- **NAMES_AT_HEAPS on.** Needs the services' idle heaps not to wait behind a swapping program's STOREs: swapd serving page-ins before STOREs, or `swap no` for the interactive chain (term, kbd, the drivers), or a limit on one program's STOREs in flight. For the owner's decision.
- **x86 maps a page just filled with A clear** (the review): until its toucher runs again it looks unused. AArch64 and RISC-V map with AF and A set. Setting A in x86's fill would make them alike; it is the fill path, another lane's.
- **AArch64: no `dsb ishst` between clearing AF and the broadcast TLBI** (the review). A walk racing the TLBI could keep AF set in the TLB; the page then looks unused once and is taken early, and refaults. Safe; a barrier at the start of `Young::forget` on AArch64 would close it.
- **A look takes each mapping's locks even where the tables keep no bit** (ARMv7, the TLB-filled ports), only to answer "not used" (the review). A check of the format once per sweep would skip it.
- **The kernel's own uses of a page** (through the direct map: system call buffers, futex words) set no bit, so such a page counts as unused.
- **RISC-V:** an A-bit fault set right leaves the spurious-fault judge's last fault in place; a later fault at the same pc and page may be logged as recurring. The fault itself is still served.

## The goals

Each page is kept for being used, not for where its object sits in a list; no new lock order; the architectures without the bit lose nothing they had. And NAMES_AT_HEAPS is left off because the numbers say so, with what is left written down.

## Testing note

Start: `make run64` with `MEMORY=192M` and a test disk (`make swap64-test` makes one).

| Type | You should see |
|---|---|
| `swapcheck 160` | `swapcheck: 160 MiB of swap memory: 40960 pages written and read back in N ticks; every page as written`, N about 4000-6000 under KVM; no `[init] ... has not answered` while it runs |
| `swapcheck 160` again | the same, every page as written |

Boots of this branch (KVM, under the shared boot slots):

| Boot | Result |
|---|---|
| swap64-test | Passed, twice with the final version and four times with earlier ones (see Measured). |
| memmanager64-test | Passed (76 s). |
| screenoff64-test | Passed (52 s). |
| boot64-test | Passed (600 s). |
| riscv64-test | Passed, the fault boots too. |
| aarch64-swap-test | Failed three times, as the base did twice of three; slower than the base (see Measured). |
| aarch64-swaplimit-test | Passed, with the version flushed after each sweep (the base passed too). |
| quickboot64-test | Passed. |
| ARMv7 | Not built or booted: its tables keep no bit read here (`accessed_bit` is None for LPAE), so it takes pages in turn, round the one hand. |

Reviewed: the whole diff, by a second reader as well.
- One real bug found: the sweep stopping at a full channel (Bugs 2); fixed and tested. Its fix had a bug of its own (Bugs 5), found by a boot and fixed.
- Lock order: mappings then tables, as `unmap_paged`; no lock held across `Young::forget`.
- No frame is freed while mapped: a page whose bit was cleared is kept in that sweep, and an evicted one goes through `unmap_paged`'s own shootdown.
- The access fault paths cannot loop: the bit is set, or the fault goes on as before.
- The other points are in Not done.
