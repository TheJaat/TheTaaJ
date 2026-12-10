# SATA links sleep when idle, as Linux's laptop default (ahci-alpm-1: K83's second device, ALPM)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `nvme-apst-1`. TheKernel: branch `ahci-alpm-1` (ahci-test's LPM line), on nvme-apst-1's kernel.*

## Why

When idle, a SATA link stays active at about 0.2-0.5 W per link, disk side and host side together. Partial (wakes in about 10 µs) and slumber (about 10 ms) cut most of that. On a laptop with a SATA SSD, link power management is one of the larger idle savings. Linux's default for mobile chipsets has been `med_power_with_dipm` since 4.15. The coordinator asked for that same policy, with the same care as APST: an off switch, the known-bad drives, and a fallback when the link errors.

## What changed

- **`ahci` crate, new `lpm` module.** It follows Linux's `drivers/ata` at torvalds/linux 15e8f9651c20: `ata_eh_link_set_lpm` (libata-eh.c), `ahci_set_lpm` (libahci.c), `sata_link_scr_lpm` (libata-sata.c) and `ahci_update_initial_lpm_policy` (ahci.c).
  - **`lpm::plan`** decides for each port:
    - **Off** if `ahci.lpm=off` is given.
    - **Off** on a hot-plug or external port (PxCMD.HPCP/ESP): AHCI 1.3.1 §7.3.1 says a removal is missed in LPM.
    - **Off** when the HBA has no partial, slumber or DevSleep (QEMU's case).
    - **Off** for a quirked disk, unless `ahci.lpm=force` is given.
    - **Off** when there is nothing to use.
    - **On** otherwise. HIPM (PxCMD.ALPE) is used when CAP.SALP is set and the disk has HIPM (IDENTIFY word 76 bit 9). DIPM is used when the HBA has both partial and slumber and the disk has DIPM (word 78 bit 3). SControl's IPM disallows only the states the HBA lacks. PxCMD.ASP is left as it is, as Linux's medium policy does, so the HBA goes to partial.
  - **`Disk::enable_lpm`** works in Linux's order: DIPM off on the disk (SET FEATURES 0x90/3), then SControl, then SError's PhyRdy-change bit cleared, then ALPE, then DIPM on (0x10/3). If DIPM is refused, the link is put back awake.
  - **The fallback.**
    - **The trigger:** a link error while LPM is on. That means a command that never ended, or the HBA's interface or bus error bits (PxIS.IFS/INFS/HBFS/HBDS). A disk refusing a command is not a link error.
    - **What happens:** the link is kept awake (`link_awake`, Linux's max_power): ALPE and ASP off, ICC active, every transition disallowed in SControl, and a 10 ms wait. DIPM off is sent to the disk before the next command, once nothing is in flight. LPM stays off until the driver restarts, as Linux's EH switches the link to max_power on its failures.
  - **`lpm::QUIRKS`** holds all 24 `ATA_QUIRK_NOLPM` entries of Linux's `__ata_dev_quirks` (libata-core.c, same commit), matched on model and, where given, firmware with `*`/`?` globs (`lpm::glob`).
    - **Not included:** `ATA_QUIRK_WD_BROKEN_LPM` (needs the SATA generation) and `NO_LPM_ON_ATI_AND_AMD` (keyed by the HBA's maker). `ahci.lpm=off` covers those.
  - `Identity` gains `hipm`, `dipm` and `firmware()` (words 23-26).
- **`ahci` driver:**
  - Each disk's start logs which plan applied: on, with HIPM/DIPM/partial/slumber, or off and why (the option, an external port, the controller has none, nothing to use, a named quirk, or forced).
  - A fallback logs `[ahci] port N: a link error with link power management on - the link is kept awake from now on`.
  - `ahci.lpm=` reaches the driver as nvme's option does: an `options` message ahead of the description, and ahead of ahci-ports-3's extras.
- **`init`:** `DRIVERS_WITH_OPTIONS` now holds `ahci` as well.
- **`ahci-test.sh` (TheKernel):** checks the line `link power management: the controller has no partial or slumber state` on both machines, because QEMU's ICH9 AHCI sets neither CAP.PSC nor CAP.SSC.

## How I checked it

- **`ahci` crate tests: 35 pass, 6 of them new.**
  - **IDENTIFY's HIPM, DIPM and firmware**, for a laptop SSD and for QEMU's disk.
  - **The globs and quirk matching:** firmware-qualified entries match only with Linux's firmware, `CT*0BX*00SSD1` against BX and MX models, and no partial matches.
  - **Every branch of the plan:** full, with DevSleep, partial only, DIPM only, QEMU's HBA, external, hot-plug, the switch, a disk with neither, a quirk, an unknown option, force, and the last word counting.
  - **`enable_lpm`'s order** and the registers it leaves.
  - **The fallback:**
    - A refusal keeps LPM.
    - A hang drops it: ALPE and ASP clear, IPM all disallowed, the drop said once.
    - The next command is preceded by DIPM off and works.
  - **QEMU's controller** gets no SET FEATURES.
- `cargo check --release --bin ahci --bin init --bin nvme`.
- **Boot tests: for the night** (`ahci64-test` with the new line).

## Bugs

None found in this step.

## What is still missing

- **Real hardware:** QEMU's AHCI has no link power states, so only the "has none" path runs in a boot. Everything else is host-tested only.
- **Measured savings, and a boot check of `ahci.lpm=off`:** the BIOS boots in the tests take no command line.
- **DevSleep and min_power** (slumber via ASP): Linux leaves these to the user's choice, and so does this step.
- **The power profile:** `saver` could pick min_power and `performance` max_power, told to the driver by `power`.

## Testing note

If `ahci64-test` fails only on the new LPM line, look at what the driver said instead. "neither HIPM nor DIPM" or "on" under QEMU would mean QEMU's CAP gained PSC/SSC (a newer QEMU), so the expected line must change. If disk checks fail after the start, look for a SET FEATURES (0xEF) refused or hung: under QEMU none should be sent, because the plan is off.
