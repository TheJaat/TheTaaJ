# Interrupt controllers and timers behind one interface

*Journal entry #247 · K165, the `arch` lane (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by night, with quick checks only. The item: "Interrupt controllers and timers behind one interface in `arch/`, so a new one (PLIC/AIA, LoongArch's, XIVE) is one file".*

## Why

Each CPU TheTaaJ is meant to reach has an interrupt controller of its own:
- the PC's local APIC and I/O APIC;
- Arm's GIC;
- RISC-V's PLIC, or AIA with its IMSIC;
- LoongArch's;
- POWER's XIVE.

Until now the kernel knew the first two by name. `device.rs` and `interrupts.rs` had per-CPU code for the GIC's line numbers. AArch64 exported `device_interrupt` and `rearm_interrupt` as functions of its own. The scheduler and the TLB shootdown called each CPU's `smp::poke` and `send_tlb_flush`. A third controller would have meant edits in all of those places. The port contract (K160) said so, and named K165 as the fix.

## What it is

**`arch/irq.rs`**, two traits.

`InterruptController`:

| Method | What it does |
|---|---|
| `name` | for the boot log |
| `wired(number, edge)` | a line for a device that raises one of the controller's inputs, set up and off until its driver waits |
| `message()` | a line for a device that interrupts by message (MSI, MSI-X), and the address and data it must write |
| `rearm(source)` | a wired line let through again when its driver waits (the GIC switches it off when it fires) |
| `send(cpus, what)` | other CPUs interrupted, to look at the scheduler's queue or to flush their TLB |

`Timer`: `name`, `now` (the counter everything is timed in), `hz`, `wake_by` (a one-shot interrupt on this CPU).

**One file a CPU** implements them:
- `x86_64/controller.rs`:
  - the local APIC: no wired lines (every device on the PC TheTaaJ drives interrupts by message), messages as MSI writes them, nothing to re-arm, IPIs;
  - the TSC with the APIC's timer.
- `aarch64/controller.rs`:
  - the GIC (version 2 or 3): wired shared interrupts, no messages yet (they need the ITS or a v2m frame), re-arm by enabling, an SGI to reschedule; no TLB IPI, since the broadcast TLB instructions reach every CPU;
  - the generic timer.

`interrupt_controller()` and `timer()` give them to the rest of the kernel. Through them now go:
- PCI devices' MSI and MSI-X messages (`devices.rs`);
- the device tree's devices' wired interrupts (`mmio_devices.rs`, and the disk self-test);
- a driver's wait re-arming its line (`interrupts.rs`);
- the scheduler's pokes (`threads.rs`);
- the PC's TLB shootdown (`tlb.rs`).

`clock`, `clock_hz` and `timer_wake_by` stay free functions, called often, but are now the timer's. AArch64's `device_interrupt` and `rearm_interrupt`, and the PC's empty `rearm_interrupt`, are gone. So are `interrupts.rs`'s two per-CPU spots: a wired line is any controller's.

The boot says which, on both CPUs:

```
[irq] the interrupt controller: local APIC; the timer: TSC and local APIC timer
[irq] the interrupt controller: GICv3; the timer: generic timer
```

`docs/port-contract.md` lists the two traits in section 1, drops the rows they replace, and moves `device.rs`'s and `interrupts.rs`'s K165 notes off section 3. Its checklist's step 4 asks a new CPU for a file of each.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Dispatch | `&'static dyn` from `interrupt_controller()`, `timer()` | A generic parameter through the kernel: every user would carry it, for calls that are not hot |
| `clock` and the like | Free functions, statically the timer's | Through `dyn`: they are called on every switch and timed path |
| Which interrupt fired | Left to each CPU's entry (the IDT's vector; the GIC's acknowledge loop) | A `dispatch` method: the vector arrives in the entry before anything else, and how to ask "which" is the controller's own (acknowledge, claim, a vector), so it stays beside the entry code that calls it |
| The PC's wired inputs | `wired` says None | Routing I/O APIC inputs to device lines: no device TheTaaJ drives uses them, and an untested path is worse than none. The PS/2 keyboard and mouse keep their own vectors in `platform` |
| AArch64's messages | `message` says None | Setting up the ITS: K79's (MSI-X queues) |

## Checked

- The kernel builds for both CPUs with no warning.
- **`smp64-test`, `boot64-test` and `nvme64-test`** pass. They exercise the reschedule and TLB interrupts, MSI-X through `message()`, and the boot's new line (`local APIC; ... TSC and local APIC timer`).
- **`aarch64-test`** failed twice, each time on a timing self-test, while the night runner loaded the machine:
  - first the read-only disk boot's "the disk interrupted 1 and 121 times", the known K?-disk-interrupts (always under load);
  - then `fault-rodata`'s "no timer interrupt came within 5 ms of unmasking", in a count that took 92 ms for the 100 expected.
  
  Neither path changed: `rearm` is `gic::enable` and `timer_wake_by` is `timer::wake_by`, as before. K165's own parts showed in every boot: the GIC's line set up, the new line (`GICv2; ... generic timer`), and `blkcheck` with interrupts.
- The full `make test64` is for the night, with its retry: every boot test uses interrupts.

## Not done

- **The I/O APIC behind `wired`**, for a PC device without MSI; and **the ITS behind AArch64's `message`**: both with K79 (Era 15's MSI-X queues).
- **`stop_other_cpus`** (a panic's NMI or SGI) stays each CPU's own: it must work when nothing else does.
- **A third controller** is the test of this interface, and comes with K169 (RISC-V).

## Testing note

| Do | You should see |
|---|---|
| `make boot64-test`, and its log | `[irq] the interrupt controller: local APIC; the timer: TSC and local APIC timer` |
| `make aarch64-test`, and its log | `[irq] the interrupt controller: GICv3; the timer: generic timer` (or `GICv2`) |

Automated: every boot test, as before (`make test64`).
