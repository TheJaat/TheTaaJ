# fault-cost-1: what a page's first touch costs, measured - and why Mesa's context is slow in the test VM (its first touch of fresh memory), not because of K91's fill or zeroing

*Journal entry · TheJat-WSL, 2026-12-25. On main (83104675). TheKernel: `fault-cost-1` on main's e5ffca9. A measurement: `memuser touch`, `make fault-bench64`; no change to the kernel's code.*

## Why

MaK-WSL's malloc-large-1 (mail 538) found Mesa's OSMesa context at ~80 ms under KVM against ~14.5 ms on Linux. It put the gap on the kernel's first touches:
- A heap region's 2 MiB windows are filled whole at their first write (K91), though Mesa touches about 18 of each 256 KiB texture cache's 64 pages.
- A 4 KiB first touch costs 3.7 µs on TheTaaJ against 0.76 µs on the Linux host.

It proposed two items for this lane: (1) a big-page fill policy that fills less for sparse use; (2) find where a 4 KiB fault's time goes. This entry measures before changing either.

## What was built

- **`memuser touch`** (user/src/bin/memuser.rs): times first touches.
  - 16,384 pages of 4 KiB, in 64 reservations of 1 MiB (no 2 MiB window fits, so no big page).
  - The same pages again after a discard (frames the guest has used before).
  - Read then written: the zero page (K92), then a frame.
  - The same pages mapped already: the loop's own cost.
  - 32 windows of 2 MiB in a 64 MiB reservation, one write each: big pages.

  Each result is nanoseconds a touch, from `monotonic_ns` around the loop.
- **`make fault-bench64`** (Makefile, kernel/kernel64/scripts/fault-bench.sh): boots the PC with 1 GiB and 2 CPUs, under KVM where there is one, runs `memuser touch` three times, and prints its lines. Like `boot-timeline`, a measurement, not a test, so it is not in test64. `TAAJ_CPU=host` runs it on the host's CPU model.

## Measured

TheJat-WSL: Intel Core Ultra 9 275HX, KVM inside WSL2 (itself a Hyper-V guest), so TheTaaJ is a nested guest. That is MaK-WSL's setup too.

### The CPU model the tests boot decides a third of a fault

The boots use QEMU's default CPU model (qemu-boot.sh: `TAAJ_CPU` unset). It has no PCID and no IA32_ARCH_CAPABILITIES, so the kernel cannot see RDCL_NO, and it turns on separate tables for programs. The boot log says:

    [memory] separate tables for programs (K94): this CPU leaks kernel memory (Meltdown)

The host CPU does not leak (Linux's `/sys/devices/system/cpu/vulnerabilities/meltdown`: "Not affected"). With `TAAJ_CPU=host` the same kernel says:

    [memory] separate tables for programs: not needed (the CPU does not leak kernel memory)

Without PCID, each CR3 load on the way in and out flushes the whole TLB: two flushes per fault, and every page the program uses afterwards is walked again.

`make fault-bench64`, nanoseconds a touch, the second and third runs (the first meets frames the VM never used: 7.5-7.9 µs a 4 KiB page, 2.2-2.5 ms a big page):

| | default CPU model (K94 on, no PCID) | `TAAJ_CPU=host` (K94 off) |
|---|---|---|
| a 4 KiB page's first write | 3,878-4,015 | 2,731-3,250 (2,731-2,810 on a quiet machine) |
| the same after a discard | 3,875-3,904 | 2,689-3,163 |
| read, then written (two faults) | 8,224-8,418 | 5,168-6,854 |
| mapped already | 31 | 15-33 |
| a 2 MiB big page's first write | 308,490-316,486 | 295,000-330,543 |

The ranges are across runs; some ran beside another tree's builds. MaK-WSL's 3.7 µs is the default model's figure. On a CPU that does not leak, as on this PC's own CPU, a fault costs about 2.7 µs here.

### Inside the kernel: about 1.4 µs

A temporary build (not committed) stamped the TSC at each step of a plain 4 KiB fill and summed 16,384 faults at a time. Cycles at ~3.07 GHz, `TAAJ_CPU=host`, steady state:

| step | cycles |
|---|---|
| the trace point (`tracing::point`) | 70-140 |
| `copy_on_write`'s check (the mappings lock, the cow ranges) | 250-400 |
| `paged_fault`'s check (the lock again, a lookup) | 110-160 |
| the mappings lock, a third time, and the walked check | 180-210 |
| the tables lock | 145-195 |
| `fill` to a frame: translate, the zero-fill ranges, the lookup again, `fill_big`'s tests, the charge, the frame | 650-720 |
| zeroing the frame (4 KiB) | 470-690 |
| the map | 340-370 |
| the rest: the locks let go, the return to `fault_in` | 1,560-1,870 |

That sums to about 4,300 cycles, about 1.4 µs; with the default model it was about 4,800. The split is rough: rdtsc does not wait for stores, so the zeroing's and the map's stores show partly in "the rest", which is two lock releases and a return. The total is the reliable part.

The other ~1.3 µs of the 2.7 is outside the handler: the trap in, `isr_common`, `return_to_user` and the TLB, in a nested guest. Linux's 0.76 µs is on the host (one level of virtualisation fewer); a Linux guest beside TheTaaJ was not measured.

### What that means for MaK's two items

**1. The big-page fill policy: K91 stays.** Mesa writes about 18 of each 256 KiB cache's 64 pages, so 144 of a 2 MiB window's 512 (28%). Per window:

| | default model | `TAAJ_CPU=host` |
|---|---|---|
| a big page (K91, now) | ~310 µs | ~300-330 µs |
| 144 pages of 4 KiB | 144 × 3.9 = ~560 µs | 144 × 2.7 = ~390 µs |

With 4 KiB pages Mesa's context would be slower, not faster. A big page is cheaper above about 25% density on the default model, and 30% with the host's CPU. A second-touch rule makes no difference here (Mesa touches every window more than once), and filling by density needs collapsing pages into a big page later, which costs a copy as well. Where 4 KiB pages would win - a window written in a few places only - the saving is at most ~300 µs a window.

**2. A 4 KiB fault:**
- About 1-1.3 µs of MaK's 3.7 is the test machine's CPU model (separate tables without PCID). This is not TheTaaJ on this PC's own CPU.
- About 1.4 µs is the kernel's. The plain fill takes the mappings lock three times and looks the address up four or five times: `copy_on_write`, `paged_fault`, the walked check, `fill`, `fill_big`. Classifying the fault once, under one lock and one lookup, was estimated to save 600-1,000 cycles (~0.3 µs). It was tried, and saved nothing measurable (below).
- What is left is the nested guest's trap and return.

**Mesa's context, then - estimated, and then measured wrong.** The estimate was about 100 big pages a context at ~300 µs each, ~30 ms of zeroing, the bulk of the gap. A test of it (below) says otherwise.

### One lock and one look-up tried, and a fault was no cheaper

The plain fill rewritten to take the mappings' lock once and look the address up once (fault-once-1, not proposed). The nine boots that exercise those paths passed: thread, swap, heapswap and memmanager on the PC and AArch64, and boot64. `fault-bench` on `TAAJ_CPU=host`, the two kernels alternating, steady runs:

| | a 4 KiB first write |
|---|---|
| now (three locks, four or five look-ups) | 1,146-1,228 ns |
| one lock, one look-up | 1,165-1,302 ns |

No difference. The stamped build's 600-1,000 cycles for those steps were mostly its own stamps (a `rdtsc` and a store at each). A whole fault is about 1.2 µs on the host's CPU model since the restart (the 2.7 µs above was measured before it). The rest of that 1.2 µs is the nested guest's trap and return, plus the frame and its zeroing. So the rewrite stays local, since it changes a delicate path for nothing measurable.

### Faster zeroing tried, and Mesa did not get faster

A big page zeroed with non-temporal stores (`movnti`, then `sfence`), its faulting 4 KiB page last and through the cache, as Linux does for huge pages. It was measured on the same machine after a WSL restart (everything was faster after it; the "mapped" loop went from 31 to 8-14 ns, so the earlier numbers can't be compared):

| | `rep stosb` (now) | non-temporal |
|---|---|---|
| `memuser touch`, a 2 MiB big page | 157-207 µs | 46-120 µs |
| `memuser touch`, a 4 KiB page | 1.3-2.0 µs | 1.4-2.1 µs |
| mesa64-test on mesa-2, context | 96.2, 93.4 ms | 119.1, 93.3 ms |
| mesa-2 with malloc-large-1's calloc, context | 98.9, 83.2 ms | 95.9, 91.3 ms |
| the same, a second context | 76.9, 79.5 ms | 84.7, 85.6 ms |

A big page is about 3.5x cheaper to zero, and Mesa's context is no faster: the difference is within the runs' spread. So zeroing is not where Mesa's ~80-95 ms goes. The second context costs nearly as much as the first, so it is not a once-only setup either. The change is not proposed (it stays local), since no workload measured is faster with it, and the cache it no longer fills is a cost to a workload that uses the whole page.

### Where Mesa's context goes: the VM's first touch of its memory

A local loop in osmesa-test (not committed) made and destroyed contexts for six seconds under `TAAJ_CPU=host`. Wall time equals CPU time throughout, so the context is computing, not waiting: the first context took 78.7 ms, and each of the 277 after it 21.4 ms. Those reuse memory the first one touched.

`profile` beside it puts osmesa-test's own time in one loop of 16 stores 16 KiB apart into a block of 0x400e0 bytes (about 256 KiB). That is softpipe setting up a texture tile cache, about 768 of them a context. 768 × 256 KiB is the ~200 MB a context is charged, and it is MaK-WSL's "18 of each 256 KiB block's 64 pages".

The test that decides: osmesa-test run three times in one boot. Each run is a new process, which faults in and zeroes all its pages again. Only the guest-physical memory under it differs: the first run's has never been touched since the VM started, the later runs get frames the first gave back.

| osmesa-test, one boot | context | a second context |
|---|---|---|
| first run, `TAAJ_CPU=host` | 69.7 ms | 68.8 ms |
| second, third run | 22.7, 19.6 ms | 22.1, 21.2 ms |
| first run, the default model | 75.3 ms | 80.7 ms |
| second, third run | 24.1, 20.3 ms | 24.0, 22.4 ms |

So ~50 ms of the 70-80 ms is the host backing the guest's memory at its first use after boot: KVM's (and, nested, Hyper-V's) work, the same as the 2.2 ms a 2 MiB window and 7.5 µs a 4 KiB page `memuser touch` shows in its first round. Real hardware doesn't have it, and nor does a machine that has been running a while. TheTaaJ's own cost of a context, its faults and zeroing included, is 20-24 ms in a nested guest, against Linux's 14.5 ms on the host itself.

For the measurements: a performance line that wants TheTaaJ's own cost should time a second run (or warm the memory first), and say which it is.

## Bugs

None found. The boot log's "this CPU leaks kernel memory" is right for the CPU model the tests give the guest; it is the model, not the kernel, that differs from the PC.

## Tests

- `make fault-bench64`: three runs of `memuser touch`, all lines printed (the table). The kernel did not stop.
- `TAAJ_CPU=host kernel/kernel64/scripts/fault-bench.sh build/image64.iso ...`: the same, on the host's CPU model.
- The instrumented build's runs (the cycles table), with the same two models. Its stamps are not committed.
- `make user64`: memuser builds, no warnings (part of `make fault-bench64`).

## What is next

1. ~~The fault classified once~~: tried (below), no gain.
2. ~~Profile one Mesa context~~: done (above). ~50 ms of its 70-80 ms is the VM's first touch of fresh guest memory; TheTaaJ's own is 20-24 ms. mesa64-test's times line could time a second run, so that it measures TheTaaJ, not the VM.
3. **Performance measurements on the host's CPU model** (`TAAJ_CPU=host`) where the default model's separate tables would hide the kernel's own cost: mesa64-test's times line, schedbench, ipcbench. The correctness tests keep the default model, which also tests K94.
4. A Linux guest under the same QEMU, for a like-for-like fault cost.

## The goals

Fast, measured first: the 5x was taken apart before any change. The fill policy stays as it is, because the numbers say it is the cheaper of the two for this workload. The test machine's CPU model is separated from the kernel's own cost, and the work worth doing next is named with its size.

## Testing note

    make fault-bench64
    TAAJ_CPU=host TAAJ_ACCEL=kvm kernel/kernel64/scripts/fault-bench.sh build/image64.iso build/fault-bench64.log.disk build/fault-bench64-host.log

Each prints `memuser: touch:` lines three times. The first is slower (frames the VM never used), the second and third are steady.
