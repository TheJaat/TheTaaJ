# K258: TheTaaJ on 64, 128 and 255 CPUs (scale-1, measured, no code)

*Journal entry #947 · MaK-WSL/sched, the night of 2026-12-16. On sched-28 (c4354caca; the x2APIC default of sched-27 and the paravirtual EOI). K258 asks for TheTaaJ "tested to 20 CPUs today; 64, 128 and more under QEMU - the run queues, the wake-up paths and the shootdowns measured at each size, as `schedbench` does at 1, 2 and 4". This entry does that under KVM on MaK-WSL, whose host has 16 threads, so every size past 16 is overcommitted.*

## Boots

`qemu-boot.sh` with `SMP=N`, `TAAJ_ACCEL=kvm`, then `check-boot.sh ... BIOS` (smp64-test's whole check):

| CPUs | Boot | Check | The kernel's line |
|---|---|---|---|
| 64 | passed | passed | `[smp] 64 CPUs awake: CPU 1, ..., 63 started through the page at 0x1000` |
| 128 | passed | passed | `[smp] 128 CPUs awake: ...` |
| 255 | passed | passed | `[smp] 255 CPUs run threads: each has its own timer and idle thread, ...` |

There were no "had no tick" lines, no CPU left asleep, and nothing else the check looks for. 255 is the most QEMU's `pc` machine takes. The kernel's limit is 256 (`smp::MAX_CPUS`). Past 255 CPUs, the x2APIC would need IDs above 255 and interrupt remapping. sched-27 makes the x2APIC the default, so that path is there, but no QEMU machine here was tried with it.

## schedbench at each size

`SCHEDBENCH_CPUS="16 64 128" make schedbench64-test TAAJ_CPU=host`, which passed. schedbench caps its busy programs at 16, so the loaded tests load 16 CPUs on every size. Medians:

| | 16 CPUs | 64 CPUs | 128 CPUs |
|---|---|---|---|
| yield | 228 ns | 322 ns | 361 ns |
| nanosleep of no time | 538 ns | 536 ns | 538 ns |
| handoff, one way | 6454 ns | 6516 ns | 7228 ns |
| thread create (made and joined) | 29 µs | 40 µs | 54 µs |
| spawn and wait | 2660 µs | 2777 µs | 2760 µs |
| wake | 36 µs | 34 µs | 39 µs |
| scale, 8 threads against 1 | 4.41× | 5.11× | 5.10× |
| loaded wake, 16 busy, nice 0 (worst) | 25 µs (341) | 15 µs (11760) | 15 µs (14163) |
| wake onto another busy CPU (worst) | 28 µs (189) | 29 µs (3811) | 28 µs (2495) |
| wake onto another idle CPU | 69 µs | 91 µs | 57 µs |

Every check held: fair and nice shares, the pinning, the real-time classes. **Nothing breaks or slows badly with size.** The worst cases of 2.5-14 ms at 64 and 128 CPUs are the host's: 64-128 vCPUs share 16 threads, and a vCPU that the host has descheduled holds whatever it was doing until it runs again.

## What grows, and why

- **Yield: 228 → 361 ns, about 1.2 ns per CPU.** `sched::choose` looks at every other CPU's published queue head (one atomic load each) at every choice, so that a thread waiting anywhere is taken by the first CPU free (journal 153's design). At 256 CPUs that would be about 0.3 µs a switch. Linux avoids such a scan by balancing within scheduling domains. A bitmap of non-empty queues would make the scan cheaper, but every queue change would then write a line that every CPU shares. Not worth it at this size; worth measuring again if the limit goes past 256.
- **Thread create: 29 → 54 µs. It is the host, not TheTaaJ.** A throwaway experiment (undone) counted the shootdowns during `schedbench`'s create step alone (200 threads made and joined), at 16 and 128 CPUs:
  - **kernel shootdowns:** fewer than 50 since boot at either size (the counter printed at every 50th, and never did), so not one per thread made: the heap trim's every-CPU shootdown was not it;
  - **process shootdowns:** 400 at each size, which asked **no other CPU** (0 in all: no other CPU was running the process's tables) and cost 3,943 and 4,226 cycles each, on the calling CPU alone.

  The step itself varied from 35-37 µs at 16 CPUs to 53, 57 and 125 µs in three runs at 128. Each thread made and joined is two wakes across CPUs: the new thread placed on an idle CPU, then the joiner woken. At 128 vCPUs on 16 host threads, a halted vCPU waits for the host to run it again. That grows with overcommit, not with anything TheTaaJ does per CPU.
- **Handoff: 6.5 → 7.2 µs**, within this host's noise when overcommitted.

## What was not done

- **No boot past 16 CPUs in the test suite.** A 64-CPU boot in `smp64-test` would cover what this entry did once. It would also lengthen every full test, on TheJat-VM most of all (TCG). That choice is the user's ("test speed ideas"). It is proposed, not done.
- AArch64 at these sizes: QEMU's `virt` with GICv3 takes up to 512 CPUs. Not tried here.

## Bugs

None found. The 64-, 128- and 255-CPU boots all passed `smp64-test`'s whole check, with no "had no tick" line and no CPU left asleep ("Boots"). Handoff 6.5 → 7.2 µs is within this host's noise when overcommitted, not a defect.

## Testing note

No code changed. Boots and `schedbench64-test` with `SCHEDBENCH_CPUS="16 64 128"`, on sched-28's tree, under KVM.
