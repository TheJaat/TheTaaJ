# The `power` protocol

*Version 2. Written by `tools/idl` from `idl/power.idl`.*

Switching the machine off and resetting it (abi::power): between init and the power service, which only init can reach. init sends Off or Reset on the request channel; power sends Button there when the power button is pressed, Hibernate when the lid asks for it, Woke after S3, and Batteries to answer Battery. On a second channel init sends a Description of how this machine is switched off. (init's own "power off" and "reboot" requests, and the kernel's "power" message to init, are init's protocol, not this one.) The power service does not serve Version yet. Version 2 (thermal-1, ec-1, gpe-1): Description grew with PowerInfo - the SSDTs, the EC's ports, the GPE blocks.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Off (request 1)

Switch the machine off (ACPI S5, or PSCI SYSTEM_OFF). Answered only if it did not work: Failed.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |

## Reset (request 2)

Reset the machine (ACPI's reset register or port 0xCF9, or PSCI SYSTEM_RESET). Answered only if it did not work: Failed.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |

## Button (request 3)

From power to init, unasked: the power button was pressed (K15). init switches off as for Off.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |

## Route (request 12)

Where a PCI pin's interrupt arrives (K14), as the firmware's _PRT says: the bus, the slot (device number) and the pin (0-3 for INTA#-INTD#). Answered with Route, or with nothing (no fields) where the firmware says nothing. Whoever holds the device's handle tells the kernel (abi::device::ROUTE).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 12 |
| 1 | bus | u8 |
| 2 | device | u8 |
| 3 | pin | u8 |

## RoutePath (request 13)

Where a PCI pin's interrupt arrives, the bridges above it known (K14's bridges): the root bus; each PCI-to-PCI bridge from the root down, a byte each (device << 3 | function: the first on the root bus, each next on the bus behind the one before; at most abi::power::ROUTE_PATH_BRIDGES), as the kernel's device::PCI_PATH gives them; the slot on the bus behind the last; and the pin (0-3 for INTA#-INTD#). The nearest bridge with a _PRT of its own that has the slot's pin says where it goes, else the pin is swizzled on up, and at the root bus the root's _PRT says - as Route after the kernel's whole swizzle when no bridge has one. Answered as Route is: Routed, or nothing.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 13 |
| 1 | bus | u8 |
| 2 | bridges | bytes8 |
| after | device | u8 |
| after | pin | u8 |

## Routed (a reply)

Route's answer: abi::device::route(gsi, level, active_low) - the global system interrupt in the low 32 bits, bit 32 level-triggered, bit 33 active low.

| Byte | Field | Type |
|---|---|---|
| 0 | route | u64 |

## Failed (a reply)

Why Off or Reset did not work, as text.

| Byte | Field | Type |
|---|---|---|
| 0 | why | text |

## Description (a reply)

How the machine is switched off (abi::PowerInfo, 44 bytes), sent by init on power's second startup channel - not an answer. `kind` is 1 for ACPI, 2 for PSCI; `reset_from_fadt` is 1 or 0. Its handles depend on the fields, so none are listed here: for PSCI, the power handle; for ACPI, the DSDT's memory, then I/O ports for PM1a control, PM1b control if `pm1b_control` is not 0, the SMI command port if `smi_command` is not 0, and the reset port; then, if `sci` is not 0, PM1a's event ports, PM1b's if `pm1b_event` is not 0, and the SCI's interrupt line last.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | dsdt | u64 |
| 9 | dsdt_length | u32 |
| 13 | pm1a_control | u16 |
| 15 | pm1b_control | u16 |
| 17 | pm1_control_length | u8 |
| 18 | smi_command | u16 |
| 20 | acpi_enable | u8 |
| 21 | reset_port | u16 |
| 23 | reset_value | u8 |
| 24 | reset_from_fadt | u8 |
| 25 | pm1a_event | u16 |
| 27 | pm1b_event | u16 |
| 29 | pm1_event_length | u8 |
| 30 | sci | u16 |
| 32 | ssdts | u8 |
| 33 | ec_data | u16 |
| 35 | ec_command | u16 |
| 37 | gpe0_block | u16 |
| 39 | gpe0_length | u8 |
| 40 | gpe1_block | u16 |
| 42 | gpe1_length | u8 |
| 43 | gpe1_base | u8 |

## Hibernate (request 4)

From power to init, unasked (lid-1, suspend-1): the lid asks for the machine to be hibernated. init runs `hibernate image` once the user has said where its passphrase comes from; until then it says so and does nothing.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |

## Woke (request 5)

From power to init, unasked (suspend-1): the machine is back from S3, where every device lost its state. init restarts every driver with a device, a DMA buffer or an interrupt line, and what uses them.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |

## Battery (request 6)

From init to power (battery-2), for the shell's `battery`: the batteries' state. power answers Batteries on the same channel.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 6 |

## Batteries (request 7)

From power to init, the answer to Battery (battery-2), which init passes to the shell. `source`: 0 not known, 1 mains, 2 the battery. `count`: batteries in their bays. `percent`: of all of them together, 255 if not known. `state`: ACPI's _BST bits of any of them (1 discharging, 2 charging, 4 critical). `rate_mw`: their sum, 0 if not known. `minutes`: to empty when discharging, to full when charging, 0xFFFFFFFF if not known.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 7 |
| 1 | source | u8 |
| 2 | count | u8 |
| 3 | percent | u8 |
| 4 | state | u8 |
| 5 | rate_mw | u32 |
| 9 | minutes | u32 |

## Watch (request 8)

From a program on "power.watch" (K159), passed on by init to power as it is: told Event on `events` from now until it is closed - first the state as it is (each lid, the source, the batteries), then each change.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 8 |

Handles, in order: events.

## Event (request 9)

From power to a watcher (K159). `kind`: 1 the power button pressed, 2 a lid (value 1 open, 0 closed), 3 the power source (value 1 mains, 2 the battery), 4 the batteries' charge (value the percent: at each step of 5, and at once at 10 and 5 on battery), 5 about to suspend, 6 back from suspend (value 1) or a suspend that did not happen (value 0), 7 a thermal zone at a trip point (value tenths of a degree Celsius), 8 whether the batteries charge (power-watch-1: value 1 charging, 0 not - on the battery, or on the mains and full or held below full; told after the charge, where one is known). `text`: a line to show.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 9 |
| 1 | kind | u8 |
| 2 | value | u32 |
| 6 | text | text |

## Hold (request 10)

From a watcher to power, on its watch channel (suspend-3, K158): wait for my Ready before each suspend. Sent once; power reads it when a suspend comes. `name`: what power calls it in its log if it does not answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 10 |
| 1 | name | text |

## Ready (request 11)

From a watcher that holds, to power, after Event kind 5 (about to suspend): done - the machine may sleep. power waits 2 s at most for every holder's (abi::power::SUSPEND_WAIT_MS), then suspends anyway and says who did not answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 11 |

## I2cHid (request 14)

From a program on "power.watch" (i2c-hid-1, K220), passed on by init as Watch is: which HID-over-I2C devices (touchpads, touchscreens) the firmware describes. Answered on `answer` with I2cDevices, and the channel closed.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 14 |

Handles, in order: answer.

## I2cDevices (a reply)

I2cHid's answer: devices::i2c_hid::encode's bytes - a count, then each device's controller (PCI device and function, 0xFF 0xFF off PCI), flags (bit 0 a GPIO pin, bit 1 SSCN, bit 2 FMCN), address, speed in Hz, HID descriptor register, GPIO pin, the controller's SSCN and FMCN counts, and its path. A count of 0 where there are none, or no ACPI.

| Byte | Field | Type |
|---|---|---|
| 0 | devices | bytes |

## Thermal (request 15)

From a program on "power.watch" (sysinfo-thermal-1, K243), passed on by init as I2cHid is: what the firmware's ACPI thermal zones say, for `sysinfo`. power runs each zone's _TMP, _CRT, _HOT and _PSV when asked - not polled for this. Answered on `answer` with ThermalZones, and the channel closed.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 15 |

Handles, in order: answer.

## ThermalZones (a reply)

Thermal's answer: devices::acpi_thermal::encode_zones's bytes - a count (at most acpi_thermal::ZONES_TOLD_MAX), then each zone's path (a length byte, then its bytes) and four u32s, little-endian: its temperature (_TMP), critical (_CRT), hot (_HOT) and passive (_PSV) trips, in tenths of a kelvin as ACPI gives them, 0xFFFFFFFF where the firmware gives none or it could not be read. A count of 0 where there are none, or no ACPI. Then, only where power drives a fan (k243-sensors-1), devices::acpi_thermal::encode_thermal adds the fans: a count (1 to acpi_thermal::FANS_TOLD_MAX), then each fan's path (a length byte, then its bytes), a flags byte (bit 0 driven, bit 1 on, bit 2 variable speed, bit 3 percent) and two u32s, little-endian: its level (_FSL) and speed in RPM (_FST), 0xFFFFFFFF where not known. The field's layout grew; the message's did not.

| Byte | Field | Type |
|---|---|---|
| 0 | zones | bytes |

## Savings (request 16)

From a program on "power.watch" (m7-power-1, K247), passed on by init as Thermal is: what each power item saves, for `energy`. power works it out when asked, from the kernel's idle-state counters and the firmware's _CST and _TSS powers (devices::savings). Answered on `answer` with SavingsLines, and the channel closed.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 16 |

Handles, in order: answer.

## SavingsLines (a reply)

Savings's answer: lines of text, each ended by a newline - an item each (the idle states, throttling, the speed cap, what is drawn), with a number only where a measured time and a firmware power stand behind it; empty where power has no firmware (no ACPI).

| Byte | Field | Type |
|---|---|---|
| 0 | lines | bytes |

## PlatformDevices (request 17)

From the gpio driver on its "platform.gpio" or i2chid on its "platform.i2c" (platform-dev-1) - channels init grants those two services alone, never in the registry, never power.watch - passed on by init: the controllers only the ACPI namespace describes that power asked the kernel for and was granted (abi::device::PLATFORM) - AMD's and Intel's GPIO controllers for the gpio driver, AMD's I2C controllers for i2chid. `asker`: 1 the gpio driver, 2 i2chid - written by init from the channel the request came on, whatever the program put there; power tells each asker its own kind of controller only. Answered on `answer` with one PlatformDevice per controller, each carrying a copy of its device handle, then the channel closed. 17: 15 and 16 are m7-power-1's THERMAL and SAVINGS.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 17 |
| 1 | asker | u8 |

Handles, in order: answer.

## PlatformDevice (a reply)

PlatformDevices' answer, one per controller: devices::acpi_pins::Granted's bytes - its kind (1 AMD GPIO, 2 Intel GPIO, 3 AMD I2C), an I2C controller's clock in kHz, its ranges in the grant's pages (offset, length), a GPIO controller's pins HID-over-I2C devices interrupt on (pin, level, polarity), its _HID and its path - and its device handle (registers and its line, no DMA).

| Byte | Field | Type |
|---|---|---|
| 0 | controller | bytes |

Handles, in order: device.

## CanSuspend (request 18)

From a program on "power.watch" (desktop-basics-1), passed on by init as Thermal is: can this machine suspend to RAM? For the desktop menu's Sleep, shown only where it can. Answered on `answer` with SuspendAbility, and the channel closed. 18: 17 is platform-dev-1's PlatformDevices.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 18 |

Handles, in order: answer.

## SuspendAbility (a reply)

CanSuspend's answer: 1 if S3 is there (the DSDT's \_S3 and the kernel's FACS), else 0 - 0 too where power has no firmware (no ACPI).

| Byte | Field | Type |
|---|---|---|
| 0 | can | u8 |

