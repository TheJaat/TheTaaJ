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

## Testing note

If `thermal64-test`'s boot 3 fails at "the processor's _CST was not read", look for `[power] C-states of \_SB_.CPX0: _CST could not be read (...)`. If the error is about a buffer in a package, the AML interpreter's package parsing is the cause; the host test has the same table. If the count line is missing, QEMU's DSDT had no processors in its namespace on that machine type: the check expects q35's ACPI0007 devices.
