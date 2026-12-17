# K252: a cross-CPU wake taken apart step by step, and KVM's paravirtual end of interrupt (sched-28)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-16. On sched-27 (10a994519). sched-27 measured a woken thread onto a busy CPU at 21-22 µs, against 9 µs for a Linux guest on the same QEMU, and said where to look next: the busy CPU's own steps after the interrupt. This entry gives the tracer a way to time each of those steps, then fixes the largest cost it found that TheTaaJ can avoid.*

## Why

schedbench times a whole wake: from the waker's call to the woken program running again. That says how slow a wake is, not which step is slow. switch-measure-1 timed the switch's own parts, but only on the CPU that switches. It could not see the time between the waker's CPU sending the interrupt and the woken CPU taking it.

## What is new

- **Two trace points** (`abi::trace::kind`):
  - `POKE` (11), on the waking CPU, once for each idle or busy CPU it interrupts (`threads::tell_idle_cpus`); its value is the target CPU.
  - `POKED` (12), on the woken CPU, when it takes that interrupt (`interrupts::poked`); its pid is the program it was running (0 for the idle loop).
- **`abi::trace::cross_wake::take_apart`**: from a POKE, finds the wake's steps in the event stream. The steps are:
  1. the waker's system call → POKE;
  2. → POKED on the target;
  3. → the target's scheduler entered;
  4. → the woken thread chosen;
  5. → the switch (its address space loaded);
  6. → the woken thread's system call returning.

  Each step must belong to this wake, not a later one:
  - the scheduler must be entered before the target's program enters another system call, and before the next POKED;
  - the thread must be chosen and switched to in that same scheduler entry;
  - its return must come before the next entry.

  A wake that breaks any of these is not taken apart at all. A lost event never makes another wake's step stand for this one's. The abi test `a_wake_onto_another_cpu_is_taken_apart_step_by_step` covers each refusal.
- **`trace -w`**: keeps the seven kinds it needs on every tick, takes apart every POKE, and prints medians and 99th percentiles per step, in two tables: wakes onto a busy CPU (POKED's pid not 0) and onto an idle one.
- **`schedbench split N`**: the wake split alone, for tracing: 100 wakes onto an idle CPU, then, with every CPU busy, 100 onto the waker's own CPU and 100 onto another.
- **`wakeparts64-test`** (`kernel/kernel64/scripts/wakeparts-test.sh`, in `TEST64_PARTS` after `ipcparts64-test`):
  - boots x86 on 2 and 4 CPUs at once, runs `trace -s 5 -e 0 -w &` beside `schedbench split N`, then the split once more, untraced;
  - checks that at least 100 wakes were taken apart, at least 50 busy and 50 idle, with every step's median;
  - never checks speed;
  - writes `build/wakeparts64.log.summary`, a table for a journal.
- **KVM's paravirtual end of interrupt** (`apic::end_of_interrupt`, `pv_eoi_on_here`, `pv_eoi_off_here`; `hypervisor::has_pv_eoi`), described below.

## The measurement that found it

MaK-WSL, KVM, `TAAJ_CPU=host`, x2APIC (sched-27's default), `make wakeparts64-test TAAJ_CPU=host`. Medians in ns, unless marked µs:

| Step | busy, 2 CPUs | idle, 2 CPUs | busy, 4 CPUs | idle, 4 CPUs |
|---|---|---|---|---|
| waker's system call → POKE | 490 | 605 | 0 | 0 |
| → POKED (the interrupt taken there) | 10090 | 26919 | 8631 | 29578 |
| → its scheduler entered | **5325** | **4721** | **3993** | **4462** |
| → the woken thread chosen | 1124 | 1278 | 1240 | 1273 |
| → the switch | 509 | 623 | 560 | 626 |
| → back in its program | 1159 | 1930 | 1129 | 1753 |
| the whole wake (trace) | 21279 | 41450 | 19993 | 45039 |
| schedbench's own wake (traced), µs | 27 | 43 | 21 | 43 |
| schedbench's own wake (untraced), µs | 21 | 51 | 23 | 47 |

trace's whole wake agrees with schedbench's own timing (20-21 µs against 21-27 µs), so the steps add up.

Step 3 was the surprise. Between taking the interrupt and entering the scheduler, the woken CPU does almost nothing: `poked()` notes the wake, then the interrupt's end. Yet the step took 4-5 µs. The interrupt's end is a write to the APIC's EOI register. Under KVM that write is a VM exit, and here KVM itself runs inside WSL2's Hyper-V.

I timed it with a throwaway boot (not committed): 10,000 EOI writes and 10,000 `cpu()` reads, timed with the TSC, right after the APIC's calibration, on three boots of `smp64-test`:

```
[experiment] an EOI write 10379 cycles, a cpu() 0 cycles (tsc 2918398000 Hz)
[experiment] an EOI write 10451 cycles, a cpu() 0 cycles (tsc 2918398000 Hz)
[experiment] an EOI write 10491 cycles, a cpu() 0 cycles (tsc 2918398000 Hz)
```

That is about 10,400 cycles, 3.6 µs, per interrupt. Every interrupt paid it: each tick, each device interrupt, and the poke itself.

## KVM's paravirtual end of interrupt

KVM offers a way round the write: leaf 0x4000_0001, EAX bit 6 (`KVM_FEATURE_PV_EOI`). It works like this:
- Each vCPU gives KVM a zeroed 4-byte word, by writing its physical address with bit 0 set to MSR 0x4b564d04.
- When KVM injects an interrupt that needs no real EOI, it sets bit 0 of that word.
- To end the interrupt, the guest clears the bit, and KVM ends the interrupt itself at its next look. No VM exit.
- If the bit was clear, the guest writes the APIC as always.

The clear must be one instruction, because KVM may set the bit again between any two. Writing the APIC anyway is always correct. Linux has done this since 3.6 (`kvm_guest_apic_eoi_write`).

TheTaaJ's version:
- `apic::end_of_interrupt` does `fetch_and(!1)` on this CPU's word, a `lock and`. If the old value had bit 0, it returns; otherwise it writes the APIC.
- The words are a static array, one per CPU. A global flag means CPUs never look at their word where KVM does not offer the feature.
- `pv_eoi_on_here` runs at the end of `apic::enable_local`. That covers each CPU as it starts, and each CPU after a suspend (`rearm_this_cpu`, `rearm_after_sleep`), when MSRs may come back reset. It zeroes the word before giving it to KVM.
- **Hibernation:** a boot that restores an image overwrites its own pages with the image's. KVM must stop writing into a word that is then the image's.
  - So `hibernate::restore` calls `pv_eoi_off_here` (MSR 0) just before the jump, with interrupts off.
  - The resumed image calls `pv_eoi_on_here` again, right after `clock::resume_at`. It registers its own word and zeroes it, since the MSR it inherits from the restoring boot is off.
  - Only x86 hibernates (`arch::hibernate` is x86's), and a restore needs one CPU, so this CPU's word is the only one.
- TheJat-WSL read these lines and found them correct (mail 242). Two optional points were taken:
  - a `debug_assert` of the one-CPU rule next to `pv_eoi_off_here`;
  - `pv_eoi_off_here` turns the global flag off, so the APIC is written until the next `pv_eoi_on_here`. The resumed image therefore logs the "on" line again.

  hibernate64-test, hibernate64-uefi-test and smp64-test passed again with both.
- The boot log says `[apic] KVM's paravirtual end of interrupt: on (no VM exit to end an interrupt)` once, under KVM. TCG (`TCGTCGTCGTCG`), VMware and real PCs say nothing and write the APIC as before.
- The host test `kvm_pv_eoi_only_where_kvm_offers_it` checks the decoding: KVM with the bit set, KVM without it, no hypervisor bit, another hypervisor with the same bit set, and a KVM without its leaf of features.

## After

The same test, the same hour, with the paravirtual EOI on:

| Step | busy, 2 CPUs | idle, 2 CPUs | busy, 4 CPUs | idle, 4 CPUs |
|---|---|---|---|---|
| waker's system call → POKE | 560 | 610 | 580 | 0 |
| → POKED | 8736 | 27060 | 9073 | 31183 |
| → its scheduler entered | **145** | **206** | **149** | **207** |
| → the woken thread chosen | 1707 | 1235 | 2056 | 1482 |
| → the switch | 537 | 639 | 552 | 642 |
| → back in its program | 1292 | 2148 | 1333 | 1998 |
| the whole wake (trace) | **16237** | 37139 | **17241** | 44036 |
| schedbench's own wake (traced), µs | **17** | 43 | **18** | 39 |
| schedbench's own wake (untraced), µs | **17** | 47 | **20** | 57 |

- The interrupt's end fell from 4-5 µs to 0.15-0.2 µs.
- A wake onto a busy CPU fell from 20-21 µs to 16-17 µs (trace), and from 21-27 µs to 17-20 µs (schedbench).
- The idle wakes moved within their noise. Their cost is the host waking a halted vCPU: the POKED step, 27-31 µs.
- Every interrupt on every CPU gains the same 3.6 µs: ticks, disks, network cards.

## What is left

- **A busy wake is 16-17 µs, against Linux's 9 µs on the same QEMU (sched-27).** The largest step is now the interrupt's flight, POKE → POKED, at 9 µs. That is the waker's ICR write (another VM exit) plus KVM interrupting the target vCPU.
  - KVM's paravirtual IPI (`KVM_HC_SEND_IPI`, a hypercall) would replace the write, but a hypercall is a VM exit too. Measure it before building it.
  - The rest after POKED is 3.7 µs: choosing 1.2-2 µs, the switch 0.5 µs, the return 1.3 µs. switch-measure-1 already timed those parts.
- **The idle wake (37-44 µs) is already 3× faster than the Linux guest's (131-147 µs, sched-27).** Nothing to do there.

## The other exits in a switch (for K254)

The same throwaway method, timing a switch's other suspects: 2,000 of each right after the APIC's calibration, on three boots of `smp64-test` (KVM, `TAAJ_CPU=host`):

```
[experiment] ibpb(true) 385 cycles, cr3 load 149 cycles, tsc-deadline write 10186 cycles
[experiment] ibpb(true) 393 cycles, cr3 load 151 cycles, tsc-deadline write 10009 cycles
[experiment] ibpb(true) 395 cycles, cr3 load 151 cycles, tsc-deadline write 10193 cycles
```

- **The IBPB** (K110's `spec::entering`, a write to PRED_CMD at each change of process) is 0.13 µs. KVM lets the guest write that MSR without an exit. It is not why the address-space part costs 350-1300 ns (switch-measure-1).
- **The CR3 load** is 0.05 µs.
- **A write to a timer MSR is an exit**: 10,000 cycles, 3.5 µs, as the EOI was. That is switch-measure-1's `timer_resume_ticks` (200-3170 ns on 2 CPUs: an idle CPU's ticks started again). TheTaaJ already writes the timer only when the new deadline is sooner (`timer_wake_by`, `resume_ticks`). KVM has no paravirtual way round it, and switch-measure-1 tried keeping an idle CPU's tick running and took it back. So it stays, and Linux pays the same.

So what is left of the address-space part is not these exits. The next split is the rest: `spaces::enter`, `set_io_bitmap`'s copy (up to 8 KiB per change of process, where a process has ports), and the cache misses of another process's tables.

## Merging with k245-user-1

A trial merge of every unmerged branch of the night found one conflict in TheKernel: `kernel64/src/ipc.rs`, `hibernate::snapshot`, the lines after `clock::resume_at`.
- k245-user-1 (unmerged) calls `arch::platform::rearm_this_cpu()` there: the timer started again after a resume.
- This branch calls `arch::pv_eoi_on_here()` at the same place.

**Keep k245-user-1's `rearm_this_cpu()`, with its comment, and drop this branch's `pv_eoi_on_here()` and its three comment lines.** `rearm_this_cpu` calls `apic::enable_local`, which on this branch ends with `pv_eoi_on_here`, so the word is given to KVM again either way. Keeping both would only write the MSR twice. In the other order (this branch merged first), the same resolution applies. After the merge, `hibernate64-test` and `hibernate64-uefi-test` are the checks.

## Bugs

### 1. `trace -w` matched a later switch to a wake that switched nothing

- **Evidence:** the first run's "busy, 2 CPUs" table had a median of 9,081,151 ns from POKED to the scheduler, and a whole wake of 10 s. The 4-CPU busy table read 13 µs for the same step, against 4.8 µs onto an idle CPU.
- **Cause:** the first `take_apart` looked for the scheduler entry, the choice and the switch anywhere before the target's next POKED. A poke that led to no switch there (the woken thread was taken by another CPU first, or a busy CPU's program simply went on) was matched to the busy CPU's next ordinary switch, seconds later.
- **Fix:** each step must come before the event that would start the next round on that CPU. The scheduler must be entered before the program's next system call or the next POKED. The choice and the switch must come in that same scheduler entry. A wake that does not happen there is now not taken apart at all.
- **Proof:** the abi test's two new refusals, "the busy program went on into another system call" and "entered, but nobody chosen in that entry". After the fix, the 99th percentiles of every step were tens of µs, not seconds, and trace's whole wake agreed with schedbench's.

### 2. The busy programs flooded the trace with clock reads

- **Evidence:** trace saw 1.5 M events and lost 15.5 M in 5 s on 2 CPUs (32 M lost on 4), and took apart only 48 wakes onto a busy CPU, under the test's 50.
- **Cause:** schedbench's `busy()` read `clock_gettime` on every spin. TheTaaJ has no vDSO, so each read is a system call, about a million a second per busy CPU. Each one made two trace events. A computing program does not behave like that, and Linux's `clock_gettime` stays in the program, so this load was unlike Linux's in the comparison too.
- **Fix:** `busy()` spins 20,000 times between looks at the clock, a few microseconds.
- **Proof:** the next run lost 3,155 events of 1.4 M on 2 CPUs and 12,429 of 2.8 M on 4, and took apart 236 and 311 busy wakes.

### 3. `wakeparts-test.sh` could read an earlier run's log

- **Evidence:** in the second run, `build/wakeparts64.log.4` said "the CMOS clock says ... 21:44:46", a boot from before that run, whose 2-CPU boot began at 21:48:43. Its numbers were the previous run's.
- **Cause:** the script did not delete the old logs before booting, and sent the boots' own output to `/dev/null`. A boot that wrote no new log left the old one to be read. Why the boot wrote none was not found. Both later runs wrote both logs.
- **Fix:** each boot's log, text and output are deleted first. QEMU's output goes to `LOG.N.out`. A missing or empty log fails with that output's last lines.
- **Proof:** in the third and fourth runs, both logs carry their own run's CMOS time (21:50:28 for both boots of the third).

### 4. trace-test.sh still read trace as it was before `-w` and the poke kinds

- **Evidence:** full-1218's test64 (TheJat-WSL, 2026-12-17, mail 268). trace64-test failed with "the last events did not each have their time, CPU, process, kind and value", and aarch64-trace-test with "trace -x did not say how to use it": trace prints `usage: trace [-s SECONDS] [-e EVENTS] [-c] [-w]`.
- **Cause:** this branch gave trace `-w` and the kinds `poke` and `poked` (`KINDS` 10 to 12), and `trace-test.sh` was not changed with it. Its usage pattern ends at `[-c]`, and its count of the last 12 events lists ten kinds, so a `poke` or `poked` line among the 12 made the count short. Neither trace test was run on this branch; wakeparts64-test was.
- **Fix:** both patterns follow trace: `[-w]` in the usage line, `poke|poked` among the kinds (TheKernel, on `full-1218-mak-fix-1`).
- **Proof:** trace64-test and aarch64-trace-test pass on full-1218 with the fix (MaK-WSL, 2026-12-17, full-1218-mak-fix-1 at 72276f455: 127 s each).

## Tests

- abi: `a_wake_onto_another_cpu_is_taken_apart_step_by_step`. Kernel host tests: `kvm_pv_eoi_only_where_kvm_offers_it`.
- `wakeparts64-test` (KVM, `TAAJ_CPU=host`): passed, with the tables above.
- Under KVM, all passed: `hibernate64-test` and `hibernate64-uefi-test` (both say `[hibernate] resumed`), `suspend64-test`, `fs-suspend64-test`, `smp64-test`, `ipcparts64-test` (trace's kinds grew), `iommu64-test`, `ahci64-test`, `nvme64-test`, `usb64-test`, `virtio-modern64-test`. Every x86 boot logged the paravirtual EOI on.
- `boot64-test` under KVM failed only its known KVM check, "four programs did not run at once" (took 4.47 s, 6.35 s of CPU: 1.42, under 1.5). Each cprimes copy is too short under KVM. This is the open item in MaK-WSL's local notes, not this change. Under TCG (`TAAJ_ACCEL=tcg`), `boot64-test` and `smp64-test` passed, and no boot said the paravirtual EOI was on: the old path is unchanged.
- `aarch64-test` and `riscv64-test` passed (trace's kinds are shared). The kernel builds for aarch64, riscv64 and loongarch64 with no new warning. Kernel host tests: 644 passed. abi tests: 85 passed.

## Testing note

See the list above. The PV EOI is used only under KVM. TCG and the other hypervisors take the old path unchanged, which the AArch64 and RISC-V boots and every TCG run of x86 cover. Under KVM, the hibernate and suspend tests check the two places where the word changes hands.
