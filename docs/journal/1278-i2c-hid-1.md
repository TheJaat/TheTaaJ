# i2c-hid-1 (M7, K220): a laptop's touchpad on I2C - found in the firmware, driven, made a pointer

*Journal entry · TheJat-WSL, 2026-12-24. On screen-after-wake-1 (ae0bdc65c); TheKernel i2c-hid-1 on screen-after-wake-1's (8fc5d76). K220, "a laptop's own devices": the I2C-HID part. 628-devices-input-1 built the protocol pieces (the `hid` crate: report descriptors, HID over I2C, the DesignWare controller, all host-tested), and acpi-aml-1 built the interpreter. What was missing was everything that joins them, and MaK-WSL 503 said nothing about it had been decided.*

*TheTaaJ: hid/src/touchpad.rs (new), hid/src/designware.rs, i2c.rs, lib.rs, tests.rs; devices/src/i2c_hid.rs (new), lib.rs, Cargo.toml, testdata/ssdt-touchpad.aml; user/src/bin/i2chid.rs (new), power.rs, init.rs; user/services/i2chid.service (new), list.rs, init.conf; servicefile/src/lib.rs (the fact `i2c`); idl/power.idl, idl/abi.lock (appended), protocols/ (generated); tools/fake-ssdt.py (`--touchpad`), tools/fuzz.sh; fuzz/src/bin/touchpad.rs and i2c_hid.rs (new); docs/items/era-15.md (K220's row).*

*TheKernel: abi/src/lib.rs (`power::I2C_HID = 14`), kernel64/src/programs.rs (`i2chid` built in), kernel64/scripts/thermal-test.sh (boot 9).*

## Why

On every laptop of the last ten years the touchpad is neither PS/2 nor USB. It is a HID device on the chipset's I2C bus, and that bus cannot be enumerated: only the ACPI namespace says a touchpad is there, at which address, and which register holds its HID descriptor. TheTaaJ had the parsers (628) and an AML interpreter (acpi-aml-1), but no program put them together, so a laptop's touchpad did nothing.

## The design

Nothing about it was decided before (MaK-WSL 503), so this is the design, following the driver lane's habits.

- **power finds them** (`devices::i2c_hid::find`), because power alone runs the interpreter.
  - A device whose `_HID`/`_CID` is `PNP0C50`/`ACPI0C50` and whose `_STA` says present.
  - From its `_CRS`: the first `I2cSerialBus` gives the address, speed and controller path; the first `GpioInt` gives the interrupt pin.
  - Its `_DSM` (the HID-over-I2C GUID, function 1) gives the HID descriptor register.
  - The controller's `_ADR` gives its PCI device and function, and its `SSCN`/`FMCN` give the board's measured SCL counts, which Linux prefers to computed ones.
  - A device with a 10-bit address, or with no answer from `_DSM`, is named in the log with the reason.
  - power logs one line per device at its start.
- **The driver asks power** with a new request on `power.watch`: `I2cHid` (14), carrying an answer channel. init passes it on as it passes `Watch` (one more value in the existing check). power answers with `devices::i2c_hid::encode`'s bytes and closes the channel.
  - The request is in idl/power.idl. Its two lines were appended to abi.lock; no existing layout changed.
  - There is a compile-time check that `abi::power::I2C_HID` equals the IDL's opcode, like Route's.
  - This needs no new grant for power and no channel from init to power beyond the existing one.
- **init binds the controllers**: Intel's Serial IO I2C PCI functions, by ID (`hid::designware::lpss::DEVICES`: Sunrise Point through Meteor Lake), are a new row in the device table, `i2chid`, with Kind Input and no DMA.
  - Each controller goes to `i2chid` as a message on `i2chid.devices`, with a copy of its device handle, the way hid's devices are sent.
  - The new fact `i2c` starts it; it is not started on QEMU, which has no such controller.
- **`i2chid`**, for each touchpad on one of its controllers:
  1. Maps BAR 0 and releases Intel's private reset (0x204 = 7, as intel-lpss does).
  2. Sets up the DesignWare controller with the firmware's counts, or ones computed from the chipset's clock. Where the clock is not known it assumes the highest clock (216 MHz), so the bus is never driven faster than asked.
  3. Starts the device: HID descriptor, power on, reset.
  4. Reads and parses its report descriptor.
  5. For a precision touchpad, sets Input Mode 3 (`touchpad::input_mode_report` and `Device::set_feature`); without that feature, or if setting it fails, the pad is read as a mouse.
  6. Polls the input register every tick (10 ms), because the interrupt is a GPIO pin and there is no GPIO driver yet. A pad that fails 100 reads in a row is given up on, and the log says so.
- **The fingers become a pointer** (`hid::touchpad::Motion`). The display gets a mouse's reports; this is Windows' default gesture set, kept small:
  - one finger moves the pointer, crossing the pad is 1600 pixels, and sub-pixel remainders are kept;
  - two fingers scroll, one wheel click per twentieth of the pad's width;
  - pressing the pad is the left button, or the right one if two fingers are down;
  - a tap (under 180 ms, moved under a fiftieth of the pad) is a left click, a two-finger tap a right click;
  - a finger added or lifted starts the motion over, so nothing jumps; a move of more than a quarter of the pad in one frame is taken as a new touch.

## Bugs

- **The simulated touchpad's check for SET_REPORT was wrong** (in the test, not the code). It required `reset`, but the simulation clears `reset` once the reset's end has been read, which comes before any feature can be set. It now checks `powered`.
- **i2chid.service did not name its names channel**: `uses power.watch` needs `grant names send`. servicefile's test of the files init is built with refused the file, before any boot.
- **init's named-handle table length** (188 → 189) and **an unused import** in devices (an `Error` the code no longer used) were found by the build.
- **Fifteen of 33 mutants survived the first tests**, and every survivor was a real gap:
  - a leap test that also passed with half the pad as the limit;
  - sub-pixel remainders carried across a change of fingers;
  - a tap's movement summed rather than taken per frame;
  - a feature report's length counted from its last field's start rather than its end;
  - an X outside the finger collections taken as the pad's range;
  - an SDA hold of 0 written over the controller's own;
  - `_STA`'s other bits taken for "present";
  - a `GpioIo` taken for the interrupt;
  - device 32 accepted;
  - a four-element `SSCN` accepted;
  - five devices and a path longer than PATH_MAX refused only for being cut short;
  - absent counts with non-zero bytes accepted;
  - a path cut in the middle of a character.

  Each now has a test. Three small functions were split out of `find` for this (`wanted`, `gpio_pin`, `pci_of`).

  The one left (`count == self.down` against `>=`) is equivalent: motion needs every finger matched, and a frame with more fingers than the last cannot have them all.
- **`decode` accepted more than one encoding of the same answer**: a pin or counts its flags call absent, with non-zero bytes. The fuzz target's round-trip check (`encode(decode(x)) == x`) would have caught it, and I made decode strict before the run.

## Tests

- hid: 20 tests pass, 5 of them new:
  - `a_touchpads_range_and_its_input_mode_report`;
  - `one_finger_moves_the_pointer_and_keeps_what_is_short_of_a_pixel`;
  - `two_fingers_scroll_and_a_finger_more_is_no_jump`;
  - `the_pad_pressed_is_a_button_and_a_tap_a_click`;
  - `the_input_mode_is_set_with_set_report`, on the simulated DesignWare controller and touchpad, checked byte for byte;
  - `lpss_controllers_are_known_by_id_and_given_the_firmwares_counts`;
  - and one that wild widths and numbers do not panic.
- devices: 166 tests pass. New:
  - i2c_hid's three tests: the touchpad found with its controller on the fake table and the switched-off one left out; paths, counts, `_ADR`, pins and presence; the answer's encoding and every refusal.
  - the device table rows for Sunrise Point's and Tiger Lake's controllers, and Sunrise Point's UART not taken.
- servicefile: 52 and 4 tests pass (a .service file and init.conf changed). abi: 100 tests pass.
- Mutants, 33, run by hand under the 3 GB cap, each run with a timeout: all caught but one equivalent (above).
- Fuzz, 300 s each:
  - `touchpad`: descriptor, Input Mode report, reports into frames and motion;
  - `i2c_hid`: AML into `find`, the round trip, and any bytes as an answer.
- Builds: `cargo check --release` of i2chid, init and power for x86_64-unknown-none and aarch64-unknown-none, 0 warnings, and clippy reports nothing in the new code. The kernel, with `i2chid` built in, for x86_64, AArch64 and LoongArch, 0 warnings.
- thermal-test boot 9 (`sh -n`; its pattern checked against power's line): a second SSDT from `fake-ssdt.py --touchpad 1` is added, and the boot checks:
  - power's `I2C-HID: \_SB_.PCI0.I2C1.TPD0 at 0x15, 400 kHz, on PCI 00:15.1; HID descriptor at 0x20; GPIO pin 0x55; the firmware's SCL counts` line;
  - no line for TPD1;
  - no `[i2chid]` line.
- Not booted.

## Coverage (round 4)

Found in the full test of `night-r5-1` (round 4), which merges this branch with M7's others. Written on MaK-WSL, branch `devices-cover-2`.

- **Evidence**: `make coverage` failed with `devices 99.3% 96.7% 2391 100 16 BELOW ITS FLOOR` (tools/coverage-floor: devices 100).
- **Cause**: 17 lines of `devices/src/i2c_hid.rs` that no host test ran, all ways the firmware can describe a touchpad by halves. The fake SSDT has only a good touchpad and one switched off, so none of these happened:
  - `find`'s three reasons for leaving a device out: no `I2cSerialBus` in its `_CRS` (and the `find_map` arm for other resources), a 10-bit address, and a `_DSM` that gives no register;
  - the register given as a buffer of one or two bytes;
  - `kind`, which names what a bad `_DSM` answered;
  - a count in `SSCN`/`FMCN` that is not an integer.

  Lines 125 and 145 were reported as uncovered even though they are reached; llvm-cov counts each `match` arm and its guard as a region of its own.
- **Fix**: tests only, with no change to the code. `odd_tables.rs` gets `touchpads_the_firmware_describes_by_halves`, which builds the firmware byte by byte, as the file's other tests do (new helpers `buffer`, `returning`, `i2c_bus`). One controller has no `_ADR`, an `SSCN` holding a string, and a good `FMCN`. Seven `PNP0C50` devices hang off it:
  - an I/O port only;
  - a 10-bit address;
  - a `_DSM` answering a two-byte buffer, which is taken as register 0x120;
  - a `_DSM` answering a string;
  - a `_DSM` answering a package;
  - a `_DSM` answering a one-byte buffer holding 0;
  - a `_DSM` answering a `RefOf` the controller.

  The test checks the one touchpad found field by field (no PCI, register 0x120, `standard` None, `fast` as given) and each of the six problem lines word for word.
- **Proof**: `python3 tools/coverage.py devices` gives `devices 100.0% 97.1% 2391 100`, so every line now runs. Ten hand mutations on the newly covered lines were each caught by the new test:
  - `if ten_bit` changed to `if false`;
  - the buffer's high byte dropped;
  - the buffer's non-zero check removed;
  - each of `kind`'s three names swapped;
  - a non-integer count taken as 2;
  - each of the three problem lines removed or turned into a register of 0.

  All 171 devices tests pass.
- **Seen on the way, not changed**: a `_DSM` with no `Return` gives Integer 0 here, and `find` takes 0 as the descriptor register. A buffer of zeros is refused, so the two forms of 0 are handled differently. Linux's i2c-hid-acpi also takes any integer. This is left as it is, and the test does not use that form.

## What is still missing

- **Real hardware**: none of this has met a touchpad. The places most likely to need a fix on the first laptop:
  - the Input Mode report (some pads want the surface and button switches in another report);
  - clocks on Ice Lake and later (FMCN is what makes them right);
  - pads that keep the interrupt line asserted until read.
- **The GPIO interrupt**: a driver for the chipset's pin controller (INT34BB, INTC1055...). Until then, polling every 10 ms costs a hundred short I2C reads a second.
- **AMD's and pre-Skylake Intel controllers**: these are ACPI-only devices (`AMDI0010`, `INT33C2`...) with no PCI function, so they would need power to hand over their MMIO.
- **Several devices on one controller**: only the first is driven, and the log says so.
- **Touchscreens on I2C**: read as a mouse; usb-touch-1's frames would suit them.
- **USB precision touchpads**: `report::pointing` still calls them absolute pointers. `hid::touchpad::Motion` is the piece usbhid could use.
- **The motion's numbers** (1600 pixels across, the tap's 180 ms) could become settings.

## Testing note

Not booted.

- Host:
  - `cd hid && cargo test`; `cd devices && cargo test`; `cd servicefile && cargo test`;
  - `python3 tools/coverage.py devices`: 100% of lines (devices-cover-2);
  - `make idl` leaves no change (protocols/ is as generated);
  - `tools/fuzz.sh run 300 touchpad i2c_hid`.
- Boots:
  - `thermal64-test` boot 9: power's `I2C-HID: ... TPD0 ...` line, none for TPD1, no `[i2chid]`;
  - every boot: `[init] started:` unchanged (no `i2chid` on QEMU), and power's other lines unchanged.
- On a laptop with an Intel Skylake-or-later chipset:
  - power's `I2C-HID:` line names the touchpad;
  - `[i2chid] 15.1: a DesignWare controller (FIFOs ...)`, then `... a precision touchpad - polled every 10 ms`;
  - the pointer moves with one finger, two scroll, tapping clicks.
