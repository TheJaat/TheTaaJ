# A switch that pokes nobody reads nothing more (sched-32: K254)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-17 to 18 (picked after the night list was done). On `sched-31` (2d17ffba, TheKernel c8110d2).*

## Why

sched-31 took a switch apart with TSC stamps. After the choice, `tell_idle_cpus` (S3-S4) was 192 cycles on 1 CPU, 256 on 2 and 320 on 4, at every switch. Nearly always it pokes nobody.

## Measured

The same throw-away stamps (TheKernel 8e08a27), on sched-31's kernel (21610c0, never pushed). `schedbench64-test`, two boots of each kernel taken in turn, medians of the program-to-program lines (64-cycle buckets).

**First guess, not kept.** The scheduler's pokes are one `AtomicCpuSet`, four words swapped to 0 at every switch on every CPU, so each switch wrote a line every CPU writes. Reading each word first and swapping only a word with something in it (6d99943, never pushed):

| S3-S4 (cycles) | 1 CPU | 2 CPUs | 4 CPUs |
|---|---|---|---|
| before | 192 | 192 | 256 |
| words read first | 192 | 192 | 224 |

The same on 1 CPU, where there is no other CPU to take the line, so the swaps were not the cost.

**The cost.** Between the two stamps there is only `take_pokes().without(cpu).difference(&HOTPLUG.off())`. `HOTPLUG.off()` (K256) reads every CPU's hotplug state, all `MAX_CPUS` = 256 of them, each a SeqCst load, to build the set of CPUs switched off. It does that at every switch, before knowing whether anyone is to be poked. The same walk is in `to_ask`, at every TLB shootdown. And `CpuSet::iter`, and the PC's `poke` and `send_tlb_flush`, walk all 256 numbers to find the one or two in a set.

**With this change** (the stamps on sched-32's kernel, c1d208e, never pushed), the same two boots each:

| cycles (median) | 1 CPU | 2 CPUs | 4 CPUs |
|---|---|---|---|
| S3-S4 (`tell_idle_cpus`) before | 192 | 256 | 256 |
| S3-S4 after | 64 | 64 | 64 |
| S2-S3 (the choice) before | 512 | 896 | 1024 |
| S2-S3 after | 512 | 704 | 928 |

64 is the lowest bucket above nothing (64-127 cycles, the stamps' own cost included). So 130-190 cycles a switch are gone: 45-65 ns at the 2.9 cycles a nanosecond of `TAAJ_CPU=host`.

**schedbench's yield** (a switch from one program thread to another), without the stamps:

| yield | 1 CPU | 2 CPUs | 4 CPUs |
|---|---|---|---|
| sched-31, round 16 | 857 ns | 426 ns | 424 ns |
| sched-31, round 22 | 860 ns | 411 ns | 404 ns |
| sched-32 | 798 ns | 332 ns | 341 ns |

60-90 ns less on each, in line with the stamps. One boot of sched-32 against two of sched-31, so the exact size of the gain is within the run-to-run spread. Linux is 84-106 ns (2026-12-09), so the gap is now about 3-4 times on 2 and 4 CPUs.

## What changed (TheKernel)

- **`tell_idle_cpus` returns when nobody is to be poked** (`threads.rs`), before anything else is read.
- **`Cpus::answering(candidates)`** (`hotplug.rs`): the candidates less those switched off, reading only the candidates' own states. `tell_idle_cpus` and `to_ask` use it. `off()` stays, and the tests use it as the reference `answering` is checked against. RISC-V's `Harts::off` (`tlb.rs`) is its own: no hart goes offline there yet, so it is empty.
- **`CpuSet::iter` walks set bits** (`smp.rs`): word by word, `trailing_zeros` and clear the lowest bit. A set of one CPU is a few steps.
- **The PC's `poke` and `send_tlb_flush`** (`arch/x86_64/smp.rs`) walk the set's CPUs, not every APIC id.

## Bugs

None found by review or by the tests below.

## Tests

- A host test, `only_the_ones_switched_off_are_left_out`: CPUs 3, 64 and 200 switched off and 5 idling (it answers). For candidates across all four words, `answering` equals the candidates less `off()`, and lists `[0, 5, 63, 65, 255]`. An empty set gives an empty one, and `to_ask` is `answering` less the asking CPU.
- `CpuSet::iter`'s existing test (CPUs 0, 63, 64, 130, 255) holds the new walk to the old one's order.
- The kernel's 659 host tests pass. The x86_64, AArch64 (both targets), RISC-V and LoongArch kernels check clean.

## What is still missing

- `off()` is still a 256-load walk; only the tests call it now.
- The rest of the choice: sched-31's list (other CPUs' published keys, the charge's double lock).

## The goals

| Goal | Kept, and how |
|---|---|
| The microkernel's line | Nothing new in the kernel: the same work, only less of it |
| Correctness | The same CPUs poked and asked: `answering` is the candidates less `off()`, tested across all four words. A CPU switched off between the look and the send was possible before too, and is answered by K256's own protocol (it masks first) |
| Security | Nothing changes in who may run where |
| Speed | 130-190 cycles less per switch (S3-S4: 192-256 to 64); yield 60-90 ns less on 1, 2 and 4 CPUs |

## Testing note

- Boots: `smp64-test` and `thread64-test` (TLB shootdowns across CPUs), `schedbench64-test`, `aarch64-test` (its K256 self-test takes the last CPU offline through PSCI and back, so `answering` leaves a switched-off CPU out) and `aarch64-thread-test`.
- `cargo test --lib` in `kernel/kernel64`: `hotplug::tests::only_the_ones_switched_off_are_left_out` and `smp`'s iter test.

Boots, on this machine under the test lock, at TheKernel d47b827: `smp64-test` passed in 37 s, `thread64-test` 48 s, `schedbench64-test` 97 s, `aarch64-test` 132 s (its K256 CPU offline and back included) and `aarch64-thread-test` 40 s.
