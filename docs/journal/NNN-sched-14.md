# K252's loaded wake: the x2APIC when asked for, to compare at night (sched-14)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-10. On `idle-loop-1`. Merge after it.*

## What was asked

My pick (mailbox 110): K252, the first of the scheduler's items. A thread woken on a busy machine reaches its CPU in 28-42 µs here (`schedbench`'s loaded wake, median), against Linux's 2-7 µs on the same PC. sched-8 measured that the time is in the interrupt to the busy CPU and its switch, not in the scheduler's choice: there is no fix in `sched.rs` or `smp.rs`.

## What was found

- **Earlier work** (search first, every branch): K7's x2APIC (entry 251), used only when the firmware left it on or a CPU's id is above 254.
- **So every boot sends its interrupts between CPUs through the xAPIC:** a 32-bit store to the memory-mapped Interrupt Command Register.
  - Under KVM that store is an APIC-access exit.
  - On MaK-WSL, KVM itself runs inside Hyper-V (WSL2), so each such exit goes out through two hypervisors.
  - In x2APIC mode the same message is one WRMSR to MSR 0x830, which KVM handles on its fast path for exits (`handle_fastpath_set_x2apic_icr_irqoff`).
  - Linux switches to the x2APIC wherever the CPU has one, and QEMU's KVM CPU models have it.
- **This is a cause to test, not a measured one.** No boot can run tonight (development only), and the night decides.
- **K7's x2APIC mode had never been booted.** Entry 251: "Otherwise it is the xAPIC, as before: every boot test so far runs exactly as it did". QEMU gives no machine with APIC ids above 254 in the tests. So making it the default for every KVM boot at once would be a large untested change.

## What was done

- **`smp::apic_mode(supported, firmware_chose, needs, asked)`**, pure and host-tested: the one choice of mode.
  - x2APIC when the CPU has one and the firmware left it on, or a CPU's id needs it (K7, unchanged), **or it was asked for**.
  - Else the xAPIC, as every boot so far. CPUs with big ids and no x2APIC are said and not started.
- **Asked for** in either of two ways:
  - `apic=x2apic` on the kernel's command line (`main.rs`'s `options`, read before the interrupts are set up). It works through the UEFI menu's entries.
  - A kernel built with the new `x2apic` feature (`kernel64/Cargo.toml`), for tests that boot through the BIOS loader with no command line: `make schedbench64-test KERNEL64_FEATURES=x2apic`.
- **The boot log says the mode and why:**
  - `[apic] x2APIC mode: asked for (...)`, `... left on by the firmware`, `... a CPU's id needs it`;
  - `[apic] xAPIC mode`, `[apic] xAPIC mode: no x2APIC on this CPU`, or `[apic] xAPIC mode: apic=x2apic asked for, and this CPU has none` (TCG's `qemu64`).
- **Unchanged by default:** no option and no feature means the xAPIC, as before.

## Bugs

None found.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | The likely cause of K252's 28-42 µs, made switchable so the night can measure it both ways on one tree |
| Safe | Off by default. The x2APIC path is K7's, unchanged; only who may choose it changed |
| Microkernel | Nothing moves into or out of the kernel |
| Portable | x86 only. AArch64's GIC is untouched |

## What decides the default

The night runs `schedbench64-test` twice under KVM: plain, and with `KERNEL64_FEATURES=x2apic`. It compares the loaded wake's median, and the `[selftest] wake-ups` line (an idle CPU's wake, which also crosses CPUs). It also runs `smp64-test` and `protect64-test` with the feature, the first boots ever in x2APIC mode below id 255.
- **If the loaded wake falls clearly** (Linux is 2-7 µs here) and those pass, the default becomes the x2APIC wherever the CPU has one, as Linux does. That is a one-line change in `apic_mode`, with its own entry.
- **If it does not fall,** K252's cause is elsewhere, the next thing to measure is the busy CPU's switch, and the option stays as a measuring tool.

(`KERNEL64_FEATURES` reaches every kernel build: the Makefile's `kernel64` target runs cargo each time with it, as `separate-tables` is used for K94.)

## Testing note

Host tests in the day (boot tests run at night):
- `cargo test --lib` (kernel64, the host's triple): 376 passed, 1 of them new. `smp::the_x2apic_when_asked_for_or_forced` covers the default (unchanged), asked for, the firmware's choice, a big id, asked for with no x2APIC (TCG), and big ids without one.
- `cargo check` of the kernel: x86_64 plain and `--features x2apic`, and AArch64. Clean, apart from sched-13's own `set_energy_saving` warning.

**Boot tests for the night:**
- `schedbench64-test`, plain and with `KERNEL64_FEATURES=x2apic`, under KVM: the loaded wake.
- `smp64-test` (2, 4 and 20 CPUs) and `protect64-test`, with `KERNEL64_FEATURES=x2apic`: wake-ups, TLB shootdowns and IPIs in x2APIC mode. The boot log must say `[apic] x2APIC mode: asked for`.
- Under TCG (`TAAJ_ACCEL=tcg`) with the feature: `[apic] xAPIC mode: apic=x2apic asked for, and this CPU has none`, and every test as before.
- The plain `boot64-test`, `smp64-test` and `aarch64-test`: unchanged (the xAPIC), with the new `[apic] xAPIC mode` line in the log.
