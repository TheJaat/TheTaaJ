# The processors' idle states read from the firmware (cst-1: K157's first step)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `power-setting-2`. TheKernel: branch `cst-1` on power-setting-2's `d5e7973` (the thermal test).*

None of TheJat-WSL's files. Nothing of `sched`'s (Track A's) either: the kernel's idle loop is untouched.

## Why

K157 asks for CPU power: idle states (C-states, `mwait`) and frequency, chosen by a user-space policy. Today an idle CPU only halts. A real PC's deeper states save watts, and on a laptop that means hours.

The firmware lists each processor's states in `_CST`: how to enter each one, how long it takes, and what it saves. Entry 314 found that QEMU gives none, so this was put off. A fake SSDT can give QEMU some, as the thermal zones, batteries and lid already are.

The item comes in steps:
1. **This branch:** read the states and say them.
2. **Next:** hand them to the kernel and let its idle loop choose one. That is the scheduler's file, so it must be agreed with Track A (`sched`).

## What changed

- **`devices::acpi_cstate` (new):**
  - `parse(_CST)` gives each state's type (C1-C3), latency (µs), power (mW), and how it is entered (`How`):
    - **Intel's Functional Fixed Hardware, class 2:** `mwait` with its hint. The access size's two flags are kept: hardware coordination and bus-master avoidance.
    - **Classes 0 and 1:** a halt.
    - **A System I/O register:** a read of that port.
    - **Anything else:** `Unknown { space }`, said and never to be entered.
  - It does not trust the count before the states; the states are what is read. A type other than 1-3 is left out, since the specification allows no other. A state that is not (register, type, latency, power), or a register buffer that is not a Generic Register descriptor, makes the whole `_CST` an error.
  - `processors` finds both kinds of processor: `Processor` objects (the old way) and devices of `_HID` ACPI0007 (the new).
  - `read` gives None for a processor with no `_CST`.
  - `describe` gives one line for the log.
- **`power`, after loading the AML:**
  - for each processor with a `_CST`, `[power] C-states of PATH: C1 halt, 1 us, 1000 mW; ...`;
  - then `[power] C-states: N of M processors have no _CST`.
- **`tools/fake-ssdt.py --cst 1`:** a processor `\_SB.CPX0` with three states:
  - C1, a halt;
  - C2, `mwait 0x10`, coordinated;
  - C3, a read of port 0x415.

  `devices/testdata/ssdt-cstates.aml` is made with it (README).

## How I checked it

- **`devices`, `cargo test`:** 52 pass, 4 of them new.
  - **The fake table:** loaded by the AML interpreter, the processor found, its three states read exactly, and the log line checked.
  - **A table with no processors, and a device with no `_CST`:** None, not an error.
  - **What is not a `_CST`:** an integer, an empty package, a state that is not a package, a state of one field, a register cut short.
  - **Odd states:**
    - an `mwait` state with both flags;
    - a fixed-hardware register that is not Intel's, a memory register, and an I/O address past the ports: each unknown;
    - a C4, left out;
    - a latency over 32 bits, clamped.
- **`cargo check --release --bin power`:** clean, with no warnings.
- **Boot tests: for the night.** `thermal64-test`'s boot 3 now also gets `--cst 1`. power must say CPX0's three states exactly, and count QEMU's own processors as having no `_CST`.

## Bugs

None found. The host tests passed the first time they ran.

## What is still missing

- **The kernel using them (K157's next step, with Track A):** power would hand the states to the kernel (an `ENERGY_INFO`-like call), and the idle loop would pick the deepest state whose latency fits the next timer. On AMD, `mwait` needs its own check (CPUID's MONITOR bit), and the I/O way needs the chipset's port, which a user-space service must not hold.
- **`_CSD`** (states shared between processors) and `_CST`'s Notify (the list changing on battery) are not read.
- **P-states (`_PSS`, `_PCT`) and frequency:** later steps of K157.

## Step 2's design (agreed with Track A, mailbox 96; not built here)

The coordinator's rule: ACPI stays in `power`. The kernel receives only a small validated table, through one privileged call that only power's capability allows. It refuses port-I/O states. Halt stays the default.

**1. The capability.**
- A new right on the system handle, `rights::POWER` (bit 8), checked by the one new call. It stays **out of `rights::ALL`** (Track A), so no copy made "with every right" gets it by accident: only init's explicit duplicate for "system.power" carries it.
- init makes three copies of the system handle:
  - "system", for every program that uses it: without DEBUG or POWER;
  - "system.debug", as now: without POWER;
  - "system.power", with POWER: only `power.service` is granted it. It replaces its `grant system none` in the same place, so its handle numbers stay.
- No service-file syntax changes: it is a name in init's list, as "system.debug" is.

**2. The call: `IDLE_STATES(handle, cpu, table, count)`** (`abi::call`, next free number).
- `cpu` is the ACPI processor UID (`_UID`, or a `Processor` object's id), or `ALL_CPUS` for one table for every CPU, which is what most firmware gives. The kernel maps UIDs to its CPUs through the MADT it already reads, and refuses a UID it does not know.
- `table` is up to 4 entries of 16 bytes each:
  - `kind`: 1 = halt, 2 = mwait;
  - `hint`: the mwait hint (EAX), 0 for a halt;
  - `exit_latency_us`, u32;
  - `target_residency_us`, u32 (power gives 3 × latency when `_CST` has none).
- `count` 0 takes the table back: halt only.
- It answers how many entries were taken, or InvalidArgument.

**3. What the kernel checks, refusing the whole table on any failure:**
- every kind is 1 or 2. There is no I/O kind at all, so `_CST`'s System I/O states never reach the kernel: power leaves them out, and says so;
- mwait entries are taken only if CPUID.1:ECX.MONITOR is set and CPUID leaf 5 says that C-state (the hint's bits 7:4) has at least (bits 3:0 + 1) sub-states;
- an entry deeper than C1 (hint bits 7:4 > 0) needs ARAT (CPUID.6:EAX bit 2) **and an invariant TSC** (CPUID 0x80000007:EDX bit 8, Track A). Without ARAT the local APIC timer stops in that state, and the CPU would sleep through its own deadline. Without an invariant TSC the clock would stop or slow there;
- no state that needs bus-master avoidance: that is a chipset port (`ARB_DIS`), so power drops states flagged with it;
- exit latencies are non-decreasing, each at most 10 ms; there are at most 4 entries.
- The table is read by the idle loop **without a lock** (Track A): each CPU's table is published with a per-CPU sequence count, written by the call and read by the loop, which retries on a change. A new table never frees one an idle CPU may still be reading. Its contents are said in the kernel's log once: `[idle] CPU n: C1 halt, C2 mwait 0x10 (50 us)`.

**4. The idle loop (Track A's half, written by Track A once the call exists):**
- **The expected idle time** comes from K72's tickless step: the time to this CPU's next timer deadline. CPU 0's limit is its next tick.
- **The choice of state** is a small host-tested function outside the scheduler: the deepest entry whose `target_residency_us` fits the expected time, and whose `exit_latency_us` is at most `IDLE_LATENCY_MAX_US` (200 µs at first). A per-program latency request is later.
- **`monitor` is armed before the idle loop's last look** at its run queue, not at the halt. A wake-up's write between that look and `mwait` then still ends the `mwait`. `mwait` itself runs with ECX bit 0 set and interrupts off.
- **The reschedule flag gets its own cache line**, so that only a real wake-up touches the monitored line.
- **The wake-up IPI to idle CPUs stays** in step 2. Waking by the monitored write alone is a later measurement.
- A halt stays `sti; hlt`, exactly as now. With no table, or on AArch64 (WFI stays WFI), nothing changes.
- Each CPU counts its entries and time per state; `ENERGY_INFO` gains a word for this.
- **Measured later under KVM:** the real-time wake cost, with `schedbench`.

**5. power's side (this lane):**
- From each processor's `_CST`, power drops I/O and unknown states, and states with bus-master avoidance, saying each one.
- It sends one table, `ALL_CPUS` if every processor's is the same, else one per UID.
- It sends again when `_CST` is notified (0x81, the list changed on battery).

**Tests:**
- host tests for the validation, as a pure function in `kernel64::idle`: refusals, ARAT, invariant TSC, leaf 5 (and Track A's for the choice of state);
- `thermal64-test` under KVM with `-cpu host`, where the host has MONITOR, ARAT and leaf 5: boot 3's fake `_CST` sent and taken (C1 halt, C2 mwait 0x10), C3's I/O refused, and the residency counters non-zero;
- under TCG (no MONITOR): the mwait entries refused, and the log says why.

## Testing note

If `thermal64-test`'s boot 3 fails at "the processor's _CST was not read", look for `[power] C-states of \_SB_.CPX0: _CST could not be read (...)`. If the error is about a buffer in a package, the AML interpreter's package parsing is the cause; the host test has the same table. If the count line is missing, QEMU's DSDT had no processors in its namespace on that machine type: the check expects q35's ACPI0007 devices.
