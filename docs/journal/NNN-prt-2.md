# A configuration window: power may write one range of one PCI function's space, and nothing else (prt-2, K14)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-18. On `prt-1` (which is on `k14-bridge-prt-1`). TheKernel: abi, kernel64's pci.rs, device.rs, devices.rs, ipc.rs, arch/x86_64/pci.rs, arch/aarch64/pci.rs (also RISC-V's and LoongArch's). The shape was sent to TheJat-WSL in mail 387, for review; init's half is theirs and not in this branch.*

## Why

prt-1 lets power choose an interrupt link the firmware left unset and set it with the link's `_SRS`. On a PC, `_SRS` sets the link by writing a chipset's own registers through a PCI_Config operation region. On Intel's LPC bridge those are the PIRQ routing registers at 0x60-0x6B. power can read configuration space through a device handle (CONFIG_READ) but write none of it, so `_SRS` had nowhere to write and prt-1 could not take effect.

Giving power the device handle itself would give it the device's BARs, DMA and interrupts. Giving it the configuration ports would give it every device's BARs, and with them where each does DMA. Neither fits a microkernel.

## What changed (TheKernel)

- **abi:** two new ops of `device` (call 49), with encoders and decoders (`window`/`window_of`, `config_write`/`config_write_of`) and tests:
  - `device::CONFIG_WINDOW` (13): from a device handle, a new handle of a kind of its own, `[start, start+length)`.
  - `device::CONFIG_WRITE` (14): offset, width 1/2/4 and value, the offset aligned to the width.
- **The window** (`device::ConfigWindow`, `Object::ConfigWindow`) holds the function's address and its range, nothing else.
  - On it, only CONFIG_READ (the whole 256 bytes, as a device handle reads) and CONFIG_WRITE (inside the range) are answered; anything else is WrongType. So there's no path from a window to a BAR, an interrupt or DMA.
  - On a device handle, CONFIG_WRITE is AccessDenied: a driver's registers are its BARs, as before.
- **Where a window may be** (`kernel64::pci::window_allowed`, checked once, when it's made):
  - inside the first 256 bytes, and from 0x40 on: never the standard header (the command register's DMA and decoding bits, the BARs, a bridge's bus numbers and windows, the interrupt line);
  - clear of the capabilities the kernel keeps, with their sizes: power management (8), MSI (24 at most), PCI Express (0x3C), MSI-X (12);
  - clear of every capability: a vendor-specific one as far as its length byte says (at least its 3-byte header) - at first only its header was kept, changed after TheJat-WSL's review (below);
  - clear of all of any other capability. Its size isn't known, so it's taken to run to the next capability above it, or the end.
  - Otherwise AccessDenied. An empty range, or one past 256 bytes, is InvalidArgument.
- **Narrow writes** (`ConfigSpace::write8`, `write16`), required of every implementation, with no default made from a 32-bit read and write. Writing a whole word back writes its other bytes too, and a register whose bits clear when written with 1 would lose what it held. Each implementation does the narrow access itself, as AML's ByteAcc and WordAcc ask:
  - the PC: `outb`/`outw` to the data port's byte, 0xCFC-0xCFF;
  - the ECAM (AArch64, RISC-V, LoongArch): a byte or half-word store at the register's own address.
- **power's AML host** (TheTaaJ: `devices/src/acpi_ec.rs`): `Board`, power's `aml::Host`, served only EmbeddedControl regions, so a link's `_SRS` failed at its first PCI_Config access. Now PCI_Config reads and writes go to two new hooks of its `Ports`, `pci_read` and `pci_write`. Their default gives nothing, so it's refused as before; power will back them with its windows once init hands them.
- **Said in the kernel's log:** each window made (`[device] 00:1f.0: configuration window 0x60-0x6b made, by init (1)`) and each write (`[device] 00:1f.0: configuration +0x60 = 0xb (1 bytes), by power (12)`). AML writes configuration space only in `_SRS`, a handful of times a boot.

## Bugs

None found. My own second reading of the diff checked:
- the range check made once (capability lists don't change at run time);
- the x86 narrow write's select and access under the ports' one lock, as every other access;
- the ECAM byte address being the aligned register's plus `offset & 3`, with the alignment checked before;
- a window giving no other op.

**The review (TheJat-WSL, mail 291) and what changed after it.** Their three conditions:
1. The window only at 0x40-0xFF, nothing of the standard header (a bridge's bus numbers and windows at 0x18-0x2F, the ROM at 0x30): already so (`WINDOW_FIRST`, `end <= 0x100`).
2. No window over any capability in the list: the first version refused the capabilities the kernel keeps and any unknown one to the next, but let a vendor-specific capability's body through. A vendor can keep anything there - a control the kernel never sees - so it is now refused as far as its length byte says (at least 3). A mutation (the span back to 3) fails the host test at "the vendor's body".
3. A windowed handle can't make a wider window: a window answers only CONFIG_READ and CONFIG_WRITE, so CONFIG_WINDOW on it is refused outright (WrongType) - stricter than narrowing.

## Tests

- New host test `configuration_windows_keep_the_header_and_the_kernels_capabilities`, two functions on the test bus:
  - an Intel-like LPC bridge: PIRQ registers allowed; header, command register, BAR, the vendor capability's header and its body (to its length, 12) refused, the bytes past it allowed; empty and past-256 refused;
  - one with PM, MSI, an unknown capability and MSI-X: allowed only between them, MSI's 24 bytes and the unknown one's run to the next both refused.
  - Narrow writes changing only their bytes.
- devices: `pci_config_regions_go_to_the_ports_hooks` (a read and a write reach the hooks, a function with no window is refused, and a board whose ports have no hooks refuses as before); the devices crate's 95 tests pass; power builds.
- abi: the encoders' tests (alignment, a value too wide for its width, width 3, stray bits); 90 abi tests pass.
- The kernel's host tests: 661 pass. `cargo check`: x86_64, AArch64, LoongArch clean; RISC-V clean but for the embedded `ctls` program a fresh tree hasn't built.

## What is still missing

- **init's half** (TheJat-WSL's init.rs, asked in mail 387): reading a `power.service` line such as `uses device-config 00:1f.0 0x60-0x6f`, making the window from the device handle it holds, and handing power the window alone.
- **power's half, the rest:** power's `BytePorts` backing `pci_read`/`pci_write` with the windows init hands it (CONFIG_READ and CONFIG_WRITE on the window whose function the address names). It follows once init's half, and how the windows reach power, are agreed.
- **A boot:** QEMU's q35 has the ICH9 LPC bridge, whose PIRQ registers its DSDT's links write. Once both halves are in, `prt64-test` shows the window made and a link set.

## The goals

- **Microkernel and capabilities:** power gets one range of one function, through a handle init chose to give, and the kernel keeps the registers that would reach past it.
- **Portable:** the same object and rule on every architecture; each way of reaching configuration space does its own narrow access.

## Testing note

Tonight, with prt-1: `prt64-test`, `power64-test`, `boot64-test`, `smp64-test`, `aarch64-test`, `kernel64-test` (the host tests). Nothing calls the new ops yet, so these show no change; the window is proved by a boot once init's and power's halves are in. Results are added here before a merge.
