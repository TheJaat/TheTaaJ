# Bridges' own `_PRT`s: the swizzle stops at a bridge that routes its own slots (k14-bridge-prt-1)

*Journal entry #NNN · MaK-WSL/devices, the night of 2026-12-17. K14's last part named in its row ("Left: usb's (Track E's), bridges' own `_PRT`s"); item 7 of the night's list (the user's yes). On `full-1218` (939df9ff0, TheKernel c7a82d2).*

## Why

Until now, a pin behind PCI-to-PCI bridges was followed up to the root bus by the kernel's swizzle (`PIN_AT_ROOT`, k14-prt-3), and power answered from the root bridges' `_PRT`s only. That is right on QEMU's q35, whose only `_PRT` is the root's. But on many PCs a PCI Express root port has a `_PRT` of its own, and the board wires its slots as that table says, not as the swizzle would. Linux's `acpi_pci_irq_lookup` asks the bus the device is on first, and swizzles up only where no table has the pin. A device without MSI behind such a port would have been given the wrong line, and its interrupts would never come.

## The change

**1. `aml::routing` (TheTaaJ):**
- `routes` now also keeps, for each root, the devices below it, by `_ADR`, that have a `_PRT` of their own, or such devices below them (`Bridge::below`, `Below`; at most 8 levels, as deep as the kernel follows a pin).
- `route_path(bridges, bus, path, device, pin)` works from the function up: the `_PRT` of the bus it is on, if it has the slot's pin; else the pin is swizzled through that bridge and the bus above is asked; at the root bus, the root's `_PRT`.
  - A bridge the namespace doesn't name, or names without a `_PRT`, or whose `_PRT` failed or lacks that pin, is swizzled through, as Linux does.
  - With no bridge `_PRT` on the way, the answer is exactly the old one.
  - It also returns which bridge's table decided.

**2. The kernel:**
- `pci::path_to_root` gives the bridges above a function, from the root down (`BRIDGES_MAX` as for `pin_at_root`; a loop gives None).
- **Device op 12, `PCI_PATH`**, answers `abi::device::path(bus, bridges)`: the root bus, the count, and a byte per bridge (`device << 3 | function`), at most `PATH_BRIDGES_MAX` (6). A deeper chain is InvalidArgument, and then init asks the old way.

**3. Power:**
- **Message 13, `RoutePath`** (idl/power.idl: the bus, the bridges as `bytes8`, the slot, the pin), answered as `Route` is (8 bytes, or nothing). A message that doesn't decode also gets nothing, so init's one-answer-per-question count holds.
- Power says each bridge `_PRT` it finds at start, and each answer a bridge's table decided.

**4. Init** (`Routes::ask`): asks `RoutePath` when `PCI_PATH` answers, else `Route` exactly as before. Its line on the answer is unchanged (the root's pin, from `PIN_AT_ROOT`, still said).

**5. `tools/prt-ssdt.py`** writes `aml/testdata/prt-bridge-ssdt.aml`: an SSDT giving q35's bridge in slot 8 a `_PRT`, routing each pin where q35's wiring takes it.
- It uses links GSIE-GSIH, not numbers: a number in a `_PRT` means level and active low, and q35's lines are active high.
- `prt-test.sh` has a **third boot** with it (`-acpitable`). Power must find the table (124 pins) and route the card, the disk and the xHCI by it (GSIs 21, 22, 23), and all three must work.
- The first two boots must say no bridge `_PRT`, since q35 has none.

## Numbers

Device op 12 and power message 13: no branch on origin used either (every branch's `abi/src/lib.rs` and `idl/power.idl` read, 2026-12-17).

## Bugs

### 1. `abi::device::path_of` would have refused six bridges in a release build

- **Evidence:** found in review before any test. The check `answer >> (16 + 8 * count) != 0` shifts by 64 for six bridges. Rust panics on that in a debug build, and in a release build the shift amount is masked to 0, so the check reads the whole answer and refuses a valid one.
- **Cause:** six bytes of bridges fill the word exactly.
- **Fix:** `checked_shr`, nothing beyond when the shift is the word's width.
- **Proof:** `a_pci_route_round_trips` packs and reads back six bridges (`[0xFF, 1, 2, 3, 4, 0xF8]` under bus 0x80), and refuses seven, a count past six, and a byte beyond the count.

No other bug found by review or by the tests below.

## Testing note

- **aml:** 19 tests, 3 of them new:
  - `a_root_ports_own_prt_routes_what_is_behind_it`: a root port with a `_PRT`, a switch below it, a port without one, a port whose `_PRT` has INTA# only, an unnamed bridge;
  - `qemus_q35_has_no_bridge_prt`: every slot and pin as before, also behind an unnamed bridge;
  - `q35_with_the_bridge_ssdt_routes_by_the_bridge`: q35's DSDT with the SSDT; every slot 1-31 and pin by the bridge, the same GSI, trigger and polarity as the swizzle to the root.
- **abi:** 90 tests (the path's packing in `a_pci_route_round_trips`). **Kernel:** `pci::` 26 (`path_to_root` two deep, and on a loop of bridges). The kernel builds for x86_64 and AArch64 with no warning.
- **protocols:** 47 tests; `make idl-check` passes. power and init check for x86_64 (and power for AArch64) with no warning.
- Boots: BOOTS_TBD.
