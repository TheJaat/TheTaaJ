# The firmware's thermal zones (thermal-1: K243)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09, Track C's wave 5. Stacked on `power-2` (K157's speed control) and Track E's `acpi-aml-1` (the AML interpreter, merged into this branch). The power service now loads the firmware's AML, the DSDT and every SSDT, finds its thermal zones and watches them every 2 s. It switches fans on at their active trip points, holds the CPU at the saver profile while a zone asks for passive cooling, and at the critical trip asks init for a clean power-off.*

## Why

K243: a laptop that runs hot needs three things from the system. It must turn its fans on, slow the CPU, and, at the firmware's critical temperature, switch off before the hardware does it uncleanly. All three are described in ACPI's thermal zones (`_TMP`, `_CRT`, `_HOT`, `_PSV`, `_ACx`/`_ALx`). Until now TheTaaJ read the DSDT only for the sleep types (`_S5`), and never ran AML.

## The design

- **The kernel hands over the SSDTs.** Thermal zones, batteries and most of a laptop's devices sit in SSDTs, not the DSDT.
  - `Acpi::find_all` lists every table with a given signature.
  - The kernel copies every SSDT (up to `PowerInfo::SSDTS_MAX`, 64) into **one** memory object, one table after another from its first byte. Each table's length is in its header, so `power` needs no addresses.
  - It hands that object over read only, right after the DSDT's handle: one handle however many SSDTs there are (bug 5). `PowerInfo` gains `ssdts` (SIZE 33), and `handles()` counts the object once.
- **init passes them on with READ,** like the DSDT (bug 1).
- **`power` loads the AML** (`Firmware::load`): the DSDT first, then each SSDT, into one `aml::Interpreter`.
  - Its host (`NoMachine`) gives AML no ports or memory, so `_TMP` methods that read an embedded controller fail cleanly. See "What is still missing".
  - It lists the `ThermalZone` objects (`acpi_thermal::zones`).
- **Every `LOOK_TICKS` (2 s), `power` reads each zone** (`acpi_thermal::read`: `_TMP`, `_CRT`, `_HOT`, `_PSV`, `_AC0..9` with `_AL0..9`). Its `Policy::step` turns the readings into actions. It acts only on changes, with 2 °C of hysteresis so that a reading hovering at a trip point does not flap:
  - **fan:** at or over `_ACx`, each device in `_ALx` is switched on. A fan device (PNP0C0B) is switched through its `_PR0` power resources (`_ON`/`_OFF`), or else through `_PS0`/`_PS3`. Under the trip minus the hysteresis, the fan goes off again.
  - **passive:** at or over `_PSV`, `power` tells the kernel `THERMAL_SLOW` (ENERGY_INFO, which needs the `system` handle: `grant system none` in `power.service`). The kernel then holds the CPU at the saver profile whatever profile was chosen, and the shell's `profile` says why. Under the trip, `THERMAL_NORMAL`.
  - **critical:** at or over `_CRT`, `power` logs the temperature and sends itself the power button. That goes through init's ordered shutdown, the same path as a press (init is Track C's now), and ends in ACPI S5.
- **The profile in force** is now worked out in one place, `kernel64::energy::effective(chosen, auto, on_battery, slowed)`:
  - the ENERGY_INFO answer gains a flags word (`WORDS` 9; `FLAG_AUTO`, `FLAG_ON_BATTERY`, `FLAG_SOURCE_KNOWN`, `FLAG_SLOWED`);
  - there is a new `PROFILE_AUTO` (3), which battery-1 uses;
  - there are new requests `SOURCE_MAINS`/`SOURCE_BATTERY`/`THERMAL_SLOW`/`THERMAL_NORMAL`.

## Testing without thermal zones

QEMU's machines have no thermal zone, so the test gives them one. `tools/fake-ssdt.py` assembles an SSDT by hand (AML bytes, no `iasl` needed on either laptop). It contains:
- a thermal zone `\_TZ.TZ00` whose temperatures come from the command line;
- a fan `\_SB.FAN0` (PNP0C0B) with a power resource `\_SB.PFAN`;
- optionally a battery and an AC adapter, for battery-1.

Its output is used in two places:
- **host tests:** `devices/testdata/ssdt-thermal-*.aml` (checked in; `README.md` gives the commands that made them) are read by `acpi_thermal`'s 4 tests through the real interpreter;
- **a new boot test,** `thermal64-test` (TheKernel's `scripts/thermal-test.sh`). It builds the SSDT at run time and gives it to QEMU with `-acpitable file=...`, so SeaBIOS adds it to the RSDT:
  - **boot 1, warm** (70 °C; critical 100, passive 60, active 40). Expected: the fan switched on (`\_SB_.PFAN._ON_`), passive cooling on, and the shell's `profile` answering `saver (held at the saver: a thermal zone asks for passive cooling)`.
  - **boot 2, hot** (105 °C, over its critical 100). Expected: `switching off, through init`, then the kernel's `[power] switching off: sleep type ... (ACPI S5)`.

## What changed

- **TheKernel:**
  - abi: the energy constants, `WORDS` 9, `PowerInfo.ssdts`;
  - `energy.rs`: `effective`, and the test `the_profile_in_force`;
  - `energies.rs`: the choice, auto, source and slowed state, and the flags word;
  - `acpi.rs`: `find_all`;
  - `power.rs`: the SSDT copies;
  - `scripts/thermal-test.sh` (new).
- **TheTaaJ:**
  - `devices/src/acpi_thermal.rs` (new), `devices/testdata/`, and `tools/fake-ssdt.py`;
  - `devices/src/power.rs`: the `AUTO` profile;
  - `user/src/bin/power.rs`: `Firmware`, `look`, the timed wait;
  - `user/src/bin/init.rs`: READ on the SSDTs;
  - `user/src/bin/shell.rs`: `profile auto` and the reason taken from the flags;
  - `user/services/power.service`: `grant system none`;
  - the Makefile: `thermal64-test`, in `TEST64_PARTS`.

## How I checked it

- **Host tests:** `devices` `acpi_thermal` 4 passed; TheKernel's abi 62 and `energy` 6 passed.
- **`thermal64-test`, under the lock (KVM): passed** (after bug 1). Boot 1:
  ```text
  [power] ACPI: DSDT loaded (8878 bytes)
  [power] ACPI: SSDT loaded (205 bytes)
  [power] ACPI: the firmware's AML loaded (381 names); 1 thermal zones
  [power] thermal: \_TZ_.TZ00 at 70.0 °C, critical 100.0 °C, passive 60.0 °C, active 0 40.0 °C (\_SB_.FAN0)
  [power] thermal: \_TZ_.TZ00 at 70.0 °C - passive cooling on: the CPU held at the saver profile
  [power] thermal: \_TZ_.TZ00 at 70.0 °C - fan \_SB_.FAN0 on (\_SB_.PFAN._ON_)
  profile: saver (held at the saver: a thermal zone asks for passive cooling) - ...
  ```
  Boot 2:
  ```text
  [power] thermal: \_TZ_.TZ00 at 105.0 °C, at or over its critical 100.0 °C - switching off, through init
  [init] the power button was pressed: switching off
  [power] switching off: sleep type 0/0 into PM1 control (ACPI S5)
  ```
- **The touched tests, under the lock:** `boot64-test` and `aarch64-power-test` passed at once. `power64-test`, `top64-test` and `aarch64-top-test` failed on their own expected text (bugs 3 and 4), and passed after the patterns were updated.

## Bugs

1. **The SSDTs were handed over but never read.** *Evidence:* the kernel logged `1 SSDTs`, yet `power` said `the firmware's AML loaded (366 names); 0 thermal zones`. A host probe loading the same q35 DSDT and the SSDT found the zone. A diagnostic line then showed `an SSDT could not be mapped (AccessDenied)`. *Cause:* init copies the power handles for `power` with rights by position: READ only for handle 0 (the DSDT), RECEIVE for the SCI's line, and nothing for ports. The SSDTs, at 1..=ssdts, got no READ. *Fix:* READ for every handle up to `ssdts`. *Proof:* the next run found the zone; see above.
2. **`devices` had no `alloc`.** *Evidence:* the first build of `acpi_thermal` failed (`alloc::vec` not found). *Cause:* the crate had never needed the heap. *Fix:* `extern crate alloc;` in `devices/src/lib.rs`. *Proof:* it builds; the host tests pass.

3. **`power64-test` expected the kernel's old line.** *Evidence:* "the kernel did not hand on the PC's PM1a control, the DSDT and 0xCF9"; the log has `... DSDT 8706 bytes at 0x1ffe0040, 0 SSDTs, SCI on IRQ 9 ...`. *Cause:* the kernel's line now counts the SSDTs. *Fix:* both patterns in `power-test.sh` accept `N SSDTs, `. *Proof:* the rerun passed.
4. **`top64-test` and `aarch64-top-test` expected `profile auto`'s old reason** ("no battery is read yet - K17"). *Cause:* the reason now comes from the kernel's flags, and with no adapter or battery reported it says "no AC adapter or battery found, so balanced". *Fix:* the pattern in `top-test.sh`. *Proof:* both reruns passed.

5. **A handle per SSDT would have taken the power service away from every laptop.** *Evidence:* found while planning ec-1. A message carries at most `MESSAGE_HANDLES_MAX` (8) handles. A typical laptop's FADT has an SMI port and an SCI, so without SSDTs it already needs 6 (the DSDT, PM1a control, SMI, reset, PM1a events, the SCI's line). A laptop has 5 to 15 SSDTs, so the "power" message would need 11 to 21 handles. init refuses such a description (`count <= POWER_HANDLES`), so `power` would get nothing: no switching off, no power button. QEMU's machines, with one fake SSDT (7 handles), never showed it. *Cause:* the first design gave each SSDT a memory object and a handle of its own. *Fix:* one object holds all the SSDTs, one after another, and costs one handle (abi, the kernel's `power.rs`, init's rights, `power`'s reading). If even that one does not fit (a machine with PM1b control, an SMI port, the SCI and both event blocks: 8 without it), the kernel says so and leaves the SSDTs out, keeping sleep and the button. *Proof:* `thermal64-test`'s boot 1 now has three SSDTs, the warm one and two empty ones, which needed 9 handles before; it passes with 7. The abi test checks 40 SSDTs cost one handle.


6. **The power protocol's test no longer built** (found 2026-12-10, while adding battery-2's request). `protocols/src/tests_nic_power.rs` builds `abi::PowerInfo` literally and checks that the IDL's `Description` writes the same bytes. This branch added `ssdts` to PowerInfo (33 bytes), so the literal missed a field and the sizes differed. `make kernel64-test` did not build, but the fileserver's error (mailbox 63) came first and hid this one. *Cause:* I ran the crates I changed, not every crate that uses the struct. *Fix:* `idl/power.idl` is now version 2. Its Description gains `ssdts: u8`, and the version-2 layouts were appended to `idl/abi.lock` by `make idl`. Version 1's lines stay as released. The test gives the field. protocols is TheJat-WSL's, and this was announced in mailbox 71. *Proof:* `make idl-check` passes, and protocols' 41 tests pass. ec-1 and gpe-1 change the same version-2 Description as PowerInfo grows. That version was never released (it is not on main), so those lines are replaced rather than added to.

## What is still missing

- **Real `_TMP` methods** usually read an embedded controller (EC) or SMBus through an OperationRegion. `power`'s AML host gives no ports or memory yet, so on such a laptop the zone's temperature cannot be read, and `power` says so once. The EC driver (a next item) is what makes real laptops work. The fake SSDT's `_TMP` returns a Name's value.
- **`_SCP`** (choosing active or passive cooling) and **`_TC1`/`_TC2`/`_TSP`** (the passive formula) are not used. Passive cooling is all-or-nothing: the saver profile.
- **Notify(TZ, 0x80)** from the firmware (the SCI) is not handled. Zones are polled every 2 s, and the zone's `_TZP` is ignored.

## Testing note

`thermal64-test` (new, in `TEST64_PARTS` after `aarch64-top-test`): two short BIOS boots with a fake SSDT through `-acpitable`. It needs `python3` on the host (already needed by other tools). The ENERGY_INFO answer grew to 9 words, so `sysinfo`, `top` and `profile` were rechecked (see above).
