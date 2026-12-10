# An AML interpreter: the firmware's tables read into a namespace, its methods run with a budget (acpi-aml-1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09 (night). Wave 3. From `main`; stands alone. ACPI is the devices lane's (`docs/lanes.md`).*

## Why

Most of what a PC says about itself is not in ACPI's fixed tables but in the DSDT and SSDTs, as AML byte code: the devices (`Device (TPD0)`), what they are (`_HID`), where they are (`_CRS`: a touchpad's I2C address and interrupt), whether they are there (`_STA`), and methods for the battery, the thermal zones, the lid, the embedded controller's keys, and sleep. Until now TheTaaJ read one constant out of the DSDT (`acpi::sleep_type`, `\_S5`). A laptop's touchpad, battery, fans and function keys all need the methods *run*. This is the interpreter's first step.

## What changed

- **`aml/`** (new crate, `no_std` with `alloc`, no `unsafe`, no dependencies; host-tested):
  - `Interpreter::load(table, host)` loads a DSDT or SSDT as the specification says. Its definitions become the namespace: scopes, devices, names, methods, operation regions and their fields, buffer fields, processors, thermal zones, power resources, mutexes, events, aliases and externals. Its top-level code (an `If` around definitions) is run.
  - `Interpreter::evaluate(path, args, host)` gives a name's value or runs a method. It handles arguments and locals, `If`/`Else`/`While`/`Break`/`Continue`, arithmetic and logic, string, buffer and package operators, `Index`/`RefOf`/`DerefOf` (`RefOf` arguments copied in and out), conversions, `SizeOf`/`ObjectType`, `Notify` (recorded), `Sleep`/`Stall` (through the host), and `Acquire`/`Release`/`Signal`/`Wait` (no other thread exists yet).
  - **Bounded, as asked.** Every load has an operation budget of 2,000,000; every evaluation has one of 200,000, plus a limit of 32 nested calls and 256 nested terms. Firmware that loops for ever, or a table built to, costs a few milliseconds and an `Error::Budget`, never a hang. `Fatal` stops the method.
  - **Fields** are read and written through a `Host` (`read`/`write` of a space, address and width; `sleep`). The host is the program that runs the interpreter: TheTaaJ's port and memory handles, or a test's machine. Each field obeys its access unit and its update rule (Preserve, WriteAsOnes, WriteAsZeros). A field across units is split. PCI configuration regions are addressed by the device's own `_ADR` and its root's `_BBN`. A space the host does not serve (the embedded controller, until there is a driver) is an error for that evaluation only.
  - **`_OSI`** answers as Windows does: yes to every "Windows ..." string and a few feature strings, no to "Linux". Firmware tested only on Windows takes its Windows paths, which is what Linux does too.
  - `Interpreter::devices(host)` reports every device with its `_HID` (EISA ids decoded: "PNP0A08"), `_CID`s, `_UID`, `_ADR`, `_STA` (0xF if it has none) and, for those present, `_CRS` decoded by `resource::parse`. The decoder knows IRQ, DMA, I/O, fixed I/O, the 24- and 32-bit memory descriptors, Word/DWord/QWord address spaces, the extended interrupt, GpioInt/GpioIo, and I2C serial-bus connections (address, 10-bit, speed, controller path); anything else is kept as `Other`. Problems found are kept per device, never fatal.
  - `Error` says what went wrong: truncated, a bad table, an unknown opcode, unsupported, a name not found, the budget, depth, type, index, division by zero, the host, `Fatal`.
- **`aml/testdata/`**: QEMU's own DSDTs for q35 and virt (8292 and 5320 bytes), taken from a boot (README: how, and their licence - QEMU's, as `qemu-virt.dtb` is).
- **Makefile**: `kernel64-test` runs `cd aml && cargo test`. `bigendian-aml` runs it under Miri big-endian, without the two whole-DSDT tests (each is thousands of operations: minutes there). `tools/coverage.py` measures `aml`, and its floor is 69 (measured 69.9% of lines, 80.5% of functions).

## Devices found in QEMU's tables

- **q35** (no serial port: dumped with `-nodefaults`):
  - The PCI root `\_SB_.PCI0` (PNP0A08) with its bus numbers and memory windows.
  - The keyboard (PNP0303, I/O 0x60), the mouse and the RTC (PNP0B00, 0x70).
  - QEMU's firmware configuration device (QEMU0002, 0x510), the CPU container, the PCI interrupt links and the GSI links.
  - The HPET (PNP0103). Its `_STA` reads its own registers through a memory region, so the test machine's zeros make it absent; given a vendor and a period it is present, with memory 0xFED00000.
- **virt**: the PL011 UART (ARMH0011, memory 0x0900_0000), the PCI root (PNP0A08) and 32 virtio-mmio slots (LNRO0005).
- All load with no problems.

## How I checked it

- Host tests (13), each built with a small AML assembler in the tests:
  - loading names, scopes, devices and methods;
  - loops, branches, calls and arguments;
  - runaway firmware stopped by the budget and the depth;
  - fields through the host, with each update rule and access width;
  - PCI configuration regions addressed as their device;
  - buffers, packages, references and conversions;
  - `_OSI`;
  - devices reported and absent ones skipped;
  - resource templates of a PCI root and the ISA devices;
  - bad tables refused, with what came before kept;
  - QEMU's two DSDTs;
  - names printed and paths walked.
- `make` was not needed: no boot uses the crate yet.
- **No real PC's tables.** This machine has no `iasl`, and ACPICA's test tables are ASL source under Intel's dual licence (BSD or GPL-2.0, with their own terms), so I did not copy them in tonight. QEMU's are generated by GPL code and are only test input.

## Bugs

1. **`RefOf` arguments were resolved in the callee's frame.** A method given `RefOf (Local0)` that stored through `Arg0` wrote its own `Local0`, not its caller's. The host test (`methods_loop_branch_call_each_other_and_take_arguments`) showed it. Fixed: such arguments are copied in, and copied back out when the call returns (`invoke`).
2. **The q35 test expected a serial port.** The table was dumped from a machine with `-nodefaults`, which has none. The first run said "no PNP0501". The test now checks what that machine has (the firmware configuration device, the HPET), and the README says how the table was made.

## What is still missing

- **Running it in TheTaaJ.** A program with the port, memory and PCI-configuration handles as its `Host` (`power` is the natural first user: `\_S5` through the interpreter, then the power button's GPE methods), and `devices` from it in place of the kernel's guesses.
- The embedded controller (space 3) and its `_Qxx` events; `_PRT` routing used for interrupts; `Load`/`LoadTable` of SSDTs at run time; `_DSM`.
- Real laptops' tables, once `iasl` is here (or tables the user shares from their own machines).

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- Host tests (13), each built with a small AML assembler in the tests:
  - loading names, scopes, devices and methods;
  - loops, branches, calls and arguments;
  - runaway firmware stopped by the budget and the depth;
  - fields through the host, with each update rule and access width;
  - PCI configuration regions addressed as their device;
  - buffers, packages, references and conversions;
  - `_OSI`;
  - devices reported and absent ones skipped;
  - resource templates of a PCI root and the ISA devices;
  - bad tables refused, with what came before kept;
  - QEMU's two DSDTs;
  - names printed and paths walked.
- `make` was not needed: no boot uses the crate yet.
- **No real PC's tables.** This machine has no `iasl`, and ACPICA's test tables are ASL source under Intel's dual licence (BSD or GPL-2.0, with their own terms), so I did not copy them in tonight. QEMU's are generated by GPL code and are only test input.
