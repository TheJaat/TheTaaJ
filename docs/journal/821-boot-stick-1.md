# The system is on the disk it was started from (boot-stick-1: K1, K12)

*Journal entry #821 · MaK-WSL, 2026-12-14. On `mem-count-1`. Milestone 1 part A: what a real PC needs, built and tested in the simulated one.*

## Why

The first thing the user will do with a real PC is start it from a USB stick and install onto the disk inside it. No test did that: `stick64-test` has a stick and no other disk, `install64-test` installs from a CD. So it was tried, on a q35 under UEFI: a stick, and one empty disk.

## Bugs

1. **Started from a stick, a PC with a disk of its own inside ignored the stick.**
   - Evidence: the stick beside an empty 8 GiB NVMe disk, and beside an empty SATA one. Both: `[fs] no TaajFS volume on the disk ...: files in memory only`, `disk` said the internal disk's size, and `install` was an unknown command, being a program on the stick. The stick was served as `usb.disk`, a stick like any other.
   - Cause: init took the first disk on PCI for the system's, whatever the machine was started from. Entry 89 (`usb-sticks`) chose that on purpose, so that putting a stick in never changes the system's disk. The loader's record of the boot disk (entries 642, 643) came later, and only usbstorage read it, to tell sticks apart.
   - The same cause: a PC with two internal disks, started from the second, took the first.
   - Fix: "What it is", below.
   - Proof: `stickinstall64-test`.
2. **The installer used 4 GiB of any disk.**
   - Evidence: its `Layout::of` stopped the partition at `taajfs::format::MAX_BLOCKS`, 2^20 blocks, "until J75". J75 was done in entry 282 (format 8) and J118 took the limit to about 10 TiB (format 17), but the installer still made the first format.
   - Fix: it makes format 17 (`format_volume17`), and its limit is that format's.
   - Proof: on a 500 GiB disk (a sparse file) TaajFS took 511966 of 512000 MiB, and the disk started alone. `stickinstall64-test` has a 6 GiB one.

3. **A disk installed under UEFI was never known as the one started from.** Found by this branch's own test, on its first run.
   - Evidence: the machine `second` of `stickinstall64-test`, started from the installed second disk: `[fs] no TaajFS volume on the disk`, the first disk's size. The loader's record said `GPT disk 9bb7d926...`; on the disk, the disk's GUID was `b14a6534...`, and `9bb7d926...` was its EFI partition's.
   - Cause: the UEFI loader takes the identity from the firmware's device path, whose "hard drive" node names the partition's GUID on a GPT disk (entry 642 took it for the disk's). The BIOS loader reads the disk's own, from the header. An MBR's signature is the disk's in both, so sticks were right. A new volume has no id of its own until it is first mounted, so nothing else told either.
   - Fix: `BootDisk::of_disk_or_partition` takes either, for init and for usbstorage. On the reading side, because an installed disk keeps the loader it was installed with.
   - Proof: the host test `a_disk_started_from_under_uefi_is_known_by_its_partition`, and `second` and `kept` in `stickinstall64-test`.

## What it is

- **init asks the internal disks** (`ask_disk`), before any service starts. Each one's driver is started for that alone, its first sectors and its TaajFS volume's two slots are read, and the driver is ended. The service's driver then starts anew, as after any restart.
  - Only where there is a choice: the loader left a record, and there is a second disk or a USB controller. A start from a CD has no record, and is as before.
  - A disk that says nothing costs at most `ANSWER_WAIT` (10 s). A controller with no disk ends its driver, which is known at once.
  - A disk whose interrupt needs power's routing (K14) cannot be asked yet. Then the first disk stays the system's, unless another one is found to be it.
- **The choice** is `usb::disks::choose_system`, beside the one among sticks, and host-tested:
  - the disk bearing the TaajFS volume id the loader read;
  - without an id, the disk bearing the boot disk's identity (the MBR's signature, GPT's GUID);
  - no such disk: the stick. The internal disks become the installer's, in the order found.
  - no id, and an internal disk with a TaajFS volume that is not the boot disk: it stays the system's, as before. That is a loader from elsewhere, and an old volume without an id.
- What was chosen is kept with keeper, so an init started again chooses the same.

## Alternatives

| | Taken | Not taken |
|---|---|---|
| Who tells | What is written on the disks | The loader saying "I was started from USB": right under UEFI, but a BIOS often hides it, and it would not tell two internal disks apart |
| When | Before the services start | fs asking for another disk once its own holds nothing: fs, the watchdog and the grants all take one disk for good |

## Not done

- **A system disk that is not the first on its SATA controller.** `ask_disk` hears the driver's first disk only. Such a machine is taken for one started from a stick. (Done in `sata-disks-1`.)
- **A big volume mounts slowly:** 2.6 s for 500 GiB in QEMU, against 15 ms for the stick's 128 MiB. The whole free map is read, a block at a time. For K259.
- **A real PC.** `docs/milestones/real-pc-list.md`, new here, is what to do when there is one.

## Testing note

- Automated: `make stickinstall64-test` (in `make test64`), four machines; `cd usb && cargo test`.
- `[init] not started from an internal disk: the system's disk is the USB stick, ...` is right on a machine started from a stick, and wrong on any other.
- By hand: `docs/milestones/real-pc-list.md`, steps 2 and 3.
