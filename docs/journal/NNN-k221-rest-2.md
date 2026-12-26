# The IOMMU's rest: the virtio console behind every unit, VT-d's DMA_MAP from 25 to 3 µs, and k221-rest-1's review (k221-rest-2)

*Journal entry #NNN · TheJat-WSL (MaK-WSL's K221 leftovers, mail 585; the review fixes agreed in mail 593), 2026-12-25. On `k221-rest-1` (023a192bd, TheKernel 0c519fa3), with `main` (831046758, TheKernel e5ffca9) already in it. TheKernel: branch `k221-rest-2`.*

## Before starting

- **The row:** K221 (`docs/items/era-15.md`) - left by `k221-rest-1`: the real PCs, "vconsole not booted behind a unit", i219 and rtl8168 without a QEMU model.
- **The journals:** `NNN-k221-rest-1` (unmerged, MaK-WSL): its audit table marks vconsole "yes (now with ACCESS_PLATFORM)" on every unit but "no" for a boot; its "What is still missing" names vconsole and the sdhci machine's ~1 ms mappings ("the VT-d flush on that machine is where to look first").
- **The branches:** `origin/k221-rest-1` is not in `main` and holds `main` (merging `origin/main` into it: already up to date, both repos). Nothing else touches vconsole or the IOMMU's flush (`iommu-2..4`, `iommu-unclaimed-1`, `rv-iommu-1/2`, `sdhci-k80-1`, `ahci-4kn-iommu*` are merged). So this branch is built on `k221-rest-1`, not beside it.
- **What was already there:** vconsole accepts ACCESS_PLATFORM through `virtio::modern::start` (`accepted_features`, k221-rest-1), and its DMA memory is init's, from `Device::dma`, so `DmaGrant` already maps and unmaps it. What it lacked was a boot behind a unit and a check that the grant does what it says.

## What changed

### The virtio console behind VT-d, AMD-Vi and the SMMU

- **`qemu-boot.sh`:** `VCONSOLE_PROPS`, more properties for the virtio-serial-pci every PC boot gets (the log's console, K280).
- **`iommu-test.sh`:** every machine - nvme, sdhci and usb on VT-d, blk and ahci on AMD-Vi - gives it `,disable-legacy=on,iommu_platform=on`. Modern only, it offers ACCESS_PLATFORM and refuses every set of features without it, and its DMA goes through the unit. The test wants: the console found as `1af4:1043`, `[vconsole] ready`, `[logd] the console is the virtio console's from here`, and none of `the device would not start`, `the virtio console is gone`, `the kernel took the console back`. Everything after the handover - most of the log, `== end ==` among it - came through its queue and buffers. The one-refusal check already covers its DMA.
- **`aarch64-pci-test.sh`, `SMMU=1`:** the NVMe machine gets a virtio-serial-pci with `iommu_platform=on` beside its GPU, its virtconsole appending to that machine's log, as `aarch64-boot.sh`'s does. The same checks. (AArch64's usual console is virtio-mmio, which the SMMU does not front.)
- **The grant, checked by the kernel:** `Device::dma_selftest`, run for every PCI function a unit translates before its driver has anything (vconsole's among them). A page from `dma` must be mapped one to one and writable; once freed, unmapped and its budget given back; a refused mapping must give nothing. One line says all passed (`[selftest] DMA memory of N function(s) mapped in each one's IOMMU domain, taken out when freed, none given when refused`), one line per failure; both test scripts want the first and no `[selftest] ... FAILED`.

### "sdhci's DMA_MAP took ~1 ms" - found, and the flush made cheaper

edu's measurement (step 4) now times each round alone - DMA_MAP and its close apart, for 1, 16 and 256 pages - and says the median and the slowest of 64. For the diagnosis the kernel was also built with timers around `iommu::map` and `unmap` (the lock, the table walk, the flush; not committed), and edu measured twice more, 5 and 10 s later, the boot's disk work done (not committed; the machines ended before the later rounds it asked for).

**What the ~1 ms was.** k221-rest-1's number was the *mean* of 64 rounds. With each round timed alone, the median is the same on all three VT-d machines, and a few rounds take milliseconds - on every machine, not only the sdhci one, and as often 5 and 10 s later with the disks quiet:

| Run (k221-rest-1's kernel, edu's new timing) | nvme: median map / close, 1 page | sdhci | usb | slowest round seen |
|---|---|---|---|---|
| 1 (boot, 3 machines at once) | 25.1 / 23.8 µs | 23.0 / 21.5 µs | 25.6 / 24.3 µs | 21.6 ms (sdhci, close of 16 pages), 0.9 ms (nvme), 0.3 ms (usb) |
| 2 | 29.0 / 25.6 µs | 24.7 / 23.4 µs | 24.3 / 23.2 µs | 8.3 ms (sdhci), 4.3 ms (nvme), 8.2 ms (usb) |
| 2, 5 s later, disks quiet | 18.9 / 18.4 µs | 28.3 / 27.1 µs | 29.7 / 28.4 µs | 2.1 ms (nvme), 1.0 ms (sdhci), 3.5 ms (usb) |
| 2, 10 s later | 29.9 / 28.4 µs | 28.3 / 27.7 µs | 21.3 / 20.5 µs | 5.6 ms (nvme), 0.13 ms (sdhci), 3.9 ms (usb) |

One 60 ms round in 64 adds a millisecond to the mean. The host was running about 14 other lanes (load average 17 to 34 on 24 CPUs), so a vCPU or QEMU's own thread now and then waits for a CPU, and a VT-d register write waits with it. Inside the kernel, in runs 1 and 2 (medians, the range over the three machines):

| | lock | tables | flush | whole |
|---|---|---|---|---|
| map, 1 page | 46-53 ns | 62-183 ns | 17.6-20.8 µs | 17.9-21.2 µs |
| map, 256 pages (run 1) | 48-61 ns | 5.3-5.4 µs (~21 ns a page) | 18.1-18.9 µs | 23.9-24.3 µs |
| unmap, 256 pages (run 1) | 47-57 ns | 3.3 µs | 17.7-18.4 µs | 21.7-22.1 µs |

So it is not the page walk (20 ns a page), not a flush per page (one per call), not the lock (50 ns, its slowest 33 µs): it is the one flush, a trap to QEMU, and the host's scheduling around it. The sdhci machine's slow rounds are more frequent than the others' in some runs (also after the fix: one run's slowest close 8 ms there, 0.1 ms on the other two). A plausible reason, not proven here: QEMU emulates the SD card's block reads synchronously under its big lock, which the VT-d unit's registers need too. A real machine has neither.

**The fix: fewer and smaller flushes on VT-d.** Every flush was a global context-cache invalidation and a global IOTLB invalidation - every device's cached translations dropped, at every DMA_MAP and close.
- A change to one domain's page tables needs only that domain's IOTLB entries invalidated (VT-d 6.5.2.3: domain-selective, reads and writes drained). Context entries change only at `attach`, which still invalidates them all. `Intel::flush` now does that (`vtd::queue::iotlb_domain`, or the register form `reg::iotlb_invalidate_domain`).
- A page made present needs no invalidation at all unless the unit caches entries it found absent (CAP.CM, caching mode; QEMU's default is off). New `Unit::added`, after `map` and one-to-one maps, is a flush for every unit but VT-d's. On VT-d without CM it only pushes the new entries to memory: wbinvd where the unit does not see the caches (QEMU's ECAP.C is 0, measured below 1 µs a time under KVM) and the write-buffer flush where CAP.RWBF asks. Under QEMU, DMA_MAP no longer traps to the unit at all.

| Medians, ns (map / close) | 1 page | 16 pages | 256 pages |
|---|---|---|---|
| VT-d nvme, before (k221-rest-1's kernel) | 25119 / 23779 | 25521 / 24442 | 30759 / 27427 |
| VT-d sdhci, before | 22950 / 21528 | 22948 / 21925 | 30211 / 26761 |
| VT-d usb, before | 25589 / 24292 | 25615 / 24217 | 31301 / 27730 |
| VT-d nvme, after (run 1 / run 2) | 2982 / 14621, 2331 / 10934 | 3295 / 15191, 3672 / 16385 | 3663 / 10440, 7878 / 19295 |
| VT-d sdhci, after | 2049 / 9197, 3263 / 16157 | 2298 / 9913, 2512 / 10815 | 4114 / 11525, 4248 / 12206 |
| VT-d usb, after | 2397 / 11647, 2351 / 11340 | 2617 / 11895, 2664 / 11670 | 4729 / 13418, 4711 / 13577 |
| AMD-Vi blk / ahci, after (its flush unchanged) | 28474 / 28214, 28472 / 28054 | 28666 / 28309, 28563 / 28028 | 42305 / 41785, 39943 / 38211 |

A DMA_MAP on VT-d is now 2-4 µs (the system call and ~20 ns a page), eight to ten times less. Its close is 9-16 µs, one domain-selective invalidation. (k221-rest-1's AMD-Vi "~110 µs" was a mean too; the median is 28 µs.) k221-rest-1's choice still holds: a network frame's copy is 25-70 ns.

## The review of k221-rest-1 (agreed with MaK-WSL, mail 593)

Each its own TheKernel commit: in Bugs below.

## Security

- **Refused DMA memory is not given** (bug 1): a driver can no longer be handed device addresses that reach a client's page lent by DMA_MAP.
- **Freed DMA memory's addresses stay out of the window** until the device has been reset and the resetting driver has ended (bug 4). Stale DMA from a device that has not been reset reaches no client's memory: it faults.
- **A refused DMA_MAP is flushed again** (bug 7), and **a refused `map_own` keeps held addresses held** (bug 8).
- **The flush change confines as before.** The pages taken away are still invalidated before the call returns, with writes in flight drained (DR/DW): the device reaches them no more. Only the invalidation of *other* domains' entries, which nothing had changed, is gone, and the invalidation after a page is *added*, which a unit without caching mode never needed (VT-d 6.1). A unit with caching mode still gets it.
- **vconsole's DMA is now translated** on every IOMMU test machine. Before, QEMU's virtio-serial-pci bypassed the unit (no ACCESS_PLATFORM), as every legacy virtio device does.
- No new call, right or message.

## Bugs

### Found by review (in k221-rest-1)

1. **`Device::dma` gave DMA memory whose IOMMU mapping was refused.**
   - Evidence: `device.rs`, `dma`: `map_own` false only logged; `Ok((memory, physical))` followed. `map_own` refuses when a page of `[physical, physical + pages)` is already mapped in the domain - a client's page lent by DMA_MAP at that address (the window is in physical memory's addresses).
   - Effect: the driver programs the device with `physical`; the device's DMA reaches the lent client page.
   - Fix (TheKernel 433e7384): the memory is freed (the grant gives the budget back) and the call fails with OutOfMemory; DMA_PIECES likewise, the runs mapped before the refused one taken back.
   - Proof: the selftest asks `dma_with` with a refusing map and wants an error and nothing counted; `screens_selftest` refuses an ask's second run and wants an error, nothing counted and its first run unmapped. Boots: every machine of iommu64-test, iommu64-amd-test and aarch64-smmu-test says the selftest passed. Mutant: with the error path taken away, the boot says `FAILED: its DMA memory in the IOMMU: memory was given though its mapping was refused` (Tests).
2. **DMA_PIECES leaked the screens' budget when its runs' list could not be had.**
   - Evidence: `dma_pieces` did `screen_pages.fetch_add`, then `held.try_reserve_exact(...)?` - a failure returned with the pages counted, for good.
   - Fix (a98149e0): the room (PIECES_MAX runs) asked for before the budget is counted.
   - Proof: by reading. A heap refusal of a 64-entry Vec cannot be made to happen in a boot; the order is now: allocate, count, never return between without uncounting.
3. **`map_own`'s `true` meant both "mapped" and "nothing translates it".**
   - Evidence: `iommu.rs`, `map_own` returned true without a unit or without a domain; `DmaGrant` kept the function, and `take_back_own` would `give_own` a range never removed from the window.
   - Effect: had a domain appeared later (a function enumerated late, hot-plug), the window would have held overlapping free runs and handed the same device address out twice.
   - Fix (1d45c5e4): `iommu::Own` (Mapped, Untranslated, Refused); the grants keep only Mapped. And `Window::give_own` first takes out whatever part is already free (a guard).
   - Proof: `memory_given_back_twice_is_free_once` (host), which fails with the guard taken away.
4. **Freed one-to-one memory's addresses went back to the window at once** (MaK-WSL's restart race).
   - Evidence: `take_back_own` called `give_own` right after the unmap and flush. The device may still hold those addresses (an old ring's place) until a driver resets it. Bus mastering is off between drivers (K77), but the next driver switches it on before its reset; a DMA_MAP in between could lend a client's page at exactly those addresses.
   - Fix (98b26ecc): each device counts its drivers (`Sessions`: bus mastering on and off), and freed memory goes to the domain's `Held` list until the second driver end after the free. Memory no driver could have reached (made and freed with bus mastering never on since: the selftests) goes back at once; memory mapped one to one again on the same frames leaves the list.
   - Why the second end, not "the next driver's reset" (MaK's suggestion): the kernel never sees a PCI driver reset its device. The end of the driver after the free is the first moment it knows a reset has happened. It costs only window addresses, never memory: the frames are freed at once. How many addresses is not bounded by the device's DMA budget (a driver may free and ask again any number of times while it runs); what is bounded is the list (bug 9: at most HELD_RUNS_MAX runs, 64, per domain).
   - Proof: `freed_memory_is_held_until_a_whole_driver_has_run` (host); `held_selftest` in the boot (back at once without a driver; held through the next end; back at the second). Mutants in Tests.

### Found here

5. **edu's measurement said a mean that a few host stalls carried** (k221-rest-1's "~1 ms" on the sdhci machine).
   - Evidence: the tables above. Medians equal on the three machines; single rounds of up to 21 ms on all of them, disks busy or not.
   - Fix (TheTaaJ, edu.rs): each round timed alone, map and close apart; the median and the slowest said.
   - Proof: the numbers above, two runs before and two after.
6. **VT-d invalidated everything at every DMA_MAP and close.**
   - Evidence: `Intel::flush` called `invalidate` (context-cache global + IOTLB global); `iommu::map` flushed after adding pages whatever the unit.
   - Effect: most of every DMA_MAP's cost on QEMU, and every other device's translations dropped each time.
   - Fix (0f7f5f37): above.
   - Proof: the numbers above; the three VT-d machines' disks, e1000e, GPU, sound card, vconsole and edu all work through it (iommu64-test twice), and edu's write after its mapping closed is still refused - so the close's invalidation still reaches the unit.

### Found by review (k221-rest-2)

An independent review of this branch confirmed the narrowed VT-d invalidation, the DMA/DMA_PIECES error paths and budget, that the selftests leave no state, and that a spoofed `Held` count is harmless. It found these; each fix is its own TheKernel commit, with a host test that failed before the fix.

7. **A refused DMA_MAP was no longer flushed.**
   - Evidence: `iommu.rs`, `map`: on a refusal part way (a table could not be made) the pages mapped so far were taken out with `tables.unmap` and the window got the addresses back, but no flush followed. Before this branch the flush after every mapping covered it; bug 6's fix moved that to `added`, on success only.
   - Effect: a unit could keep translations it cached in between, so the refused call's addresses could still reach the frames until the next flush, and the window could lend them again.
   - Fix (TheKernel 339079c2): `Tables::map_frames` maps a program's frames in order and, refused, takes them out and calls the flush it is given; `map` passes the unit's flush, with translation on.
   - Proof: `a_refused_program_mapping_is_taken_out_and_flushed` (host, all four formats): failed before the flush was written, at "what was mapped a while is flushed".
8. **A refused `map_own` gave held addresses back to the window early.**
   - Evidence: `map_own` called `held.take_out` before `map_one_to_one`; refused, `take_back_own(.., None)` gave the whole range to the window, held part included.
   - Effect: the addresses an old ring may still use (bug 4) could be lent by DMA_MAP before a whole driver had run.
   - Fix (38584c38): `vtd::Space` keeps the window and `Held` together. The held part is taken out only once mapped (`own_mapped`); a refusal (`own_refused`) gives back only what was not held.
   - Proof: `a_refused_own_mapping_leaves_held_memory_held` (host): failed before the fix ("the window as before").
9. **`Held` was unbounded** (weaker).
   - Evidence: `hold` pushed a run per free, and `take_out` rebuilt the list each time, both with allocation that panics when it fails. A driver freeing and asking again while its bus mastering stays on grew the list, and the kernel's heap, without end.
   - Fix (2c497b06): runs that touch are joined, kept until the later of their times. At most `HELD_RUNS_MAX` (64) runs are held; past that the oldest stays out of the window for good, so DMA_MAP no longer lends those addresses (the frames are the system's again either way). Allocation is fallible: with no memory, the run stays out for good. `take_out` works in place, and a split with the list full keeps the part past the mapping out for good. `release` hands runs to a closure instead of building a list.
   - Proof: `held_memory_is_bounded` (host): failed before the fix (1000 adjacent frees made 1000 runs).
10. **`map_own` said Untranslated for a function its unit blocks** (weaker).
    - Evidence: with units in use but no domain for the function (`attach` failed: no domain or table memory left), `map_own` returned `Own::Untranslated`. The unit still claims the function and has no entry for it, so once translation is on its DMA reaches nothing (VT-d: no context entry; AMD-Vi: the device table's "valid, reaching nothing" entry; the SMMU and RISC-V: an invalid entry).
    - Fix (c7896724): `Own::Blocked`, said apart. Like Untranslated, nothing to take back.
    - Proof: by reading; no boot runs out of domains.
11. **A device's driver counts could be read torn** (weaker).
    - Evidence: `Sessions` kept starts and ends in two atomics, and `now()` read one after the other, so it could return a pair that never was.
    - Effect: none found: a torn pair can only make `held_until` hold memory that did not need it. But the code's claim, "the counts when it was made", was not true.
    - Fix (ba202dbb): both under one lock.
    - Proof: by reading; the boots' `held_selftest` passes through the new calls.

### Found by second review (k221-rest-2)

A second independent review confirmed the flush-before-release order, the completion waits on all four kinds of unit, that Blocked reaches nothing, and the lock order. It found these. Each fix is its own TheKernel commit; 12 and 13 have a host test that failed before the fix.

12. **A run kept out for good came back to the window on a refused `map_own`.**
    - Evidence: bug 8's `own` took the range out of the window first, and `own_refused` gave all of it back except the runs still in `Held`. A run dropped past HELD_RUNS_MAX (bug 9) is no longer in `Held`, and a run split in `take_out` with no room, or not pushed for want of memory, is not there either. Such a run went back to the window while the device might remember it.
    - Fix (TheKernel a8d7bd7f): `Space::own` takes the mapping as a closure and changes the window and `Held` only once the range is mapped. A refusal changes neither. Nothing else reads the window meanwhile, because the state lock is held throughout. `own_refused` is gone.
    - Proof: `a_refused_own_mapping_gives_back_nothing_it_did_not_take` (host): 65 runs held, then a refused `own` over the first one; the window must not grow. It failed before the fix.
13. **Held memory mapped again lost its time.**
    - Evidence: `take_out` dropped the held run's time when its frames were mapped one to one again (new DMA memory). Freed again with no driver running (`until` None), the range went straight to the window, though the device might still hold the old ring's address from before.
    - Fix (4b0ad320): `Held` keeps the times of the parts mapped again (`used`). `freed` holds the range until the latest of those times and the new one, None counting lowest. When a record is dropped (past the cap, or no memory), `lost` is set: from then on, memory freed with no driver running is never given back, because it may sit on a dropped record's addresses. `release` drops `used` times that have passed.
    - Proof: `held_memory_mapped_again_keeps_its_time` (host): freed during driver N, mapped again, freed with no driver, and held until its old time. Also an earlier new time, a time passed while mapped, and a lost record. It failed before the fix.
14. **The partial-refusal flush and `added` waited on the shared `on`** (narrow).
    - Evidence: `map` flushed a refused mapping's pages only if `State::on`, and `map` and `map_own` called `added` only then too. `on` is false when one unit would not enable while others translate, so those units kept stale translations.
    - Fix (97fe4c57): the gates and the field are gone. Each unit's flush and `added` already ask nothing of a unit not translating: Intel's and AMD's check their own `on`, and the SMMU's and RISC-V's queues run from start-up.
    - Proof: by reading. No host test: `State` and the units are in the kernel binary, which the host tests do not build, and no QEMU machine has a unit that fails to enable.
15. **Freed DMA memory's time was read before the unmap** (weaker).
    - Evidence: the grants called `held_until` and then `unmap_own`. A driver ending in between ran `release_held` before the memory was held, so the memory went back one driver end early.
    - Fix (be20001d): `unmap_own` asks for the time through a closure, after the flush and under the state lock.
16. **A flush the unit never confirmed was ignored** (weaker).
    - Evidence: VT-d's queued or register invalidation timing out, AMD-Vi's COMPLETION_WAIT not written, the SMMU's or RISC-V's queue stopping: each was only logged, or not even that, and the addresses went back to the window.
    - Fix (b2a5e1f6): `Unit::flush` and `added` return whether the unit confirmed. If it did not, the addresses stay out of the window for good (`Held::lose` for freed DMA memory), the unit is marked broken (said once), and `map` and `map_own` refuse through it from then on.
17. **The window's list allocated and grew under the lock** (weaker).
    - Evidence: `Window::remove` built a new list each call, and `give` inserted without a bound. Both allocations panic on failure, under `iommu`'s IrqLock.
    - Fix (20cdaac3): the list is reserved whole when the window is made (`WINDOW_RUNS_MAX`, 256; `attach` refuses without the memory), and `remove` works in place. Past the cap, a run cut in two keeps its bigger part, and a run given back apart from every other stays out. Both say so by returning false, and no address is ever lent twice.
    - Proof: `a_window_keeps_at_most_its_runs_and_never_grows_its_list` (host): its list's capacity never changes, it never holds more than the cap, and no address is handed out twice. It failed before the fix.
18. **An unconfirmed attach on the SMMU or RISC-V's IOMMU stayed half done** (weaker).
    - Evidence: a failed send after the STE or device context was written left the entry valid, pointing at a domain the kernel then gave up on, and `given[unit]` was not advanced, so the ASID/GSCID could be handed out again.
    - Fix (517af999): the entry is cleared, valid bit first (`clear_entry`), and the unit told if its queue will take it. The function is then Blocked. `attach` advances `given[unit]` whether or not the unit confirmed.
    - Proof: by reading; `cargo check` for AArch64 and RISC-V. No QEMU unit refuses a command.

### Found by third review (k221-rest-2)

A third independent review confirmed fixes 12, 14, 15 and 18. It model-checked fix 13 over 3000 seeds and found no early return. It found these; each fix is its own TheKernel commit.

19. **An unconfirmed flush kept the addresses out, but the frames were freed.**
    - Evidence: after bug 16's fix, `unmap_own` and `unmap` kept the IOVA out of the window when the unit did not confirm, but `DmaGrant`, `ScreensGrant` and `DmaMapping` freed the memory object's frames all the same. The same happened on a refused `map_own` whose take-back was not confirmed. The unit's stale translation then reached whatever reused the frames.
    - Fix (TheKernel cf2f5aca):
      - `unmap` and `unmap_own` return whether the unit confirmed. A unit already broken is not asked at all (no more one-second spins with interrupts off) and counts as unconfirmed.
      - Unconfirmed, the frames are kept for good. The grants answer through a new `memory_object::OnFree::free`; `DmaMapping` calls `MemoryObject::keep_frames` (for a composed object, its parts' frames too).
      - A refused `map_own` whose take-back was not confirmed returns a new `Own::Stuck`; its grant keeps the frames.
      - One log line, `broke`'s, now naming the frames.
    - Proof: `dma_selftest` asks `dma_with` with a map that says `Stuck`, wants an error, wants the frame not freed (`is_free`), then frees that one test page by hand. Boot mutant: with `MemoryObject::drop` ignoring the grant's answer, `iommu64-test` fails on every function with `FAILED: its DMA memory in the IOMMU: memory its unit may still reach was freed`. `unmap`'s and `unmap_own`'s unconfirmed paths rest on reading: no QEMU unit fails a flush.
20. **The window's fixed cap drained a domain under ordinary DMA_MAP churn.**
    - Evidence: bug 17's fix capped the free runs at 256. Past that, a run cut in two lost a part for good. The reviewer's churn (1000 live mappings, 400k rounds) lost 96.5% of the window.
    - Fix (dd222a14): the list keeps its 256 runs reserved from the start and grows past them with `try_reserve` (under the lock, fallible, as `Held`'s). Only when memory runs out does a part stay out: the bigger part is kept, and no address is ever lent twice. There is no fixed bound: the free runs number at most one more than the pieces out of the window (live mappings, held and reserved memory), which memory bounds.
    - Proof: `a_window_under_dma_map_churn_comes_back_whole` (host): the reviewer's scenario, randomized, everything given back, and the window must be whole again. It failed before the fix. Also `a_window_grows_its_list_as_it_needs`; the no-memory path is still tested through a smaller `runs_max` (`a_window_with_no_room_for_a_run_never_lends_an_address_twice`).
21. **A late VT-d wait could confirm a later submit** (weaker).
    - Evidence: every queued wait descriptor wrote 1 to the status word, and `submit` waited for 1. A wait that timed out and completed late could then pass for the next one.
    - Fix (6219c265): `Remap` keeps an increasing sequence number (never 0). Each wait writes its own number, and `submit` waits for exactly that.
    - Proof: by reading; the boots' VT-d invalidations all confirm.

### Found by fourth review (k221-rest-2)

A fourth independent review confirmed three things: `try_reserve` under the IrqLock is safe (the heap is IRQ-safe, the lock order matches attach's, no cycle); every kept-frames path (grants, mappings, composed objects, process death, table pages); and the VT-d sequence (width, wrap, ordering, serialized under REMAP). It found the bugs below. Each fix is its own TheKernel commit.

22. **A refused DMA_MAP whose take-back was not confirmed freed the client's frames.**
    - Evidence: `iommu::map`, refused part way with its flush unconfirmed, kept the addresses out of the window and marked the unit broken, but returned `None` like any refusal. `dma_map` then gave the memory object back, and the client's frames were freed once it let go, while the unit might still cache partial translations to them.
    - Fix (TheKernel dca50dde): `map` returns `Result<u64, Unmapped>`; `Unmapped::Stuck` is that case. `dma_map` (now `dma_map_with`, the mapping function passed in) calls `MemoryObject::keep_frames` on `Stuck`, as `DmaMapping`'s drop does.
    - Proof: `dma_selftest` maps a client's page through `dma_map_with` with a map that says `Stuck`, wants an error, lets the client's object go, and wants the page not freed (`is_free`); then it frees that one test page by hand. Boot mutant: with `dma_map_with` not keeping the frames, `iommu64-test` fails on every function with `FAILED: its DMA memory in the IOMMU: a client's memory its unit may still reach was freed`.
23. **Kept frames were refunded with no trace** (weaker).
    - Fix (b309bfde, 270b3407, 4f78921d): a kept object's frames leave its program's account (which goes with it) and are added to `memory_object::KEPT_FRAMES`, with a log line `[memory] N page(s) never freed: a device may still reach them ...`. The selftest line now ends `kept when not confirmed (N page(s) kept now)`. `dma_selftest` checks both its stuck cases are counted, then takes its own pages off the count. Its deliberate keeps are not logged (`QUIET_KEEPS`, reset after each case, so a failing case cannot hide a real keep later): the boot mutant above showed the line printed for them on every function. A paged object's drop asserts it was never kept (`debug_assert!`): DMA memory and DMA_MAP refuse a pager's object. `iommu-test.sh` and `aarch64-pci-test.sh` want the selftest line with `(0 page(s) kept now)`: on a healthy boot nothing is kept.
24. **VT-d went on submitting to a unit marked broken; the queue's tail could lap its head** (weaker).
    - Evidence: the broken flag lived in the shared state only. `Intel::invalidate` (attach) and the interrupt-entry submits, which take `REMAP` and not the shared state, still queued descriptors behind a wait that never came. `submit` never read IQH, so after a timeout the tail could pass descriptors the unit had not fetched.
    - Fix (dcdce608): `Remap` carries a `broken` flag. It is set by a wait that never came, a queue that never had room, or a register invalidation or write-buffer flush that never finished, and logged once. `submit`, `Intel::invalidate`, `invalidate_domain` and `added` skip a broken unit (false where they answer), and `interrupt_entry` gives a broken unit no new entry. `submit` waits for room for all its descriptors and the wait (`vtd::queue::head`, `vtd::queue::room`, one slot always empty) before writing any; a unit that never makes room is broken.
    - Proof: `queued_invalidation_descriptors` (host) tests `head` and `room`: empty, full, and across the wrap. The broken paths rest on reading: no QEMU unit fails.
25. **`Held` kept 64 records** (weaker).
    - Evidence: past 64, `lost` was set for good, and from then on a domain's memory freed with no driver running never came back to its window.
    - Fix (beeadaa8): `Held` grows with `try_reserve` as the window does, with a per-object `runs_max` that the tests can lower. The bound goes from 64 to 4096 (corrected by the fifth review: about 192 KiB a domain at most, as `runs` and `used` may each grow to 4096 entries of 24 bytes). Why it stays bounded, unlike the window's: the window's runs are at most one more than the live mappings, which the device's budget bounds, while held runs come from frees, which nothing bounds while a driver runs.
    - Proof: `a_held_list_grows_as_it_needs_up_to_its_bound` (host): 1000 runs apart all held and nothing lost, then the bound still holds. The tests that reach the bound use 64.
26. **The churn test had one size and one limit** (test only).
    - Fix (8563f591): `a_window_under_mixed_churn_never_lends_twice_and_finds_its_room`. It keeps 500 live mappings of 1 page or 32-256 pages; a quarter are for a device that reaches only below 1 GiB (bits 30). Over 200k rounds it checks that no two live mappings overlap and that a limited mapping ends below its limit. Every 10k rounds, a take as long as the longest gap the live mappings leave below 1 GiB must succeed, and one page longer must be refused.

### Found by fifth review (k221-rest-2)

A fifth independent review of 6219c265..4f78921d found no real bugs in the changed code. It confirmed five things: the one caller of `map` handles `Stuck`; unmaps through a broken unit keep the frames; IQH's room and wrap; a failed `try_reserve` in `Held` loses addresses but never lends one twice; and `QUIET_KEEPS` cannot hide a real keep. It found the bugs below in the code around the changes. Each fix is its own TheKernel commit.

27. **AMD-Vi's command ring could lap its head** (older than this branch).
    - Evidence: `Ring::send` ignored its wait for room and moved the tail on anyway, so a full ring looked empty (tail == head), and a later completion wait could pass over commands the unit never read. `attach` dropped its wait's answer, and new interrupt entries were queued after a timeout and handed out though never confirmed.
    - Fix (TheKernel f708d416), as VT-d's (bug 24):
      - `Ring::send` reads COMMAND_HEAD and waits for room for all its commands (`amdvi::ring::room`, one entry always empty) before writing any.
      - A ring that never makes room, or a completion wait that never comes, makes the unit broken, logged once. Nothing more is sent to it, and `Amd::flush` answers false, so the shared code marks it broken too.
      - `attach` skips a broken unit and answers the wait's result. On false the shared code forgets the domain; its tables are never freed, so the entry the unit may hold still points at tables.
      - A new interrupt entry is given only once the unit confirmed it. Otherwise it is cleared again, so that asking again does not find it and take it for confirmed.
    - Proof: `entries_and_commands` (host) tests `room`: empty, full, across the wrap, COMMAND_HEAD's other bits. Host mutants: room keeping no slot empty, and room ignored, caught; masking the head's bits off is an equivalent mutant (the division drops them). The broken paths rest on reading: no QEMU unit fails.
28. **VT-d's first invalidation at `start` failed with no trace.**
    - Evidence: it ran before the unit's `Remap` was in `REMAP`, so `broke` found no unit to mark.
    - Fix (2365e68a): the `Remap` is pushed first.
    - Proof: two boot mutants of `iommu64-test` with the first invalidation forced to fail.
      - With the fix: the log says `did not do what it was given`, `is broken: translation not turned on` and `remapping unit 0 did not turn translation on`, and the test fails (`translation was not switched on`).
      - With the `Remap` pushed after the invalidation again: none of those lines, translation on, and the test passes. The failure was lost.
29. **`Intel::invalidate`'s write-buffer flush dropped its answer**, though bug 24's entry said every register wait marks the unit broken.
    - Fix (2365e68a): it goes through `flush_write_buffer`, which marks the unit broken.
30. **A broken VT-d unit still turned translation on; a unit that did not turn it on still lent addresses.**
    - Fix (2365e68a): `Intel::enable` on a broken unit leaves translation off and logs it. `iommu::enable` marks any unit whose `enable` answered false as broken and logs it, so nothing is mapped through it. Before, a unit whose translation command timed out went on lending its window's addresses, which a device that is not translated reaches as physical memory.

### Found by sixth review (k221-rest-2)

A sixth independent review of 4f78921d..f7e429b3 confirmed three things: AMD's room math (byte offsets, the 4096-byte ring, the wrap); the lock order shared state, then `REMAP`, then a ring, with no reentry; and VT-d's `Remap` order, with the write-buffer result honoured. It found one real hole, which the fifth round's fix 30 opened.

31. **A device behind a VT-d unit whose `enable` failed could DMA to all of physical memory.**
    - Evidence: after fix 30, `Intel::enable` on a broken unit left translation off. `pci::Gate::may_master` and `devices::may_master` still let the driver turn bus mastering on, and a ring-3 driver could then program any physical address.
    - Fix (TheKernel f60b6a9c, 61b49932):
      - Every unit says whether it translates (`Unit::translating`).
      - `iommu::may_master` refuses a function whose claiming unit does not translate, once `enable` has run. `devices::may_master` asks it, outside the gate's lock, and logs `bus mastering refused - the IOMMU unit that claims it does not translate`.
      - A unit that breaks later while translating still lets its devices master: they stay confined to their tables.
      - AMD-Vi's `on` stays true after an unconfirmed `enable`, since ENABLE is written and the unit translates. The shared state's broken flag guards it. RISC-V counts as translating once its mode is taken.
    - In the boots no driver reaches BUS_MASTER behind such a unit: its DMA memory is refused first, since the unit is broken. So `enable` (61b49932) also names, through the same decision, each attached function whose bus mastering will be refused.
    - Proof: boot mutants of `iommu64-test` with the first VT-d invalidation forced to fail.
      - With the fix: `remapping unit 0 did not turn translation on`, then `00:00.0 ... 00:1f.3: its unit does not translate - its bus mastering will be refused` for each of the ten functions.
      - With `may_master` allowing every function (the mutant): the first line only, nothing refused.
32. **Broken units were answered unevenly** (consistency).
    - Fix (f60b6a9c):
      - `Intel::invalidate` answers, and `Intel::attach` returns it, as AMD-Vi's does.
      - `iommu::attach` marks a unit broken at once when its attach failed and the unit says it is broken (`Unit::broken`), so `map` and `map_own` refuse before one more unconfirmed mapping.
      - A VT-d interrupt entry that is not confirmed is cleared and not given, as AMD-Vi's (fix 27).
      - `start_remapping` refuses while a unit is broken.
    - Proof: by reading; no QEMU unit fails.

### Found by seventh review (k221-rest-2)

A seventh independent review of f7e429b3..61b49932 confirmed:
- `may_master` covers user space: CONFIG_WRITE is refused, and configuration windows cannot reach the command register (0x04);
- the boot's order before `enable`, and no race after the gate's lock is let go;
- `start_remapping`'s all-or-none keeps interrupts in the old format;
- the consistency fixes.

It found these:

33. **Bus mastering the firmware left on was never switched off** (older than this branch).
    - Evidence: a USB controller's legacy emulation, a network card's PXE or a disk controller may be left mastering by the firmware. Bug 31's refusal then did not stop a device already mastering behind a unit that does not translate.
    - Fix (TheKernel 158f5831): `offer` switches off the bus mastering of every endpoint it hands out, and logs `bus mastering left on by the firmware - off until its driver asks`. Bridges keep theirs, since they carry their devices' DMA; the kernel's own functions are never offered. A driver turns bus mastering on through `BusMaster`, as before. At `enable` (2bd80375), each function `may_master` refuses has its bus mastering switched off too; the kernel's card for debugging is only logged, as kept by the kernel with its DMA not confined.
    - Proof: boot mutants of `iommu64-test` with the first VT-d invalidation forced to fail.
      - With the fix: `bus mastering left on by the firmware - off until its driver asks` for eight functions (00:01.0-00:06.0, 00:1f.2, 00:1f.3: QEMU's firmware leaves them mastering). Their drivers, given DMA memory their unit blocks, then asked for bus mastering, and each was refused (`bus mastering refused - the IOMMU unit that claims it does not translate`).
      - With offer's switching off disabled (the mutant): no `left on by the firmware` line. The firmware's bus mastering stayed on behind the unit that does not translate, though every driver's request was still refused.
    - Since this round no domain is made behind a broken unit (`iommu::attach`, bug 36). In that boot the `enable`-time pass has no function to switch off; offer's pass is the one that does it.
34. **AMD-Vi and RISC-V counted as translating before their enable was confirmed.**
    - Evidence: after an unconfirmed `enable` (a broken ring or a wait that timed out), INVALIDATE_ALL and DEVICE were never processed, and devices may still DMA untranslated.
    - Fix (2bd80375): AMD-Vi's `translating` is `on && confirmed`, where `confirmed` is `enable`'s wait. `on` stays, for the flush logic. RISC-V translates only once its invalidation is confirmed.
35. **`restore_config` after D3hot wrote bus mastering back with no `BusMaster` alive.**
    - Fix (158f5831): `restore_config` takes `master`. After D3hot it is true only for a function whose driver holds a `BusMaster` and `may_master` allows. The S3 resume passes true: only drivers' and the kernel's bus mastering were on by then.
    - Proof: `a_reset_function_gets_its_configuration_back_but_not_its_state` (host) restores with and without `master`. Host mutant (`master` ignored): caught.
36. **A unit that never started was more lenient than one whose enable failed.**
    - Evidence: a unit the DMAR or IVRS names that failed to start, or one past the most used, left its functions "unclaimed", and they were let through.
    - Fix (2bd80375): such a unit is kept among the units as `iommu::Dead`, for what it claims. It never attaches, never translates and is broken, so its functions get no domain, no DMA memory and no bus mastering. Functions no unit claims keep the old policy. `iommu::attach` gives a unit that is not working nothing, and makes no tables for it.
    - Proof: by reading; QEMU's units all start.
37. **Smaller:**
    - At `enable`, the kernel's card for debugging gets its own wording.
    - netcons switches the card's bus mastering off when it gives up after `keep`.
    - `PortBitmap::allow` refuses any range touching PCI's configuration ports (`PCI_CONFIG`): 0xCF8 and 0xCFA-0xCFF.
      - First it refused all of 0xCF8-0xCFF. `boot64-test` then failed twice: power's ports include the FADT's reset register at 0xCF9, so power did not start (`the kernel would not enable the ports`). init's e1000 waited for power to say where its pin arrives, and the watchdog stopped net, which was waiting for the card.
      - 4208a064 allows 0xCF9 again. A configuration access still needs 0xCF8's or 0xCFA's bit: a dword at 0xCF8 covers 0xCF8, and one at 0xCF9 covers 0xCFA.
      - Test: `pci_configuration_ports_are_never_allowed`. Host mutants, each caught: the check off; an overlap from below missed; 0xCF9 refused again.
    - VT-d's remapping is given up as AMD-Vi's (`intel::abandon_remapping`: entries cleared, tables forgotten). It is called on every failure path, including a failed `prepare_remapping` and a failed `start_remapping`.

### Found by eighth review (k221-rest-2)

An eighth independent review of 4208a064 confirmed:
- 0xCF9: only a byte access reaches it alone (a 16- or 32-bit access also covers 0xCF8 or 0xCFA, whose bits are not set, and faults);
- `abandon_remapping` on every failure path;
- AMD-Vi and RISC-V counted as translating only once confirmed;
- the matching of a `Dead` unit's scope;
- the PCI configuration S3 saves is the kernel's own, not a way round the firmware.

It found these:

38. **An S3 wake left the IOMMU off, with bus mastering back on** (older than this branch's IOMMU work).
    - Evidence: the firmware resets VT-d and AMD-Vi on the wake. `suspend.rs`'s `restore_pci` then wrote every saved command register back, bus mastering included, so drivers' devices could DMA to all of memory.
    - Choice: S3 is refused while any unit translates. The full restore was not done: putting VT-d back means its root table, queued invalidation, the interrupt table (IRTA), TE and IRE again, in order, each confirmed; AMD-Vi its device table, command ring, event log and enable; RISC-V its DDT and queues; and on any failure, bus mastering left off for that unit's functions. That is a second start path for three drivers, on resume, which QEMU's S3 cannot exercise for AMD-Vi or RISC-V. Refusing is safe, small and says why; the restore is under Not done.
    - Fix (TheKernel 7eb23071): `arch::suspend::sleep` returns `an IOMMU unit translates, and its state is not put back after a wake yet - not suspended` when `iommu::translating_any()`. power already passes the refusal on (`suspend: the kernel did not (InvalidArgument)`) and puts its devices back. A hibernate snapshot (`park_for_snapshot`) is refused the same way: the image would wake on units the restoring kernel set up with its own tables.
    - Proof: `iommu64-test`'s NVMe machine now has S3 on (`ICH9-LPC.disable_s3=0`) and types `suspend`. Its log: `[power] suspend: to S3 (sleep type 1/1)`, then `[acpi] suspend: an IOMMU unit translates, ... - not suspended`, and the steps after it (edu, the network card's DHCP) still run with translation on. The script checks that line. Boot mutant (the refusal off): the machine went to S3 with VT-d on (`[acpi] suspend: to S3 ...`, then nothing); nothing woke it, and the test failed: `the steps did not all run`. `suspend64-test` (no IOMMU) still sleeps and wakes.
39. **`power`'s restore after D3hot raced a driver's bus-mastering handle.**
    - Evidence: `devices.rs`'s `power` read `mastering()` with the device's master lock let go before `restore_config` wrote the command register. A driver's last `BusMaster` closing in between switched bus mastering off, and the restore then switched it on again with no handle alive.
    - Fix (7eb23071): `Device::with_mastering` runs the decision and the write under the master lock, the one `bus_master` and `BusMaster::drop` hold. The lock order stays the device's master lock, then the IOMMU's state lock (`may_master`), as in `BusMaster::drop`.
    - Proof: by reading. QEMU's devices with a driver have no power management (bug 35), so no boot takes this path, and the race is not one a mutant can show in a boot.
40. **Offer switched off the firmware's bus mastering behind a translating unit too.**
    - Evidence: behind a working unit with no context entry for it, a function's DMA already reaches nothing, so switching it off only cost compatibility. And where it must be switched off, the display controller scanning out the boot framebuffer would go dark until its driver asked.
    - Fix (7eb23071): offer switches it off only where `iommu::will_confine` says no working unit will confine the function: no units, none claims it, or its unit is broken or never started. This is checked after `attach`, which marks a unit that refused the function broken. A display controller (class 03) keeps it, logged as `a display controller - the bus mastering the firmware left on is kept, for its boot framebuffer, though nothing confines its DMA`. `enable`'s pass for refused functions goes through the same `master_off_unconfined`.
    - Proof:
      - `iommu64-amd-test` (both machines) and `iommu64-test`: no `left on by the firmware` line now; the round before, eight on each IOMMU machine.
      - `boot64-test` and `gui64-test` (no IOMMU): `00:04.0: bus mastering left on by the firmware - off until its driver asks (no IOMMU unit confines it)`, as before.
      - Boot mutants: `will_confine` always true, on `boot64-test`: no `left on by the firmware` line (00:04.0 kept mastering); always false, on `iommu64-amd-test`: 7 and 6 functions switched off behind the translating unit (blk, ahci), against none with the fix.
      - No QEMU display controller is left mastering by its firmware, so the class 03 exemption is not booted.
41. **Smaller:**
    - On a tie, the claiming unit is now the first of the strongest claims (`iommu::claimer`). `max_by_key` took the last: a `Dead` unit, appended after the started ones, over a started one naming the same function. `amdvi::unit_for`, `Dmar::unit_for` and AMD-Vi's interrupt side take the first. VT-d's interrupt side (`vtd::remap::unit_of_device`) took the last too and now takes the first (2fc9dd37). Test: `several_units_each_get_their_own_sources` (a function two units name, two units taking all the rest). Host mutant (`>=`, the last): caught.
    - `enable` names each unit that never started (`remapping unit N never started: its functions get no DMA memory and may not master the bus`). It still says `translation on` when every started unit turned it on: a `Dead` unit no longer keeps that line away.
    - The comment at `attach`'s unclaimed branch no longer says a unit that could not be started lands there (it is a `Dead` unit since bug 36).

### Found by ninth review (k221-rest-2)

A ninth independent review of 2fc9dd37 confirmed:
- the lock order: no deadlock;
- AMD-Vi's default device table entry blocks DMA (BLOCKED, mode 0, IR=IW=0);
- the claiming unit's ties;
- S3 and hibernation have no other entry points.

It found two real bugs, both from edges bug 40's rule made. They were fixed by simplifying, not patching:

42. **Behind a unit whose `attach` failed for another reason, the firmware's bus mastering stayed on all boot.**
    - Evidence: bug 40 kept the firmware's bit wherever `will_confine` said a working unit would confine the function. When `attach` failed for want of a domain id or memory, the unit was not broken, so the bit was kept. The function had no context entry; `enable`'s pass only walks domains, so it never reached it, and the firmware's DMA ran untranslated.
    - Fix (TheKernel 276e3a3f): back to the seventh review's rule. offer switches off every endpoint's firmware bus mastering, whatever the IOMMU, and now before `size_bars`, so no firmware DMA runs while the BARs are sized and moved. `will_confine` is gone.
      - The only exemption is the function that shows the boot framebuffer. `pci::shows_framebuffer` decides it: one of its memory BARs holds the framebuffer's address, or, for the legacy window (0xA0000-0xBFFFF), it is a VGA controller (class 03, subclass 00) decoding memory, with every bridge above it forwarding VGA. A display controller is decided once its BARs are known; the boot screen's is logged as `shows the boot framebuffer (at ...) - the bus mastering the firmware left on is kept, for its screen`. AArch64's screen is ramfb's, in memory, so no function is exempt there.
      - `enable`'s line for a refused function no longer comes with a contradictory `off until its driver asks`. The boot screen's says its driver's bus mastering will be refused, and that the firmware's, kept, is not confined.
    - Proof:
      - Host: `the_boot_framebuffer_s_device_is_the_one_whose_bar_or_vga_window_holds_it` (a BAR's first and last byte, just outside it, the VGA window with memory decoding off and on, a display controller that is not VGA-compatible, a bridge that does and does not forward VGA).
      - Boots: on a q35 with UEFI, OVMF leaves the VGA controller at 00:01.0 mastering. Its log says `00:01.0: shows the boot framebuffer (at 0x80000000) ... kept`; 00:02.0, 00:03.0, 00:04.0, 00:1f.2 and 00:1f.3 say `left on by the firmware - off until its driver asks`.
      - Boot mutants on that machine: offer's switching off disabled (with VT-d): no `left on by the firmware` line, five functions left mastering. No framebuffer address given: 00:01.0 is switched off like the rest. So a display controller is exempt only when it shows the boot screen, not for being one.
43. **S3 and snapshots were refused only while a unit translated, not while VT-d remapped interrupts.**
    - Evidence: VT-d's IRE comes on early in the boot and stays on when `enable` fails to turn translation (TE) on, and a wake loses IRE and IRTA.
    - Fix (TheKernel 78339665): `sleep` and `park_for_snapshot` refuse on `translating_any() || remapping()` (`suspend.rs`'s `iommu_on`). The message is now `an IOMMU unit translates or remaps interrupts, ...`; `iommu-test.sh` checks the new line.
    - Proof, boot mutants on a q35 with VT-d and S3 on, VT-d's `enable` forced to fail (TE never on, IRE on): S3 still refused. With that and the remapping check removed: `[acpi] suspend: to S3 ...` - the machine slept with remapping on.
44. **A hibernation restore had no check** (`stop_for_restore`).
    - Evidence: a restoring boot whose units translate would have its tables overwritten by the image while the units still walk them, and the image's kernel would find units it did not set up.
    - Choice: refused, not quiesced. Clearing bus mastering already happens there (`ipc.rs` switches off every endpoint's before the copy). But the units would still walk this boot's root and interrupt tables, which the image overwrites, and the image's kernel would not know they are on. Turning the units off before the copy is a third path through each driver, and the image's kernel would still find no IOMMU of its own. Refusing keeps this boot running and the image as it was.
    - Fix (78339665): `stop_for_restore` refuses with `an IOMMU unit translates or remaps interrupts here, and the image would overwrite its tables - this boot goes on`. The IOMMU refusals (snapshot and restore) come back to the program as AccessDenied, not TimedOut, which `hibernate` reported as "the other CPUs did not all stop".
    - Proof: on a q35 with UEFI, an image was made with no IOMMU, then the same machine was booted with VT-d. `hibernate resume` gave `[hibernate] not restored: an IOMMU unit translates or remaps interrupts here, ...`, and `/var/hibernate is back`. `hibernate image` gave `[hibernate] no snapshot: an IOMMU unit translates or remaps interrupts, ...`. The boot went on to its last step. Boot mutant (the restore check removed): `[hibernate] restoring 16113 pages: this boot ends here`, with VT-d on.
45. **Refusal lines had no limit** (weaker).
    - Evidence: VT-d's fault interrupt and AMD-Vi's, the SMMU's and RISC-V's event queues said every record. A device the firmware left mastering, now switched off from memory, may fault until its driver resets it.
    - Fix (276e3a3f): every refusal line asks `iommu::may_say` first: at most 20 a second. The rest are counted, and the count is said with the next line, or from the tick once a second starts with none said (`[iommu] N more refusal(s) not said (at most 20 a second)`). Every record is still cleared whether said or not. `kernel64::saylimit::SayLimit` uses atomics only, for interrupt handlers.
    - Proof: `at_most_so_many_lines_a_window_and_the_rest_counted` (host). The test machines' one refusal (edu's) is still said.

### Found by tenth review (k221-rest-2)

A tenth independent review of 276e3a3f found nothing that breaks correctness. It confirmed:
- the BAR containment;
- the bound on the legacy walk;
- the refusals' consistency;
- `saylimit`.

It asked for these:

46. **The boot display was the last function that matched, not the first.**
    - Fix (TheKernel 27117add): the first function that shows the framebuffer is the boot display. A later one is said (`also claims the boot framebuffer ..., which another function shows - not kept`) and switched off. `shows_framebuffer` requires memory decoding on the BAR path too. The legacy VGA walk stops after `BRIDGES_MAX` (8) bridges, as the pin swizzle's does. offer's comment says a display controller is sized with the firmware's bit still on.
    - Proof:
      - Host: the test now covers a BAR that holds the framebuffer with memory decoding off, and bridges that loop. Mutant (the memory-decoding check removed): caught.
      - Boot: a q35 with UEFI and a second VGA (`-device secondary-vga`), with a hook making every display controller match. With the fix: `00:01.0: shows the boot framebuffer (at 0x80000000) ... kept`, then `00:04.0: also claims the boot framebuffer (at 0x80000000), which another function shows - not kept`. With the last winning (the mutant): both say `shows the boot framebuffer ... kept`, and 00:04.0, the second, became the boot display.
47. **The IOMMU refusals were told apart by their text.**
    - Evidence: `ipc.rs` matched `why.contains("IOMMU")`. AccessDenied, what it returned, is also the system handle's rights refusal.
    - Fix: HIBERNATE_SNAPSHOT and HIBERNATE_RESTORE check before anything is copied and return `abi::hibernate::REFUSED_FOR_IOMMU`, a value no handle reaches, as `RESUMED` is (TheKernel fba22e2c). `park_for_snapshot` and `stop_for_restore` keep their checks as guards. `hibernate` says the reason for both (TheTaaJ 2ac63bef7): `no image made - an IOMMU translates or remaps interrupts here, and the kernel cannot put it back after a restore yet`, and, for the restore, the line in bug 48.
    - Proof: boot mutant, the restore's check removed (so only `stop_for_restore`'s guard refuses): the kernel's guard said `not restored: ...`, but the program got TimedOut and said `this boot's other CPUs did not all stop for it ... /var/hibernate is back: try again` - the image put back and the wrong reason given.
48. **An image the IOMMU refused was put back, for a later boot to restore.**
    - Evidence: a later boot that could restore it would roll memory back over a file system that moved on since.
    - Fix (2ac63bef7): on `REFUSED_FOR_IOMMU`, `hibernate` removes the image it put aside, as Linux drops an image it does not resume. It says so: `not restored - an IOMMU translates or remaps interrupts here, and the kernel cannot put it back after a restore yet; the image is invalidated: /var/hibernate.used removed`.
    - Proof: the scratch scenario (an image made with no IOMMU, resumed with VT-d), with `hibernate check` after the refused resume. `[hibernate] not restored: an IOMMU unit translates or remaps interrupts here, ...`, then `hibernate: not restored - an IOMMU translates or remaps interrupts here, ...; the image is invalidated: /var/hibernate.used removed`, and `hibernate check` found `no image in /var/hibernate`. `hibernate image` then gave `no image made - an IOMMU translates or remaps interrupts here, ...`. Mutant (the image kept): the program said `the kernel did not restore the image (Ok(2305843009213693952)) ... /var/hibernate is back`, and `hibernate check` found the whole image still there. (This mutant's disk was rebuilt by `hibernate64-test` with the mutated program: the disk's programs are its own, not the ISO's.)

## Tests

- **Host:**
  - kernel `cargo test --lib --target x86_64-unknown-linux-gnu`: 782 pass, 3 ignored after the fifth review's fixes (new assertions in `entries_and_commands`), and after the fourth review's fixes (new: `a_held_list_grows_as_it_needs_up_to_its_bound`, `a_window_under_mixed_churn_never_lends_twice_and_finds_its_room`; new assertions in `queued_invalidation_descriptors`); 780 pass, 3 ignored after the third review's fixes (new: `a_window_under_dma_map_churn_comes_back_whole`, `a_window_grows_its_list_as_it_needs`; `a_window_keeps_at_most_its_runs_and_never_grows_its_list` became `a_window_with_no_room_for_a_run_never_lends_an_address_twice`); 778 pass, 3 ignored after the second review's fixes (775 after the first's). New from the second review: `a_refused_own_mapping_gives_back_nothing_it_did_not_take`, `held_memory_mapped_again_keeps_its_time`, `a_window_keeps_at_most_its_runs_and_never_grows_its_list`. New: `memory_given_back_twice_is_free_once`, `freed_memory_is_held_until_a_whole_driver_has_run`, and from the k221-rest-2 review `a_refused_program_mapping_is_taken_out_and_flushed`, `a_refused_own_mapping_leaves_held_memory_held`, `held_memory_is_bounded` (each failed before its fix); new assertions in `queued_invalidation_descriptors` and `capabilities_read_as_qemus`.
  - `virtio`: 73 pass.
- **Builds, each TheKernel commit checked on its own** (`cargo check --release`, no warnings); `make iso64 cprogs64` and `make kernel-aarch64 user-aarch64 cprogs-aarch64`, no warnings of Rust's.
- **Hand mutants, each alone, then restored:**
  - host:
    - ACCESS_PLATFORM left out of `accepted_features`: `access_platform_is_accepted_whenever_offered_and_never_otherwise` fails;
    - `iotlb_domain` with global granularity, then with its DID at bit 32: `queued_invalidation_descriptors` fails;
    - `iotlb_invalidate_domain` with IIRG 01: the same;
    - `caching_mode` reading bit 8: `capabilities_read_as_qemus` fails;
    - `give_own` without its `remove`: `memory_given_back_twice_is_free_once` fails;
    - `Held::release` one end early, without its `retain`, `take_out` doing nothing, `hold` keeping empty runs: `freed_memory_is_held_until_a_whole_driver_has_run` fails, each.
    - from the fifth review: AMD's `ring::room` keeping no entry empty, and room ignored, each caught; the head's low and high bits not masked off survives as an equivalent mutant.
    - from the fourth review, each caught: `Window::take` ignoring its limit (the mixed churn and two others); `queue::room` keeping no slot empty; `queue::head` not shifting IQH; `Held::room` ignoring its bound; the bound back at 64 (`a_held_list_grows_as_it_needs_up_to_its_bound`).
    - from the third review, each caught: the window's room capped at 256 again (`a_window_under_dma_map_churn_comes_back_whole`, `a_window_grows_its_list_as_it_needs`), never room, and `runs_max` ignored.
    - from the second review, each caught: `own` removing from the window before mapping, and giving back on refusal as before; `take_out` keeping no time; `freed` ignoring the old time, and taking the new time over the old (survived at first: a case with an earlier new time added, TheKernel efd991f6); `release` keeping passed `used` times; `lost` ignored; the window inserting past its cap on `remove` and on `give`, and keeping the smaller part.
    - from the k221-rest-2 review, each caught: `map_frames` without its flush, without its unmap, and flushing on success too (`a_refused_program_mapping_is_taken_out_and_flushed`); `own_refused` giving held runs to the window, and taking them out of `Held` (`a_refused_own_mapping_leaves_held_memory_held`); `hold` with no cap, not joining, joining with the new run's time only; `take_out`'s split dropping the left part, and splitting past the cap (`held_memory_is_bounded`, and the other two Held tests for the split).
  - boots, each a build and an `iommu64-test` (three VT-d machines):
    - from the sixth review: see bug 31 (bus mastering behind a unit that does not translate);
    - from the fourth review: `dma_map_with` not keeping a `Stuck` refusal's frames: fails on every function - `FAILED: its DMA memory in the IOMMU: a client's memory its unit may still reach was freed`;
    - ACCESS_PLATFORM refused (`accepted_features` without it): fails - `vconsole did not start behind the IOMMU` on the sdhci and usb machines, the NVMe one's steps never ending; vconsole says `the device would not start: the device did not take the features`;
    - the DMA grant not unmapping (`DmaGrant::drop` without `unmap_own`): fails - `a kernel selftest failed` on all three, `FAILED: its DMA memory in the IOMMU: its memory was still mapped for it after it was freed`;
    - refused DMA memory given (bug 1's error path off): fails - `memory was given though its mapping was refused`;
    - freed memory back to the window at once (bug 4's hold off): fails - `memory a driver's device could reach was not held out of the window`.
- **Boots after the tenth review's fixes** (TheKernel fba22e2c, TheTaaJ 2ac63bef7): `iommu64-test`, `hibernate64-test`, `gui64-test` and `quickboot64-test` passed on the first run. `boot64-test` failed once on check-boot's channel count: power's late watch of settingsd (`settingsd did not answer the watch of power.* in time ... looking again in 2 s`, the flake in the third review's boots), which nothing here touches; it passed on the rerun. The scratch scenarios on the final tree: as in bugs 46-48; with a second VGA and no hook, only 00:01.0 shows the framebuffer.
  - Host tests: 785 pass, 3 ignored. `cargo check --release` for x86_64, AArch64 and RISC-V: no warnings.
- **Boots after the ninth review's fixes** (TheKernel 276e3a3f): `iommu64-test`, `iommu64-amd-test`, `aarch64-smmu-test` (the kernel rebuilt for AArch64), `suspend64-test`, `hibernate64-test`, `boot64-test`, `quickboot64-test` and `gui64-test` all passed on the first run. The firmware's bus mastering was switched off on 8, 6 and 6 functions of `iommu64-test`'s machines; the sdhci and usb machines' VGA, which shows the boot screen, kept it (the NVMe machine has none). `boot64-test` and `gui64-test` (BIOS, no IOMMU): 00:04.0 switched off, as before. The scratch scenarios on the final tree: S3 with VT-d refused; the image made with no IOMMU not restored with VT-d, no new snapshot (`hibernate: the kernel made no snapshot (AccessDenied)`), and the boot went on to its last step.
  - Host tests: 785 pass, 3 ignored (new: `the_boot_framebuffer_s_device_is_the_one_whose_bar_or_vga_window_holds_it`, `at_most_so_many_lines_a_window_and_the_rest_counted`). `cargo check --release` for x86_64, AArch64 and RISC-V: no warnings.
  - Mutants: see bugs 42-44, each a build and a boot of a q35 with UEFI (scratch scenarios: S3 with VT-d; an image made with no IOMMU, resumed with VT-d; a plain boot).
- **Boots after the eighth review's fixes** (TheKernel 7eb23071; 2fc9dd37 changes only VT-d's interrupt-side tie and its host test): `iommu64-test`, `iommu64-amd-test`, `aarch64-smmu-test` (the kernel rebuilt for AArch64), `suspend64-test`, `boot64-test`, `quickboot64-test` and `gui64-test` all passed on the first run.
  - Host tests: 783 pass, 3 ignored. `cargo check --release` for x86_64, AArch64 and RISC-V: no warnings.
  - Mutants: bug 38's refusal off (iommu64-test): failed, the machine went to S3 with VT-d on (`[acpi] suspend: to S3 ...`, then nothing); nothing woke it, and the test failed: `the steps did not all run`; bug 40's check: `will_confine` always true, on `boot64-test`: no `left on by the firmware` line (00:04.0 kept mastering); always false, on `iommu64-amd-test`: 7 and 6 functions switched off behind the translating unit (blk, ahci), against none with the fix; bug 41's tie (host, `>=`): caught. Bug 39's race and the class 03 exemption are not boot-testable on QEMU (no D3hot path; no display left mastering).
- **Boots after the seventh review's fixes** (the final tree, after 4208a064): `boot64-test`, `iommu64-test`, `iommu64-amd-test`, `aarch64-smmu-test`, `quickboot64-test` and `audio64-test` all passed.
  - The firmware's bus mastering was switched off on the functions it had left on: 00:04.0 on `boot64-test`'s machine, eight on each IOMMU machine. The drivers turned it back on through `BusMaster` (`bus mastering on, for its driver`): on `boot64-test`'s machine the disk (00:04.0), the NIC (e1000, 00:03.0) and 00:05.0. Each test's disk, network, USB, sound and display checks passed.
  - power started (`ACPI: DSDT loaded`, no `would not enable the ports`). No machine says `mastering refused`, `will be refused`, `did not do what it was given`, `did not turn translation on`, `did not confirm` or `never freed`.
  - Before 4208a064, `boot64-test` failed twice as bug 37 says; the other five passed.
  - QEMU's sound card has no power management (`the card has no power state to go to`), so no boot takes the D3hot path. Bug 35's fix rests on its host test.
  - Host tests: 783 pass, 3 ignored. `cargo check --release` for x86_64, AArch64 and RISC-V: no warnings.
- **Boots after the sixth review's fixes**: `iommu64-test`, `iommu64-amd-test`, `aarch64-smmu-test` (the kernel rebuilt for AArch64), `boot64-test` and `quickboot64-test` all passed on the first run. Drivers turned bus mastering on as before (`[pci] ... bus mastering on`), with no `will be refused` or `bus mastering refused` line. Every IOMMU machine shows the selftest line with `(0 page(s) kept now)`, and none says `did not do what it was given`, `did not turn translation on`, `did not confirm` or `never freed`. Host tests: 782 pass, 3 ignored. `cargo check --release` for x86_64, AArch64 and RISC-V: no warnings.
- **Boots after the fifth review's fixes**: `iommu64-amd-test`, `iommu64-test`, `aarch64-smmu-test` (the kernel rebuilt for AArch64), `boot64-test` and `quickboot64-test` all passed on the first run. Every IOMMU machine shows the selftest line with `(0 page(s) kept now)`, and none says `did not do what it was given`, `did not turn translation on`, `not turned on`, `did not confirm` or `never freed`. VT-d medians for 1 page: 1.9-3.2 µs to map, 16-26 µs to close; AMD-Vi 31-52 µs (the host loaded). `cargo check --release` for x86_64, AArch64 and RISC-V: no warnings.
- **Boots after the fourth review's fixes**: `sdhci64-test`, `quickboot64-test`, `boot64-test` and `aarch64-smmu-test` (the kernel rebuilt for AArch64) passed on the first run. `iommu64-test` and `iommu64-amd-test` failed on the first run, both on one check: the scripts still wanted the selftest line's old end, without `kept when not confirmed (...)` (4f78921d fixed the scripts). Run again, both passed. Every IOMMU machine shows the new selftest line with `(0 page(s) kept now)`, vconsole ready, no FAILED, and no `did not confirm`, `did not do what it was given` or `never freed`. VT-d medians for 1 page: 1.9-3.1 µs to map, 16-26 µs to close (the host loaded with other lanes' boots); AMD-Vi 32-45 µs.
  - `cargo check --release` for x86_64, AArch64 and RISC-V: no warnings.
- **Boots after the third review's fixes**: `iommu64-test`, `iommu64-amd-test`, `aarch64-smmu-test` (the kernel rebuilt for AArch64), `sdhci64-test` and `quickboot64-test` passed on the first run. Every IOMMU machine shows the selftest line (now with the stuck-refusal check) and vconsole ready, with no FAILED and no `did not confirm`. VT-d medians for 1 page: 2.0-2.2 µs to map, 10.4-16.8 µs to close; AMD-Vi 28 µs.
  - `boot64-test` failed twice before it passed, both times in code these commits do not touch, with no IOMMU on the machine:
    - first run: check-boot's channel count was one higher at the last `ps`, in power and settingsd. The log says `[power] settingsd did not answer the watch of power.* in time ... looking again in 2 s`: the late watch, with the host loaded (load average ~10). check-boot's late-watch exception did not recognise it.
    - second run: its `smp64-test` prerequisite stalled with 2 CPUs in `selftest::threads` (`Scheduler::pick_next_charging`).
    - third run: passed. Logged here as other lanes' flakes, not fixed.
  - `cargo check --release` for x86_64, AArch64 and RISC-V: no warnings.
- **Boots after the second review's fixes**: `iommu64-test`, `iommu64-amd-test`, `aarch64-smmu-test` (the kernel rebuilt for AArch64), `sdhci64-test`, `boot64-test`, `quickboot64-test`: all passed. Every IOMMU machine shows the selftest line, vconsole ready, no FAILED and no `did not confirm`. VT-d medians, map and close: 2.3-2.7 and 11.1-12.7 µs for 1 page, 5.1-5.2 and 14.4-15.3 µs for 256; AMD-Vi 34-37 µs. `cargo check --release` for x86_64, AArch64 and RISC-V: no warnings.
- **Boots after the k221-rest-2 review's fixes** (2026-12-26, the final tree, shared slots with many other boots running):
  - `iommu64-test`: passed. VT-d medians, map and close: 2.6-3.9 and 12.5-18.3 µs for 1 page, 5.8-9.1 and 19.0-22.1 µs for 256.
  - `iommu64-amd-test`: passed (36-48 µs a map, against 28 before: the host was loaded with other lanes' boots; AMD-Vi's path is unchanged).
  - `aarch64-smmu-test`: passed (kernel rebuilt for AArch64; the NVMe machine's vconsole behind the SMMU; every machine's selftest line).
  - `sdhci64-test`, `screen64-test`, `boot64-test`, `quickboot64-test`: passed.
- **Boots** (2026-12-25, KVM for x86_64, TCG for AArch64, each through the shared boot slots), all on the final tree:
  - `iommu64-test`, twice: passed both times (the numbers above; vconsole ready and logd's handover, the selftest line, one refusal - edu's - on each of the three machines).
  - `iommu64-amd-test`: passed (blk and ahci machines: vconsole, selftest, e1000e/virtio-net DHCP).
  - `aarch64-smmu-test`: passed (the NVMe machine's vconsole on PCI behind the SMMU took the log; every machine's selftest line).
  - `sdhci64-test` (the SD card and eMMC without an IOMMU): passed; the sdhci machine of `iommu64-test` (with VT-d) passed twice.
  - `screen64-test` (the screens' selftest's changed line, no IOMMU): passed, after the mutants, on the restored tree rebuilt.
  - `boot64-test`: passed. `quickboot64-test`: passed, and again at the end on the restored tree (the shell in 2.1 s).

## Not done

- **The real PCs:** several Intel units, AMD-Vi's remapping, and a VT-d unit *with* caching mode (QEMU's `caching-mode=on`, used with VFIO, was not booted: `Unit::added` then invalidates as before, the path every boot took until this branch).
- **AMD-Vi's flush** is unchanged: its INVALIDATE_IOMMU_PAGES is already domain-wide, and whether a page added needs it depends on the unit's NpCache bit, not read here. 28 µs a map there.
- **Freed frames that come back as the same device's new DMA memory** (from the k221-rest-2 review, older than this branch): mapped one to one again, at addresses an old ring of the device's may still use until its next driver resets it. Only that device's own memory is reached, and only before the reset. Avoiding it needs `Device::dma` to keep refused frames while it asks for others, which is more change than the risk asks for here. `map_own` takes such frames out of `Held` (bug 8 keeps that right).
- **A unit that fails to enable, or stops confirming flushes,** is not booted: QEMU's units do neither. Bugs 14, 16, 18 and 19's unmap paths rest on reading the code.
- **Attaching through a broken VT-d unit** writes the context entry without an invalidation (`Intel::invalidate` skips a broken unit). Only a function newly attached is affected, and a broken unit already refuses every mapping.
- **A broken unit stays broken until the next boot:** one unconfirmed invalidation stops all mapping through that unit, and every address and frame it may still reach is kept. That is acceptable for what it means, a hardware fault; no recovery (resetting the unit, re-checking its queues) is tried.
- **A domain attached late** (hot-plug, a function found after its memory was made) would need to account for live `Untranslated` or `Blocked` memory: it was never mapped, and nothing takes it back. Today every domain is attached at enumeration, before any DMA memory is asked for.
- **The sdhci machine's occasional slow rounds** are not explained beyond the host's scheduling; the QEMU big-lock reason above is a guess.
- **i219 and rtl8168:** still no QEMU model.
- **No suspend or hibernation on most PCs with an IOMMU, for now** (a loss at the product level, bugs 38, 43, 44): VT-d's interrupt remapping comes on early in every boot that has a DMAR with interrupt remapping, and AMD-Vi's where it remaps interrupts. So S3, hibernate snapshots and restores are refused on essentially every recent Intel PC, and on AMD PCs with remapping, until the units are put back after a wake or a restore (the entry below). A laptop with VT-d cannot sleep or hibernate on this system today.
- **USB keyboards before their driver:** offer switches off the bus mastering of an xHCI or EHCI controller the firmware left on, before the BIOS handoff. Where the firmware's SMM code emulates a PS/2 keyboard from a USB one, that keyboard may stop until the USB driver takes the controller over. To be checked on real hardware with a USB-only keyboard (the firmware's menu, then the boot until `usb` starts).
- **The IOMMU after an S3 wake or a restore** (bugs 38, 43, 44): S3, hibernate snapshots and restores are refused while any unit translates or remaps interrupts. Putting the units back on resume is not done: VT-d's root table, queued invalidation, IRTA, TE and IRE; AMD-Vi's device table, command ring and enable; RISC-V's DDT and queues; each confirmed, and with bus mastering left off for a unit's functions if it cannot be. A PC with an IOMMU cannot suspend or hibernate until then.
- **USB controllers' legacy handoff:** where offer switches a firmware-mastering xHCI or EHCI off (every endpoint's, since bug 42), the firmware's SMM code may still own the controller (USB legacy support, the BIOS-owned semaphore). Its handoff is the driver's, later; between the two, the firmware's emulation may see its DMA stopped. Not seen on QEMU.
- **No `iommu=off`:** there is no way to turn the IOMMU off at boot. A machine whose only unit fails to start or to enable gives its devices no DMA memory and no bus mastering, so disks and network behind it do not work.

## Testing note

- `make iommu64-test`: each of `build/iommu64.log`, `.sdhci`, `.usb` shows `[pci] ... 1af4:1043`, `[vconsole] ready: 8 buffers of 16 KiB`, `[logd] the console is the virtio console's from here`, `[selftest] DMA memory of N function(s) mapped in each one's IOMMU domain, taken out when freed, none given when refused, kept when not confirmed (0 page(s) kept now)`, and `[edu] measured (median of 64): DMA_MAP ...` - on VT-d a few µs for the map, ~10-16 µs for the close. No `[selftest] ... FAILED`, one `[iommu] refused` (edu's). On `build/iommu64.log` (the NVMe machine), `suspend` is refused: `[acpi] suspend: an IOMMU unit translates or remaps interrupts, and its state is not put back after a wake yet - not suspended`. On a q35 with UEFI and a VGA, `[pci] 00:01.0: shows the boot framebuffer (at 0x80000000) - the bus mastering the firmware left on is kept, for its screen`, and every other endpoint the firmware left mastering `left on by the firmware - off until its driver asks`.
- `make iommu64-amd-test`: the same lines on `build/iommu64-amd.log.blk` and `.ahci`.
- `make aarch64-smmu-test`: `build/aarch64/pci-smmu.log.nvme` shows `[vconsole] ready` and logd's handover; every machine the selftest line.
- Reviewed: each TheKernel commit's diff and the whole branch's against k221-rest-1, as a reviewer would. Checked:
  - the lock order (`BusMaster::drop` holds the device's master lock, then the IOMMU's state lock; nothing takes them the other way);
  - each function's selftest runs before that function is offered to init (`devices.rs`: the selftest, then `OFFERED` and `kernel_send`), so pretending a driver by its counts races with nothing (corrected by the fifth review: this said the selftests run before init has the device; init is already running then, and holds the functions offered before);
  - `Held` and the window: no range both mapped and free (`take_out` when frames are mapped one to one again), none freed twice (`give_own`'s guard);
  - the refusal paths free the memory through its grant (budget back, mapped runs unmapped) before returning;
  - the VT-d invalidations: the domain-selective descriptor's and register's encodings against VT-d 6.5.2.3 and 10.4.8.1, host-tested; context entries still invalidated globally at `attach`.
  Found and fixed before committing: the refusal's log line was in `dma_with`, so the selftests' deliberate refusals would have printed `could not be mapped` on every boot - moved into the real path's mapping function; blank lines left by the timing probes. The timing probes and edu's extra rounds were taken out before the commits (`git grep -n PROBE-K221R2` finds nothing, in either repo).
- Reviewed (the k221-rest-2 review's fixes, TheKernel 339079c2..ba202dbb): each commit's staged diff, as a reviewer would. Checked:
  - `map`: the flush closure borrows only `state.units` and runs before the window gets the addresses back, so they are never lent while a unit may still translate them;
  - `map_own`: the held part leaves `Held` only after `map_one_to_one` succeeds; a refusal takes the pages out and flushes (`take_out_own`) before `own_refused`, which removes every held run that touches the range from the window again;
  - `Held`: joining only runs that touch, never ones with a gap (the gap may be in the window or mapped); the oldest dropped at the cap stays out of the window, never in it; `take_out`'s in-place loop does not skip the element moved in by `remove`; the split part pushed at the end lies past `end` and is not cut again;
  - `Sessions`: no lock is held across `release_held` (the device's master lock, then the counts' lock, let go before the IOMMU's state lock);
  - `Own::Blocked` is handled wherever `Own` is matched (DMA_PIECES), and compared like Untranslated elsewhere (`dma_with`, netcons).
- Reviewed (the second review's fixes, TheKernel a8d7bd7f..efd991f6): each commit's staged diff, as a reviewer would. Checked:
  - `Space::own`: the closure runs with the state lock held, so nothing reads the window between the mapping and its removal from it; a refusal's flush happens inside the closure;
  - `Held`: `room` never drops a record while `take_out` or `freed` walk a list, so no index shifts under them; only `hold`, outside any walk, drops the oldest; every dropped record sets `lost`;
  - `unmap_own`'s closure takes the device's counts lock inside the state lock, and nothing takes them the other way (`BusMaster::drop` lets the counts' lock go before `release_held`);
  - a flush not confirmed never gives an address back, on all three paths (`map`'s refusal, `unmap`, `unmap_own`);
  - `Window`: every insert is within the capacity reserved at `new`, so nothing allocates after it;
  - `clear_entry` writes the valid word first; the RISC-V MSI table is recorded only once the attach is confirmed.
- Reviewed (the third review's fixes, TheKernel dd222a14..6219c265): each commit's staged diff, as a reviewer would. Checked:
  - every path that takes a mapping away now passes the unit's answer on to whoever frees the frames: `DmaGrant` and `ScreensGrant` through `OnFree::free`, `DmaMapping` through `keep_frames`, a refusal through `Own::Stuck` (matched in DMA_PIECES, `dma_with`, both refusal log lines and netcons);
  - `MemoryObject::drop` asks the grant before it frees anything, and `keep_frames` reaches a composed object's parts, whose own drops free the frames;
  - the selftest's stuck page is freed by hand only after the check, and its budget is given back by the grant;
  - `Window::room` is the only place the list can grow; `try_reserve` never panics;
  - the VT-d sequence never repeats 0, the word's starting value, and wraps only after 2^32 waits.
- Reviewed (the fourth review's fixes, TheKernel dca50dde..4f78921d): each commit's staged diff, as a reviewer would. Checked:
  - `map`'s every early refusal returns `Refused`, and only the unconfirmed partial take-back returns `Stuck`: that path does not give the window back, and the frames are kept before the memory object can go;
  - `dma_map_with` gives back its writable count on both refusals, as before;
  - the selftest's `QUIET_KEEPS` is reset after each case whether its drop came or not, so a failing case cannot hide a later real keep; the hand-freed pages are taken off `KEPT_FRAMES` only after both checks;
  - VT-d: `Intel::broken`/`broke` take `REMAP` only after any `REMAP` guard of the same function is let go, and always under the shared state's lock when they are under one (the order stays shared, then `REMAP`); `submit` reads IQH before writing anything, and with every submit waiting for its own wait, the queue is empty at each start unless a wait timed out, which now breaks the unit;
  - `Held`'s bound is the only thing changed in its logic; the walks still never drop a record.
- Reviewed (the fifth review's fixes, TheKernel f708d416..f7e429b3): each commit's staged diff, as a reviewer would. Checked:
  - AMD: the lock order stays the shared state's, then `REMAP`, then a ring's. `Amd::broken` takes a ring's lock under `REMAP` in `attach`, as `send` already did. `interrupt_entry` sends under `REMAP` and the ring, as before;
  - `Ring::send` writes nothing unless all its commands fit, and the tail register is written once, after them;
  - an interrupt entry not confirmed is cleared before `REMAP` is let go, so nothing else can find it in between;
  - VT-d: the `Remap` pushed before the first invalidation is the one `broke` finds by `slot`. `enable` checks the flag after `invalidate`, so a failure in `enable`'s own invalidation counts too;
  - `iommu::enable` marking a unit broken touches only `state.broken`, which `map`, `map_own`, `unmap` and `unmap_own` read under the same lock.
- Reviewed (the sixth review's fixes, TheKernel f60b6a9c, 61b49932): its staged diff, as a reviewer would. Checked:
  - `devices::may_master` lets the gate's lock go before taking the IOMMU's, and nothing takes them the other way (`iommu::enable` calls `iommu_decided` only after dropping its state lock);
  - `iommu::may_master` picks the claiming unit as `attach` does, and answers true before `enable` and for functions no unit claims, as before;
  - every unit's `translating` is the hardware's state: VT-d's TE command answered, AMD-Vi's ENABLE written, the SMMU's CR0 acknowledged, RISC-V's mode taken;
  - the inherent `is_broken` and the trait's `broken` cannot recurse into each other;
  - VT-d's interrupt entry is recorded in `entries` only once confirmed, so its index stays the next free one after a refusal.
- Reviewed (the seventh review's fixes, TheKernel 158f5831, 2bd80375, 4208a064): each commit's staged diff, as a reviewer would. Checked:
  - offer switches off only endpoints (header type 0, not class 06), before the function is handed to init, so no driver's `BusMaster` can be alive then;
  - at `enable`, `devices::kept` and `clear_bus_master` take the gate's lock and configuration space under the IOMMU's state lock, and nothing takes them the other way (`devices::may_master` lets the gate go first);
  - `Dead` units are appended after the started ones, so `REMAP`, `REGISTERS` and `RINGS` slots still match the started units' indices; a `Dead` unit's functions are attached nowhere and refused by `may_master` through `translating`;
  - `power` reads `mastering` with no lock held of its own; `restore_config`'s `master` masks only bit 2;
  - VT-d's `abandon_remapping` leaves IRE off and the queue on; `interrupt_entry` then answers None (its table is 0).
- Reviewed (the tenth review's fixes, TheKernel 27117add, fba22e2c, TheTaaJ 2ac63bef7): each commit's staged diff, as a reviewer would. Checked:
  - `BOOT_DISPLAY` is set only while it is None, under its lock, so the first match wins whatever the order; a later match is switched off, as any endpoint;
  - `REFUSED_FOR_IOMMU` (1 << 61) is below `RESUMED` (1 << 62) and above any handle; the program checks it before `Ok(handle)`;
  - the restore's check comes before the image is read or anything allocated; the program removes `/var/hibernate.used` only on that value, and every other refusal still puts the image back;
  - `hibernate.rs` is the only caller of either call.
- Reviewed (the ninth review's fixes, TheKernel 78339665, 276e3a3f): each commit's staged diff, as a reviewer would. Checked:
  - offer switches off every endpoint but a display controller before `size_bars`. A display controller is decided right after its BARs are sized, and is switched off unless it shows the boot framebuffer. Nothing hands a function to init before that, and the gate keeps drivers from mastering until `enable`;
  - `shows_framebuffer` compares CPU addresses on both sides: `size_bars` gives each BAR's base through `bus::to_cpu`, and the loader gives the framebuffer's;
  - `boot_display` takes its own lock under the IOMMU's state lock in `enable`, and nothing takes them the other way;
  - `stop_for_restore`'s refusal comes before anything is parked, so the caller's error path (interrupts back on, frames given back) is the whole undo;
  - `SayLimit`: a race at a window's edge can say one line too many or too few, never stop the saying; every VT-d record is cleared whether said or not, so PPF still clears.
- Reviewed (the eighth review's fixes, TheKernel 7eb23071, 2fc9dd37): each commit's staged diff, as a reviewer would. Checked:
  - `sleep`'s refusal comes before anything is saved, parked or written to the FACS, so a refusal changes nothing; power's error path puts its devices and registers back as for any other refusal (`power.rs`'s `not asleep after all` path: the firmware's leaving steps, the devices back to D0, the GPEs armed again);
  - `with_mastering` holds the device's master lock across `may_master` (the IOMMU's state lock) and the configuration write: the same order as `BusMaster::drop`, and nothing takes them the other way (`enable` takes the gate's lock and configuration space under the state lock, never a master lock);
  - `will_confine` before `enable` answers for a started, unbroken unit, and `enable` itself switches off a function whose unit then fails, through `master_off_unconfined`; between offer and `enable` the gate refuses every driver's bus mastering, so no driver's bit is switched off by mistake;
  - `master_off_unconfined` reads the class from configuration space (offset 08, bits 24-31) and only reads the command register for a display controller;
  - `claimer` and `unit_of_device` skip `Claim::No` and replace only on a strictly stronger claim.
