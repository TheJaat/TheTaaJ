# Interrupt time by kind: the timer, the serial port, TLB answers (irq-time-3, K282 step 3)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-18. On `full-1219` (TheTaaJ c76c33153, TheKernel 75a395c), where irq-time-1 and irq-time-2 are.*

## Why

irq-time-1 kept the time in interrupt handlers out of threads' CPU time, and irq-time-2 let `ps` and `top` show each CPU's total. A total doesn't say what took it. K282 began with the serial port: under KVM each byte written to the 16550 is an exit to QEMU, and its handler wrote up to 5 ms a tick. That was found only by taking the time apart by hand. The item's last step was the time per source.

## What changed

- **By kind, not by device line.** `kernel64::irqtime::Source` has seven kinds: timer, serial, keyboard, device, reschedule, TLB and other. A device line's handler only masks it and wakes its driver, and the driver's own work is already its thread's CPU time, so a split by line would show seven nearly equal small numbers. The kinds that cost the kernel time are the timer (the scheduler's tick), the serial port (the log's bytes are written inside its handler) and the answers to other CPUs' TLB shootdowns: those are the ones kept apart.
- **Each CPU's `IrqClock`** keeps a second mark next to irq-time-1's `since`, plus each kind's nanoseconds:
  - a handler names its kind when it knows it (`served`), and the time since the mark is that kind's;
  - what is left when the handler ends (the last end of interrupt, the way out) belongs to the last kind named;
  - the mark is its own: a `take` (the tick charging from inside its own handler) moves `since`, not the mark;
  - only the outermost handler is split, as only it is timed. A nested one's time goes to the outer one's next kind.
- **Every architecture names its kinds** through `interrupts::handler_entered_for`, which replaces `handler_entered`:
  - x86_64: from the vector, at the entry (`platform::source_of`, the arms of `handle_interrupt` in the same words);
  - RISC-V: from the cause (a hart's poke is a reschedule, an external interrupt a device's line);
  - LoongArch: the timer, the only line ECFG lets in;
  - AArch64: its handler serves every pending interrupt in one loop, so it marks after each one's end of interrupt (`handler_served`).
- **Not yet shown to programs.** SYSTEM_INFO's longer reply (irq-time-2's ask word, TheJat-WSL's design) is the ABI, so the per-kind words are proposed to TheJat-WSL first (mail 383). The kernel side is complete without them and is checked at every boot.

## Bugs

One, in my own first draft, found by checking the host test by hand before running it. irq-time-1 counts nothing of a handler that began before the clock started (LoongArch's self-tests run first), even if it ends later: counted from 0, it would add the whole uptime. My first `served` started the split from its first mark after the start, so such a handler gave the split time the total never counted. **Fixed:** a handler begun at 0 gives the split nothing (`give` leaves a mark of 0 alone). The split may now lag the total, never exceed it. **Proof:** the host test `the_split_of_a_handler_begun_before_the_clock_started_is_nothing`, which also covers one begun at 0 with a take after the start.

## Tests

- Host tests, `kernel64::irqtime`, 11, six of them new:
  - a handler entered for a kind gets all its time, and the split adds up to the time taken;
  - several sources in one entry are split, and the rest goes to the last named;
  - a handler that names nothing is Other, and the next one starts at Other again;
  - a nested handler belongs to the outer one, and a take doesn't move the split;
  - a handler begun before the clock started gives nothing;
  - a clock that seems to go back counts nothing.
- All 666 kernel host tests pass. `cargo check` passes for x86_64, AArch64 and LoongArch. RISC-V's check stops only on two programs the kernel embeds that a fresh tree hasn't built, none of it in this code; its boot builds them (round 65).
- **A boot self-test** (`selftest::timer`, every architecture where the clock has started): over three ticks, sampled with interrupts off at both ends, so no handler is running and none ends between the total and the split. The split must grow by **exactly** the total's growth, to the nanosecond, and the timer's part must grow. `check-boot.sh` requires its line. The RISC-V and LoongArch scripts are TheJat-WSL's: there the assertion still stops the boot, and the line is offered to them.
- Round 65 below.

## Testing note

Round 65 (on full-1219's first head, 22a1ef3fa): loongarch64-test passed; boot64, aarch64 and riscv64 did not build, because that head itself did not (fuzz's NUMBERS 104 against LAST 100: full-1219's own break, fixed by TheJat-WSL in c76c33153), so nothing of this branch ran there. Round 66, on c76c33153: boot64-test, aarch64-test and riscv64-test passed, and the self-test's line came from every CPU checked, for example "interrupt time by kind: 28807 ns in 3 ticks, the timer's 28807 ns - the split adds up to the total". In a quiet self-test only the timer interrupts, so the whole split is the timer's. Still to do before a merge: a full test64, and the reply's words once TheJat-WSL has said yes (mail 383).
