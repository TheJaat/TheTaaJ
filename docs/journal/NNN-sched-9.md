# Where a thread switch's time goes (K254), and hyper-threads seen by the scheduler (K256's first step)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-09, at night, while the user slept. The user's order: every planned item gets its next real step, to the goals, with a table of the goals kept for every speed change. Built on `sched-8` (its `schedbench` changes); merge after it.*

## Why

- **K254:** `schedbench`'s yield took 333-515 ns here, against Linux's 84-106 ns on the same PC. Before cutting anything, where the time goes.
- **K255/K256:** the scheduler knew nothing of the machine's shape. Two threads could share one core's two hyper-threads while another core idled. That costs each of them about a third of its speed on a real PC.

## K254: the switch, measured

The same kernel, the same `schedbench`, under KVM, with five QEMU CPU models (`TAAJ_CPU`; no test's QEMU line changed). Each model turns on or off what the kernel does at a switch and at every system call:

| CPU model (`TAAJ_CPU`) | Separate tables (Meltdown, K94) | PCIDs (K71) | Registers saved | yield, 1 CPU | yield, 2 CPUs | hand-off, 1 CPU |
|---|---|---|---|---|---|---|
| QEMU's default (`qemu64`; what every test uses) | **on** - the model hides ARCH_CAPABILITIES, so the kernel must assume the CPU leaks | **no** - every CR3 load forgets the TLB | FXSAVE, 512 B | 1262 ns (760-790 in other runs that day) | 390 ns | 6073 ns |
| `qemu64,+pcid` | on | yes | FXSAVE | 559 ns | 311 ns | 2493 ns |
| `host,-xsave` | off (RDCL_NO seen) | yes | FXSAVE | 426 ns | 241 ns | 1938 ns |
| `host` (what the real PC is) | off | yes | XSAVE, 832 B (AVX) | 478 ns | 170 ns | 2083 ns |

(On 2 CPUs the two yielding threads mostly run on two CPUs: yield there is mostly the system call alone.)

What the numbers say:

1. **The biggest part was not the switch: it is the test's CPU model.** QEMU's default model has no PCIDs and does not say the CPU is safe from Meltdown. So the kernel, rightly, runs programs on separate page tables (K94) and loads CR3 twice per system call, and with no PCIDs each load empties the TLB. That alone is 300-800 ns of a 1-CPU yield. With PCIDs it drops to 559 ns; on the CPU this PC really has, the tables are not needed (426-478 ns).
2. **Separate tables, even with PCIDs, cost about 130 ns** (559 against 426, FXSAVE both). On the real PC they are off.
3. **XSAVE with AVX instead of FXSAVE costs about 50 ns** (478 against 426): 832 bytes saved and restored, not 512.
4. **What is left on the real CPU model, 426-478 ns,** is one system call in and out, the scheduler's choice, the lock, the register save and the stack switch - and KVM. Linux's 84-106 ns was measured natively, not in a VM, so the two are not yet compared alike (Not done).

### What was cut, and what was not

**Nothing in the switch itself was cut tonight.** The candidates, each against the goals:

| Candidate | Saves | Safe? | Done? |
|---|---|---|---|
| Lazy FPU (save the registers only when another thread uses them) | ~50 ns | **No**: LazyFP (CVE-2018-3665) leaks one thread's registers to another through speculation; Linux dropped it in 2018 | No, and should not be |
| XSAVEOPT (skip parts unchanged since the last restore) | some of the 50 ns | **Not here**: it trusts that the save area was not touched since the restore, and this kernel saves on the thread's stack, which other code reuses in between. It would leave stale bytes in a thread's registers | No |
| XSAVEC (compacted; parts in their initial state not written) | part of the 50 ns | Yes, with the area moved off the stack or the header handled | Next, with a per-thread area |
| PCIDs where the CPU has them | ~700 ns on a leaking CPU | Yes | **Already in** (K71); off only because the test's CPU model lacks them |
| Separate tables off on a CPU that does not leak | ~130 ns | Yes | **Already in** (spec.rs reads RDCL_NO) |
| The scheduler's choice and its lock, shorter | unknown | - | Needs a measure inside the kernel first (Not done) |

So the honest gap to Linux on this machine is 426-478 ns against 84-106, measured unlike for like. The next step is measuring inside (Not done), not guessing.

## K256's first step: cores and hyper-threads

- **The kernel reads the topology** (`arch/x86_64/smp.rs`, `topology`). CPUID leaf 0xB's first level, when it is the SMT level, says how many low bits of an x2APIC id number a core's threads. CPUs whose ids differ only there share a core, and each CPU's core is told to the scheduler (`threads::set_core`, `Scheduler::set_core`). Boot log: `[smp] topology: 4 CPUs on 2 cores (CPUID 0xB: 1 bit(s) of thread); an idle core is chosen before an idle sibling`. With no leaf 0xB, or one thread per core, nothing is said and nothing changes.
- **The scheduler prefers a whole idle core** (`offer_from`). A thread made ready first looks for an idle CPU whose siblings idle too - in the usual order: this CPU, the one it last ran on, then the rest. Only if there is none does it take an idle sibling of a busy CPU. As Linux's `select_idle_core` before `select_idle_cpu`.
- **No cost without hyper-threads:** a flag (`smt`) is set only when two CPUs share a core. Until then the first pass takes exactly what the old loop took, and there is no second pass.

## How it was checked

Under the lock, on this branch: `make kernel64-test` passed, with the two new tests and the other 64 of the scheduler; `make smp64-test` passed; `make schedbench64-test` passed (yield 766/379/377 ns at 1/2/4 CPUs under QEMU's default model, as before); the hyper-thread run (`QEMU_ARGS="-smp 4,sockets=1,cores=2,threads=2" SCHEDBENCH_CPUS=4 SCHEDBENCH_CORES=2`) passed and logged `[smp] topology: 4 CPUs on 2 cores (CPUID 0xB: 1 bit(s) of thread)`. `boot64-test` was not run again for this branch: the placement change is inert without hyper-threads, which no other test's machine has, and the host tests cover both cases.

## Bugs

1. **A test-run slip of mine, no product effect:** to stop my own queued measurement I first tried a `pkill` pattern that could have matched another session's `schedbench64-test`. The tool refused it. I killed only my own two processes, by number, after listing them. Lesson: never kill by a pattern on a shared machine.

No bug in the kernel came up: the two new host tests passed the first time, and the 64 other scheduler tests with them.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | A ready thread gets a whole core when there is one; nothing added to the switch |
| Efficient | The sibling check runs only on machines with hyper-threads |
| Portable | x86's CPUID 0xB now. AArch64 (MPIDR's MT bit, ACPI PPTT) next. Without them every CPU is its own core, as before |
| Modular | The scheduler takes "CPU n is on core c" and knows nothing of CPUID; the architecture reads it |
| Safe | No lazy FPU, no XSAVEOPT on a reused stack: both rejected above for leaking or corrupting registers |
| Reliable | Without topology, placement is exactly as before (host test) |
| Microkernel | Policy stays in `sched.rs`, mechanism in the architecture's code; nothing new in the system-call interface |

## Not done

- **A measure inside the kernel** (TSC stamps at system-call entry, the pick, the lock and the stack switch, read through the tracer) to split the remaining 426-478 ns. Linux measured in the same VM, to compare alike.
- **XSAVEC with a save area per thread** (not the stack): then XSAVEOPT's skip is safe too.
- **AArch64's topology** (MPIDR_EL1's MT bit and affinity levels; ACPI PPTT). **NUMA** (ACPI SRAT: each CPU's and each memory range's node): the scheduler's side is the same `set_core`-like call, but keeping a thread's memory on its node needs the frame allocator, which is not this lane's - a step for later, with TheJat-WSL.
- **K255, fast and slow cores** (Intel's P- and E-cores, CPUID leaf 0x1A): read the same way next; placing by it needs a measure of each core's speed.

## Testing note

- `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu sched::` (in `kernel64-test`): `a_woken_thread_takes_a_whole_idle_core_before_a_busy_cores_sibling` and `without_hyper_threads_a_woken_thread_still_goes_back_where_it_ran`.
- `QEMU_ARGS="-smp 4,sockets=1,cores=2,threads=2" SCHEDBENCH_CPUS=4 SCHEDBENCH_CORES=2 make schedbench64-test`: the log says `[smp] topology: 4 CPUs on 2 cores`, and the test checks it.
- K254's table: `TAAJ_CPU=qemu64,+pcid` (or `host`, `host,-xsave`) `SCHEDBENCH_CPUS="1 2" make schedbench64-test` under KVM.
