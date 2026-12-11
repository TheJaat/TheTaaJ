# The `power` protocol

*Version 2. Written by `tools/idl` from `idl/power.idl`.*

Switching the machine off and resetting it (abi::power): between init and the power service, which only init can reach. init sends Off or Reset on the request channel; power sends Button there when the power button is pressed. On a second channel init sends a Description of how this machine is switched off. (init's own "power off" and "reboot" requests, and the kernel's "power" message to init, are init's protocol, not this one.) The power service does not serve Version yet. Version 2 (thermal-1, ec-1, gpe-1): Description grew with PowerInfo - the SSDTs, the EC's ports, the GPE blocks.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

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

How the machine is switched off (abi::PowerInfo, 37 bytes), sent by init on power's second startup channel - not an answer. `kind` is 1 for ACPI, 2 for PSCI; `reset_from_fadt` is 1 or 0. Its handles depend on the fields, so none are listed here: for PSCI, the power handle; for ACPI, the DSDT's memory, then I/O ports for PM1a control, PM1b control if `pm1b_control` is not 0, the SMI command port if `smi_command` is not 0, and the reset port; then, if `sci` is not 0, PM1a's event ports, PM1b's if `pm1b_event` is not 0, and the SCI's interrupt line last.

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

