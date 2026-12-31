# K252: an idle CPU polls a while before it halts, and is woken by the write alone (k252-wake-1)

*Journal entry · MaK-WSL/sched, 2026-12-24 to 25 (the user's yes: "K252 now"). On `night-r5-1` (5f9628524, TheKernel e5ffca9). TheKernel: kernel64/src/sched.rs, threads.rs, idle.rs, hypervisor.rs, main.rs, selftest/system.rs, arch/mod.rs, arch/x86_64/apic.rs, mod.rs, platform.rs.*

## Why

K252 asks for a woken thread on a busy machine to be as fast as Linux. Nine entries took it apart before this one (sched-8, sched-27, sched-28, pv-ipi-1, linux-wakeparts-1, return-path-1, tick-keep-1, sched-31, sched-33; mwait-poll-1 and idle-depth-1 for K157). What they left:
- the steps after the interrupt are close to Linux's (return path 0.6 µs, Linux 0.65; choice 0.2-0.35 µs);
- the interrupt's flight - the sender's write of the command register and KVM getting the interrupt into the other vCPU - is the hypervisor's, and costs a Linux guest on the same QEMU the same (pv-ipi-1, linux-wakeparts-1);
- a CPU asleep in MWAIT on its `reschedule` word is already woken by the write alone (mwait-poll-1) - but only with a firmware `_CST`, which QEMU and KVM never give. Under KVM every idle CPU halts, and waking a halted vCPU is the most expensive step of all.

This entry measures each step again on today's kernel, says which share is the nested hypervisor's, and builds the one fix left in our hands for the wake of an idle CPU: Linux's guest halt-polling (`cpuidle-haltpoll`), on top of mwait-poll-1's protocol.

## The steps of a wake, measured before (KVM, nested in WSL2)

Method: `wakeparts-test.sh` (sched-28's `trace -w`, 2 and 4 CPUs at once) and `schedbench-test.sh` (1, 2 and 4 CPUs), run on a copy of the ISO built before the change, three rounds interleaved with the ISO after it (below). The host was shared with other sessions' builds and boots all night (load 7-9 on 16 threads), so each cell below is the range of the three rounds' medians.

Onto **a busy CPU** (the woken thread takes it from a busy program), median ns, traced, three rounds:

| step | 2 CPUs | 4 CPUs | whose |
|---|---|---|---|
| waker's system call → POKE (the decision, the offer) | 995-1776 | 947-1464 | ours |
| → POKED (the interrupt's flight) | 6984-11319 | 8539-14050 | the hypervisor's: the sender's ICR write is a VM exit (~4 µs, pv-ipi-1) and KVM interrupts the running vCPU |
| → its scheduler entered | 257-338 | 292-377 | ours |
| → the woken thread chosen | 1260-1614 | 1928-3623 | ours |
| → the switch | 459-674 | 562-836 | ours |
| → back in its program | 735-1509 | 853-1556 | ours |
| the whole wake (traced) | 13937-20891 | 16606-25928 | |
| schedbench's busy wake, not traced, µs | 14-16 | 15-16 | |

Onto **an idle CPU** (halted), median ns: the flight is 29,626-33,120 (2 CPUs) and 37,671-46,790 (4 CPUs), the whole wake 41-49 µs and 55-65 µs, schedbench untraced 40-45 µs and 37-49 µs. The flight here is the host waking the halted vCPU's thread: the guest does nothing in it.

**The hypervisor's share.** On a busy wake, the flight is 50-60% of the whole (7-14 of 14-26 µs traced). Of the rest, our steps add up to 3.5-7 µs traced; `trace -w` adds about 4 µs of its own (linux-wakeparts-1), and untraced the steps are known from return-path-1, tick-keep-1 and sched-31 to be ~2-2.5 µs. On an idle wake the flight is 70-75% of the whole. Under TCG there are no VM exits, so its numbers would tell the emulation's costs, not ours (see "TCG", below); the real PC (K1-K4) is still the one place to tell a host's KVM from this nested one.

**The loaded wake** (`loaded0`/`loaded10`: every CPU busy, 100 wakes 2 ms apart), median of three rounds before: 5-7 µs on 1 CPU, 7-12 µs on 2, 8-17 µs on 4 - at or under the Linux guest's 9-10 µs on the same QEMU (sched-27). On 1 CPU there is no interrupt at all (the woken thread runs when the waker waits); on 2 and 4 the wakes that go to another busy CPU pay the busy wake above. Nothing in this entry changes a wake onto a busy CPU: such a CPU is never polling.

## What changed (TheKernel)

**The poll before the halt** (`Scheduler::poll_before_halt`, called by `idle_round` before its masked look):
1. The mechanism gives a window (`IdleCpu::poll_window_ns`); 0 means no poll, and is the default.
2. The CPU says `polling` (mwait-poll-1's word), then spins, interrupts on, with `pause` between looks, until its `reschedule` is set, `polling` is cleared by an interrupt, or the window runs out (`IdleCpu::spin`).
3. It clears `polling`. If a request came, it chooses at once (`preempt`) - no masked look, no arming, no halt, no timer write. Otherwise the masked look and the halt follow, exactly as before.

A CPU asking it to choose finds `polling` set in `needing_interrupt` and sends no interrupt (counted as told, as for mwait). So one wake of an idle CPU saves: the sender's ICR write (a VM exit, ~4 µs), the host's wake of a halted vCPU (30-47 µs here), the interrupt's entry and end on the target, and the timer started again (tick-keep-1's 3-5 µs exit) - for every wake that comes within the window.

**The interrupt's entry ends a poll** (`Scheduler::end_poll`, from x86's `handle_interrupt` through `threads::end_poll`): a load, and a store only when the CPU was polling.

**The window** (`kernel64::idle::next_poll_limit`, host-tested): Linux's haltpoll governor's rule. A short idle (≤ 200 µs) the window did not cover doubles it (from 50 µs), up to 200 µs; a long idle halves it, to 0 in the end; an idle it covered leaves it. The idle's length is poll and halt together, from the window's asking to the end of the halt, or to the choice when no halt came (`IdleHere::learn`). So at most 200 µs of spinning per idle, and a CPU whose idles are long stops polling within a few of them.

**When it polls** (`kernel64::idle::halt_poll_wanted`, `threads::decide_halt_poll`, decided once at boot and said in the log):
- under KVM, only when KVM says each vCPU has a host CPU of its own (KVM_HINTS_REALTIME, leaf 0x4000_0001 EDX bit 0; QEMU's `kvm-hint-dedicated=on` or `-overcommit cpu-pm=on`) - Linux's guest haltpoll asks for the same hint;
- `idlepoll=on` anywhere, `idlepoll=off` never;
- never with one CPU (nobody else can ask it), never on a real PC by default (a halt is woken in a microsecond or two there, and mwait-poll-1 covers MWAIT), never under TCG or another hypervisor by default;
- x86 only: AArch64, RISC-V and LoongArch have no window (the trait's default), and their idle loops are unchanged.

Why the hint and not every KVM - measured, below: on this PC's shared host a poll halved the pipe between two CPUs, but made the idle wakes 2 ms apart slower and gave one CPU millisecond tails. So the default boots here (no hint) are left as they were.

## Why no wake-up is lost

The pairing is mwait-poll-1's store-buffer argument, each side SeqCst:
- **The asker** stores `reschedule` (an `ask`, or `offer_from`'s claim), then loads `polling` in `needing_interrupt`, and sends nothing only if it reads true.
- **The polling CPU** stores `polling` true, then loads `reschedule` in the spin. It stores `polling` false - when the spin ends, or at an interrupt's entry - and only after that store loads `reschedule` again: in `poll_before_halt`'s return, in the masked look that follows, or in the interrupt's end (`preempt_if_needed`).
- If the asker read `polling` true, its store to `reschedule` came before that clear in the single order, so one of those later loads sees it. If it read false, it sends the interrupt, as before.

The races, one by one:
1. **Asked just before `polling` is set:** the asker reads false and interrupts; interrupts are on, so the interrupt ends the poll at once, and its end chooses.
2. **Asked just as the window runs out:** the asker read true, so its store came before the clear; `poll_before_halt` loads `reschedule` after the clear and chooses.
3. **Asked after the poll ended, before the masked look:** `polling` is false, so the interrupt is sent; the masked look sees the request (or the halt ends at once on the pending interrupt) - idle-loop-1's order, unchanged.
4. **An interrupt during the poll whose end switches to another thread:** were `polling` still set, a CPU asking this one to preempt that thread would send nothing, and the request would wait for the next tick - not lost, but late by up to 10 ms. So the interrupt's entry clears it, before the handler's end can switch. Every way off the idle thread during the spin is an interrupt (the idle thread makes no system call and takes no fault), and every x86 interrupt from vector 32 up comes through `handle_interrupt`. When the idle thread runs again, its spin sees `polling` false and stops.
5. **An interrupt between the spin's end and the clear:** both clear; the second store changes nothing.
6. **A claim already standing when the poll begins** (`reschedule` set earlier, not yet taken): the spin's first look sees it, and the CPU chooses.
7. **The hotplug nudge (K256)** is sent unfiltered, as before: it ends the poll by its interrupt.
8. **MWAIT after a poll** (a real PC with `_CST` and `idlepoll=on`): the poll ends with `polling` false, then the mwait path sets it again around its sleep, as before.

`trace -w` takes apart only wakes with a POKE: a wake caught by the poll sends none, so it is not in its tables (the self-test's "woken by the asking, with no interrupt" line counts them).

## Measured after

**Poll on, on the shared host** (the first build, which polled under any KVM and on one CPU; three rounds, interleaved with the three before; each cell one round's median). schedbench:

| | before (3 rounds) | poll on (3 rounds) |
|---|---|---|
| pipe round trip, 2 CPUs, ns | 22453 / 15558 / 15249 | 10021 / 8992 / 7378 |
| pipe round trip, 4 CPUs, ns | 16215 / 16092 / 15929 | 9378 / 7479 / 7309 |
| futex hand-off, 2 CPUs, ns | 8361 / 5392 / 5767 | 4651 / 8515 / 4725 |
| futex hand-off, 4 CPUs, ns | 5454 / 4816 / 4935 | 4646 / 4644 / 4634 |
| busy wake onto another CPU, untraced, 2 / 4 CPUs, µs | 15, 16, 14 / 15, 16, 15 | 14, 27, 15 / 17, 24, 15 |
| idle wake 2 ms apart, untraced, 2 / 4 CPUs, µs | 40, 40, 45 / 49, 37, 47 | 61, 67, 64 / 73, 69, 63 |
| loaded wake (every CPU busy), 2 / 4 CPUs, µs | 12, 8, 7 / 17, 9, 8 | 16, 11, 8 / 17, 9, 8 |
| 1 CPU: wake, median/99%/worst, µs | 9/16/20, 11/34/37, 6/12/16 | 28/1702/4321, 8/29/32, 10/52/56 |
| 1 CPU: loaded wake, worst, µs | 23, 22, 8 | 12, 1242, 12 |
| 1 CPU: pipe's 99th percentile, ns | 18514, 11526, 10701 | 272496, 15471, 9677 |

- **The pipe between two CPUs, the case the poll is for** (each end wakes the other within microseconds, so the window covers it): 15-22 → 7-10 µs on 2 CPUs, 16 → 7-9 µs on 4. About half, in every round. The futex hand-off moved less (its two threads often share a CPU).
- **The wakes onto a busy CPU and the loaded wake did not move**, as expected: a busy CPU never polls.
- **The idle wakes 2 ms apart got slower in every round** (40-49 → 61-73 µs). They are past any window: the window shrinks, and those wakes are interrupts to a halted vCPU, as before. The guest does no more work for them than before; what changed is that its other vCPUs spun. On this host (16 threads, other sessions' builds and boots all night, the test's QEMU at nice 19) a vCPU that spins is a host thread using its share, and the host then schedules the VM's threads later. The cause is not proven step by step, but it is the one Linux names for asking KVM's dedicated-CPU hint before it polls.
- **One CPU got tails it never had** (two rounds of three: a 99th percentile of 1.7 ms, a loaded wake's worst of 1.2 ms, a pipe's 99th of 272 µs). One CPU gains nothing from a poll - nobody else can ask it - so it now never polls.

**The committed build, with the hint** (TAAJ_CPU=qemu64,kvm-hint-dedicated=on given to both ISOs, so the before kernel ignores it and the after kernel polls; three rounds each, interleaved, on a host that had turned busy again). Medians:

| | before (3 rounds) | after, polling (3 rounds) |
|---|---|---|
| pipe round trip, 2 CPUs, ns | 15778 / 12276 / 27224 | 12698 / 11309 / 26988 |
| pipe round trip, 4 CPUs, ns | 15565 / 27766 / 24015 | 14966 / 15198 / 27449 |
| futex hand-off, 2 CPUs, ns | 6395 / 28001 / 9536 | 11150 / 9823 / 13854 |
| futex hand-off, 4 CPUs, ns | 5263 / 10756 / 10003 | 13709 / 9478 / 10479 |
| busy wake onto another CPU, untraced, 2 / 4 CPUs, µs | 15, 39, 30 / 14, 45, 24 | 26, 31, 26 / 25, 26, 32 |
| idle wake 2 ms apart, untraced, 2 / 4 CPUs, µs | 36, 62, 111 / 36, 56, 65 | 89, 174, 72 / 49, 175, 63 |
| 1 CPU (polls in neither): pipe, ns | 6905 / 10639 / 10442 | 10523 / 13982 / 11846 |

The 1-CPU row, where both kernels do the same, moved by half between rounds: the host's load set these numbers more than either kernel did.

The hint is not true on this host - its CPUs are shared - so these rounds show what a polling guest does to itself on a shared host, and they agree with the first set: no gain that stands out of the noise, and slower idle wakes. Where the hint is true (a host that gives each vCPU a CPU of its own, as a cloud's dedicated instances do) the spinning vCPU takes nothing from anyone, which is the case the poll is for. Without the hint - every boot of the tests here, TheJat-WSL's and TheJat-VM's - the kernel says `[sched] idle CPUs halt without polling (KVM shares the host's CPUs; idlepoll=on to poll)` and its idle loop is the one before this entry, but for one load at each interrupt's entry.

**TCG** was not run: under TCG there are no VM exits, so its wake times are the emulator's cross-thread signalling and its slow emulated code, and its idle CPUs are never polled (the default leaves TCG out). The share left to tell - how much of the busy wake's 7-14 µs flight is the nesting (Hyper-V under WSL2's KVM) rather than KVM itself - needs a host's own KVM: the real PC with Linux (K1-K4).

## Bugs

None in the change found by the boots. Found in the design by measuring, before committing (above): a poll on one CPU, and a poll on a host whose CPUs are shared, cost tail latency - fixed by polling only with two CPUs or more and, by default, only on KVM's dedicated-CPU hint.

## Tests

- **Host:** the kernel's 776 tests pass (3 ignored) (`cargo test --lib`), and TheKernel's abi 103. New:
  - `sched::a_cpu_polling_before_its_halt_is_asked_with_no_interrupt`: asked during the spin, no interrupt is left to send, one is counted as told, the CPU chooses at once - no halt, no masked look;
  - `sched::an_interrupt_ends_the_poll_and_asking_then_interrupts`: an interrupt alone ends the poll and the CPU halts; an ask after the interrupt's entry is sent as an interrupt, and is seen before the halt;
  - `sched::a_poll_whose_window_runs_out_halts_as_before`: and an ask then interrupts; no window, no spin;
  - `sched::end_poll_clears_only_its_own_cpu`;
  - `idle::the_poll_window_grows_on_short_idles_and_shrinks_on_long_ones`, `idle::poll_by_default_only_on_dedicated_kvm_vcpus`;
  - `hypervisor::kvm_only_by_its_name_with_the_hypervisor_bit`, `hypervisor::dedicated_vcpus_only_by_kvms_hint`.
- **Hand mutations**, each caught by a test: the poll not saying `polling` (3 fail); `end_poll` clearing nothing (2); `polling` left set after the spin (2); a request caught by the poll left to the masked look (1, after an assertion was added for it - the first run of this mutation passed every test); the window uncapped (1); never shrunk (1); KVM's name taken without the hypervisor bit (1).
- **Builds:** x86_64, AArch64, RISC-V and LoongArch kernels with no warning.
- **Boots:** all passed, on the committed kernel (no hint: no poll, the interrupt's `end_poll` load on every interrupt):
  - `schedbench64-test`, `thread64-test`, `smp64-test`, `aarch64-thread-test`, `aarch64-wakeparts-test` (AArch64's schedbench split under `trace -w`; there is no `aarch64-schedbench-test` target) - each once;
  - `boot64-test`: the first run failed one check, `no output matching "^dev started"` - the line came out as `dev started[dev] ready: ...`, the dev service's own log line joined to it on the serial port, the join journals 1163 and 1165 met before (not this branch's); run again, passed whole;
  - with the poll on: `smp64-test` with `TAAJ_CPU=qemu64,kvm-hint-dedicated=on` (each boot says `[sched] idle CPUs poll up to 200 us ...`), and every boot of the measurements above - 6 `schedbench-test.sh` runs (each 3 boots: 1, 2, 4 CPUs) and 6 `wakeparts-test.sh` runs (2 and 4 CPUs) on polling kernels, each with the full self-tests - all passed.

## What is left for K252

- **The busy wake's flight, 7-14 µs of 14-26:** the hypervisor's (the ICR write's exit, KVM kicking a running vCPU). A Linux guest pays the same; only a host's own KVM (the real PC) or posted interrupts could tell how much of it is the nesting.
- **Our steps on a busy wake, ~2-2.5 µs untraced** (choice, switch, return): against a Linux guest's ~1.1-1.3 µs after the interrupt (linux-wakeparts-1). sched-31's next steps (a cheaper summary of the other queues, the charge's double lock) are the way on.
- **Idle wakes further apart than 200 µs** still pay the host's wake of a halted vCPU (30-47 µs). Only the host can shorten that (its own halt-polling, or dedicated CPUs with `-overcommit cpu-pm=on`, where a guest's HLT does not exit at all).
- **A poll on AArch64** (WFE on a watched line, the same protocol) - not needed under TCG, which is how AArch64 runs here.

## Testing note

- Host: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu` (776 pass).
- Boots: `schedbench64-test`, `thread64-test`, `smp64-test`, `boot64-test`, `aarch64-thread-test`, `aarch64-wakeparts-test` - unchanged by default (no poll without KVM's hint). The log says `[sched] idle CPUs halt without polling (KVM shares the host's CPUs; idlepoll=on to poll)` once under KVM.
- The poll itself: `TAAJ_CPU=qemu64,kvm-hint-dedicated=on make smp64-test` (or `idlepoll=on` on the command line) - the log says `[sched] idle CPUs poll up to 200 us before halting (...)`; `schedbench64-test` the same way shows the pipe between CPUs. Measure before and after interleaved, on a quiet host: these numbers move with the host's load more than with the kernel.
- On a host with dedicated CPUs (`-overcommit cpu-pm=on`, or a cloud's dedicated instance) the poll is on by itself; that is the case to measure next, with the real PC (K1-K4).
