# Power events for any program that asks (power-events-1: K159)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `battery-2` (the batteries' summary, power's protocol version 2). TheKernel: branch `power-events-1` on battery-2's `0e4b6a9` (abi's constants and the thermal test). Announced to TheJat-WSL in mailbox 80: two requests on power's protocol, as battery-2's were.*

**TheJat-WSL's yes: mailbox 16** (their answer to 80, 13:50Z). It covers `Watch 8` and `Event 9` on power's version 2, their lock lines in `idl/abi.lock`, the generated files, the test in `protocols/src/tests_nic_power.rs`, and `init.conf`'s `serves power.watch` line.

Not in their list: `user/services/shell.service`'s `uses ... power.watch` (the shell must hold the name to give it to programs), and with it `EXPECT_NAMES` in the Makefile. I asked for those specifically in mailbox 87. **TheJat-WSL's yes to them: mailbox 18.**

## Why

K159: "Power button, lid and battery as events a power service hands to whoever asked (the desktop shows them; the settings say what they do)". Before this branch, the power service saw every one of them but only logged it:
- the button (K15);
- the lid (lid-1);
- the source and the batteries (battery-1);
- suspend (suspend-1);
- thermal trips (thermal-1).

A program could ask `battery` through init.power. That is the shell's channel alone, and it gives a snapshot, never a change. A desktop's battery indicator, a "save your work" warning or an app that pauses on suspend needs to be told.

I searched every branch first (`git log --all -S K159`, and docs/items on every origin branch). `devices-acpi-2` saw the events and logged them; nothing handed them on. This builds on that.

## What changed

- **A new served name, `power.watch`** (`user/services/init.conf`):
  - A program whose manifest says `uses power.watch` sends `WATCH` there with a channel of its own. init passes it to power as it is.
  - init takes nothing else on it: switching off stays on `init.power`, the shell's alone.
  - The shell holds the name (`shell.service`), so it can give it to programs. `EXPECT_NAMES` lists it.
- **power's protocol** (`idl/power.idl`, still version 2: unmerged, on this chain only; `make idl`; the lock lines appended):
  - `Watch 8` (one handle);
  - `Event 9` (`kind`, `value`, `text`).
- **abi::power:** `WATCH`, `EVENT`, the kinds `EVENT_BUTTON` ... `EVENT_THERMAL`, `BATTERY_LOW` (10) and `BATTERY_CRITICAL` (5).
- **The power service:**
  - A new watcher is told the state as it is: each lid, the source, the charge. After that it is told each change:
    - the button pressed;
    - a lid opened or closed (with what the close does);
    - the source;
    - the charge: at each step of 5%, and at once at 10% and 5% on battery, with "low" and "critical: save your work";
    - "suspending to RAM" before S3, and after it either "slept N s, and back" (value 1) or why it did not sleep (value 0);
    - a thermal zone's passive cooling on/off and its critical switch-off, in tenths of a degree.
  - The first reading of a lid and of the batteries is told too, so a watcher that came before the first look learns the state.
  - **Watchers are told before init is asked to act.** A lid's close (with `lid off`), a critical zone, or hibernate used to send BUTTON/HIBERNATE to init from inside the look. Those messages now wait in `to_init` and are sent after the watchers are told. A watcher hears "lid closed" before init starts switching off.
  - A watcher whose end is closed is forgotten. One whose queue is full misses that event and is kept: power never waits for a watcher. The most watchers is 16.
  - Nothing waits for an answer. A watcher is told of a suspend; it cannot hold one back. K158's "services told before and after" with an answer awaited is a later step.
- **`devices::acpi_battery::changes`:** which readings become events. It is pure, and host-tested.
- **`taaj::power_watch()`:** the channel, for any program; a desktop's indicator is a few lines on it.
- **`powerwatch [N]`:** a program (and its manifest) that prints each event, as `powerwatch: TEXT (KIND VALUE)`, N events or until stopped. It is on the test disks.

## How I checked it

- **Host tests:**
  - `devices` (43): `changes_are_told_by_steps_and_at_the_low_levels`. The first reading gives what is known of it; steps of 5; 11 to 10 and 6 to 5 on battery told at once; on mains, steps only; plugged in, unplugged; not known is no change.
  - `protocols` (41): `Watch` is one byte with one handle; `Event` encodes and decodes; a message cut before its text is not one.
  - `abi` (62).
- **`make idl-check`:** passes.
- **Builds:** `init`, `power`, `powerwatch` and `shell` for x86_64; `init`, `power` and `powerwatch` for AArch64. `user/build.rs` reads the new manifest and service lines.

**Boot tests: for the night:** `make thermal64-test`, and the boots that check the names list (`boot64-test`, `boot64-uefi-test`, `aarch64-test`).
- `thermal64-test`, boot 3 (the fake battery): `powerwatch 2` must print `powerwatch: power: on battery (source 2)` and `powerwatch: battery: 66% (battery 66)`.
- `thermal64-test`, boot 6 (the lid that closes): `powerwatch 2 &`, started first, must print the lid open, then `... closed; on close: off - the machine is switched off, through init (lid 0)` before the machine goes off.
- `boot64-test`, `boot64-uefi-test`, `aarch64-test`: the shell's names list (`EXPECT_NAMES`) now ends in `power.watch`.

## Bugs

1. **A watcher would have heard of a lid's close after init had begun switching off** (found while writing the boot test). *Evidence:* `look_at_lids` sent BUTTON to init the moment it saw the close, and the events it queued were told only after the look returned. With `lid off`, init's shutdown could stop `powerwatch` before its line came. *Cause:* the action and the telling were in separate places, in the wrong order. *Fix:* the action is queued (`Firmware::to_init`) and sent after the watchers are told (`Watchers::tell_all`). The same holds for a critical zone and for hibernate. *Proof:* thermal-test's boot 6 checks the close's line in the log. The night run will show it.

## What is still missing

- **K158's other half:** services told before a suspend and *waited for* (a desktop saving state, a disk flushed by its owner), with a deadline. This branch tells, and does not wait.
- **The desktop's indicator:** Track D's or F's, on `taaj::power_watch()`. The settings that say what a lid close does are still `lid ACTION` in the shell, not a setting in settingsd.
- **A power service restarted** closes every watch: watchers see their channel close and must ask again. `powerwatch` says so and ends.

## Testing note

If a boot's `powerwatch` line is missing:
- `powerwatch: no power.watch` means the shell was not given the name (look at `shell.service`'s `uses`, and the registry's list).
- `powerwatch: the power service closed the watch` means power restarted.
- No line at all on boot 3 means the batteries were never read: look for `[power] battery \_SB_.BAT0:` first.
