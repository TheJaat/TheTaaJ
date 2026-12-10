# Device power states (devpower-1: K83)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `suspend-2`. K83 asks for PCI devices put in D0-D3, and put to sleep when idle. Developed and host-tested by day; the boot tests are tonight's.*

## Why

S3 (suspend-1/2) cut the devices' power without first putting them to sleep. An idle device stayed fully on. Era 27's "done when" includes "idle CPUs and devices save power", and K158 (suspend and resume end to end) needs K83.

## The design

PCI Power Management 1.2 is a capability (id 1) whose control register, PMCSR, holds the function's D-state:

- D0 is on.
- D3hot is off, but the function still answers configuration reads and writes.
- D1 and D2 exist only if the function's capabilities say so.

Leaving D3hot takes 10 ms, and resets the function unless its No_Soft_Reset bit is set. After such a reset, everything the kernel set up has to be written again: the BARs, the command register, and MSI.

- **`kernel64::pci` (host-tested)** adds:
  - `power_management`, which finds the capability;
  - `power_state` and `set_power_state`. A state the function lacks is refused and nothing is written. PME_Status is write-1-to-clear, so it is never written as 1 and a recorded wake event is kept;
  - `transition_wait_us`;
  - `save_config` and `restore_config`, covering all 256 bytes. The capabilities are written back first, except PMCSR, which would change the state. Then the header is written from the end down, with the command register last.
- **For drivers: `abi::device::POWER` (op 8)** takes D0 or D3HOT (`taaj::device::power`) and returns the state before.
  - The kernel saves the function's configuration when it leaves D0.
  - It waits as long as the change needs, by sleeping the thread rather than spinning.
  - Back in D0, a function that was reset gets its configuration back.
  - A function left asleep (its driver ended or was restarted) is woken when a driver next asks for one of its BARs, so a new driver always finds it on.
- **The first user is the sound card's driver (`audio`, the sound lane):**
  - after 5 s with nothing playing, recording or asked, it puts the card in D3hot;
  - the next request wakes it, and the driver sets it up again (controller reset, codec found), as at start. The mapping of the registers and the DMA memory is kept;
  - if the card has no power management, the driver says so once and stays on.
- **S3:** before the sleep, after the other CPUs are parked, every endpoint with power management goes to D3hot. Bridges are left alone, since one in D3hot would take the functions behind it with it.
  - After the wake, each endpoint is brought back to D0 and every function's whole configuration is written back. Before this branch only the 64-byte header was, so MSI is now restored too.
  - The same happens if the machine did not go to sleep.

## What changed

- **TheKernel:**
  - `pci.rs`: the PM capability, D-states, configuration save and restore, and 2 tests;
  - `devices.rs`: `set_power` and `wake_if_asleep` (the latter called from `bar`);
  - `device.rs`: the POWER op;
  - `abi`: `device::POWER`, `D0`, `D3HOT`;
  - `arch/x86_64/suspend.rs`: endpoints to D3hot before S3, and back after;
  - `audio-test.sh`: the idle check.
- **TheTaaJ:**
  - `user/src/device.rs`: `power`;
  - `user/src/bin/audio.rs`: going to sleep when idle, and waking.

## How I checked it

- Host tests:
  - kernel64: 352 pass, among them `power_states_are_set_through_pmcsr` and `a_reset_function_gets_its_configuration_back_but_not_its_state`;
  - abi: 62 pass;
  - hda: 20 pass.
- Builds: `make iso64` builds, and so does the AArch64 kernel.
- No boot by day.

## Bugs

1. **The audio test would have failed on my own message** (found while writing the check). The first wording, "the card cannot be put to sleep", matched audio-test's `would not|cannot|did not|not all` check for driver failures. A card without power management is not a failure, so the line now reads "has no power state to go to".

## Testing note

**Boot tests: for the night:**

1. `make audio64-test`. It now waits for the driver's idle line first. Then it checks one of two outcomes: the card went to D3hot and the first beep woke it (both changes logged by the kernel), or it has no power management. Everything after that plays as before, byte for byte. Whether QEMU's `intel-hda` has the capability is one of the things the log will show.
2. `make suspend64-test` (S3 now puts the endpoints in D3hot), `make hibernate64-test`, `make power64-test`.

## What is still missing

- **ACPI's `_PS0`/`_PS3`** for devices that the firmware powers. It needs each PCI function matched to its namespace device (`_ADR`).
- **D3cold** (power removed through `_PR3`).
- **Wake events:** PME and `_PRW` on real hardware.
- **Other drivers' idle power:** the network cards, USB controllers and disks, each in its own driver, one at a time.
