# The power button

*Journal entry #NNN · a step, MaK-WSL/devices' K15 (the power button shuts down cleanly), with the x86 kernel's first wired interrupt lines. The other items planned for the branch (K13, K14, K16-K18, K159, K83, K158) are not built: see the end. Written on MaK-WSL/sched's session, overnight (the user's order of 2026-11-30: build the lanes, nothing merged).*

## Why

Pressing the power button did nothing: the button belonged to the firmware, and TheTaaJ never asked for it. On a PC the button is one of ACPI's *fixed events*: the PM1 status register's bit 8, raised whatever the DSDT says, with the SCI (ACPI's interrupt) once the operating system has asked for it. So K15 needs no AML interpreter (K13): only the PM1 event registers, ACPI mode, and the SCI.

## What changed

**1. The FADT's event registers and the SCI** (`kernel64::acpi::Fadt`). The kernel now reads:
- the SCI's ISA number (offset 46);
- PM1a's and PM1b's event blocks (56 and 60, or the wide 148 and 160);
- their length (88).

An event block not in I/O space is no error: there is then no button, and switching off works as before. Host tests: the version 1 table and the wide fields.

**2. Wired interrupt lines on x86** (`platform::wire_isa`). Until now every device line on the PC came by message (MSI, MSI-X), and the I/O APIC carried only the keyboard and mouse.
- The SCI is an ISA line, level-triggered, routed where the MADT's override says (on QEMU's PC: IRQ 9, level, active high).
- A level-triggered line keeps interrupting until its device is dealt with. So the line is switched off (masked at the I/O APIC) in the handler, before the end of the interrupt. It is switched on again only when its program comes back to wait with nothing pending (`rearm`, which on the PC did nothing until now).
- This is what AArch64's GIC lines already did (K165).

**3. The kernel hands them on** (`power::offer`): PM1a's (and PM1b's) event ports and the SCI's line, after the ports it gave before. `PowerInfo` has the event ports, their length and the SCI's number (`abi`, 32 bytes now; `handles` counts them). Its log line says "SCI on IRQ 9, PM1a events 0x600".

**4. `power` arms the button** (`acpi::arm_power_button`; host-tested):
- it switches the chipset into ACPI mode at start, not only when switching off, or the firmware keeps the button;
- it forgets any old press;
- it sets PWRBTN_EN, keeping the other enables.

It then waits for the SCI beside its requests. On one it reads the status (`acpi::power_button_pressed`): a press is cleared (only its bit written, since writing 1 clears an event) and told to init once (`abi::power::BUTTON`).

**5. init switches off for it.** It now also waits on its channel to `power`. BUTTON there means "[init] the power button was pressed: switching off", and then exactly what `poweroff` does: the services stopped in order, then OFF to power.

**6. The test** (`power64-test`): a sixth machine, a PC whose button is pressed through QEMU's monitor (`system_powerdown`) once power says it is armed. It must:
- say it was pressed;
- stop the services in order;
- end with power's "switching off";
- have QEMU end by itself.

All five other machines must say the button is armed, with the kernel's new line.

**Merged with main on 2026-12-01** (the night test): with `devices-storage` merged first (entry 262), this branch's power button did not build. `devices-storage` gave init's `shut_down` the disk as well as the files, so that the disk is told to finish its writes before the machine is switched off (K8). The button's call was written against the old `shut_down`; it now passes the disk too, and is switched off as `poweroff` is. Git saw no conflict: the night test's build found it (`error[E0308]: mismatched types`, init.rs).

## Bugs

**1. init started no `power` on a PC.** Found by `power64-test`: `build/power64.log.pc-off: init did not start power`. The log showed `[acpi] power: ... SCI on IRQ 9, PM1a events 0x600 - handed to init`, and then `[init] started: ... kbd; supervising`, without `power`.
- **Cause:** the "power" message now carries the event port and the SCI's line too. QEMU's PC has six handles: the DSDT, PM1a control, reset, SMI command, PM1a events, and the line. init kept at most 5 (`[Handle; 5]`, `count <= 5`), so it took the message for a wrong one and dropped it. `PowerInfo::handles` said 6 correctly; only init's limit was old.
- **Fix:** init keeps up to `POWER_HANDLES`, which is all a message can carry (`MESSAGE_HANDLES_MAX`, 8, which is `handles()`'s largest: 3 + PM1b control + SMI + two event ports + the line).
- **Proof:** `power64-test` (re-run below).

**2. `power` ended as soon as it had armed the button, and was restarted for ever.** Found by `power64-test`'s second run: `pc-button: power did not see the button pressed`. The log repeated `[power] the power button: armed (PM1 events at 0x600, the SCI)`, then `"power" exited with code 0`, then `[init] power ended with code 0 - restarting it`.
- **Cause:** init copies the power handles for `power` with no rights, except the DSDT's READ. Waiting on an interrupt line needs RECEIVE, as a driver's line is granted. So `object_wait(&[requests, line])` failed, and `power` took any failed wait to mean "init has gone" and ended, saying nothing.
- **Fix:** init gives the SCI's line (the last handle, when there is an SCI) RECEIVE. And `power` now says when it cannot wait on the line, and goes on without the button: switching off and resetting still work.
- **Proof:** `power64-test` (the third run, below).

## How I checked it

On MaK-WSL, under the test lock, on 2026-11-30 (in TheTaaJ-night's built tree; KVM for the PC, AArch64 emulated):

| Test | Result |
|---|---|
| the host tests | the acpi crate's 10 (the power button armed and read), the kernel's FADT reading, the ABI's `PowerInfo` |
| `power64-test` | failed twice (bugs 1 and 2). Passed on the third run: the pc-button boot pressed QEMU's power button (`system_powerdown`), and the log has `[power] the power button: armed (PM1 events at 0x600, the SCI)`, `[power] the power button was pressed - telling init`, `[init] the power button was pressed: switching off` |
| `aarch64-power-test` | passed |
| `aarch64-test` | all passed |
| `boot64-test` (with `smp64-test`) | passed (on the first run; bug 1 and 2's fixes touch only init's power handles) |

A full `make test64` has not been run on this branch.

## What is still missing

- **K13, an AML interpreter: not built.** It is size L. `\_S5` is found by a pattern (`acpi::sleep_type`), which is all switching off needs. A laptop's lid, battery and most buttons are AML (`_LID`, `_BST`, GPE methods).
- **K14, interrupt routing from `_PRT`: not built** (after K13). The wired lines above are what it will use.
- **K16, services asked to finish instead of killed:** the disk part (flushed and told before the power goes) is on branch `devices-storage`. Asking every service is init's protocol change.
- **K17 and K159** (battery, lid; the events handed to whoever asked), **K18, K83 and K158** (suspend, device power states): not built. They need K13 and a laptop.
- **Other SCI events.** Only the power button is enabled. If firmware leaves a general-purpose event enabled, its SCI would come back each time power waits. power ignores what it does not know, so that is a busy loop. Clearing or disabling GPEs needs the FADT's GPE blocks: with K13.

## Testing note

```
make power64-test
```

| Look for | You should see |
|---|---|
| `build/power64.log.pc-button` | `[power] the power button: armed (PM1 events at 0x600, the SCI)`, then `[power] the power button was pressed - telling init`, `[init] the power button was pressed: switching off`, and last `[power] switching off: ...` |

To try it by hand: `make run64`, and in QEMU's monitor (Ctrl-A C on the serial console) `system_powerdown`.
