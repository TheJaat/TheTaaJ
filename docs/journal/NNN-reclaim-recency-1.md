# reclaim-recency-1: reclaim keeps a page that was used since its clock's hand last came by - one hand round all paged objects, the accessed bits read and cleared in every mapping, one shootdown per process and turn of the hand; a few looks per page wanted; swapd answers page-ins before it writes; recency only where the hardware sets the bit; NAMES_AT_HEAPS still off

*Journal entry · TheJat-WSL, 2026-12-27. On stack-night-3 (767bf285d; TheKernel 6149e92d). init-watchdog-1's "Not done": reclaim with recency, so that the services' heaps may be swapped again (`taaj::NAMES_AT_HEAPS`). TheKernel: `kernel64/src/memory/clock.rs` (new), `kernel64/src/memory/mod.rs`, `kernel64/src/reclaim.rs`, `kernel64/src/process.rs` (`Young`, `accessed_in`, `maps_paged_at`), `kernel64/src/paging.rs` (`Format::accessed_bit`, `take_accessed`, `mark_accessed`), `kernel64/src/arch/aarch64/vectors.rs`, `kernel64/src/arch/riscv64/traps.rs`. TheTaaJ: `user/src/lib.rs` (`NAMES_AT_HEAPS`'s comment only). Second round (Round 2 below): TheKernel `memory/clock.rs`, `reclaim.rs`, `memory_object.rs` (`Paged::present`, `FILL_ROOM`), `channel.rs` (`Channel::room`), `ipc.rs` (`kernel_room`), `process.rs`, `arch/riscv64/traps.rs`; TheTaaJ `swapkeep/src/order.rs` (new), `swapkeep/src/lib.rs`, `user/src/bin/swapd.rs`, `user/src/lib.rs`.*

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

**4. Per architecture** (`paging::Format::accessed_bit`), as the first two rounds had it - Round 3 reads the bit only where the hardware sets it:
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
- Round 2: TheKernel `memory/clock.rs` (the look budget, `Ring::next`, `held_up`; 17 tests then, 20 after Rounds 3 and 4), `reclaim.rs` (`Hand` without vectors, `OBJECTS`, plain locks for what only the running reclaim takes), `memory_object.rs` (`Paged::present`, `FILL_ROOM`), `channel.rs` (`Channel::room`), `ipc.rs` (`kernel_room` for `kernel_can_send`), `process.rs` (`Young::used` returns at once without a bit), `arch/riscv64/traps.rs` (the judge's record reset). TheTaaJ `swapkeep/src/order.rs` (new, 4 tests), `user/src/bin/swapd.rs` (`Keeper::round_done`, `order`), `user/src/lib.rs` (the comment).

## Bugs

1. **The services' pages were taken a moment after each use** (init-watchdog-1's thrash): reclaim began at the oldest object every time, and read no accessed bit. Fixed: the clock.
2. **The first version stopped the sweep at a full channel** (found by the review): one program's swap object on a channel it never reads could hold up every other object's swap pages. Fixed: only that object is left for the sweep.
3. **A test of the sequential reader was wrong:** it expected pages in turn to serve a program reading more than memory in order. In the simulation, as in LRU, they do not (a cyclic scan longer than memory misses every time). Taken out; the in-turn rule is kept for its cost, which the boots measured, not for a hit rate.
4. **A hand mutant that counted a used page as taken survived**, because the match's first arm caught `Used` already (an equivalent mutant). Rewritten, it is killed. **One that started past the ring's end at its last object survived**: a test of a start that wraps round was added.
5. **Going on past a full channel, the sweep went round the small objects again and again** (found by the next swap64 boot: swapcheck 160 in 16124 ticks, and the second not read back). An object left for the sweep took its pages out of the count, while the budget still counted them: the hand went round the shell's heap until the big object's pages were made up, taking every page of it - and with no other object, it would have gone round for ever, RUNNING held. Fixed: each object comes once in a sweep (and the first again, up to its hand), whatever the budget; two tests, one killed by taking that out.
6. **The look budget made a reclaim give nothing while pages were there** (the second round's review). A sweep stopping after its budget with none taken could give nothing for many reclaims running, while the bits of a large ring were cleared 512 at a time. Ten reclaims with nothing given, and a first touch calls reclaim stalled and takes the last frames. Fixed: the budget counts only once a page was taken. A test checks it, and a mutant counting it always is killed.
7. **Held up flickered** (the same review). Set from one reclaim's result alone, it went false in every sweep that stopped before the object whose channel was full. A first touch waiting with its 60 s patience fell back to 10 ticks and called reclaim stalled; memd then ended swapcheck "for fs waiting" (seen once with heaps on, on2 in Measured). Fixed: `clock::held_up`, with a test; three mutants killed.
8. **A hand past its object's end was used for the revisit** (a surviving mutant). The first object would then have been swept twice in one sweep, had it been made shorter. A test was added, and the mutant is killed.
9. **A sweep over pages all used took nothing** (the whole branch's review): every bit cleared, no page taken, and the first-touch path called reclaim stalled. Fixed: a second turn in the same sweep (Round 4); tests and mutants.

## Tests

- **Host:** `cargo test --release --lib` of kernel64: 1375 passed (memory::clock 14, paging's accessed-bit tests 2). Twice, under load, `waitnote::tests::a_reader_never_sees_a_note_whose_objects_are_gone` failed; it passed three times alone, and waitnote.rs is not changed here.
- **Hand mutants** (15, all killed): clock.rs - a used page counted as taken; the hand not kept where the sweep stopped; no budget; the hand left at a refused page; the sweep going on inside a refused object; in_turn at half of memory; a start not taken round the ring; no limit of one visit per object; no `round` at the ring's end; none for a start past it. paging.rs - `take_accessed` never clearing; always saying used; `mark_accessed` setting nothing; x86's bit wrong; the atomic clear keeping the bit.
- **Not killed by any test:** "always take" (`Young::used` skipped) and "no shootdown" (`Young::forget` empty) in the kernel-only code. Neither is a correctness bug - a page whose bit was missed is only taken too early, and an evicted page is always unmapped and flushed by `unmap_paged` - so only a timing would show them.
- **Builds:** x86_64, AArch64 and riscv64, no warnings. ARMv7 and i686: see Round 4.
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

**Round 2** (Round 2 above). The same tests, `MEMORY=192M`, under the measurement lock, base and branch in turn. Throwaway builds with two counters each (reclaims, looks), on the base as well. p1 is the look budget alone; p2 adds swapd's order, with four batches kept; p3 has one batch; p4 is the final code. The base is stack-night-3's kernel, with this tree's user programs at the time.

AArch64 under TCG, heaps not in swap. First swapcheck in ticks; looks a reclaim from the counters:

| Kernel | First swapcheck | Looks a reclaim | Result |
|---|---|---|---|
| stack-night-3 | 26403, 23055, 21568, 23321, 19809 (mean 22831) | 258, 258, 258, 258, 263 | passed twice, failed three times (the second swapcheck not done in time once, ended by memd "for fs waiting" twice) |
| p1 | 27901 | 1.05 | passed |
| p2 | 27598 | 1.08 | failed (memd, as the base) |
| p3 | 31600 | 1.06 | passed |
| p4 (final) | 22229, 29161, 26254 (mean 25881) | 1.08, 1.10, 1.09 | failed three times (memd, as the base) |

A reclaim now looks at about one page, not 250. Even so, on AArch64 swapcheck's first pass is still about 13% slower than the base on average, though the runs overlap (19809-26403 against 22229-29161). The cause is not found: a reclaim's own frame was 0.4% of the guest's samples in the first round's profile, and the access flag faults were 11743 in a run. The test fails on the base as on the branch, mostly in its last step (the file service restarted while swapcheck runs).

x86-64 under KVM, heaps not in swap. swapcheck 160, first and second pass, in ticks:

| Kernel | Runs |
|---|---|
| stack-night-3 | 4221/5620, 3720/3678, 3186/3150 |
| p2 | 7909/5982 |
| p3 | 4318/3887 |
| p4 (final) | 3720/3083, 4365/3645 |

All passed; the final code is within the base's spread (round 1: 3262-6732).

x86-64 under KVM, **the services' heaps in swap** (NAMES_AT_HEAPS on):

| Kernel | First swapcheck | Slow to answer | Result |
|---|---|---|---|
| p2 without the held-up fix (on2) | 25162 | 77 | failed: memd ended the second swapcheck "for fs waiting" (Bugs 7) |
| p2 (on3) | 22946 | 347 | failed: the second swapcheck not done in the script's time |
| p2 with page-in counters (on4) | 22454 | 367, one service stopped | failed; 49291 page-ins supplied, none short of a frame, 561 asked again |
| p3, one batch kept (on5) | 15369 | 348 | failed, as on3 |

So with the heaps in swap, swapcheck takes 4-6 times as long as with them off, and the services answer init's pings late hundreds of times. NAMES_AT_HEAPS stays off (Round 2, point 3).

## Not done

- **AArch64 under TCG** (first round: 15-45% slower): the second round's cuts brought a reclaim's looks from hundreds to about one, and the rest was the recency's faults; Round 3 turns recency off where the CPU does not set the flag itself, and the base's median is met.
- **RISC-V with both Svadu and Svade:** taken as faulting. Asking the firmware to turn hardware updating on (SBI FWFT) would let such a hart use recency too.
- **NAMES_AT_HEAPS on.** swapd now serves page-ins first and the kernel keeps room for them (Round 2), and it still fails: each page-in of a swapped heap is one read through the file service. Reading a heap ahead, swapd reading while it writes, or `swap no` for the services init pings - for the owner's decision.
- **x86 maps a page just filled with A clear** (the review): until its toucher runs again it looks unused. AArch64 and RISC-V map with AF and A set. Setting A in x86's fill would make them alike; it is the fill path, another lane's.
- **AArch64: no `dsb ishst` between clearing AF and the broadcast TLBI** (the review). A walk racing the TLBI could keep AF set in the TLB; the page then looks unused once and is taken early, and refaults. Safe; a barrier at the start of `Young::forget` on AArch64 would close it.
- **The kernel's own uses of a page** (through the direct map: system call buffers, futex words) set no bit, so such a page counts as unused.

## Round 2

Asked after the first round: cut what a reclaim costs (AArch64 was slower), have page-ins not wait behind STOREs, measure NAMES_AT_HEAPS on again, and reset RISC-V's spurious-fault record.

**1. A reclaim's cost** (`clock::sweep`, `reclaim::Hand`):
- **Looks bounded by the pages wanted:** a sweep looks at `LOOKS_PER_PAGE` (8) pages for each page wanted, `LOOKS_MIN` (64) at least, and the next reclaim goes on from where it stopped. The first round's sweep went once round the whole ring: 386 looks a reclaim on AArch64. The budget counts only once a page was taken: a sweep that has taken nothing goes on, round at most, as before (Bugs 6).
- **Pages not in memory cost no look** (`Ring::next`): the hand passes over them.
- **No vectors built per reclaim:** `Hand::new` built two over every paged object, twice a reclaim. Now what the clock asks of an object is worked out when the hand comes to it. A small list keeps the objects whose channel refused a page in this pass. The objects' vector is kept between reclaims (`OBJECTS`), and the machine's frame count is read once.
- **The pages lock once per batch, not per look:** `Paged::present` finds up to 32 pages there (of 512 scanned) under one hold. `look` uses the frame found; after `begin_eviction`, a page whose frame changed meanwhile is put back and left.
- **No IrqLock for what only the running reclaim takes:** `At::young` and `OBJECTS` are plain locks, never waited for (`RUNNING`). Unmasking interrupts is not cheap on AArch64 under TCG: the first round's profile had `restore_interrupts` and `gic::enable` at 19% and 17% of the guest (16% and 15% on the base).
- **`Young::used` returns at once where the tables keep no bit** (ARMv7, the TLB-filled ports): it no longer takes each mapping's locks only to answer "not used".
- **Held up stays held up** (`clock::held_up`, Bugs 7): set by a full channel, it lasts until a reclaim gives all it wanted, or the swap hand has passed the list's end twice with no channel full.

**2. Page-ins before STOREs:**
- **swapd** (`swapkeep::order`, host-tested): a FILL is answered when it is read. The STOREs read are kept and written once every ready channel has been read, not at the end of each channel's turn. So a page-in read after a writer's channel waits for no write of that writer's pages. STOREs still go on:
  - they are written at once when one batch waits (256 KiB: 64 pages of 4 KiB, fewer of a larger page size);
  - and after 16 FILLs answered while any waits.
  With four batches kept (the first version), heaps-on swapcheck took 22454-22946 ticks; with one, 15369 (Measured).
- **One program's STOREs are bounded** by its pager channel, as before (32 messages a channel). The kernel now leaves `FILL_ROOM` (4) places in it to FILLs: `can_store` asks for more than that free (`Channel::room`, `ipc::kernel_room`). A toucher's page-in no longer finds its program's channel full of STOREs and sleeps a tick at a time.
- **The kernel's queue:** each program's FILLs and STOREs share one channel, read in order. With the reserve, a FILL always finds room; it is not moved ahead of STOREs already queued (at most 28).

**3. NAMES_AT_HEAPS stays off** (Measured): swap64-test still fails with it on. The counters of one run: of 49291 page-ins, none waited for a frame (`supply` found one every time), and 561 asked again after a refusal. The page-ins wait in swapd and the file service: each is one read through the file service, made while swapd writes, and a service touching its swapped heap waits that once for each page. What is left: reading a swapped heap ahead (more pages per FILL), swapd reading while it writes, or `swap no` for the services init pings. For the owner.

**4. RISC-V:** an A-bit fault set right (`accessed_in`) now clears the spurious-fault judge's last fault. A later fault at the same pc and page is no longer taken for a recurrence.

**5. Noted, not changed:** x86 maps a page just filled with A clear (Not done); the fill path is another lane's.

## Round 3: recency only where the hardware sets the bit

The final round 2 code, measured again without counters (base and branch in turn, under the measurement lock), left AArch64 under TCG clearly slower. First swapcheck 160, ticks:

| Kernel | Runs | n | Median |
|---|---|---|---|
| stack-night-3 | 26403, 23055, 21568, 23321, 19809, 20278, 21216, 21219 | 8 | 21394 |
| round 2 (final) | 22229, 29161, 26254, 27985, 24769, 31922 | 6 | 27120 |

Only 4 of the 48 pairs have the base slower. A reclaim there looks at about one page, so it is not the reclaim's loop. It is the recency itself on a CPU that does not set the access flag: every page whose flag reclaim cleared costs an access flag fault at its next use, and the shootdowns with it, all of which TCG makes dear.

**The decision (the coordinator's):** recency only where the hardware sets the accessed bit for nothing; in turn, as before, where each first use after a clear is a fault.
- **x86:** on (the CPU sets A).
- **AArch64:** `ID_AA64MMFR1_EL1.HAFDBS` read at boot (`aarch64::hardware_access_flag`). 1 or more: `TCR_EL1.HA` set on the boot CPU before the others start, which copy its TCR, and recency on (`arch::mmu::hardware_access_flag_on`). 0 (cortex-a72): off.
- **RISC-V:** on with Svadu, and not Svade as well (`clock::riscv_hardware_accessed`, the tree's ISA extensions, `devicetree::Riscv::svadu`/`svade`). With both, the behaviour is `menvcfg.ADUE`'s, which the kernel does not ask the firmware about: taken as faulting. QEMU's `virt` lists Svadu alone, so riscv64-test runs the on path.
- **ARMv7 (LPAE) and the TLB-filled ports:** in turn, as before.
- `clock::set_recency` at boot, said once: `[memory] reclaim: recency on (hardware accessed bit): ...` or `... recency off (no hardware accessed bit): pages go in turn`. Off, `Young::used` returns at once: no bit is cleared, so no access fault comes of reclaim.
- Kept on every architecture: the look budget, swapd's FILL-first order, `can_store`'s reserve, held up.

**Measured** (AArch64 under TCG, cortex-a72, so the off path; base and branch in turn under the measurement lock, no counters, the same user build and disk). First swapcheck 160, ticks:

| Kernel | Runs | Median |
|---|---|---|
| stack-night-3 | 29956, 22021, 19913, 27952 | 24987 |
| round 3 (recency off here) | 30213, 23456, 22952, 23561 | 23509 |

The branch's median is now the base's within noise, a little below it. Another lane's large build ran during the first pair, which shows in both runs. As before, the test failed mostly in its last step, on both kernels: base 3 of 4, branch 4 of 4.

- **The on path on AArch64** (QEMU `-cpu max`, FEAT_HAFDBS; not a speed target, TCG emulates the walker's update): the boot says `recency on (hardware accessed bit)`; swapcheck 160 in 25687 and 25787 ticks, every page as written.
- **aarch64-heapswap-test:** passed, `pressure 160` in 19513 ticks (24078 in a run beside a timing run).
- **RISC-V** (QEMU `virt` lists Svadu): `recency on` in every riscv64-test boot. **x86:** `recency on`.

Host tests: kernel64 1381 passed - `aarch64::hardware_access_flag` (HAFDBS 0, 1, 2, the fields above), `clock::riscv_hardware_accessed`, `set_recency`, the tree's Svadu. Four mutants, all killed: HAFDBS 2 needed; Svade ignored; recency never set; Svadu not read from the tree.

## Round 4: after the whole branch's review

A second reader went over the whole branch (both repositories, from stack-night-3). No correctness or data bug was found: lock order, the plain locks, the shootdowns, the cached frame, termination and swapd were all checked. The rest, fixed here:

1. **A sweep over pages all used took nothing** (medium, liveness; Bugs 9). It cleared every bit and stopped, where textbook CLOCK takes on its second pass. Say every program's working set is touched once a turn and each holds under a quarter of memory, so none goes in turn. Then a first touch's `make_room` got nowhere, reclaim was called stalled after 10 ticks, and the toucher took frames down to the reserve, where memd may end it. Fixed: a turn that found only used pages (none taken, no channel full) goes round once more in the same sweep. The list's end lies between, so the bits cleared were forgotten (`Ring::round`). The look budget carries over from the first turn, so on a ring bigger than the budget the second turn returns once it has taken one page: progress is sure, and the next reclaim takes from pages whose bits are clear already. Two tests; three mutants killed (no second turn; one after a full channel; one after a page taken).
2. **`in_turn` by the maker's account:**
   - **Who makes what:** a heap's swap pieces are made by the program itself (taaj's allocator), so the maker is the toucher. A clean object (code, files read) is made by the file service and charged to nobody: no account, so it keeps its second chance. A FILE object (j79-shared-1, files mapped shared) is made by the file service and charged to it, on behalf of every program sharing the file.
   - **The effect:** the file service holding a quarter of memory would have sent every such page in turn, however hot. Rare, but real.
   - **The fix:** a FILE object never goes in turn. It is not measured by the object instead: swapcheck's 160 MiB is nine pieces, none a quarter alone.
3. **AArch64's HAFDBS on the boot CPU only:** each CPU now checks it as it comes up (K256's return path too). One without clears its `TCR_EL1.HA`, which it took from the boot CPU, and turns recency off for all, saying so.
   - **The kernel's own accesses to a page with AF clear** cannot happen, with or without PAN (K84): the kernel never touches a program's memory through the program's addresses - copy_from_user, copy_to_user, the futex words and signal frames all walk the tables and copy through the direct map or a temporary kernel mapping, whose AF is never cleared (`user_pages`, `mm::with_page`). So no EL1 access-flag fault can come of a cleared flag.
4. **Nits:** two test doc comments put back on their tests; `set_recency` no longer between a SAFETY comment and its `unsafe` block in boot_i686.rs; this journal's test counts, the batch's size in bytes, and design point 4 marked as the first two rounds'.
5. **i686 and ARMv7 do not build in this tree** (`make kernel-i686`, `make kernel-armv7`), and not because of this branch. i686 fails with 17 errors: the watchdog, APIC and controller code, `threads.rs`, and `boot_i686.rs:230`'s `devices::offer`, which wants two arguments. ARMv7 fails with 10: the watchdog, `threads.rs`, `netcons` at main.rs:960, and `device.rs:1039`. None of those lines is this branch's. Their tables read no bit (`process::ACCESSED_BIT` is false for `arm`), so `Young::used` returns at once there.

Tests: kernel64 `--lib` 1382 passed (memory::clock 20); swapkeep 17. Boots in the Testing note.

## The goals

Each page is kept for being used, not for where its object sits in a list; no new lock order; the architectures without the bit lose nothing they had. And NAMES_AT_HEAPS is left off because the numbers say so, with what is left written down.

## Testing note

Start: `make run64` with `MEMORY=192M` and a test disk (`make swap64-test` makes one).

| Type | You should see |
|---|---|
| `swapcheck 160` | `swapcheck: 160 MiB of swap memory: 40960 pages written and read back in N ticks; every page as written`, N about 4000-6000 under KVM; no `[init] ... has not answered` while it runs |
| `swapcheck 160` again | the same, every page as written |

Boots of this branch (KVM, under the shared boot slots). The second round's final code:

| Boot | Result |
|---|---|
| swap64-test | Passed: p4 twice and p3 once (Measured, builds with counters). |
| swaplimit64-test | Passed (161 s). |
| heapswap64-test | Passed (110 s). |
| memmanager64-test | Passed (62 s). |
| screenoff64-test | Passed (51 s). |
| boot64-test | Passed (594 s). |
| quickboot64-test | Passed: the shell in 1.7 s. |
| riscv64-test | Passed (268 s), the fault boots too. |
| aarch64-swap-test | Failed three times in its last step (memd ended the second swapcheck "for fs waiting" across the file service's restart), as the base did in three of five runs (Measured). The p1 and p3 builds passed once each. |
| aarch64-swaplimit-test | Passed (378 s). |
| aarch64-heapswap-test | Passed (367 s): `pressure 160` in 16521 ticks, which on MaK's round-3 base had not finished in 300 s. |
| ARMv7 | Not built or booted: its tables keep no bit read here (`accessed_bit` is None for LPAE), so it takes pages in turn, round the one hand. |

Round 4's boots: swap64-test passed (133 s, swapcheck 160 in 3518 ticks); quickboot64-test passed (the shell in 1.29 s); riscv64-test passed (181 s); aarch64-heapswap-test passed (340 s, `pressure 160` in 15984 ticks); aarch64-swap-test failed in its last step as the base does (first swapcheck 27893 ticks, recency off).

Round 3's boots (recency by hardware): aarch64-swap-test as in Round 3's Measured (fails in its last step, as the base does); aarch64-swaplimit-test passed (422 s); aarch64-heapswap-test passed (406 s, `pressure 160` in 19513 ticks); riscv64-test passed (273 s, recency on); swap64-test passed (206 s); quickboot64-test passed.

The first round's boots: swap64-test passed six times; memmanager64, screenoff64, boot64, riscv64 and quickboot64 passed; aarch64-swap-test failed three times (the base two of three); aarch64-swaplimit-test passed.

Host tests of the second round: kernel64 `cargo test --release --lib` 1378 passed (memory::clock's 17); swapkeep 17 passed (order 4). Mutants of the second round's logic: 14 by hand, all killed. Nine are in clock.rs: the budget always, or never; pages not in memory looked at; the first object revisited in whole, or not rested at; a hand past the end used; held up not kept, kept one round only, or set when the want was met. Five are in order.rs: never written at once; FILLs never making a write; FILLs counted with nothing waiting; nothing written at a round's end; the count not reset at a write. `Hand::next`, `Paged::present` and swapd's loop are kernel- or target-only code: the boots tested them.

Reviewed: the whole diff, by a second reader as well.
- One real bug found: the sweep stopping at a full channel (Bugs 2); fixed and tested. Its fix had a bug of its own (Bugs 5), found by a boot and fixed.
- Lock order: mappings then tables, as `unmap_paged`; no lock held across `Young::forget`.
- No frame is freed while mapped: a page whose bit was cleared is kept in that sweep, and an evicted one goes through `unmap_paged`'s own shootdown.
- The access fault paths cannot loop: the bit is set, or the fault goes on as before.
- The other points are in Not done.
- Round 4: the whole branch by a second reader - no correctness or data bug; its points fixed (Round 4).
- Round 3: the detection read twice over (HA set only where HAFDBS says so, before the other CPUs copy TCR_EL1; the bit is RES0 without it); no second reader.
- Round 2, reviewed by a second reader: one serious finding, held up flickering with the look budget (Bugs 6 and 7), fixed and tested. Found correct: the cached frame in `look` (a stale frame is caught by `begin_eviction`'s frame), `next`'s loop and cache, the revisit, `OBJECTS` (cleared outside its lock), `can_store`'s reserve, the cfg list of `Young::used`, the RISC-V reset, and swapd: every round of the main loop ends in `round_done`, and the failing, refusing, parked and ended-session paths still write, give back or drop what is kept.
