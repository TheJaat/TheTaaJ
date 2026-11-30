# The installer, and the kernel on the EFI system partition

*Journal entry #NNN · a step, MaK-WSL/devices' K12 (the installer) and MaK-WSL/boot's K134 (where kernels live). The user's decision on 2026-11-30: "go with the EFI partition, build K134 and K12". Written on MaK-WSL/sched's session, branch `boot-install`, not merged. It replaces branch `devices-install` (whose only entry said K12 waited for K134).*

## Why

TheTaaJ only ran from a CD or a USB stick, with its files on a second disk. Two things were missing before it could live on a machine's own disk:
- **K134: where the kernel lives on an installed disk, and how it is replaced.** The UEFI loader already reads `\kernel\kernel.elf` from the partition it was started from. The CD's EFI image (`efiboot.img`) is laid out that way. So the answer chosen is the **EFI system partition**: a FAT partition that UEFI firmware reads anyway. The loader needs no TaajFS reader, and the kernel is replaced by writing a file in FAT, which TheTaaJ's `fat` crate (J68) can do.
- **K12: something that puts a disk in that shape**, from the running system.

## What changed

**The disk an installed system has** (`install`, in `user/src/bin/install.rs`):

```text
  a GPT (K11), two partitions:
    1  EFI system partition, 32 MiB at 1 MiB, FAT (FAT16 at that size):
         \EFI\BOOT\BOOTX64.EFI   the loader (the path firmware starts when nothing else is set)
         \kernel\kernel.elf      the kernel
         \kernel\menu.cfg        the boot menu (K133), if /boot has one
    2  TaajFS, the rest of the disk, in whole 4 KiB blocks: every file of the running system
```

32 MiB leaves room for about nine kernels of today's 3.4 MiB, enough for K132's A and B kernels and a few old ones.

**`install`** is a disk program.
- On its own it says what it would write, and writes nothing.
- `install --erase-target` writes everything, in this order:
  1. the GPT, both copies;
  2. FAT on the first partition, and the loader and kernel copied in;
  3. TaajFS on the second partition, and every file and directory of the running system copied in, with the free map and times turned on, as fs does when it mounts a volume.
- It reads the boot files before it writes anything. Without them it stops and the disk is untouched.
- There is no second "are you sure?", so that a script and a test can run it. The flag's name says what it does.

**The loader and kernel come from `/boot`** on the system's files. A system booted from a CD cannot read the CD, since there is no ATAPI or ISO 9660 driver. So the Makefile puts them there (`put-boot`):
- on the stick (`make stick64`, the installer's medium);
- on the installer test's disk;
- on the run disk only when asked, with `RUN_DISK_BOOT=yes`. It is 3.4 MiB of a 16 MiB disk that holds the user's files.

**The second disk.** init used to drive only the first disk it found. It now also starts a driver for a second PCI disk (virtio, SATA or NVMe), once and not watched, as for the GPU and sound.
- The channel is registered as `install.disk`.
- Only the shell's `install` is given it, together with the files service, and nothing else (not /tmp, /dev or /proc, so only files on the disk are copied).
- No other program can write that disk.
- With no second disk the channel is closed, and `install` says "no second disk to install on".

**The writing is done by the system's own libraries.**
- `taajfs::partition::gpt_table` is the GPT writer, now for any partitions. It refuses ones that overlap or do not fit. `gpt_sectors` (tfstool's one-partition table) is now one call to it, and gives the same sectors as before (host test).
- `ESP_GUID` is the EFI system partition's type.
- `taaj::disk::Region` is fs's `DiskDevice`, moved into the library and unchanged: a stretch of a disk, seen as TaajFS's block device. It is also FAT's `Sectors` device. fs uses it as before.

**qemu-boot.sh** takes `none` for the ISO: the machine boots from a disk QEMU_ARGS gives it.

**The registry's names per namespace** went from 16 to `SERVICES_MAX` (32). The shell's namespace had 16 names; `install.disk` made it 17, and the registry would have refused the whole namespace (devices-audio hit the same with `audio`, its Bugs section).

## K134's other half: updating a kernel

Replacing the kernel of an installed system, from that system, is writing `\kernel\kernel.elf` on its own EFI system partition. That needs the system disk's FAT partition served as files. That is J67 (the FAT service under /mnt, TheJat-WSL's lane). Until then, a kernel is replaced by installing again, or by writing the partition from another machine (`mcopy -i disk@@1M`). K132 (A and B kernels) builds on this layout: two files on the same partition.

BIOS: an installed disk does not boot from BIOS. The BIOS loader (stage2) reads the kernel from the ISO, and would need a FAT reader. On a PC with only BIOS, the stick stays the way to run TheTaaJ.

## Bugs

1. **`boot64-test` and `boot64-uefi-test`: the shell's names were not what the test expected.**
   - *Evidence:* both failed with `FAIL: no output matching "^keys display init system files files.look tmp tmp.look dev proc disk.look nic net windows trace trace.symbols\s*$"`. Every other check of both boots passed.
   - *Cause:* the shell's namespace now has `install.disk`, the name the shell gives `install`. The test lists every name in that namespace (EXPECT_NAMES, Makefile), and was not told.
   - *Fix:* `install.disk` added at the end of that line, where init registers it.
   - *Proof:* the rerun below.
2. **Found while writing, before any test: a TaajFS of more than 4 GiB.**
   - *Evidence:* the first `Layout::of` refused only a disk whose TaajFS needed more than 2^32 blocks. A TaajFS volume holds at most 2^20 (`taajfs::format::MAX_BLOCKS`, until J75).
   - *Cause:* `format` refuses more (`BadSize`). So any disk bigger than about 4 GiB, which means every real one, would have had its table and EFI partition written, and then failed at "making TaajFS".
   - *Fix:* the partition stops at MAX_BLOCKS; the rest of the disk stays free.
   - *Proof:* the 64 MiB test disk is laid out as before (the same sizes in the log). The cap itself is not run in a test: a disk of more than 4 GiB would have to be filled.
3. **Found while writing: the registry's 16 names per namespace.** As in `devices-audio`: one more name for the shell would have been a 17th. The registry refuses a whole namespace that is too long, and the shell would have had no names at all. `NAMES_MAX` is now `SERVICES_MAX` (32), so it went in before any boot was tried.

## How I checked it

- **Host tests:** `cargo test partition` in taajfs passes 10 of 10. Two are new: an installed disk's table (TaajFS found as the second entry, the EFI entry in its place, the copy at the end enough alone), and overlapping or oversized partitions refused. `gpt_sectors` gives exactly the sectors `gpt_table` gives for one TaajFS partition.
- **`install64-test`, run in a built tree (TheTaaJ-night) under the test lock, passed on its first run:**
  - The live PC started `nvme` for the second disk ("for the installer, as "install.disk"") and kept virtio as the system's.
  - `install` alone wrote nothing.
  - `install --erase-target` wrote the table and a FAT16 EFI system partition, and copied 83 files in 12 directories (10838 KiB).
  - On the host, `sgdisk -v` found no problems, with partition 1 `EF00` at 2048-67583 and partition 2 TaajFS from 67584. mtools read the loader and kernel back byte for byte, and tfstool read `long` and `bin/wc`.
  - The q35 with OVMF and no CD booted from the NVMe disk. Its fs said "TaajFS partition: sectors 67584 to 131031", and read, ran and wrote files there.
- **The tests this touches**, on the same branch:
  - first run: `nvme64-test`, `ahci64-test`, `kill64-test` and `power64-test` passed (fs now uses `taaj::disk::Region`, and init sees a second disk on machines that have two);
  - `boot64-test` and `boot64-uefi-test` failed on the shell's names (bug 1);
  - after the fix, `install64-test`, `boot64-test`, `boot64-uefi-test` and `aarch64-test` all passed (rerun 23:39-23:49).
- **Not run:** the full `make test64`.

## What is still missing

- **Updating the kernel from the running system** (J67's FAT service, above).
- **BIOS boot of an installed disk** (a FAT reader in stage2).
- **Choosing the disk.** `install` installs on "the second disk", the one init found after the system's. A machine with three disks, or one where the system runs from the disk to be installed on, needs `install` to list the disks and be told one. That waits for a disk service that knows more than one disk (K9's "more than one disk").
- **Disks bigger than 4 GiB.** A TaajFS volume holds at most 2^20 blocks of 4 KiB until J75. The installer stops its partition there, and the rest of the disk stays free, outside any partition. A real PC's disk is far bigger than that.
- **A real PC** (K1): only QEMU's NVMe disk and OVMF were tried.

## Testing note

`make install64-test` (part of test64) boots two machines in turn:
1. QEMU's PC from the ISO, with the test disk (`/boot` on it) and an empty 64 MiB NVMe disk. `install`, then `install --erase-target`.
2. The host reads that disk: `sgdisk -v` (if installed) finds the table whole; mtools reads the loader and kernel back byte for byte; tfstool reads TaajFS's files.
3. A q35 with OVMF boots from the NVMe disk alone, with no CD. fs finds TaajFS in the second partition, files written by the installer are read, and a file written there is read back by the host.
