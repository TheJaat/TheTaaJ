/* The `power` protocol, version 2. Switching the machine off and resetting it (abi::power): between init and the power service, which only init can reach. init sends Off or Reset on the request channel; power sends Button there when the power button is pressed, Hibernate when the lid asks for it, Woke after S3, and Batteries to answer Battery. On a second channel init sends a Description of how this machine is switched off. (init's own "power off" and "reboot" requests, and the kernel's "power" message to init, are init's protocol, not this one.) The power service does not serve Version yet. Version 2 (thermal-1, ec-1, gpe-1): Description grew with PowerInfo - the SSDTs, the EC's ports, the GPE blocks.
 * Written by tools/idl from idl/power.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_POWER_H
#define TAAJ_PROTOCOL_POWER_H

#include <taaj/wire.h>

#define POWER_VERSION 2
#define POWER_OP_VERSION 0
#define POWER_OP_OFF 1
#define POWER_OP_RESET 2
#define POWER_OP_BUTTON 3
#define POWER_OP_ROUTE 12
#define POWER_OP_ROUTE_PATH 13
#define POWER_OP_HIBERNATE 4
#define POWER_OP_WOKE 5
#define POWER_OP_BATTERY 6
#define POWER_OP_BATTERIES 7
#define POWER_OP_WATCH 8
#define POWER_OP_EVENT 9
#define POWER_OP_HOLD 10
#define POWER_OP_READY 11
#define POWER_OP_I2C_HID 14
#define POWER_OP_THERMAL 15
#define POWER_OP_SAVINGS 16
#define POWER_OP_PLATFORM_DEVICES 17
#define POWER_OP_CAN_SUSPEND 18

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t power_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Switch the machine off (ACPI S5, or PSCI SYSTEM_OFF). Answered only if it did not work: Failed. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_off_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    return at;
}

/* Reset the machine (ACPI's reset register or port 0xCF9, or PSCI SYSTEM_RESET). Answered only if it did not work: Failed. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_reset_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    return at;
}

/* From power to init, unasked: the power button was pressed (K15). init switches off as for Off. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_button_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    return at;
}

/* Where a PCI pin's interrupt arrives (K14), as the firmware's _PRT says: the bus, the slot (device number) and the pin (0-3 for INTA#-INTD#). Answered with Route, or with nothing (no fields) where the firmware says nothing. Whoever holds the device's handle tells the kernel (abi::device::ROUTE). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_route_encode(unsigned char *out, size_t room, uint8_t bus, uint8_t device, uint8_t pin)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 12))
        return 0;
    if (!taaj_put_u8(out, room, &at, bus))
        return 0;
    if (!taaj_put_u8(out, room, &at, device))
        return 0;
    if (!taaj_put_u8(out, room, &at, pin))
        return 0;
    return at;
}

/* Where a PCI pin's interrupt arrives, the bridges above it known (K14's bridges): the root bus; each PCI-to-PCI bridge from the root down, a byte each (device << 3 | function: the first on the root bus, each next on the bus behind the one before; at most abi::power::ROUTE_PATH_BRIDGES), as the kernel's device::PCI_PATH gives them; the slot on the bus behind the last; and the pin (0-3 for INTA#-INTD#). The nearest bridge with a _PRT of its own that has the slot's pin says where it goes, else the pin is swizzled on up, and at the root bus the root's _PRT says - as Route after the kernel's whole swizzle when no bridge has one. Answered as Route is: Routed, or nothing. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_route_path_encode(unsigned char *out, size_t room, uint8_t bus, const void *bridges, size_t bridges_length, uint8_t device, uint8_t pin)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 13))
        return 0;
    if (!taaj_put_u8(out, room, &at, bus))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, bridges, bridges_length))
        return 0;
    if (!taaj_put_u8(out, room, &at, device))
        return 0;
    if (!taaj_put_u8(out, room, &at, pin))
        return 0;
    return at;
}

/* Route's answer: abi::device::route(gsi, level, active_low) - the global system interrupt in the low 32 bits, bit 32 level-triggered, bit 33 active low. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_routed_encode(unsigned char *out, size_t room, uint64_t route)
{
    size_t at = 0;
    if (!taaj_put_u64(out, room, &at, route))
        return 0;
    return at;
}

/* Why Off or Reset did not work, as text. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_failed_encode(unsigned char *out, size_t room, const void *why, size_t why_length)
{
    size_t at = 0;
    if (!taaj_put_text(out, room, &at, why, why_length))
        return 0;
    return at;
}

/* How the machine is switched off (abi::PowerInfo, 44 bytes), sent by init on power's second startup channel - not an answer. `kind` is 1 for ACPI, 2 for PSCI; `reset_from_fadt` is 1 or 0. Its handles depend on the fields, so none are listed here: for PSCI, the power handle; for ACPI, the DSDT's memory, then I/O ports for PM1a control, PM1b control if `pm1b_control` is not 0, the SMI command port if `smi_command` is not 0, and the reset port; then, if `sci` is not 0, PM1a's event ports, PM1b's if `pm1b_event` is not 0, and the SCI's interrupt line last. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_description_encode(unsigned char *out, size_t room, uint8_t kind, uint64_t dsdt, uint32_t dsdt_length, uint16_t pm1a_control, uint16_t pm1b_control, uint8_t pm1_control_length, uint16_t smi_command, uint8_t acpi_enable, uint16_t reset_port, uint8_t reset_value, uint8_t reset_from_fadt, uint16_t pm1a_event, uint16_t pm1b_event, uint8_t pm1_event_length, uint16_t sci, uint8_t ssdts, uint16_t ec_data, uint16_t ec_command, uint16_t gpe0_block, uint8_t gpe0_length, uint16_t gpe1_block, uint8_t gpe1_length, uint8_t gpe1_base)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u64(out, room, &at, dsdt))
        return 0;
    if (!taaj_put_u32(out, room, &at, dsdt_length))
        return 0;
    if (!taaj_put_u16(out, room, &at, pm1a_control))
        return 0;
    if (!taaj_put_u16(out, room, &at, pm1b_control))
        return 0;
    if (!taaj_put_u8(out, room, &at, pm1_control_length))
        return 0;
    if (!taaj_put_u16(out, room, &at, smi_command))
        return 0;
    if (!taaj_put_u8(out, room, &at, acpi_enable))
        return 0;
    if (!taaj_put_u16(out, room, &at, reset_port))
        return 0;
    if (!taaj_put_u8(out, room, &at, reset_value))
        return 0;
    if (!taaj_put_u8(out, room, &at, reset_from_fadt))
        return 0;
    if (!taaj_put_u16(out, room, &at, pm1a_event))
        return 0;
    if (!taaj_put_u16(out, room, &at, pm1b_event))
        return 0;
    if (!taaj_put_u8(out, room, &at, pm1_event_length))
        return 0;
    if (!taaj_put_u16(out, room, &at, sci))
        return 0;
    if (!taaj_put_u8(out, room, &at, ssdts))
        return 0;
    if (!taaj_put_u16(out, room, &at, ec_data))
        return 0;
    if (!taaj_put_u16(out, room, &at, ec_command))
        return 0;
    if (!taaj_put_u16(out, room, &at, gpe0_block))
        return 0;
    if (!taaj_put_u8(out, room, &at, gpe0_length))
        return 0;
    if (!taaj_put_u16(out, room, &at, gpe1_block))
        return 0;
    if (!taaj_put_u8(out, room, &at, gpe1_length))
        return 0;
    if (!taaj_put_u8(out, room, &at, gpe1_base))
        return 0;
    return at;
}

/* From power to init, unasked (lid-1, suspend-1): the lid asks for the machine to be hibernated. init runs `hibernate image` once the user has said where its passphrase comes from; until then it says so and does nothing. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_hibernate_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    return at;
}

/* From power to init, unasked (suspend-1): the machine is back from S3, where every device lost its state. init restarts every driver with a device, a DMA buffer or an interrupt line, and what uses them. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_woke_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    return at;
}

/* From init to power (battery-2), for the shell's `battery`: the batteries' state. power answers Batteries on the same channel. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_battery_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 6))
        return 0;
    return at;
}

/* From power to init, the answer to Battery (battery-2), which init passes to the shell. `source`: 0 not known, 1 mains, 2 the battery. `count`: batteries in their bays. `percent`: of all of them together, 255 if not known. `state`: ACPI's _BST bits of any of them (1 discharging, 2 charging, 4 critical). `rate_mw`: their sum, 0 if not known. `minutes`: to empty when discharging, to full when charging, 0xFFFFFFFF if not known. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_batteries_encode(unsigned char *out, size_t room, uint8_t source, uint8_t count, uint8_t percent, uint8_t state, uint32_t rate_mw, uint32_t minutes)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 7))
        return 0;
    if (!taaj_put_u8(out, room, &at, source))
        return 0;
    if (!taaj_put_u8(out, room, &at, count))
        return 0;
    if (!taaj_put_u8(out, room, &at, percent))
        return 0;
    if (!taaj_put_u8(out, room, &at, state))
        return 0;
    if (!taaj_put_u32(out, room, &at, rate_mw))
        return 0;
    if (!taaj_put_u32(out, room, &at, minutes))
        return 0;
    return at;
}

/* From a program on "power.watch" (K159), passed on by init to power as it is: told Event on `events` from now until it is closed - first the state as it is (each lid, the source, the batteries), then each change. Handles: events. Its length, or 0 if it does not fit. */
static inline size_t power_watch_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 8))
        return 0;
    return at;
}

/* From power to a watcher (K159). `kind`: 1 the power button pressed, 2 a lid (value 1 open, 0 closed), 3 the power source (value 1 mains, 2 the battery), 4 the batteries' charge (value the percent: at each step of 5, and at once at 10 and 5 on battery), 5 about to suspend, 6 back from suspend (value 1) or a suspend that did not happen (value 0), 7 a thermal zone at a trip point (value tenths of a degree Celsius), 8 whether the batteries charge (power-watch-1: value 1 charging, 0 not - on the battery, or on the mains and full or held below full; told after the charge, where one is known). `text`: a line to show. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_event_encode(unsigned char *out, size_t room, uint8_t kind, uint32_t value, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 9))
        return 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u32(out, room, &at, value))
        return 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

/* From a watcher to power, on its watch channel (suspend-3, K158): wait for my Ready before each suspend. Sent once; power reads it when a suspend comes. `name`: what power calls it in its log if it does not answer. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_hold_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 10))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* From a watcher that holds, to power, after Event kind 5 (about to suspend): done - the machine may sleep. power waits 2 s at most for every holder's (abi::power::SUSPEND_WAIT_MS), then suspends anyway and says who did not answer. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_ready_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 11))
        return 0;
    return at;
}

/* From a program on "power.watch" (i2c-hid-1, K220), passed on by init as Watch is: which HID-over-I2C devices (touchpads, touchscreens) the firmware describes. Answered on `answer` with I2cDevices, and the channel closed. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t power_i2c_hid_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 14))
        return 0;
    return at;
}

/* I2cHid's answer: devices::i2c_hid::encode's bytes - a count, then each device's controller (PCI device and function, 0xFF 0xFF off PCI), flags (bit 0 a GPIO pin, bit 1 SSCN, bit 2 FMCN), address, speed in Hz, HID descriptor register, GPIO pin, the controller's SSCN and FMCN counts, and its path. A count of 0 where there are none, or no ACPI. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_i2c_devices_encode(unsigned char *out, size_t room, const void *devices, size_t devices_length)
{
    size_t at = 0;
    if (!taaj_put_bytes(out, room, &at, devices, devices_length))
        return 0;
    return at;
}

/* From a program on "power.watch" (sysinfo-thermal-1, K243), passed on by init as I2cHid is: what the firmware's ACPI thermal zones say, for `sysinfo`. power runs each zone's _TMP, _CRT, _HOT and _PSV when asked - not polled for this. Answered on `answer` with ThermalZones, and the channel closed. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t power_thermal_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 15))
        return 0;
    return at;
}

/* Thermal's answer: devices::acpi_thermal::encode_zones's bytes - a count (at most acpi_thermal::ZONES_TOLD_MAX), then each zone's path (a length byte, then its bytes) and four u32s, little-endian: its temperature (_TMP), critical (_CRT), hot (_HOT) and passive (_PSV) trips, in tenths of a kelvin as ACPI gives them, 0xFFFFFFFF where the firmware gives none or it could not be read. A count of 0 where there are none, or no ACPI. Then, only where power drives a fan (k243-sensors-1), devices::acpi_thermal::encode_thermal adds the fans: a count (1 to acpi_thermal::FANS_TOLD_MAX), then each fan's path (a length byte, then its bytes), a flags byte (bit 0 driven, bit 1 on, bit 2 variable speed, bit 3 percent) and two u32s, little-endian: its level (_FSL) and speed in RPM (_FST), 0xFFFFFFFF where not known. The field's layout grew; the message's did not. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_thermal_zones_encode(unsigned char *out, size_t room, const void *zones, size_t zones_length)
{
    size_t at = 0;
    if (!taaj_put_bytes(out, room, &at, zones, zones_length))
        return 0;
    return at;
}

/* From a program on "power.watch" (m7-power-1, K247), passed on by init as Thermal is: what each power item saves, for `energy`. power works it out when asked, from the kernel's idle-state counters and the firmware's _CST and _TSS powers (devices::savings). Answered on `answer` with SavingsLines, and the channel closed. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t power_savings_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 16))
        return 0;
    return at;
}

/* Savings's answer: lines of text, each ended by a newline - an item each (the idle states, throttling, the speed cap, what is drawn), with a number only where a measured time and a firmware power stand behind it; empty where power has no firmware (no ACPI). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_savings_lines_encode(unsigned char *out, size_t room, const void *lines, size_t lines_length)
{
    size_t at = 0;
    if (!taaj_put_bytes(out, room, &at, lines, lines_length))
        return 0;
    return at;
}

/* From the gpio driver on its "platform.gpio" or i2chid on its "platform.i2c" (platform-dev-1) - channels init grants those two services alone, never in the registry, never power.watch - passed on by init: the controllers only the ACPI namespace describes that power asked the kernel for and was granted (abi::device::PLATFORM) - AMD's and Intel's GPIO controllers for the gpio driver, AMD's I2C controllers for i2chid. `asker`: 1 the gpio driver, 2 i2chid - written by init from the channel the request came on, whatever the program put there; power tells each asker its own kind of controller only. Answered on `answer` with one PlatformDevice per controller, each carrying a copy of its device handle, then the channel closed. 17: 15 and 16 are m7-power-1's THERMAL and SAVINGS. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t power_platform_devices_encode(unsigned char *out, size_t room, uint8_t asker)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 17))
        return 0;
    if (!taaj_put_u8(out, room, &at, asker))
        return 0;
    return at;
}

/* PlatformDevices' answer, one per controller: devices::acpi_pins::Granted's bytes - its kind (1 AMD GPIO, 2 Intel GPIO, 3 AMD I2C), an I2C controller's clock in kHz, its ranges in the grant's pages (offset, length), a GPIO controller's pins HID-over-I2C devices interrupt on (pin, level, polarity), its _HID and its path - and its device handle (registers and its line, no DMA). Handles: device. Its length, or 0 if it does not fit. */
static inline size_t power_platform_device_encode(unsigned char *out, size_t room, const void *controller, size_t controller_length)
{
    size_t at = 0;
    if (!taaj_put_bytes(out, room, &at, controller, controller_length))
        return 0;
    return at;
}

/* From a program on "power.watch" (desktop-basics-1), passed on by init as Thermal is: can this machine suspend to RAM? For the desktop menu's Sleep, shown only where it can. Answered on `answer` with SuspendAbility, and the channel closed. 18: 17 is platform-dev-1's PlatformDevices. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t power_can_suspend_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 18))
        return 0;
    return at;
}

/* CanSuspend's answer: 1 if S3 is there (the DSDT's \_S3 and the kernel's FACS), else 0 - 0 too where power has no firmware (no ACPI). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t power_suspend_ability_encode(unsigned char *out, size_t room, uint8_t can)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, can))
        return 0;
    return at;
}

#endif
