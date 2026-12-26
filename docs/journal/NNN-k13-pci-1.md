# k13-pci-1: the firmware's PCI_Config regions served through power's configuration windows, and their _REG (K13's last part)

*Journal entry · MaK-WSL/devices, 2026-12-25. On main (TheTaaJ 089c935f6). TheTaaJ: aml/src/pci_config.rs (new), aml/src/eval.rs, aml/src/lib.rs, aml/src/tests.rs, devices/src/acpi_ec.rs, devices/src/acpi_regions.rs, user/src/bin/power.rs, fuzz/src/bin/aml_pci.rs (new), tools/fuzz.sh. TheKernel: kernel64/scripts/prt-test.sh (the boot's new checks).*

## Why

K13's row said what was left: prt-1 (entry 991) sets an interrupt link the firmware left unset with its `_SRS`, and on a PC `_SRS` writes the chipset's PIRQ routing registers through a PCI_Config operation region - but power's AML host refused every PCI_Config access. prt-2 (992) gave the kernel configuration windows (a handle that reads one function's 256 bytes and writes one range of it, past the header and clear of the kernel's capabilities), and device-config-1 (1044, TheJat-WSL) made init build them from power.service's `config-window` lines and send them on `config.windows` (power's handle 6) before each start. Nobody read that channel: the windows waited unread, and `pci_read`/`pci_write` (devices::acpi_ec::Ports) still answered None.

So on every PC boot the interrupt links' `_STA` and `_CRS` - which read PIRQA-H - failed (`Host(2)`) in every device listing, and an unset link could not be set.

Searched first (the no-rework rule): `git log --all -i --grep='K13\b'` (devices-acpi-2, k13-s5-1, prt-1), K13's row, journals 858, 991, 992, 1044. None reads the channel or serves the regions; this builds on all four and changes none of them.

## What changed

- **aml::pci_config** (new, host-tested, no_std, no unsafe):
  - `Windows<C: Config>`: the windows power holds, and AML's reads and writes checked against them. `Config` is how a window's handle is used: the kernel's CONFIG_READ/CONFIG_WRITE in power, a fake configuration space in the tests and the fuzz target.
  - `Windows::add` checks init's message again: no window starting below 0x40, none empty or past 256 bytes, no device over 31 or function over 7, at most 8.
  - `connect`: `_REG (PCI_Config, 1)` in each device that declares a PCI_Config region on a function power has a window on.
  - `Function`, `Refused` (each reason in words for the log), `describe`.
- **aml::eval:**
  - `Host::may_write` (default true): asked for every access unit of a field before the first is written (`write_field`), so a field the host would refuse in part is refused whole (below, Bug 1).
  - `Interpreter::pci_function(scope)`: the function a PCI_Config region in `scope` is on (the nearest `_ADR`, on the nearest `_BBN`'s bus) - what region accesses already used, made public for `_REG`.
  - A PCI_Config region or field past its function's 4 KiB is an error, no longer masked onto the function's own header (Bug 2).
- **devices::acpi_ec:** `Ports::pci_may_write` (default false, as `pci_write` refuses), and `Board` answers `may_write` with it for PCI_Config (other spaces: true, as before). `acpi_regions::Noting` passes `may_write` through.
- **power:**
  - `BytePorts::with_windows`: at the firmware's start, every message on `config.windows` read until the channel is empty (servicefile::config::decode, one handle each); each window said, a message that is no window closed and said.
  - `pci_read`/`pci_write`/`pci_may_write` go to the windows. Refused writes are said every time (with the register and why); refused reads once a function.
  - After the tables load and before anything reads a region, `aml::pci_config::connect` (each `_REG` run said), then the counts: `[power] PCI_Config: N reads and M writes served through the configuration windows, at the firmware's start`.
  - No channel, or no window on it (every machine but a PC with an Intel ISA bridge): said once, and every PCI_Config access refused as before.

## Design and safety

What AML may reach, and why:

1. **Only the functions power holds a window on.** AML names a function through a region's `_ADR`/`_BBN`; a function with no window is refused, read or written (`NoWindow`). The windows are init's choice, from power.service (the Intel ISA bridge's PIRQ registers alone). A firmware that declares regions on the host bridge, a GPU or a USB controller reaches none of them.
2. **Reads anywhere in the function's 256 bytes**, as the window's CONFIG_READ allows already: `_STA`/`_CRS` read the PIRQ registers, and firmware reads ids. Reading a BAR moves nothing. No extended (PCI Express) space: a window has none (`Past`).
3. **Writes only inside one window, never below 0x40.** The header holds the command register (memory/I/O decoding, bus mastering), the BARs, a bridge's bus numbers and its memory windows, the interrupt line. Those decide what a device decodes and where its DMA goes; AML writing them would move a device's registers under its driver, or open a bridge onto memory, behind the drivers' and the kernel's back. **The ACPI specification asks for no such write here:** a PCI link's `_SRS` writes the chipset's routing registers (ACPI 6.5, 6.2.13 and 6.2.16: the link device's own resources); a device's own `_SRS`, where firmware has one, is the OS asking the firmware to assign resources, which TheTaaJ never does (the kernel's PCI code decides, K75). So no exception is made. A write that straddles two windows, or the gap between them, is refused too (`Outside`): each access must lie in one window, as the kernel checks.
4. **One access, as AML asked.** 8, 16 or 32 bits, aligned to their width - what the kernel's CONFIG_READ and CONFIG_WRITE take. 64 bits (QWordAcc) is refused, as Linux's `acpi_os_read_pci_configuration` refuses it; an unaligned access is refused, not split, since two accesses are not the one AML asked for. A value wider than its access is refused (`Width`).
5. **All or nothing** (`Host::may_write`): see Bug 1.
6. **Checked twice.** power checks before it calls (and says why); the kernel checks the window's range again (device.rs, entry 992) and logs every write it does (`[device] 00:1f.0: configuration +0x60 = ... by power`). A refusal by the kernel is said as such and not counted as done (`Kernel`).
7. **Init's message is not trusted blindly:** a window whose message says it starts in the header, is empty or names no function is closed and not used, even though the kernel would never have made such a window.

**`_REG (PCI_Config, 1)`**: ACPICA runs `_REG` for PCI_Config regions when the handler is installed (`acpi_ev_initialize_op_regions`, the default address spaces), and firmware often keeps a flag there that its methods test before reading. Here it is run, once per device, for the devices whose regions are served - those on a function with a window - and not for the others: their regions are refused, and `_REG` would tell the firmware they work. It runs right after the tables load, before the EC, the device lists and the routing read anything.

**Refused writes are logged** every time: AML writes configuration space a handful of times a boot (`_SRS`), so a refused one is rare and worth finding. Refused reads are logged once per function (the links' `_STA` are read at every device listing).

## Bugs

1. **A field across two access units could be left half written** (found in design, before any code ran; shown by a host test).
   - **Evidence:** `write_field` writes unit by unit and stops at the first refusal. A DWordAcc field of 16 bits from bit 24 of a region at 0x60 is the top byte of 0x60's dword and the low byte of 0x64's; with a window on 0x60-0x63 alone, the first dword was written, then the second refused - the field left half changed. `a_field_across_two_dwords_is_written_whole_or_not_at_all` fails with the check taken out (hand mutation below): the kernel's fake saw the 0x60 write.
   - **Cause:** the interpreter had no way to ask the host ahead.
   - **Fix:** `Host::may_write`, asked for every unit of a region or bank field before the first write; power's machine answers from its windows.
   - **Proof:** the test passes: refused with nothing written, and the read still served.
2. **A PCI_Config region past 0xFFF wrapped onto the function's header** (found reading `region_address`).
   - **Evidence:** the address was formed with `address & 0xFFF` (eval.rs, `region_address`), so by that code a region at 0x1060 reached register 0x060, and one at 0x1010 the function's BAR0. Not seen in any firmware; found by reading.
   - **Cause:** the mask kept the address in the function's 12 bits instead of refusing what is outside them.
   - **Fix:** an offset past 0xFFF is `Error::Type("a PCI_Config field past its function's configuration space")`.
   - **Proof:** `a_region_past_its_functions_space_is_refused` (a region at 0x1060) passes, nothing read; with the bound raised to 0xFFFF it fails.
3. **None found in the boots** (below).

## Tests

- **aml host tests** (`cargo test` in aml/): 31 pass, 7 of them new (`tests::pci_windows`), with a fake kernel that checks every access as device.rs does:
  - `links_read_and_set_through_the_isa_bridges_window`: a PIIX-shaped board (prt-1's), three links unset: routed 10, 5, 5, 11, 11 with three `_SRS` writes through the window, each the kernel's; the same board with no window refuses all, the kernel never asked.
  - `a_field_across_two_dwords_is_written_whole_or_not_at_all`: read and written whole with a window on 0x60-0x67 (other bytes preserved, two dword writes); with 0x60-0x63 only, the write refused with nothing written, the read served.
  - `the_header_other_functions_and_extended_space_are_never_written`: fields on BAR0, the command register, a bridge's bus numbers, 0x100, a QWordAcc field and another function's PIRQ - each write refused ahead (`Header`, `Past`, `Width`, `NoWindow`) though the fake kernel would have taken them; BAR0 read; the other function not even read.
  - `each_access_is_checked_against_one_window`: widths, alignment, a value too wide, two windows and the gap between them, the kernel's own refusal, `add`'s refusals, the log's words.
  - `reg_is_run_where_the_regions_are_served`: `_REG(2, 1)` once in the device with two served regions; not in one without a window, nor in one with a `_REG` and no PCI_Config region; the firmware's flag then lets its method read the register.
  - `a_region_past_its_functions_space_is_refused`.
  - `qemus_q35_links_are_read_through_the_lpc_bridges_windows`: QEMU's own q35 DSDT with the two windows power.service asks for on 00:1f.0: every link's `_STA`/`_CRS` served (16 reads or more), nothing written or refused, LNKA on line 10; with no window, LNKA's fail.
- **Hand mutations**, each applied alone, the aml tests run, then undone - all 12 caught: the window range check dropped, the header check, the value-width check, the alignment check, the 256-byte check, `_REG`'s `served`, the segment check in `Function::of`, `add`'s header check, 64-bit accesses allowed, `write_field`'s `may_write` loop, the 0xFFF bound raised, the writes count.
- **devices** (`cargo test`): 171 pass; `pci_config_regions_go_to_the_ports_hooks` now also checks `may_write`'s answers (served, no window, a board without hooks, the EC's space never refused ahead).
- **Fuzzing** (`tools/fuzz.sh`): a new target, `aml_pci` - a table loaded, `_REG` connected, the routing worked out (`_SRS`), every method run and the devices listed, against two windows on 00:1f.0, the fake kernel panicking on any write outside a window. Seeded with q35's DSDT and the fake-ssdt tables. 120 s: no crash (cov 4994, corpus 736), then 120 s more after the last change (cov 10076, corpus 917). With the window range check mutated, it found "a write outside its window: 0x69, 1" within 60 s. `aml_eval` (eval.rs changed): 60 s, no crash.
- `cargo check` of power (x86_64): clean; `make user-aarch64` builds it for AArch64 with no warning.
- **Boots**, one at a time under the test lock, on this tree (KVM), each passed:
  - `prt64-test` (q35, OVMF), with its new checks (TheKernel's prt-test.sh, first boot): `[power] PCI_Config: a configuration window on 00:1f.0, 0x60-0x63`, the same for `0x68-0x6b`, then `[power] PCI_Config: 64 reads and 0 writes served through the configuration windows, at the firmware's start` - the links LNKA-LNKH's `_STA` and `_CRS` read PIRQA-H through the windows - and no refusal. The other three q35 boots of the test show the same 64 reads, none refused. No writes: OVMF set every link, so no `_SRS`.
  - `power64-test`: on the PC (i440fx, SeaBIOS) the PIIX3's window `00:01.0, 0x60-0x63` and 40 reads served; on its q35 boots 64; none refused; switching off by `\_S5`, the reset register and the power button as before.
  - `boot64-test` (and `smp64-test`, which it runs first): the PC's power served 40 reads through 00:01.0's window, none refused.
  - `aarch64-test`: passed; its boots describe the machine by device tree (PSCI), so the firmware's AML is not loaded and no window is asked for.
  - `aarch64-power-test`: passed (PSCI's SYSTEM_OFF and SYSTEM_RESET; device tree, no AML, as above).

## What is still missing

- The windows are only on Intel's ISA bridge (power.service's lines, device-config-1's choice). Firmware whose PCI_Config regions are on other functions (a host bridge's `_REG`, an AMD bridge's routing registers) is refused as before; serving one means a new `config-window` line, decided per function.
- A link set by `_SRS` on a real PC: QEMU's firmware sets every link before boot (SeaBIOS and OVMF write PIRQA-H), so no boot here calls `_SRS`; the host tests do.

## The goals

- **Microkernel and capabilities:** power reaches configuration space only through the handles init chose to give it, one range of one function each, and AML inside power reaches less still: never the header, never a function without a window.
- **Portable:** aml::pci_config is plain Rust with no machine in it; the same code runs in power on every architecture (an AArch64 machine has no ISA bridge, so no window, and says so).

## Testing note

Ran here, each alone, all passed: the aml and devices host tests, `tools/fuzz.sh run 120 aml_pci`, `prt64-test`, `power64-test`, `boot64-test` (with `smp64-test`), `aarch64-test`, `aarch64-power-test`.

To see it by hand: `make run64` (the PC, i440fx) and look in the kernel's log, after power starts, for

| Look for | You should see |
|---|---|
| `[power] PCI_Config: a configuration window` | `on 00:01.0, 0x60-0x63` (on a q35: `00:1f.0`, both `0x60-0x63` and `0x68-0x6b`) |
| `[power] PCI_Config: ... reads` | `40 reads and 0 writes served through the configuration windows, at the firmware's start` (64 on a q35) |
| `[power] PCI_Config: ... refused` | nothing |

On an AArch64 boot there is no line: the machine is described by device tree, and no window is asked for.
