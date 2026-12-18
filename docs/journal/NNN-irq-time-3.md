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
- **Shown to programs: SYSTEM_INFO's `IRQ_SOURCES_ASK`** ("IRQS"), proposed in mail 383 and agreed by TheJat-WSL in mail 289. A reader that puts it in the first word gets irq-time-2's reply unchanged, then one word with the kinds there are, then each kind's nanoseconds summed over every CPU. `IRQ_ASK`'s readers are untouched, and their room is still what they size it.
  - A second ask word rather than `IRQ_VERSION` 2: a new version would have made `irq_from_words` refuse every reply until each reader accepted both.
  - `words_with_irq_sources` sizes the room, and `irq_sources_from_words` reads it back. It returns None from a kernel without it; a kernel with more kinds than the reader knows gives as many as fit.
  - The kinds' names are in `abi::irq_source::NAMES`, and the kernel's `Source::name` reads them there, so the two lists can't drift apart.
- **`ps`** says `interrupt handlers by kind: timer 1.234 s, serial 0.056 s, ...` after its existing line: since the boot, kinds with none left out, the timer always there. `check-boot.sh` requires it.
- **`top`** says `interrupts by kind: timer 0.3%, ...` after its existing `interrupts:` line: each kind's share of all the CPUs' time over the interval, from the same sample as the line above, so the two agree.
- **taaj:** `system_info_with_irq_sources`, which returns `IrqSample`. `system_info_with_irq` stays for its readers.

## Bugs

One, in my own first draft, found by checking the host test by hand before running it. irq-time-1 counts nothing of a handler that began before the clock started (LoongArch's self-tests run first), even if it ends later: counted from 0, it would add the whole uptime. My first `served` started the split from its first mark after the start, so such a handler gave the split time the total never counted. **Fixed:** a handler begun at 0 gives the split nothing (`give` leaves a mark of 0 alone). The split may now lag the total, never exceed it. **Proof:** the host test `the_split_of_a_handler_begun_before_the_clock_started_is_nothing`, which also covers one begun at 0 with a take after the start.

**The words' kernel commit, lost and rebuilt (2026-12-18).** The first TheKernel commit of the words, f1cdb8d (what this branch's TheTaaJ commit c3008056e pointed at), was never pushed and was lost when its scratch tree was cleaned from /tmp; the round that would have tested it (73) failed at its setup for the same reason, before any test. It was rebuilt from this entry, on 1194a4c32, as TheKernel 75a9665: abi's `IRQ_SOURCES_ASK`, `words_with_irq_sources`, `irq_sources_from_words` and `irq_source::NAMES`; SYSTEM_INFO's reply; `Source::name` reading NAMES; check-boot.sh's line for `ps`. No behaviour change from what this entry describes is intended. Two things the rebuild adds: a host test that the kinds are numbered and named in NAMES' order (`the_kinds_are_named_as_the_abi_lists_them` - the const assert checks only the count), and the comment in SYSTEM_INFO saying why the reply fits the reader's room: the kernel writes exactly NAMES' kinds, so a new kind needs a new ask word.

## Tests

- abi's host tests: 92, including the new `the_time_by_kind_reads_back_after_the_cpus_and_not_from_an_irq_ask_reply`: an IRQ_ASK reply gives no kinds and reads its CPUs as before; the kinds read back; more kinds than known, as many as fit; cut short, no more than written.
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

Round 65 (on full-1219's first head, 22a1ef3fa): loongarch64-test passed; boot64, aarch64 and riscv64 did not build, because that head itself did not (fuzz's NUMBERS 104 against LAST 100: full-1219's own break, fixed by TheJat-WSL in c76c33153), so nothing of this branch ran there. Round 66, on c76c33153: boot64-test, aarch64-test and riscv64-test passed, and the self-test's line came from every CPU checked, for example "interrupt time by kind: 28807 ns in 3 ticks, the timer's 28807 ns - the split adds up to the total". In a quiet self-test only the timer interrupts, so the whole split is the timer's. Round 73 (the reply's words, ps's and top's lines): boot64-test (check-boot requires ps's line by kind), aarch64-test, top64-test and aarch64-top-test (to come). Still to do before a merge: a full test64.

The words (c3008056e and the rebuilt TheKernel 75a9665) have not been booted yet: boot64-test (check-boot.sh now requires `ps`'s "interrupt handlers by kind: timer ..." line twice), aarch64-test, top64-test and aarch64-top-test (top's "interrupts by kind" line) are the boots they need. Host: abi 92 tests, kernel64 667; kernel64 checks clean on x86_64, AArch64 and LoongArch (RISC-V stops only at the fresh tree's missing build/c-riscv64/ctls, as always); top and shell build (clippy, release), no warning on the new lines.
