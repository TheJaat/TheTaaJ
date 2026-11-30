# More CPUs: 256, sets of any size, and the x2APIC

*Journal entry #NNN · a step, MaK-WSL/sched's K74 (more than 16 CPUs), K102 (more than 64) and K7 (x2APIC, APIC ids above 255; a `devices` item, taken with them). Written on MaK-WSL/sched, overnight (the user's order of 2026-11-30: build the lanes, nothing merged).*

## Why

The kernel used at most 16 CPUs (`MAX_CPUS`) and left the rest asleep. Raising the number was not enough on its own: every set of CPUs was a `u64`, so 64 was a hard limit: a thread's affinity, the CPUs to interrupt (`pokes`), the CPUs running an address space (TLB shootdowns). Past 255 CPUs the xAPIC cannot name a CPU at all: its ids are 8 bits, and 255 means "everyone".

## What changed

**1. `CpuSet`** (K102; `kernel64::smp`).
- A set of CPUs as wide as `MAX_CPUS`, in 64-bit words: `one`, `first`, `contains`, `insert`, `remove`, `without`, `intersection`, `len`, `iter`. `AtomicCpuSet` for the sets several CPUs add to at once (`insert`, `take`, `get`).
- The scheduler keeps affinities as sets: in its settings, in each queued entry and for the running thread. `pokes` is an `AtomicCpuSet`. The interrupt controllers' `send`, `poke` and `send_tlb_flush` take a set (x86 and AArch64). So do `threads::cpus_running` and the TLB shootdown.
- **Programs still give a `u64`** (SCHED_SET/SCHED_GET, `abi`): bit n for CPU n of the first 64, and all ones for every CPU, past 64 too (`from_mask`, `to_mask`). The interface is unchanged.
- `choose`'s note of what it has seen in each queue was `[Option<u64>; MAX_CPUS]`, 16 bytes a CPU on the stack of every choice. It is now one word a CPU, with `UNSEEN` (never a key) for "not looked into": 2 KiB at 256 CPUs.
- The SMP self-test's "every CPU ran a spinner" was a `u64` built as `(1 << cpus) - 1`, which overflows at 64 CPUs. It is now a set.

**2. 256 CPUs** (K74). `MAX_CPUS` is 256. What each CPU costs before it is started is small: a few words in each per-CPU array, and the scheduler's `Cpu`. Stacks and descriptor tables are allocated only for the CPUs started. 256 and not more: x86's xAPIC numbering stops at 255, and nothing here has had more.

**3. The x2APIC** (K7).
- APIC ids are `u32` throughout (`acpi::Processor`, `smp::Cpu`, the x86 `APIC_IDS`).
- The MADT's Local x2APIC entries (type 9, 16 bytes) are read: firmware lists CPUs with ids above 254 there.
- The boot CPU chooses the mode once, for every CPU. It is x2APIC when the CPU has one (CPUID 1, ECX bit 21) and either the firmware already turned it on (it must stay on: the way back is through switching the APIC off) or a listed CPU's id needs it (`smp::needs_x2apic`). Otherwise it is the xAPIC, as before: every boot test so far runs exactly as it did.
- In x2APIC mode the local APIC's registers are MSRs (0x800 + offset / 16). The id register gives all 32 bits. A message to another CPU is one 64-bit write with the whole id in its high half (`smp::x2apic_command`), and there is no "still sending" bit to wait on. Each CPU switches itself in `enable_local`, before it uses its APIC.
- Without an x2APIC and with ids above 254, the kernel says so. The plan still lists those CPUs, but no message can reach them.
- Device interrupts still go to the boot CPU. The I/O APIC and MSI name 8 bits of id without interrupt remapping, and the boot CPU is id 0 on every PC seen.

**4. `smp64-test`.** Its 20-CPU boot used 16 and checked that 4 were "left asleep". Now all 20 run (check-boot.sh's SMP self-test counts 20), and the test fails if any is left asleep.

## Bugs

None found. The `(1 << cpus) - 1` in the SMP self-test would have overflowed at 64 CPUs, and is fixed above (1).

## How I checked it

CHECKS

## What is still missing

- **K195** (the join counter per CPU) is not built. Its own condition was "measure first, with more than 4 CPUs", and it changes how threads across queues are ordered (FIFO by a shared counter). It is left for its own step, with a measurement on 8 or more CPUs.
- Interrupt remapping (VT-d) to send device interrupts to a CPU with an id above 255. Not needed while they go to the boot CPU.
- `MAX_CPUS` above 256.
- AArch64's GICv2 can name only 8 CPUs as interrupt targets. Its CPUs past 8 run, but the GIC distributor's targets are not changed here.

## Testing note

```
make smp64-test
```

| Look for | You should see |
|---|---|
| `build/smp64-20.log` | `[smp] CPU 19 awake`, and no "left asleep" |

Automated: `make kernel64-test` (`smp`, `sched`, `acpi` tests), `make smp64-test`, `make test64`.
