# The embedded controller (ec-1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C's wave 6. Stacked on `battery-1`. TheTaaJ now drives a laptop's ACPI embedded controller (EC): the kernel hands its two ports to `power`, and the AML interpreter's `EmbeddedControl` regions read and write through the EC protocol. That is what most laptops' `_TMP` and `_BST` read, so thermal-1's zones and battery-1's batteries can now be read on real hardware, not only from the tests' fixed values. The EC's events (`_Qxx`) are queried and run.*

## Why

thermal-1 and battery-1 found every zone and battery and read them through the AML interpreter. On QEMU, with the test's fixed values, that works. On a laptop, `_TMP` and `_BST` are methods that read the EC: an `OperationRegion (ECOR, EmbeddedControl, 0, 0xFF)` and its fields. `power`'s AML host served no space, so those reads failed and the zone said "its temperature cannot be read". The EC is the gap between the tests and real laptops.

## The design

- **The protocol: `devices::acpi_ec`** (ACPI 6.5, 12.2-12.3), over two ports: data (0x62) and command/status (0x66).
  - **Status bits:** OBF (a byte to read), IBF (the EC has not yet taken the last byte), SCI_EVT (an event waits).
  - **Read (0x80):** wait until IBF is clear, then send the command; wait, then send the address; wait until OBF is set, then read the byte.
  - **Write (0x81):** wait until IBF is clear before each of the command, the address and the byte, and once more after the byte.
  - **Query (0x84):** sent only when SCI_EVT is set. The answer is the `_Qxx` to run; 0 means none.
  - **Every wait is bounded:** `SPINS` status reads, about 0.5 s at ~1 µs a port read, the same as Linux's `ec_delay`. A wait that runs out is a `Timeout` naming what was waited for.
  - **Death after `FAILS_MAX` (3) timeouts in a row:** the EC is then taken for dead and every access fails at once. A broken EC costs a moment once, not ~1.5 s every 2 s for ever.
  - **No EC at all:** a status of 0xFF means nothing is at the ports. No EC shows that state (bit 7 is reserved), and it is what ports with nothing behind them read. `probe` checks it before anything is sent.
  - **A late answer is flushed:** a byte left in the output buffer is read and thrown away before each command, so a reply that came after its wait timed out is not taken for the next reply.
  - **Wider fields:** region accesses of 16 to 64 bits are made of byte accesses, least significant byte first, within the EC's 256 bytes.
- **The AML host: `acpi_ec::Board`** serves `EmbeddedControl` through the EC and refuses every other space. `find` gives the PNP0C09 device's path and its `_CRS` ports; `connect` runs `_REG (3, 1)`, because many firmwares return a dummy value until `_REG` says the region works.
- **The kernel finds the ports** (TheKernel's `power.rs`, `embedded_controller`):
  - from the ECDT, when there is one (its registers in I/O space);
  - else, when the DSDT or an SSDT names a PNP0C09 device (the EISA id's bytes, or the string), the PC's 0x62/0x66. The kernel runs no AML, so it cannot read `_CRS` itself.

  It hands them over as two one-port handles: `PowerInfo` gains `ec_data` and `ec_command` (SIZE 37). `power` uses the ports only if the device's `_CRS` names the same ones, and says why not otherwise.
- **Handle budget, again** (see thermal-1's bug 5): a message carries at most 8 handles. A laptop's DSDT, SSDTs, PM1a control, SMI port, reset, two EC ports, PM1a events and the SCI's line would make 9. `PowerInfo::port_ranges` now merges port ranges that touch, and the kernel builds the port handles from it, so the kernel and init count the same way.
  - A laptop's PM1a event and control blocks sit side by side (0x1800/0x1804 on Intel's chipsets, 0x600/0x604 on QEMU's), so they become one handle, and the laptop fits in 8.
  - Port handles are not positional: `power` enables them all. Only the DSDT (first), the SSDTs (second) and the SCI's line (last) have places.
  - If the EC still does not fit, the kernel says so and leaves it out.
- **`power`:**
  - `Firmware::connect_ec` finds, checks, probes and connects the EC, and says each outcome;
  - every look (2 s), `look_at_events` queries while SCI_EVT is set (at most 8 a look) and runs each `_Qxx`, then the zones and batteries are read through the EC;
  - an EC that dies is said once.

## What is tested, and how

QEMU has no EC. So there are three levels of test:

1. **The protocol, on a simulated EC** (`acpi_ec`'s tests). The simulation has a register file and the protocol's state machine. It asserts that no byte is ever written while IBF is set, and it can be made to misbehave:
   - **byte and wider reads and writes,** and addresses past 255 refused;
   - **a slow EC** (200 status reads before each byte is taken) is waited for;
   - **a stuck EC** (IBF never clears): a timeout naming the wait, death after 3, and nothing more read from the ports once dead;
   - **a mute EC** (it takes the bytes but never answers): a timeout on the reply. Then its late byte is flushed, and the next read gets its own reply;
   - **no EC** (0xFF): `probe` refuses it;
   - **queries** come in order, then none; and the `_Qxx` method's name;
   - **the ECDT's ports and `_CRS`'s.**
2. **AML through the EC** (`aml_reads_through_the_ec`). The fake SSDT `devices/testdata/ssdt-ec.aml` has, made the way firmware does it:
   - an EC device with `_CRS`, `_GPE`, `_REG` and `_Q50`, and an EmbeddedControl region with fields TMPC and BRMC;
   - a zone whose `_TMP` method computes deci-kelvins from TMPC;
   - a battery whose `_BST` stores BRMC into its package (`Store (BRMC, Index (PBST, 2))`).

   The test checks, in order:
   - before `_REG`, the zone is unreadable, and refused cleanly;
   - after it, `_REG` has run (ECOK = 1), the zone reads 45 °C from the EC's register, and the battery's remaining capacity reads 12345 mWh;
   - an event runs `_Q50` (QHIT = 1);
   - an EC that sticks makes the zone unreadable 3 times, after which the EC is taken for dead.
3. **A boot with an EC declared and none there** (`thermal64-test`'s boot 4). It uses the same kind of SSDT via `-acpitable`:
   - the kernel hands 0x62/0x66 (`EC 0x62/0x66 (a PNP0C09 device: the PC's ports)`);
   - `power` finds that nothing answers (`status 0xff`), says so and does not wait;
   - the zone is unreadable;
   - the shell answers.

   This is the real code at real (empty) ports, on the case every desktop and VM with a stray PNP0C09 is in.

**What only hardware can verify:**
- that a real EC answers this code: the timing, burst mode not being needed, and the actual registers;
- that the 0.5 s bound suits real ECs, some of which are slow while their firmware is busy;
- that `_Qxx` methods doing more than storing a name work: they Notify, and they read other regions;
- that the ECDT and `_CRS` of real machines give these ports.

The interpreter and the protocol are tested. Their meeting with a real chip is not. The first laptop boot should show `[power] EC ... status 0x.., its regions read through it` and a real temperature.

## What changed

- `devices/src/acpi_ec.rs` (new), `devices/src/lib.rs`, `devices/testdata/ssdt-ec.aml`, and the testdata README.
- `tools/fake-ssdt.py`: `--ec 1` (the EC device and region; the zone's `_TMP` and the battery's `_BST` read it).
- `user/src/bin/power.rs`: `EcPorts`, `Machine` (`acpi_ec::Board`) replacing `NoMachine`; `connect_ec`, `look_at_events`.
- TheKernel:
  - abi: `PowerInfo.ec_data`, `ec_command`, SIZE 37, `port_ranges`, and `handles()` from them;
  - `power.rs`: `embedded_controller`, and the port handles built from `port_ranges`;
  - `scripts/thermal-test.sh`: boot 4.

## How I checked it

- **Host tests:** `devices` 23 passed (`acpi_ec` 8, `acpi_battery` 3, `acpi_thermal` 4, and the rest); TheKernel's abi 62 passed.
- **Under the lock (KVM):** `thermal64-test` (4 boots), `power64-test`, `boot64-test` and `aarch64-power-test` passed. Boot 4:
  ```text
  [acpi] power: ..., 1 SSDTs, EC 0x62/0x66 (a PNP0C09 device: the PC's ports), SCI on IRQ 9, PM1a events 0x600 - handed to init
  [power] EC \_SB_.EC0_ at 0x62/0x66: nothing answers (status 0xff) - its regions are not read
  [power] ACPI: the firmware's AML loaded (392 names); 1 thermal zones, 0 batteries, 0 AC adapters
  [power] thermal: \_TZ_.TZ00: its temperature cannot be read (_TMP)
  profile: balanced - the CPU's own choice, ...
  ```

## Bugs

1. **The fake `_BST` first put the EC's field name inside the Package.** *Evidence:* the AML test read the battery's remaining capacity as None, while the zone's `_TMP` read 45 °C through the same EC. *Cause:* a name inside a Package is a reference and is not read (ACPI 19.6.102), so the element was a name, not a number. Firmware stores the value into the package at each call. *Fix:* the fake does what firmware does: `Store (\_SB.EC0.BRMC, Index (PBST, 2)); Return (PBST)`. *Proof:* the test reads 12345.
2. **The EC's two ports would have made a laptop's power message 9 handles, over the 8 a message can carry.** *Evidence:* the abi test, written for a typical laptop (SMI port, SCI, SSDTs, EC), came to 9. *Cause:* one handle per port range, though PM1a's event and control blocks are adjacent. *Fix:* `port_ranges` merges ranges that touch; the kernel and init both count from it. *Proof:* the abi test gives 8 for that machine. `thermal64-test`'s boot 4 (with the EC) and `power64-test` pass, as do boots 1-3.
3. **The kernel's `PowerInfo` was missing the new fields** (a build error, E0063). *Fix:* `ec_data`/`ec_command` start at 0 and are set once the EC is found.

## What is still missing

- **The SCI's GPE.** The EC's `_GPE` names a general-purpose event bit, and its events should arrive as an interrupt. The kernel hands no GPE block (the FADT's GPE0_BLK), so `power` polls SCI_EVT every 2 s instead. The lid, hot keys and AC plug events are therefore seen within 2 s, not at once. Next step: the GPE block's ports in `PowerInfo`, which may need another handle merged.
- **Burst mode** (0x82/0x83), for many bytes at once, is not used: every byte is a full transaction. It is correct, just slower for wide fields.
- **The global lock** (a field declared `Lock`) is not taken. On machines where SMM also uses the EC, firmware expects the OS to take it.
- **An EC whose `_CRS` names other ports than 0x62/0x66, with no ECDT,** is not used: the kernel would have to hand those ports, and it runs no AML.
- **SMBus-over-EC** (smart batteries, ACPI 13) is not read.

## Testing note

- `thermal64-test` has a fourth boot (about 30 s), with an EC declared and none there.
- The host tests of `devices` cover the protocol on a simulated EC (8 tests with the AML one).
