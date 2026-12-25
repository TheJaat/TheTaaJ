# K252: a busy CPU's way from the interrupt to the woken thread, made cheaper (k252-wake-2)

*Journal entry · MaK-WSL/sched, 2026-12-25. On `k252-wake-1` (8db826045, TheKernel 2778393). TheKernel: kernel64/src/smp.rs, threads.rs, sched.rs, process.rs, interrupts.rs, spaces.rs, irqtime.rs, tracing.rs, mm.rs, futex.rs, ipc.rs, perf/governor.rs, selftest/user.rs, arch/mod.rs, arch/x86_64/apic.rs, context.rs, platform.rs, spec.rs.*

## Why

k252-wake-1 left one part of K252 in our hands: once the interrupt has come, a busy CPU took ~2-2.5 µs, untraced, to run the woken thread - its scheduler entered, the thread chosen, the switch, the way back to the program - where a Linux guest on the same QEMU takes 1.1-1.3 µs (linux-wakeparts-1). The aim of this entry: halve ours, without losing a wake-up, and with fairness and K100's group weights as they were.

`trace -w` has six steps and adds ~4 µs of its own (linux-wakeparts-1), too coarse to say where 2 µs go. So each step was taken apart further first.

## Method

**A throw-away probe** (never committed): 31 time-stamp counter reads on the way of a busy wake, from the reschedule interrupt's entry to the woken thread's system call end - the steps are listed in the table below. A chain counts only if it ran whole, on a CPU that was running a program when the interrupt came ("busy") or idle ("idle"), each step's cycles kept; every 64 chains the CPU printed each step's median. The probe costs about 20 cycles a point, ~0.2 µs in all, the same before and after.

**The load:** `schedbench split` (the wake split of sched-28), three times a boot, on 2 CPUs, KVM - its busy wakes are a program on one CPU waking a thread whose CPU runs another program.

**Rounds:** the kernel before (TheKernel 2778393 with the probe) and after (with the probe) booted in turn, rounds interleaved, the medians of each round's lines taken, the range over rounds given. The host was shared with other sessions' boots and builds (load 1-9 on 16 threads through the night) - two rounds taken an hour apart differed by more than any one change. So only interleaved rounds are compared, and a change counts only if it showed in every round.

**Then the official numbers**, without the probe: `wakeparts-test.sh` (`trace -w`, 2 and 4 CPUs) and `schedbench-test.sh` (1, 2, 4 CPUs) on the ISO before (built from 2778393) and after, three rounds interleaved, as k252-wake-1 did.

## Each step's cost, before and after (the probe)

Three builds, each with the probe, three rounds interleaved (`before` = 2778393; `no prefetch` = every change below but the prefetch; `after` = all of it, the committed kernel), 2 CPUs, KVM. Busy wakes, ns, the range over the three rounds of each round's median per step (the probe's own reads included, ~0.2-0.3 µs in all):

| step | before | no prefetch | after |
|---|---|---|---|
| the interrupt: entry, EOI, its end | 453-882 | 615-1002 | 404-690 |
| into the scheduler: the charge | 217-401 | 284-483 | 135-245 |
| the choice: lock, account, choose, switch_to | 495-960 | 636-1294 | 395-729 |
| the given-way thread queued again and offered | 249-519 | 480-960 | 291-495 |
| idle CPUs told | 92-149 | 82-204 | 77-262 |
| the switch: FP, FS, debug, space, CR3, I/O bitmap, registers, reap | 777-1507 | 982-1644 | 630-1120 |
| back to the program: the wait's end, futex, the system call's end | 622-1240 | 752-1106 | 476-868 |
| **all the steps** | **2929-5659** | 3831-6675 | **2465-4410** |
| each round, in turn | 5659, 2929, 4034 | 4710, 3831, 6675 | 2530, 2465, 4410 |

Single steps whose range moved down whole (the after's worst under the before's best, or nearly): the EOI 51-91 → 25-38; the scheduler entered 66-134 → 29-58; the reap 38-76 → 11-19; `preempt_if_asked` 84-152 → 36-57; `stop_if_killed` 85-156 → 29-52; the heap trim's look 57-112 → 28-45; the space change with the IBPB look 130-225 → 69-115; CR3 162-312 → 82-156. One moved up: the FP and FS step 100-215 → 170-321 - it now holds the prefetches issued for the next thread (its record, its process's seven lines, its stack frame: several dozen lines, more than the CPU keeps in flight, so the last wait), which the steps after it do not then wait for.

Idle wakes (the CPU halted when the interrupt came), all the steps: 3074-8752 before, 2783-7771 after - the halted vCPU's own wake-up dominates, and these changes do little for it.

**Reading it.** The host's load moved the sums by a factor of two between rounds an hour apart, more than any change. In the one quiet stretch (03:35-04:10, both builds within minutes), all the steps came to 2929 before and 2465-2530 after: **about 15% less, not half**. The `no prefetch` build was not better than `before` in two rounds of three: the false sharing and writes it removes are real (each is a write of a line other CPUs read on the same way), but on two CPUs, with one program running on each, few of those lines were contended at the moment of the wake - the measured gain is mostly the prefetch's, which hides misses that are not shared at all, only cold.

## What was found

No single step held the time: it was spread over thirty, 30-500 ns each, and most of each was waiting for a cache line. Three causes, in this order of size:

1. **False sharing.** Per-CPU values kept as arrays of 8-byte atomics: eight CPUs' values in one 64-byte line, so a write by one CPU took the line from the seven others, and their next read missed. On the way of every wake: `threads.rs`'s seven per-CPU arrays (`CURRENT`, `PREVIOUS`, `ACTIVE_ROOT`, `RUNNING_SINCE`, `ASKED`, `SYNC_WOKEN`, `SYNC_HELD_SINCE` - written at every switch and system call), KVM's paravirtual EOI words (4 bytes each, sixteen CPUs to a line, written by every interrupt's end), the timer's `NEXT_TICK`/`ARMED`, the tracer's event numbers, the space counters `KEPT`/`FORGOT` (one global pair, every CPU's every switch), the poke count (one global, every interrupt), `IrqClock` (104 bytes, so each CPU's spanned its neighbour's line), the governor's per-CPU row, and in the policy the global `joined`, `reference`, `pokes` and `queued`, which sat beside `cpus` and `count` - read by every look at the policy. A process's `cpu_ns` and `wakeups`, written by each of its threads' CPUs, sat among its read-mostly fields. Under the nested hypervisor (WSL2's Hyper-V, then KVM) a line moving between vCPUs costs ~100-300 ns, and a wake took several such misses.
2. **Writes that change nothing.** A store or swap of the value already there still takes the line for writing (and a swap is a locked instruction): `ASKED.swap(false)` and `TRIM_WANTED.swap(false)` at the end of every system call, `AtomicCpuSet::take` swapping every word of the poke set at every choice, the IBPB check's `swap` of the last root when IBPB is off, `reference` stored at every wake-up, and the chosen thread's queue published twice in a row (once by `choose`, once by the given-way thread's `push`).
3. **Shared reference counts.** Every system call's way out cloned the running process's `Arc` two or three times (`take_signal`, `stop_if_killed`, the futex key's pid), each clone and drop a locked add on the one count all the process's threads share; the I/O-port bitmap's lock was taken at every switch to a program, though nearly no program has any port.

And on the CPU taking the wake, whatever is not falsely shared is still cold: its policy record was written by the waker's CPU (the queue), the woken thread's record and stack were last touched on another CPU, and each read of them waited in turn for its miss.

## The design

- **`kernel64::smp::Padded<T>`** (`#[repr(align(64))]`, `Deref` to `T`): a value on a line of its own. Used for the per-CPU arrays that are written often (`POKES`, `PV_EOI`, the timer's pair, the tracer's `NEXT`, the space counters, a process's counts). `IrqClock` and the governor's `Cpu` are aligned themselves. The policy's four globals are wrapped in its existing `OwnLine`.
- **`threads::HOT`**: the seven per-CPU arrays become one `#[repr(align(64))] struct Hot` per CPU - what a CPU writes at its switches and system calls is on its own line, together, and nobody else's is there. Their meaning, and every reader and writer, is unchanged.
- **Load before a write that may change nothing:** `preempt_if_asked` (`asked`), `mm::trim_heap` (`TRIM_WANTED`), `AtomicCpuSet::take` (each word swapped only when nonzero), `spec::entering` (IBPB's flag looked at first), `Scheduler::reference` (stored only when it moved).
- **One publish of a queue per choice:** `choose` no longer publishes this CPU's own queue when it takes from it; `pick_next_as` does, before the switch - unless the thread that gave way goes back into that queue, whose `push` publishes the queue as it ends up. The lock is held throughout; `choose` returns whether the thread came from its own queue.
- **No `Arc` clone on a system call's way out:** `threads::with_current_process` lends the running process (interrupts off) for a quick look; `take_signal` returns at once when nothing is pending, `stop_if_killed` when neither an exec's stop nor a kill is asked, and the futex key reads the pid through it. The slow paths, when a flag is set, are as before.
- **The I/O bitmap without its lock:** `Process::io_ports_any`, set (Release) when `ioports_enable` first grants a port; a switch to a process with none loads the empty bitmap, as before, without taking the lock.
- **Prefetch** (`arch::prefetch`, `prefetcht0` on x86, `prfm pldl1keep` on AArch64, nothing elsewhere; a hint that never faults): when the reschedule interrupt is taken (`interrupts::poked`), this CPU's policy record, its `HOT` line and the running thread's record - the choice reads them a few hundred nanoseconds later, after the EOI; at the switch, as soon as the next thread is known, its record, its process's lines that the switch and the way back read, and its stack from the saved stack pointer up (the switch frame - on x86 the vector registers' block - and 1 KiB above it, the system call's frames).

What was looked at and not changed: `clock::monotonic` (its u128 division measured ~4 ns on the host - not a cost); the policy's choice itself (sched-31's design); the FS base `wrmsr` (FSGSBASE would need the user-mode instructions enabled, an ABI choice; see what is left).

## Why no wake-up is lost, and what else could race

- **`HOT`, the padded arrays, `IrqClock`, the counts:** layout only. Each field is the same atomic with the same orderings and the same single writer as before; a counter summed over CPUs (`pokes()`, `spaces::kept()`/`forgot()`) is a statistic, read without ordering as the one global was.
- **`asked`:** only its own CPU sets it (`threads::with`, interrupts off), and `preempt_if_asked` reads and clears it with interrupts off - nothing can come between the load and the swap. A wake-up's request to this CPU is in its `reschedule` (SeqCst, the policy's), which this hint only shortcuts.
- **`AtomicCpuSet::take` reading first:** a bit set after the load that saw the word empty is left for the next take - exactly as a bit set just after a swap would be. Every caller already copes with that: the set is collected again after each change to a queue (`tell_idle_cpus`).
- **`TRIM_WANTED`:** a request set after the load is trimmed at the next system call's end, as one set after the swap was.
- **`reference` written only when it moved:** two CPUs may compute it at once; the value left is one of the values computed, as with two plain stores - "a moment late at worst", its documented contract. A host test now checks that it is kept when no fair thread is runnable (a mutation that dropped the store passed all 110 scheduler tests before it).
- **The single publish:** between `choose`'s take and the publish, this CPU holds its queue's lock; another CPU reading the published head sees the thread that was taken, looks for it under the lock, and finds it gone - the same case as before, a moment longer, never a queue that looks empty with a thread in it. When the thread that gave way is put back, `requeue` always `push`es, and `push` publishes. From idle (`from.idle`), there is no requeue, and the queue is published before `switch_to` - so the `offer` of the next waiting thread that follows sees it as it is.
- **The signal and kill fast paths:** the pending bits and the kill flag are set by the sender before it interrupts a thread running elsewhere; a bit not seen by the look is one set after it, and is taken at the next return - as one set after the old path's lock was let go would have been. With a flag seen, the old path runs whole.
- **`io_ports_any`:** set with Release after the bitmap changed, under its lock; a switch reading it set (Acquire) then takes the lock and copies the bitmap. A switch that read it clear just before a first grant loads the empty bitmap - the same as one that took the lock just before the grant. Exec makes a new process, whose flag starts clear with its empty bitmap. It is never cleared: a process that had ports takes the lock as before.
- **Prefetch** reads nothing a program could see and changes no state; a stale or unmapped address only wastes the hint.

## Measured after (without the probe)

`wakeparts-test.sh` (`trace -w`) and `schedbench-test.sh`, the ISO before (2778393) and after (this kernel), three rounds interleaved between 04:30 and 09:00, on a host shared all night with other sessions' boots and builds. Ranges over the three rounds' medians; ns unless said.

Onto **a busy CPU**, traced:

| step | before, 2 CPUs | after, 2 CPUs | before, 4 CPUs | after, 4 CPUs |
|---|---|---|---|---|
| → the interrupt taken there (the flight, the hypervisor's) | 10652-17573 | 13922-19520 | 11028-19343 | 15070-17162 |
| → its scheduler entered | 307-495 | 272-336 | 335-513 | 306-342 |
| → the woken thread chosen | 1685-3407 | 2050-5923 | 2582-7819 | 3855-5229 |
| → the switch | 611-1026 | 599-871 | 728-1097 | 785-837 |
| → back in its program | 1213-2758 | 1040-2702 | 1335-1980 | 1080-2712 |
| the whole wake | 21387-34779 | 24514-48474 | 20842-37898 | 26762-40568 |

`schedbench`'s split, untraced, µs (same CPU / another, busy / another, idle), each round in turn: before 25/92/130, 20/71/116, 7/20/45 on 2 CPUs and 21/70/110, 20/67/116, 7/17/40 on 4; after 13/45/95, 17/53/103, 22/66/123 on 2 and 8/23/74, 19/69/106, 18/55/113 on 4.

**Reading it.** The flight - the hypervisor's, which no change here touches - moved by up to 40% between neighbouring runs, and the after's first round ran through a host stall (its idle flight 191 µs against 37-75 µs in every other run; left in the ranges, which is why its upper ends are high). The before's third round fell in the quietest stretch of the night (its busy wake 17-20 µs untraced, half its other two rounds). With that noise, **the official measurement shows no change it can vouch for, either way**: the scheduler's entry and the switch are at or under the before's best in every round, the way back to the program lower in two rounds of three; the choice is not better, and on 4 CPUs worse in the rounds there are. The probe's quiet stretch (above) is the cleanest number this host gave: about 15% off our steps.

**The goal - halve ~2-2.5 µs - is not reached.** What remains after these changes is not cache misses that can be removed by layout: it is the choice's own reads of the other CPUs' queues (sched-31), the given-way thread's requeue and offer (~0.3 µs: it must be offered, or a waiting CPU idles), the FS base `wrmsr` and the FP state, the CR3 write without PCID (every switch flushes the TLB; the user half is reloaded on the way back), and the interrupt's own entry and exit (~0.4 µs) - each needing a design change, listed below.

Fairness and weights, from the same runs: `fair_cpu_ms` equal across four threads on 1, 2 and 4 CPUs in every round (e.g. after: 988 988 989 989 on 2 CPUs); `nice_cpu_ms` nice 10 at ~10% of nice 0 (186-190 against 1763-1766), as before; K100's group weights are checked by the host tests (unchanged, all pass).

## Bugs

None in the kernel change, found by the tests or the boots. In the method, two, both in the throw-away probe, found before any number was used:
1. **Garbage medians** (u32::MAX steps, 35,000 lines a boot): a chain abandoned midway cleared only its first two stamps, and a chain's end did not clear its own - so every later system call's end recorded a "sample" with stale stamps. Fixed by clearing every stamp, stamping forward only (a point earlier than the last one taken ends the chain), and counting a chain only if it passed the choice, the switch and the CR3 write.
2. **The probe in the scheduler** (`sched.rs`, in the `kernel64` library) could not call the binary crate's probe: a hook (a function pointer in an atomic) set by the probe's first use.

And one gap in the tests, found by a hand mutation: dropping `reference`'s store entirely (the place a thread started with no fair thread runnable begins at) passed all 110 scheduler tests. A test for it was added (below); the mutation now fails it.

## Tests

- **Host:** the kernel's 780 tests pass (3 ignored) (`cargo test --lib --target x86_64-unknown-linux-gnu`). New:
  - `smp::padded_values_are_on_lines_of_their_own`, and in `smp::cpu_sets` a take of each word of a set (`take` reads first);
  - `irqtime::each_cpus_clock_is_on_lines_of_its_own`, `perf::governor::each_cpus_row_is_on_lines_of_its_own`;
  - `sched::a_thread_started_when_none_is_runnable_starts_where_the_last_left_off`.
- **Hand mutations**, each caught: `Padded`'s alignment removed (1 test fails); `IrqClock`'s (1); the governor row's (1); `take` swapping only empty words (1); `reference` never stored (1, the new test; 0 of 110 before it); `reference` stored only when unchanged (1); the single publish left out (many of the scheduler's tests).
- **Builds:** x86_64, AArch64, RISC-V and LoongArch kernels with no warning.
- **Boots**, one at a time under the test lock, on the committed kernel: `thread64-test`, `smp64-test`, `aarch64-thread-test`, `aarch64-wakeparts-test`, `schedbench64-test` passed; `boot64-test` passed on its third run. The first failed one check, `no output matching "^dev started"` - the line came out as `dev started[dev] ready: ...`, the dev service's log line joined to it on the serial port, as k252-wake-1's first run and journals 1163 and 1165 met (not this branch's). The second failed `four programs did not run at once: took 4.04 s; the 4 CPUs worked for 4.12 s` - its log shows three of the four `cprimes` copies done before the test typed `time wait` (the host was at load 9-12), so the wait timed the last one alone: a known case of check-boot.sh's ratio under KVM, where each copy takes about a second (the first run, same kernel, gave 9.18 s against 24.41 s). The third passed whole. Besides these, 9 probe boots (3 builds × 3 rounds, each 3 `schedbench split` runs on 2 CPUs) and 12 official runs (2 ISOs × 3 rounds × `wakeparts-test.sh` and `schedbench-test.sh`), all with the full self-tests, all passed.

## What is left for K252

- **Our steps on a busy wake, still ~2-2.5 µs untraced** against a Linux guest's 1.1-1.3 µs. What is left needs design changes, in order of size as the probe saw them:
  - the choice (0.4-0.7 µs with its lock and charge): sched-31's cheaper summary of the other queues;
  - the given-way thread queued again and offered (~0.3 µs): an offer that looks only when some CPU idles (a summary of idle CPUs);
  - the FS base `wrmsr` with the FP state (~0.2 µs): FSGSBASE (`wrfsbase`), which also lets programs set their own - an ABI decision;
  - the CR3 write (~0.1-0.15 µs, then the TLB refilled on the way back): PCID, which QEMU's default CPU model does not offer; on a CPU that has it the kernel tags already (`mmu::tags_on`);
  - the interrupt's entry and exit (~0.4 µs): the hypervisor's share of it is the APIC's; posted interrupts on a real host.
- **A quiet host to measure on**: this host's load moved every number by more than the changes did. The real PC (K1-K4) or a night with no other boots is where the next step should be measured.

## Testing note

- Host: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu` (780 pass).
- Boots: `schedbench64-test`, `thread64-test`, `smp64-test`, `boot64-test`, `aarch64-thread-test`, `aarch64-wakeparts-test` - nothing visible changes; the wake numbers in `schedbench64-test`'s and `wakeparts64-test`'s tables are the ones to compare.
- To compare two kernels, build each ISO and run `kernel/kernel64/scripts/wakeparts-test.sh ISO DISK OUT build/c/schedbench` and `schedbench-test.sh` on them in turn, three rounds or more, under the test lock, and only when nothing else runs: a single run is not evidence on a shared host.
