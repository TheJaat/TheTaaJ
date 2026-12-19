# full-1221-fix-1: init gave the system's disk to an empty SATA controller, raceescape's waits probe never ran, an empty manifest, and devices' coverage floor

*Journal entry #NNN · TheJat-WSL, 2026-12-19. On full-1221 (TheTaaJ 5eda52294, TheKernel 0f0042c). TheTaaJ only: user/src/bin/init.rs, user/src/bin/raceescape.rs, user/manifests/raceescape.manifest (removed), devices/src/acpi_regions.rs, devices/src/igd_opregion.rs, devices/src/acpi_backlight.rs (tests). All but init.rs are MaK-WSL's. The user decided that I fix them in this round (2026-12-19), and MaK-WSL was told what changed (mailbox 308).*

## Why

full-1221's night run (2026-12-19, 01:52-06:20) failed six test64 parts. Five were still failing on their retry:

- **raceescape64-test and aarch64-raceescape-test:** "waits: could not be set up".
- **kernel64-test:** servicefile's `the_manifests_the_shell_is_built_with_are_right` failed: "raceescape.manifest gives nothing: then it needs no manifest".
- **coverage:** devices covered 98.7% of its 1625 lines, below its floor of 100%.
- **iommu64-test's usb case:** "usb did not start, through the IOMMU".

The sixth, ab64-test's "good" step, passed on its retry. Its serial text had run into the firmware's console ("trying kernel ng kernel B"): the loader had tried kernel B, and the check's exact line was cut.

Everything else passed: the six cross-architecture parts, and schedbench at 16, 64 and 128 CPUs.

## Bugs

1. **init: an empty SATA controller took the system's disk from a USB stick** (mine, since usb-dma-1).
   - **What happened:** a q35 machine always has its chipset's SATA controller. When the loader named no boot disk (a start from a CD or from the network) and no other internal disk was there, init took that controller for the system's disk. It had no disk on it: ahci said "no disk is attached", and usbstorage served the stick as a plain `usb.disk`, never as the system's.
   - **Why:** init already had the right choice, `ON_A_STICK` (the stick is the system's disk, the internal controllers are the installer's), but chose it only when the loader knew the boot disk. With nothing known it took the first controller.
   - **Not only in QEMU:** a PC with empty SATA ports, started from a CD or the network with a stick in, lost the stick as its system's disk the same way.
   - **The fix:** one arm before the others. An `ahci` with no disk on it (`sata_disks == 0`; an optical drive doesn't count), no other internal disk, and a USB controller: `ON_A_STICK`, whatever the loader knew. A restarted init keeps what was chosen through the keeper, as before. A SATA controller with a disk, or any other internal disk, goes the old way.
2. **raceescape: the waits probe was refused at its setup, every time.**
   - It made a number it doesn't hold with `duplicate(good, RECEIVE)`, then closed it. `good` holds RECEIVE alone, and the kernel's duplicate needs DUPLICATE on the source handle (cap.rs), so the call was AccessDenied and the probe returned before racing.
   - **The fix:** the number is made from `a_send`, which holds every right, and then closed.
   - **Diagnostics:** the setup now says which step was refused and the kernel's answer. A racing thread that can't start says why too. That is the other way to "could not be set up".
   - **One failure still unexplained:** with the fix, the first boot of each arch (06:38 and 06:40) still said "could not be set up". The rebuilt binary was on the disk; the build logs show it compiled and packed. After that, 11 x86 and 7 AArch64 boots passed, both probes racing both ways (for example: 248 timed out, 19752 refused, 55359 pages given back). The new diagnostics will name the step if it comes back.
3. **raceescape.manifest held only comments.** servicefile's rule is that a manifest gives something: a program that asks for nothing has none.
   - The file is removed. Its text, why raceescape asks for no service, is now in the program's module docs.
   - Nothing it is given changes: with no manifest, `signed_manifest` gives an empty list, and `Grant::Usual` gives nothing, as the empty file did.
4. **devices below its floor.** mak-1221's new ACPI code had lines no test reached:
   - `space_name`'s other spaces;
   - four of igd_opregion's ASLE fields (ALSI, PFIT, CPFM, EPFM);
   - `describe` on a read of BCLP, on a write of BCLP without its valid bit, and on a region that isn't the OpRegion's size;
   - `Noting`'s `sleep`;
   - `adapters` given a name with no scope above it.

   Tests reach each one now. In `describe`, a branch for `field_at` saying None could never be taken: inside a region of the OpRegion's size, every offset has a field. It is folded into one line with a fallback.

## Tests

- **iommu64-test:** passes. `[init] not started from an internal disk: the system's disk is the USB stick, ...` and `[usbstorage] port 1: the system's disk`; the disk works through the IOMMU.
- **Other q35 and USB boots,** with the init change: stick64-test, stickinstall64-test, usb64-test, prt64-test, power64-test and boot64-test pass. Each booted; the logs were read.
- **kernel64-test:** passes, servicefile's manifest test included.
- **coverage:** every crate at or above its floor. devices is at 100.0% of 1624 lines.
- **raceescape64-test:** 11 passes. **aarch64-raceescape-test:** 7 passes.
  - One AArch64 boot, the first after its rebuild, said "raceescape did not start". The check looks for the program's first line at the start of a serial line. Its log was written over by the next boot before it was read. The 6 boots after it passed.
  - The 06:38/06:40 failures are under Bugs, item 2.

## Testing note

- Booted on full-1221 with this fix, one part at a time, after the night run (06:25-07:09).
- Still open from the night run: ab64-test's serial line, cut by the firmware's console, passed on its retry. If it fails again, its check should match the words wherever they start on the line.
