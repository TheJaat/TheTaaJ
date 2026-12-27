# bugfix-3-1: the three follow-ups looked at again - XSAVE's block never smaller than any save writes, the RAM list never cut short, DropCache through a ring tested at boot

*Journal entry · TheJat-WSL, 2026-12-27. On `followups-1` (29bf82655, TheKernel 8e1dc7c0); TheKernel at bugfix-3-1 (a4bd92fc). TheTaaJ: `user/src/bin/fsbench.rs`. TheKernel: `kernel64/src/xstate.rs` (`standard_size`, `block_size`, `Block`), `kernel64/src/arch/x86_64/context.rs`, `kernel64/src/pci.rs` (`RamList`), `kernel64/src/platform_devices.rs` (`bar_lie`, `ram_cut`), `kernel64/src/devices.rs` (`believed`), `kernel64/scripts/fsbench-test.sh`, `kernel64/scripts/vector-test.sh` (`VECTOR_CPU`, `VECTOR_SAVE`).*

## Before starting

- The three items were claimed in mail 578, on followups-1. followups-1 itself (mail 569) already closed all three, as its journal says (NNN-followups-1.md, bugs 1-3):
  1. DropCache's MAP copies go through one function on both paths (`mapcache::Dropping`, serve.rs `drop_cache_begin`/`drop_cache_finish`), and a ring refuses DropCache outright (`rings::takes`; host test `only_the_requests_a_ring_takes_are_served`).
  2. A memory BAR over RAM of any kind in the firmware's map is refused and said ("not believed, not given", devices.rs `believed`, `pci::bar_lie`, `MemoryRegion::is_ram`).
  3. XSAVEC's block is the larger of CPUID 0xD,1:EBX and XCR0's parts added up (`xstate::xsavec_area`).
- So this branch does not redo them. It reads each fix again for what is still open, and closes that. What was found:
  1. **XSAVE and XSAVEOPT still trust 0xD,0:EBX alone.** The standard form's size is CPUID's word with nothing to check it against, the same gap followups-1 closed for XSAVEC.
  2. **XSAVES, when small-kernel-1 meets this branch, has a fallback with a short block.** small-kernel-1 (TheKernel 70252ba4, not in followups-1) adds XSAVES. When it does not trust 0xD,1:EBX it falls back (`how_without_xsaves`) and keeps EBX as the size. If the fallback is XSAVEC, that is the very size it just refused.
  3. **The RAM list for BARs can be cut short.** `believed` checks against at most 128 RAM regions (MEMORY_MAX). A firmware map with more (UEFI maps of 150-300 entries are common on real PCs, many of them RAM kinds side by side) leaves the rest unchecked: a BAR there is believed, with one line in the log.
  4. DropCache: nothing open in the code. The ring path is tested on the host only. The boots never send a DropCache through a ring.
- Branches: `git branch -r` shows no bugfix branch. small-kernel-1 (70252ba4) and big-usb-fault-1 (77e9392c) are not in followups-1 (`git merge-base --is-ancestor`). big-usb-fault-1's EHCI window reads BAR 0 from `BARS`, the record `believed` filters, so it inherits whatever `believed` refuses; nothing to change there.
- The lane rules list J115 (the file service's request paths) and K254 (XSAVEOPT) as MaK-WSL's claims. The coordinator says they are out of date: everything is this machine's now, and MaK-WSL only tests. The changes are kept small anyway.

## Design (written before the code)

### 1. One size for every save form, from CPUID and from the parts

`xstate::block_size(how, xcr0, standard, compacted, sub)`, host-tested, replaces `area` + `xsavec_area` in `context.rs`:

- `sub(i)` gives sub-leaf i's EAX (size), EBX (offset in the standard form) and ECX (bit 1: aligned to 64 in the compacted form).
- FXSAVE: 512.
- XSAVE, XSAVEOPT (the standard form): the larger of 0xD,0:EBX and `standard_size(xcr0)` - the furthest end (offset + size) of any part XCR0 has, at least 576. XSAVE writes each part at its fixed offset, so the block must reach the last one's end.
- XSAVEC (the compacted form): the larger of 0xD,1:EBX and `compacted_size(xcr0)` (small-kernel-1's function, unchanged). XSAVEC writes XCR0's parts only, never IA32_XSS's, so XCR0's sum is what it needs; EBX (which counts XCR0 | IA32_XSS) may be larger, and is then taken.
- Never 0xD,0:EBX for a compacted form: the compacted block can be larger than the standard one once IA32_XSS has parts (tested with such a table).
- Rounded up to 64, at most u32::MAX before rounding (never wraps).
- `context.rs` logs once when CPUID's word is short of the parts: "[cpu] XSAVE...: CPUID gives its block N bytes, its parts add up to M".
- For the merge with small-kernel-1 (the journal's merge note): its XSAVES size is `compacted_size(xcr0 | SUPERVISOR)` checked as it is; its fallback must call `block_size` again for the form it falls back to, so a fallback to XSAVEC gets XCR0's sum and not the refused EBX. `block_size` takes the parts as an argument (`xcr0`) so XSAVES can pass `xcr0 | SUPERVISOR` through the compacted rule.
- Host tests with CPUID tables shaped like real CPUs: an XSAVE-only CPU (no XSAVEOPT, no XSAVEC: QEMU's SandyBridge with xsaveopt off); Skylake client (AVX); Skylake-SP (AVX-512: standard 2688, compacted 2432); a CPU with supervisor parts in IA32_XSS (Intel PT and CET) where the compacted size of XCR0 | IA32_XSS exceeds the standard size; Sapphire Rapids' AMX parts (the 64-byte alignment of XTILEDATA); and each with EBX short or 0.

### 2. The RAM list: adjacent regions joined, and what is past the list refused

`kernel64::pci::RamList` (lib, host-tested) holds the RAM ranges `believed` checks:

- `add(range)`: an empty range is skipped. A range that touches or overlaps one kept is joined to it. Firmware maps list RAM in order, in runs of regions of different RAM kinds side by side (loader, usable, ACPI reclaimable), so joining keeps a long map to a few ranges.
- When the list is full, the range is not dropped: `rest` grows to cover it (the smallest range holding every range not kept); `cut()` gives it.
- `lie(range, also, limit)`: `bar_lie` against the kept ranges (`kept()`), then against `also` (the kernel's image, which `platform_devices` passes), then against `rest`. So a BAR past the list is refused (fail closed) rather than believed. The cost on such a machine: a BAR inside `rest` but between two RAM regions is refused too, and said ("past the RAM regions kept"). (The review replaced `rest`: see "After the review", 1.)
- `platform_devices::note_memory` feeds every RAM region (`is_ram`) and the kernel's image through it, replacing the array and `ram_cut`.
- Host test with a crafted firmware map: every kind of region, RAM runs side by side joined into one range, BARs at each edge; and a map of 300 regions (more than MEMORY_MAX) where a BAR over the last RAM region is refused.

### 3. DropCache through a ring, at boot

fsbench (the k251 ring boot test, `fsbench64-test`) asks for a DropCache through its ring: it must be refused (BadRequest), and the ring must still answer the next lookup. Then one by a call on the same root: answered, with the bytes given back. The service side's refusal stays host-tested (`only_the_requests_a_ring_takes_are_served`), as the client refuses first.

## Bugs

### 1. XSAVE's and XSAVEOPT's block came from 0xD,0:EBX alone

- **Evidence**: `enable_fpu` gave the standard form `area(how, cpuid(13, 0).ebx, ...)`: CPUID's word, with nothing to check it against. followups-1 checked only XSAVEC's word. A hypervisor's CPUID whose 0xD,0:EBX is short of XCR0's parts (the same case followups-1 names for XSAVEC) would have XSAVE or XSAVEOPT write past each thread's heap block at every switch. XSAVEOPT is the form most CPUs get.
- **Fix**: `xstate::block_size` sizes every form the same way: the larger of CPUID's word for that form and the parts' own sizes from their sub-leaves.
  - Standard form: `standard_size`, the furthest end (EBX offset + EAX size) of any part XCR0 has.
  - Compacted form: `compacted_size` (small-kernel-1's, unchanged).
  - 0xD,0:EBX is never used for the compacted form.
  - Rounded to 64, at most u32::MAX first.
  - `context.rs` calls it for every form and says "[cpu] XSAVE...: CPUID gives its block N bytes, its parts add up to M: the block made S" when CPUID's word is short. `area` and followups-1's `xsavec_area` are no longer used to size the block (`xsavec_area` is gone; `area` stays for the host tests that time and round-trip the instructions).
- **Proof**:
  - `xstate::tests::every_form_on_real_cpus_tables_is_never_short`: six CPUID tables. For each table, every form, and CPUID's words right, 1 byte short, 64 short or 0, the block is never below what the instruction writes, is a multiple of 64, and is CPUID's word when that is larger.
    - XSAVE only (no XSAVEOPT or XSAVEC, as QEMU's SandyBridge with xsaveopt off): XSAVE, 832.
    - Skylake client: XSAVEOPT, 832.
    - Skylake-SP: XSAVEOPT 2688; XSAVEC 2432.
    - Supervisor parts on in IA32_XSS (Intel PT, CET): the compacted size 1000 (1024 rounded) is larger than the standard 832. So a compacted block sized from 0xD,0:EBX would be short for XSAVES.
    - AMX: XTILEDATA aligned to 64 gives compacted 10752; standard 11008.
    - Zen 2: XSAVEOPT, 832.
    - Also checked: XSAVEOPT with EBX 832 on Skylake-SP gives 2688, said as short.
  - `the_hosts_cpuid_adds_up`: on this machine's CPU (XCR0 0x7) the standard parts end at exactly 0xD,0:EBX (832). 0xD,1:EBX is 848, larger than XCR0's compacted 832: the host's IA32_XSS has a 16-byte supervisor part. That is a real CPU where compacted > standard.
  - `the_xsavec_size_is_the_larger_of_cpuid_and_the_parts` (followups-1's) now goes through `block_size`.

### 2. small-kernel-1's XSAVES fallback would keep a refused size (merge note)

- **Evidence**: small-kernel-1 (TheKernel 70252ba4, round 3, not on this branch) reads 0xD,1:EBX into `compacted`. When `xsaves_area` does not trust it, it picks `how_without_xsaves`, then sizes with `area(how, standard, compacted)`. If that fallback is XSAVEC (a CPU with XSAVEC and no XSAVEOPT), the block is the EBX it has just refused as short of the parts.
- **Fix, at the merge** (done on bugfix-3-1-sk after the review; as followups-1 already noted for `context.rs`'s size block):
  - keep small-kernel-1's XSAVES check (`xsaves_area` on `compacted_size(xcr0 | SUPERVISOR)`);
  - size whatever form is finally chosen with `block_size(how, xcr0, ...)`, after the fallback. A fallback to XSAVEC then gets XCR0's sum.
  - `block_size` takes the parts as an argument, so XSAVES can pass `xcr0 | SUPERVISOR` through its compacted rule once `How::Xsaves` exists (one more arm: `How::Xsaves` with `How::Xsavec`).
- **Proof**: at the merge. `block_size(How::Xsavec, xcr0 | xss, standard, 0, ...)` on the supervisor-parts table gives the parts' 1000 (1024), more than the standard size (tested).

### 3. A firmware map with more RAM than the list held left BARs unchecked

- **Evidence**: followups-1's RAM list kept the first 128 RAM regions (MEMORY_MAX). Past that, `believed` said once "a BAR in the rest of it is not caught", then believed BARs there. Real PCs' UEFI maps run to hundreds of regions, many of them RAM of different kinds side by side (the loader's, boot services' converted to usable, ACPI's).
- **Fix**: `kernel64::pci::RamList<N>`:
  - Each RAM region (`note`: `is_ram` kinds only) is joined to a kept range it touches or overlaps. So a run of RAM regions is one range.
  - Past N ranges, `rest` grows to hold every range not kept. `lie` refuses a BAR overlapping it, "among RAM regions past the ones kept (the map is longer): it may be RAM" (fail closed).
  - `platform_devices` keeps a `RamList<128>` in place of the array. `bar_lie` checks the list and the kernel's image under one lock.
  - `believed` says once where the rest is: "[pci] the firmware's map has more RAM regions than kept: a BAR in A..B, where the rest are, is refused".
- **Proof**:
  - `pci::tests::a_crafted_maps_ram_refuses_the_bars_over_it`: a crafted map with every kind of region, fed through `note` as the boot feeds it. The run from the loader's to the unaccepted memory is joined into one range: 3 ranges for the map's 8 RAM regions.
    - A BAR in each RAM kind, or in the kernel's image (outside the map's RAM): refused.
    - A BAR in the EBDA, the legacy hole, the firmware's own memory, an ECAM, the PCI hole, persistent or soft-reserved memory, or past the map: believed.
    - A BAR beside the high RAM: believed. One reaching into it: refused.
  - `pci::tests::ram_past_the_list_is_refused_not_dropped`: 300 regions, RAM and reserved by turns, so 150 RAM ranges and 128 kept.
    - A BAR over the last RAM region: refused as past the list.
    - A reserved gap inside the rest: refused too (the cost of failing closed).
    - A reserved gap among the kept ranges, or a BAR below all RAM or above it: believed.
    - Joining out of order and with overlaps; an empty range is nothing.
  - No boot logged "not believed" or "more RAM regions" (QEMU's maps are short and have no BAR over RAM). So the boots' BARs are handed out as before.

### 4. DropCache through a ring: tested at boot

- **Evidence**: no code bug. Both paths share `drop_cache_begin`/`drop_cache_finish` (followups-1), and a ring refuses DropCache (`rings::takes`). But only host tests sent one through a ring. (At boot, the client's library refuses it before the ring: see "After the review", 3.)
- **Fix**: `fsbench` sends a DropCache through its ring once its timings are done, and checks:
  - it is refused BadRequest;
  - the ring answers the next lookup;
  - a DropCache by a call on the same root is answered with the bytes given back.
  - fsbench-test.sh requires the line on all four boots.
- **Proof**: fsbench64-test (under KVM): "fsbench: a DropCache through a ring refused, the ring answering after it; by a call, 10514432 bytes given back" on the PC, and 29351936 bytes on AArch64, on 1 and 2 CPUs.

## Tests

On TheJat-WSL, 2026-12-27, cargo under `systemd-run --user --scope -p MemoryMax=3G`:

- **`cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`: 1323 passed**, 3 ignored (followups-1: 1319; four new tests).
- **15 hand mutants**, each applied alone, the tests run (`-- xstate pci::`), then restored. All caught. One survived at first (R7); the test was strengthened, then it was caught.
  - XSAVE's block:
    - K1: the standard end without the part's offset;
    - K2: the standard form sized by the compacted sum;
    - K3: `min` for `max`;
    - K4: the compacted form from 0xD,0:EBX (the sizing the item warned of);
    - K5: CPUID's word alone for XSAVE and XSAVEOPT (followups-1's state);
    - K6: `short` with `<=`;
    - K7: no clamp at u32::MAX.
  - The RAM list:
    - R1: touching ranges not joined;
    - R2: a range past the list dropped (followups-1's state);
    - R3: `rest` only the last range;
    - R4: `rest` not checked;
    - R5: the kernel's image not checked;
    - R6: every kind of region noted, reserved included;
    - R7: a join that only grows the range's end. It survived: no test added a range below a kept one. It is now tested, and caught.
  - DropCache through a ring: the ring taking it is followups-1's F7, caught by `rings::tests`. It would also fail fsbench64-test's new line.
- **Boots**, built with `make iso64 cprogs64 tfstool-rs user64 user-aarch64 kernel-aarch64 cprogs-aarch64`:
  - `make quickboot64-test`: passed (the shell in 1.317 s; 2.420 s on the final build, with other lanes booting).
  - `make boot64-test` (with smp64-test before it): passed.
  - `make hibernate64-test` (fs-cache-2's boots): passed, all six. "the file service gave back 27 MiB of its caches before the restore" (boot 3).
  - `TAAJ_ACCEL=kvm make fsbench64-test` (k251's ring boots): passed on the PC and on AArch64, 1 and 2 CPUs each, with the new DropCache line. 0 late wakes.
  - `make vector64-test`: passed (FXSAVE on QEMU's usual CPU; XSAVEOPT, 832 bytes, on -cpu max).
  - The XSAVE forms, one CPU model each, `TAAJ_ACCEL=kvm VECTOR_CPU=... VECTOR_SAVE=... make vector64-test`. All passed: 8 threads kept every YMM register, and 20 AVX signal handlers left the interrupted code's alone.
    - `max,xsaveopt=off`: "by XSAVEC (832 bytes)".
    - `max,xsaveopt=off,xsavec=off`: "by XSAVE (832 bytes)".
    - `SandyBridge,xsaveopt=off`: "by XSAVE (832 bytes)".
    - `max`: "by XSAVEOPT (832 bytes)".
    - No boot said "CPUID gives its block": KVM's CPUID adds up. The short path is tested on the host only. QEMU cannot be made to report a short EBX.
    - No AVX-512 run: this machine's CPU has none (XCR0 0x7), and QEMU's TCG has no XSAVEC. The AVX-512 and AMX sizes are tested from the tables only.
  - `make aarch64-test`: all passed. `pci.rs` and `platform_devices.rs` are shared code. The AArch64 boots' BARs, placed by the kernel in the host bridge's window, were handed out as before.
  - No boot log, on either architecture, has "not believed" or "more RAM regions than kept".

Reviewed: the whole diff of both repos read as a reviewer would. Checked:
- **XSAVE**:
  - `block_size` never returns less than CPUID's word or the parts' size.
  - It never wraps: sums in u64 from u32 parts, at most 63 of them; clamped to u32::MAX before rounding.
  - Only the form chosen reads the sub-leaves, as followups-1's code did for XSAVEC.
  - FXSAVE never reaches it (`enable_fpu` returns before XSAVE).
  - The block is the same on every CPU (`AREA`, set once).
  - A CPUID reporting absurdly large parts still gets a block as large as it says (at most 4 GiB). That is unchanged from followups-1's XSAVEC: the allocation fails visibly rather than the save writing past.
- **The RAM list**:
  - Joining only ever grows a kept range to cover the RAM added, never past it. Adjacent ranges are joined, so no BAR fits between them.
  - `rest` holds every range not kept.
  - `lie` checks the kept ranges, the kernel's image, then `rest`, under one lock.
  - `bar_lie` reads `address_limit` before taking the lock, as `believed` did.
  - Empty regions are nothing, as before.
  - Cost of failing closed: on a map with more than 128 separate RAM ranges after joining, a BAR between two RAM regions inside `rest` is refused. It is said, once, with the range.
- **fsbench**: the DropCache comes after the timings. The lookup after it goes through the same `ringed` check. The call path's bytes are printed and required by the script.
- No capability is newly reachable. The ring still refuses DropCache. No debug output was left.

Found: R7's survival (fixed in the test, above). Nothing else.

## After the review

The independent review found the code correct, one real risk, and gaps. Fixed in new commits (TheKernel 7337c6df):

1. **The RAM list's `rest` could span a PC's 32-bit PCI hole** (real risk).
   - One range over every RAM range past 128 spans whatever lies between them. With a long or unsorted map, that can be the 3-4 GiB hole, and then every 32-bit BAR is refused: no disk, no NIC.
   - The full firmware map is not kept to check against exactly: `mm::init` is its last reader.
   - Now `RamList` keeps its ranges in address order, whatever order the map is in. A new range is joined to every kept range it touches.
   - With N kept and a new one apart from all, the two neighbours with the smallest gap between them are joined, gap and all (`joined()` gives the largest gap joined). So the list covers the fewest non-RAM bytes, and a big hole is joined only after every smaller gap.
   - A BAR in a joined gap is refused, said "in RAM the firmware's map names, or between two of its RAM ranges joined (the map is longer than kept)". `believed` says once how large a gap was joined.
   - Host test `a_long_maps_ram_is_joined_where_the_gaps_are_smallest`: 300 RAM regions with reserved gaps (1 or 2 MiB), shuffled, around a hole from about 2.2 to 4 GiB.
     - 128 ranges kept, in order. The largest gap joined is under 256 MiB.
     - Every RAM region and its last byte refused.
     - BARs at the hole's start, middle and top, below all RAM and above it: believed.
     - Some reserved gaps refused, not all.
     - Each joining case by hand: with the one before, with the one after, two kept ones with a place made, touching from below, overlapping and out of order.
   - The joining is online, in the map's order, so it is not always the globally smallest gaps, but it never joins a gap larger than every kept one.
2. **A hostile sub-leaf (near 2^32) inflated every form's block** now that the parts' sizes are believed. The heap would panic at the first thread, and hibernate_save's block on its stack would be as big.
   - `xstate::BLOCK_MAX` is 16 KiB. The largest real block is Sapphire Rapids' with AMX on (11008 standard, 10752 compacted). The kernel turns on at most AVX-512 (2688; 2696 with PKRU), and supervisor parts add a few hundred bytes. So 16 KiB holds every real CPU with room.
   - `plan_block`: past BLOCK_MAX, only x87 and SSE are kept. That block is 576 bytes in either form (the legacy area and the header), a size that needs no CPUID.
   - `context.rs` sets XCR0 back to x87|SSE and says "[cpu] XSAVE...: CPUID gives its block N bytes, its parts M: past 16384 - only x87 and SSE kept (576 bytes)". Programs then see AVX off (XGETBV), so none uses the registers the kernel no longer saves.
   - Host test `a_block_past_16_kib_keeps_x87_and_sse_only`:
     - every table passes unchanged;
     - a sub-leaf of 0xFFFF_FF00 bytes, or an offset of 0xFFFF_0000, gives x87|SSE and 576 in every form;
     - so does CPUID's own word at u32::MAX;
     - exactly 16 KiB is kept, one byte more is not;
     - FXSAVE reads no CPUID.
3. **fsbench's comment claimed more than it tests.**
   - The client library refuses DropCache (`rings::Client::submit`, `rings::takes`) before anything is put in the ring. The service never sees it.
   - So fsbench checks the client's refusal and that the ring still answers. The comment now says exactly that.
   - The service's own refusal of a DropCache pushed into the ring raw (`Served::take`) is already host-tested: `rings::tests::only_the_requests_a_ring_takes_are_served` pushes raw records with DROP_CACHE among them through a `ring::Producer`.
4. **The merge with small-kernel-1** was done on a branch of its own, bugfix-3-1-sk (its section below, on that branch).
5. **Nits**: vector-test.sh's failure message uses `${VECTOR_CPU:-max}`. The design section's lines on `ranges()` now name what was built (`kept`, `cut`, `lie`, the kernel's image checked as `also`).

**Tests after the review** (TheKernel 7337c6df):
- `cargo test --lib`: **1324 passed**, 3 ignored. The old "past the list" test was replaced by the long map's; the bound's test was added.
- **11 more hand mutants**, all caught:
  - J1: join the first pair, not the closest;
  - J2: join the largest gap;
  - J3: drop the new range when full;
  - J4: merge only the first overlapping range;
  - J5: don't keep the joined gap;
  - J6: no check of the kernel's image;
  - J7: a join with the one before keeps the new range's start;
  - X1: no bound;
  - X2: the bound with `<`;
  - X3: the parts kept when too big;
  - X4: the claimed block made.
- Boots, built afresh: `make quickboot64-test`, `make boot64-test` and `TAAJ_ACCEL=kvm make fsbench64-test` all passed. fsbench passed on the PC and AArch64, 1 and 2 CPUs, with the DropCache line.


## The merge with small-kernel-1 (bugfix-3-1-sk)

At the review's request, the merge is done here rather than left as a note: branch bugfix-3-1-sk in both repos, bugfix-3-1 plus small-kernel-1 (TheKernel 70252ba4, TheTaaJ c9773df66). Conflicts, both repos:
- **TheTaaJ**: only the kernel submodule, set to the kernel's merge (7c614d35).
- **`xstate.rs`**:
  - `compacted_size` was in both, word for word: one copy kept.
  - `area`'s doc: small-kernel-1's (XSAVES) plus this branch's last sentence.
  - `block_size` gets `How::Xsaves` in its compacted arm. `parts` is XCR0 | IA32_XSS for it.
  - The tests' Cpuid literals get small-kernel-1's fields (`amd`, `hygon`, `family`). The Zen 2 table is now AMD family 17h, so `how` gives XSAVEOPT (erratum 1386).
  - Every form loop includes XSAVES. New checks: `xsaves_area` accepts the supervisor-parts table's 1000 (1024) and refuses a compacted word that is only the standard size.
- **`context.rs`**, in this order:
  1. `how`.
  2. For XSAVES: IA32_XSS is written first. Then 0xD,1:EBX is read, and `xsaves_area`'s refusal is checked against `compacted_size(xcr0 | SUPERVISOR)`. If refused, `how_without_xsaves`, said "XSAVES not used".
  3. Then `plan_block` for the form finally chosen. Parts are XCR0, or XCR0 | SUPERVISOR for XSAVES. Both EBX words are read again here, after IA32_XSS. So a fallback to XSAVEC gets XCR0's sum, not the word just refused.
  4. Past 16 KiB, XSAVES is dropped too (its supervisor parts would not fit 576 bytes), and XCR0 goes back to x87|SSE.
- **`vector-test.sh`**: small-kernel-1's regex (`XSAVE(C|OPT|S)?`) with `VECTOR_CPU`/`VECTOR_SAVE`. It also prints an "XSAVES not used" line if there is one. The doc's cases gain `xsaves=off`.
- **`arch/mod.rs`**: the AArch64 export list keeps this branch's names (`shared_line_exists`; `wait_for_interrupt` already gone) and adds small-kernel-1's `home_of_line, platform`.

**Tests on bugfix-3-1-sk** (TheTaaJ ceaa0c7db, TheKernel 7c614d35):
- `cargo test --lib`: **1330 passed**, 3 ignored (bugfix-3-1's 1324 and small-kernel-1's).
- Built with `make iso64 cprogs64 tfstool-rs user64 libc64 kernel-aarch64`, no warnings.
- vector64-test under KVM, one CPU model each. All passed: 8 threads kept every YMM register, and 20 AVX signal handlers left the interrupted code's alone.

  | `VECTOR_CPU` | the kernel's line |
  |---|---|
  | `max` (this host has XSAVES) | by XSAVES (832 bytes) |
  | `max,xsaves=off` | by XSAVEOPT (832 bytes) |
  | `max,xsaves=off,xsaveopt=off` | by XSAVEC (832 bytes) |
  | `max,xsaves=off,xsaveopt=off,xsavec=off` | by XSAVE (832 bytes) |
  | `SandyBridge,xsaveopt=off` | by XSAVE (832 bytes) |

  - No run said "XSAVES not used" or "CPUID gives its block".
  - The guest's IA32_XSS is 0 (SUPERVISOR), so 0xD,1:EBX is XCR0's 832. On the host, with its own IA32_XSS, it is 848.
- `make vector64-test` (QEMU's usual CPU, then -cpu max): passed.
- `make quickboot64-test`: passed.
- `make hibernate64-test`: passed, all six boots, on FXSAVE (QEMU's usual CPU). "the file service gave back 27 MiB of its caches before the restore".
- `TAAJ_CPU=max TAAJ_ACCEL=kvm make hibernate64-test`: passed, all six boots, with XSAVES ("by XSAVES (832 bytes)" in boots 1 and 3). So hibernate_save's XSAVES path and the resume work after the merge.

## The goals

- Secure: no save form writes past a thread's block, whatever CPUID says, and no CPUID makes a block past 16 KiB. No BAR over RAM is believed, however long the firmware's map, and a long map no longer costs the PCI hole's BARs.
- Reliable: DropCache through a ring is refused at boot as on the host, and the ring keeps serving.

## Testing note

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu
make quickboot64-test
make boot64-test
make hibernate64-test
TAAJ_ACCEL=kvm make fsbench64-test
make vector64-test
# on bugfix-3-1 alone (with no XSAVES form; on bugfix-3-1-sk add xsaves=off, as below):
TAAJ_ACCEL=kvm VECTOR_CPU=max,xsaveopt=off VECTOR_SAVE=XSAVEC make vector64-test
TAAJ_ACCEL=kvm VECTOR_CPU=max,xsaveopt=off,xsavec=off VECTOR_SAVE=XSAVE make vector64-test
# on bugfix-3-1-sk (XSAVES first, where the host has it):
TAAJ_ACCEL=kvm VECTOR_CPU=max VECTOR_SAVE=XSAVES make vector64-test
TAAJ_ACCEL=kvm VECTOR_CPU=max,xsaves=off,xsaveopt=off VECTOR_SAVE=XSAVEC make vector64-test
TAAJ_ACCEL=kvm VECTOR_CPU=max,xsaves=off,xsaveopt=off,xsavec=off VECTOR_SAVE=XSAVE make vector64-test
TAAJ_CPU=max TAAJ_ACCEL=kvm make hibernate64-test
make aarch64-test
```

The kernel's tests end with 1324 passed. fsbench64-test prints "fsbench: a DropCache through a ring refused, the ring answering after it; by a call, N bytes given back" on all four boots. The two vector64-test runs say "by XSAVEC (832 bytes)" and "by XSAVE (832 bytes)" in build/vector64.log.max. No boot log has "not believed", "more RAM regions" or "CPUID gives its block".

**After the re-review (bugfix-3-1-sk):** when XSAVES is refused, the boot CPU keeps IA32_XSS at SUPERVISOR, while the other CPUs leave it alone. This is harmless while SUPERVISOR is 0, because only XSAVES and XRSTORS read IA32_XSS. Before any supervisor part is turned on, write IA32_XSS back to 0 after the fallback, so every CPU agrees.
