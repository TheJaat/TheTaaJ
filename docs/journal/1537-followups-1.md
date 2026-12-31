# followups-1: DropCache's MAP copies on one path for a channel and a ring, PCI BARs refused over any RAM, XSAVEC's block never short; hibernate-test agrees with 42d13e65c

*Journal entry · TheJat-WSL, 2026-12-26. On `stack-night-2` (9171fd579, TheKernel 08de3a2d). TheTaaJ: `fileserver/src/mapcache.rs` (`Dropping`), `fileserver/src/rings.rs` (a test), `user/src/bin/common/serve.rs`. TheKernel: `kernel64/src/bootinfo.rs` (`MemoryRegion::is_ram`), `kernel64/src/platform_devices.rs` (`ram`), `kernel64/src/devices.rs` (`believed`), `kernel64/src/pci.rs` (`bar_lie`'s tests), `kernel64/src/xstate.rs` (`compacted_size`, `xsavec_area`), `kernel64/src/arch/x86_64/context.rs`.*

## Why

Three follow-ups from the reviews of the stack's branches:

1. fs-cache-2's DropCache (files request 119) lets the copies kept for MAP go only on the channel path (`serve_request`). A ring's path (`serve_ring_request`, k251-rings-1) has no such step.
2. A PCI memory BAR that names RAM would give a driver the kernel's memory. The check (`pci::bar_lie`, platform-dev-1) only compared against "usable" memory.
3. XSAVEC's block was sized from CPUID 0xD,1:EBX alone. small-kernel-1 checks XSAVES's size against the parts added up, but not XSAVEC's.

Before starting:
- No branch carries these. `git branch -r` shows no followups branch.
- fs-cache-2, platform-dev-1, k254-fpu-1 and k254-fpu-2 are all in stack-night-2, both repos (`git merge-base --is-ancestor`).
- small-kernel-1 (TheKernel 70252ba4) is not in stack-night-2. Its `compacted_size` is copied here word for word, with its test cases. When the two branches meet, keep one copy: small-kernel-1's `xsaves_area` sits beside this branch's `xsavec_area`, and `context.rs`'s size block needs both, by hand.
- Their journals: 1532-fs-cache-2.md (DropCache), 1517-platform-dev-1.md (lying BARs, its third review), 1366-k254-fpu-1.md and 1367-k254-fpu-2.md (XSAVEOPT, the block).
- The lane rules list J115 (the file service's request paths) and K254's XSAVEOPT as MaK-WSL's claims. The coordinator says those claims are out of date: everything is this machine's now, and MaK-WSL only tests. The changes are kept small anyway.

## Bugs

### 1. A DropCache through a ring would not let the MAP copies go

- **Evidence**:
  - `serve_request` takes the memory count before `nodes.serve`. After an Ok answer it runs `let_go(service.maps.cache.clear())` and writes the bytes given back into the answer.
  - `serve_ring_request` calls the same `nodes.serve` and has neither step.
  - **But a ring refuses DropCache today.** `rings::takes` lists the path requests a ring takes, and DROP_CACHE is not among them. Both `Served::take` and the client's `Ring::submit` refuse it. So the copies were never left behind in practice. The gap was latent: it would open the day `takes` grew.
- **Fix**: one function for both paths.
  - `fileserver::mapcache::Dropping` is host-tested:
    - `begin(message, used)` counts memory only for a DROP_CACHE. It reads the op with the flag bit (protocol::HERE) masked off, as the request is dispatched, so a DROP_CACHE marked to be answered in place still lets the copies go. (The channel path takes the mark off before this anyway, `take_here`; the independent review asked that `begin` not depend on that.)
    - `finish(cache, let_go, used, reply, length)`, after an Ok answer, hands every copy to `let_go`. It then counts memory again (after the let-go, so the copies' pages count as given back), writes the fall (saturating) into the answer, and returns 9.
    - A refusal leaves the copies and the answer as they were.
  - serve.rs's `drop_cache_begin` and `drop_cache_finish` wrap it with `taaj::memory_used` and `let_go`. `serve_request` and `serve_ring_request` both call them around `nodes.serve`.
  - DropCache is still not taken through a ring. It is an emptying of everyone's cache, not a file request, and `takes` keeps the admin requests out on purpose.
- **Proof**:
  - `mapcache::tests::a_drop_cache_lets_every_copy_go_once_allowed` checks:
    - refused: nothing let go, nothing counted;
    - allowed: all three copies let go, and only then counted;
    - the answer is 6000 bytes given back and 9 bytes long;
    - a count that rose meanwhile gives 0;
    - a STAT, or an empty message, begins nothing;
    - a DROP_CACHE marked HERE is begun and lets its copy go; a STAT marked HERE begins nothing.
  - `rings::tests::only_the_requests_a_ring_takes_are_served` now includes DROP_CACHE among the refused ops.
  - hibernate's DropCache before the snapshot answered through the shared function: "hibernate: the file service gave back 0 MiB of its caches before the snapshot" (hibernate64 boot 1). The one before the restore is checked by the modified run under Tests.

### 2. A PCI BAR in RAM the map does not call "usable" was believed

- **Evidence**:
  - `believed` (devices.rs) checks each memory BAR with `pci::bar_lie` against `platform_devices::usable_memory()`.
  - On a PC that list is only the map's MEMORY_USABLE regions. `note_memory` adds ACPI's regions only on a tree's machine (`MAP_ALLOWS`), because on a PC the platform-grant rules read the map's reserved ranges separately.
  - So a BAR over the loader's memory (MEMORY_LOADER: the kernel's image, the boot info, the entry page tables) was believed and handed to a driver through `bar()`. So was a BAR over ACPI's reclaimable tables, ACPI NVS, RAM marked bad, or a confidential VM's unaccepted memory. All of these are RAM.
- **Fix**:
  - `MemoryRegion::is_ram` names the RAM kinds: usable, loader, ACPI reclaimable, ACPI NVS, bad, unaccepted.
  - These kinds are left out, because firmware may legitimately put devices' registers there:
    - reserved, and the firmware's own (EfiReservedMemoryType): an ECAM, a chipset's registers;
    - persistent (NVDIMM) and soft-reserved (EFI_MEMORY_SP): memory behind its own controller.
  - `note_memory` keeps every RAM region in a list of its own (`Memory::ram`, up to MEMORY_MAX), on every architecture. The list keeps going past the map's own overflow; the map's handling did `return` there and now does `continue` with the same effect for the map.
  - `platform_devices::ram()` returns that list plus the kernel's image, and whether it is whole.
  - `believed` checks against it. If the list was cut short, it says so once.
  - `bar_lie`'s reason now reads "in RAM the firmware's map names".
- **The cases asked about**:
  - Firmware-reserved regions stay allowed (above).
  - On AArch64, the device tree's /memory ranges arrive as MEMORY_USABLE (main.rs). Its reserved-memory nodes arrive as MEMORY_RESERVED inside them, so they are still covered by the usable range around them.
  - A 64-bit BAR is one range `base..base + size` from `pci::bar`. A size whose end wraps is refused as past the machine (`range.end < range.start`).
  - An unassigned BAR (base 0) never reaches `believed` as 0. `size_bars` places it in a host bridge's window (`bus::place_bar`) or drops it (a PC's `place_bar` gives None).
  - `bar()`, the MSI-X table lookup and `bar_ranges` read `BARS`, where a refused BAR is None. No driver is given it.
- **Proof**:
  - `pci::tests::a_bar_overlapping_ram_anywhere_is_refused_and_one_beside_it_is_not` covers:
    - refused: overlap at its start, at its end, inside, the same range, around;
    - allowed: beside RAM's end, beside RAM's start;
    - 64-bit, RAM above 4 GiB: start in RAM, end in RAM, beside it, far above it;
    - a wrapped end: refused;
    - an empty BAR at an address in RAM: refused.
  - `bootinfo::tests::ram_is_every_kind_of_memory_but_the_reserved_and_the_set_aside` checks every kind both ways, unknown kinds included.
  - The boots that hand out BARs pass: e1000-64-82574l, nvme64 (a PC's and a q35's NVMe controller), vector64, quickboot64, usb64's controllers, aarch64-test (BARs the kernel places itself). No boot logged "not believed".

### 3. XSAVEC's block came from CPUID's EBX alone

- **Evidence**:
  - `enable_fpu` sized the compacted block from `__cpuid_count(13, 1).ebx` alone (`xstate::area`).
  - small-kernel-1 checks XSAVES's EBX against the parts added up (`compacted_size`, `xsaves_area`), because a hypervisor's CPUID may not add up.
  - With XSAVEC (used where there is no XSAVEOPT), an EBX short of XCR0's parts would have XSAVEC write past the heap block every thread switch.
- **Fix**:
  - `xstate::compacted_size` is small-kernel-1's, word for word: the legacy area and the header, then each part i >= 2 of XCR0 with its sub-leaf's size, aligned to 64 where ECX bit 1 says.
  - `xstate::xsavec_area(reported, computed)` takes the larger of the two, at most u32::MAX, and `area` rounds it to 64. XSAVES can fall back to XSAVEC. XSAVEC has nothing to fall back to, so a CPUID that does not add up is not refused: the block is simply made big enough.
  - `context.rs` computes it for How::Xsavec only, and logs "[cpu] XSAVEC: CPUID gives its block N bytes, its parts add up to M" when EBX is short.
- **Proof**:
  - `xstate::tests::the_xsavec_size_is_the_larger_of_cpuid_and_the_parts` covers:
    - small-kernel-1's sums: 832, 576, 2432, and part 9 aligned;
    - EBX the larger (2440 gives 2496);
    - EBX short, or 0: the parts' size;
    - no wrap at u64::MAX or u32::MAX.
  - The XSAVEC path itself on QEMU is under Tests.

### 4. hibernate-test disagreed with 42d13e65c (stack-night-2's own failure)

- **Evidence**:
  - Boot 2 tries `hibernate resume` with 2 CPUs, to check that a 1-CPU image is refused (k245-smp-1).
  - Since 42d13e65c (the review of k220-k245-1, bug 5, on platform-dev-1, in this stack), a resume that can never succeed puts the image aside: "/var/hibernate can never be resumed: put aside as /var/hibernate.failed".
  - Boot 3 then found "no image in /var/hibernate", and the test stopped at "a wrong passphrase was not refused at resume". It failed the same way on stack-night-2 with or without this branch.
- **Fix** (`kernel64/scripts/hibernate-test.sh`, at the coordinator's request; MaK-WSL told):
  - Boot 2 checks the refusal and its reason, then that the image was put aside, and that a `hibernate check` after it finds no image (so it is not tried again).
  - It then removes /var/hibernate.failed. Otherwise the 256 MiB test disk would not hold it as well as boot 3's used image and boot 4's new one (95 MiB each): the first fixed run failed at boot 4 with "writing /var/hibernate failed at page 9440".
  - A new boot 2b (one CPU) makes the image again as boot 1 does, for boot 3 to resume. WRITTEN comes from it, and UEFI=1's two-address check compares boots 2b and 3.
  - DropCache's "gave back N MiB of its caches" is now checked before the snapshots of boots 1 and 2b, and before boot 3's restore.
- **Proof**: hibernate64-test passes, all six boots (Tests).

## Tests

On TheJat-WSL, 2026-12-26, cargo under `systemd-run --user --scope -p MemoryMax=3G`:

- **`cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`: 1319 passed**, 3 ignored.
- **`cd fileserver && cargo test --release`: 351 passed** in the lib, and the integration tests (7, 5, 6) passed.
- **16 hand mutants**, each applied alone, the tests run, then restored. All caught. One survived at first (F5); the test was strengthened and then caught it.
  - Fileserver:
    - F1: `begin` for any request but DROP_CACHE;
    - F2: `finish` on a refusal instead of Ok;
    - F3: the copies cleared but not let go;
    - F4: `wrapping_sub` for `saturating_sub`;
    - F5: the store's length kept instead of 9 (survived: the test passed 9 in; it now passes 1 and expects 9);
    - F6: counting before letting go;
    - F7: DROP_CACHE taken through a ring.
  - Kernel:
    - K1: `is_ram` without the loader's memory;
    - K2: `is_ram` with reserved;
    - K3: `bar_lie` with `<=` at RAM's start;
    - K4: `bar_lie` with `<=` at RAM's end;
    - K5: alignment read from ECX bit 0;
    - K6: `xsavec_area` without the parts;
    - K7: overflow giving 0;
    - K8: the parts counted from 3;
    - K9: `bar_lie` without its wrap check.
- **Boots**, built with `make iso64 cprogs64 tfstool-rs`:
  - `make quickboot64-test`: passed (the shell in 1.548 s; 1.493 s on the final build).
  - `make vector64-test`: passed (XSAVEOPT on -cpu max, 832 bytes; FXSAVE on QEMU's usual CPU).
  - `make e1000-64-82574l-test`: passed.
  - `make nvme64-test`: passed.
  - `make usb64-test`: FAILED, and not from this branch. Every check before the hot-plugged stick's passed: the PC's and the q35's xHCI, polled, sticks, sole. Then "the registry was not told usb.disk.look went": the log has "[registry] usb.disk.look withdrawn, and was not registered". It failed twice on this branch. It fails the same way on stack-night-2 itself (9171fd579, TheKernel 08de3a2d), built and booted in this worktree.
  - `make hibernate64-test`: passed, all six boots, with hibernate-test.sh fixed (TheKernel 8e1dc7c0; see bug 4).
    - Boot 1: "the file service gave back 0 MiB of its caches before the snapshot".
    - Boot 2: the refused two-CPU resume, then "put aside as /var/hibernate.failed", then "no image in /var/hibernate".
    - Boot 3: "the file service gave back 27 MiB of its caches before the restore". So DropCache, through the shared function, let the MAP copies and the block cache go and answered the bytes.
    - Before the fix it failed on stack-night-2 itself, at boot 3 ("a wrong passphrase was not refused at resume"), as bug 4 says.
  - **XSAVEC**: vector-test.sh's copy, with `-cpu max,xsaveopt=off,xsavec=on` and TAAJ_ACCEL=kvm, passed. The log has "[cpu] each thread's registers: x87 SSE AVX, by XSAVEC (832 bytes)" (EBX and the parts agree here, so no "short" line), and 8 threads and 20 AVX signal handlers kept their YMM registers. Under TCG, QEMU gives no XSAVEC and the kernel used XSAVE.
  - `make aarch64-test`: all passed. Its boots' PCI functions, a virtio card with BARs the kernel places in the host bridge's window, were handed out ("1 of 1 functions handed to init" in 29 logs). No boot log, on either architecture, has "not believed" or "more RAM regions than kept".

Reviewed: the whole diff of both repos read as a reviewer would. Checked:
- **DropCache**: both paths begin before `nodes.serve` and finish right after it, before anything else reads the answer. A refusal changes nothing. `finish` writes `reply[1..9]` only after checking the length. The ring path's answer length comes from `finish`. No capability is newly reachable: the ring still refuses DropCache, and the channel path's view rule (`nodes`) is unchanged.
- **The RAM list**: `note_memory`'s map handling is unchanged in effect (`continue` past overflow, as `return` did for the map). The RAM array is bounded by MEMORY_MAX, with `ram_cut` set past it. Empty regions are skipped. `ram()` takes the lock briefly and allocates as `usable_memory` did. `believed` runs at boot, and for `keep`/`keep_iommu`, after mm::init.
- **XSAVEC**: the size never wraps (u32::MAX at most, then rounded in u64). Only How::Xsavec reads the extra sub-leaves. XSAVEOPT, XSAVE and FXSAVE sizes are unchanged.
- No debug output left; the two new log lines are each said at most once.

Found: F5's survival (fixed in the test, above). Nothing else.

The independent review then found nothing, and asked for two more changes: `begin` matching DROP_CACHE with its flag bits masked, and hibernate-test fixed (bug 4). Both are done. A hand mutant that dropped the mask was caught by the new HERE case. The fileserver tests pass again: 351 in the lib.

## The goals

- Secure: no driver is given a BAR over the kernel's memory of any kind, and XSAVEC never writes past a thread's block.
- Reliable: DropCache lets the MAP copies go by the same code, whichever way it arrives.

## Testing note

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu
cd fileserver && cargo test --release
make quickboot64-test
make vector64-test
make e1000-64-82574l-test
make nvme64-test
make usb64-test
make hibernate64-test
make aarch64-test
```

The kernel's tests end with 1319 passed, the fileserver's lib with 351. vector64-test, e1000-64-82574l-test, nvme64-test, hibernate64-test (six boots; "gave back 27 MiB of its caches before the restore" in build/hibernate64.log.3), aarch64-test and quickboot64-test pass. No boot log has "not believed" or "more RAM regions than kept".

usb64-test fails on stack-night-2 itself, with or without this branch (see Tests): it stops at its hot-plugged stick, "usb.disk.look withdrawn, and was not registered".
