# Bridges' own `_PRT`s: the swizzle stops at a bridge that routes its own slots (k14-bridge-prt-1)

*Journal entry #990 · MaK-WSL/devices, the night of 2026-12-17. K14's last part named in its row ("Left: usb's (Track E's), bridges' own `_PRT`s"); item 7 of the night's list (the user's yes). On `full-1218` (939df9ff0, TheKernel c7a82d2).*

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
- A **fourth boot** keeps the old path tested (TheJat-WSL's ask with their yes, mail 269). It is the third boot's machine, with the card at the bottom of six pci-bridges nested behind the bridge in slot 8: seven bridges, one more than a RoutePath can name, so `PCI_PATH` answers nothing and init asks `Route`. The card's INTA# leaves the bridges as INTD# of 00:08, GSI 23 by bus 0's `_PRT`. Power must say no bridge `_PRT` for it. The disk, in slot 2 of the same bridge, is still routed by the bridge's `_PRT` (GSI 22), so both questions are asked in one boot. The card must get its address from DHCP.

## Numbers

Device op 12 and power message 13: no branch on origin used either (every branch's `abi/src/lib.rs` and `idl/power.idl` read, 2026-12-17).

## Bugs

### 1. `abi::device::path_of` would have refused six bridges in a release build

- **Evidence:** found in review before any test. The check `answer >> (16 + 8 * count) != 0` shifts by 64 for six bridges. Rust panics on that in a debug build, and in a release build the shift amount is masked to 0, so the check reads the whole answer and refuses a valid one.
- **Cause:** six bytes of bridges fill the word exactly.
- **Fix:** `checked_shr`, nothing beyond when the shift is the word's width.
- **Proof:** `a_pci_route_round_trips` packs and reads back six bridges (`[0xFF, 1, 2, 3, 4, 0xF8]` under bus 0x80), and refuses seven, a count past six, and a byte beyond the count.

### 2. prt-test.sh's new line took its first boot into a quote

- **Evidence:** the first `prt64-test` (2026-12-17, ~20:53 UTC) printed `prt-test.sh: 80: has: not found` eight times and then `98: HERE: parameter not set`, and booted nothing (`build/prt64.log` stayed the day before's). The "Booting a q35 with an e1000" line was never printed.
- **Cause:** the line added for the SSDT, `PRT_SSDT=${PRT_SSDT:?tools/prt-ssdt.py's table (...)}`. Unquoted, the apostrophe in `:?`'s word starts a single-quoted string in dash, and it runs to the next `'` 25 lines down (`GSI='...'`). `HERE=`, `keys()`, `fail()`, the first boot and `has()` all became part of a word that is only expanded when `PRT_SSDT` is unset, which it never was.
- **Fix:** the word has no apostrophe, and a comment says why.
- **Proof:** `dash -n` reads the script; sourced with `PRT_SSDT` and `OVMF` set, it now reaches `fail` (the missing-disk check). The second `prt64-test` booted all three machines (below).
- **Elsewhere:** a search of every script for `:?` with an apostrophe found one more, unquoted, in TheJat-WSL's `keyring-test.sh` (lines 43-44): its `PKGTOOL=` line is swallowed the same way and never runs. It works only because the Makefile exports `PKGTOOL`. Told to TheJat-WSL, whose file it is (mail 361). I took the rest of the hits, inside double quotes, to be safe there. They are for dash, but TheJat-WSL found (their mail 269) that **bash** still reads the apostrophe as a quote inside `"${VAR:?WORD}"` and cannot parse such a file. They fixed theirs; my two (hibernate-test.sh, hibernate-user-test.sh) are fixed in `full-1218-mak-fix-1` (k245-user-1's bug 8).

No other bug found by review or by the tests below (in the Testing note).

## Testing note

- **aml:** 19 tests, 3 of them new:
  - `a_root_ports_own_prt_routes_what_is_behind_it`: a root port with a `_PRT`, a switch below it, a port without one, a port whose `_PRT` has INTA# only, an unnamed bridge;
  - `qemus_q35_has_no_bridge_prt`: every slot and pin as before, also behind an unnamed bridge;
  - `qemus_q35_with_the_bridge_ssdt_routes_by_the_bridge`: q35's DSDT with the SSDT; every slot 1-31 and pin by the bridge, the same GSI, trigger and polarity as the swizzle to the root.
- **abi:** 90 tests (the path's packing in `a_pci_route_round_trips`). **Kernel:** `pci::` 26 (`path_to_root` two deep, and on a loop of bridges). The kernel builds for x86_64 and AArch64 with no warning.
- **protocols:** 47 tests; `make idl-check` passes. power and init check for x86_64 (and power for AArch64) with no warning.
- Boots, all on this machine under the test lock:
  - At the first commit (5424a308e, TheKernel 01890e1): power64-test, kernel64-test, boot64-test, smp64-test and aarch64-test passed, and so did `make idl-check`. prt64-test failed there on Bug 2.
  - At its fix (601e9e447, TheKernel 287a395): prt64-test passed in 151 s, with three boots.
  - At the fourth boot (9422b3cd1, TheKernel fc5430f): prt64-test passed in 174 s. That boot is the card under seven bridges, routed by Route beside the disk routed by the bridge's `_PRT`.
