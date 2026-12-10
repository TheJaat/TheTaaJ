# usb-volid-1: the system's stick known by its TaajFS volume id (K78)

Branch `usb-volid-1`, MaK-WSL/devices (Track E), 2026-12-10, on `usb-disk-2`. It also touches TheBootloader (`usb-volid-1`).

## Why

`usb-disk-2` has the loaders tell the kernel which disk they booted from: the MBR's signature or GPT's disk GUID. usbstorage then serves the stick that bears it. That identifies the *disk*, not the system's *volume*.

TheJat-WSL's `volid-1` (on `inline-1`; their mailbox 24) gives every TaajFS volume, from version 20, a 16-byte id in its own superblock. It is kept through copies, resizes and snapshots, and changed on purpose by `tfstool clone-id`. The coordinator asked (2026-12-10) for it to be used alongside the disk identity, in the loaders and in usbstorage, host-tested with bad CRCs, the bit missing, and both slots.

Searched first: nothing reads the id outside `taajfs` and `fileserver`.

## The plan, in three parts

1. **The readers** (done, below): one in C for the loaders (`bootdisk.h`) and one in Rust for usbstorage (`usb::disks::volume`). They read the same bytes the same way, against the same test cases.
2. **The loaders:** BIOS stage 2 and UEFI find the TaajFS volume on the boot disk, read its two slots' first sectors, and put the id in BootInfo and the AArch64 `taaj,boot-disk` property, and so in a bigger `abi::BOOT_DISK_SIZE`.
   - The coordinator's condition: a new kernel with an old loader, and an old kernel with a new loader, must both still boot. The existing length byte is used, a short record is "no volume id", and both directions are host-tested.
   - The BootInfo offsets will be named here, so TheBootloader's change can be checked.
3. **usbstorage** chooses the stick by its volume id first, then by the disk identity as before.

## Part 1: the readers

What the id is, as volid-1 publishes it, read from the first sector of each superblock slot. Slot 0 is the volume's block 0; slot 1 is its block 1, 8 sectors on (TaajFS blocks are 4096 bytes).

| Byte | Field | Required |
|---|---|---|
| 0 | magic, u32 LE | 0x5346414A |
| 4 | version, u32 LE | 20 or more |
| 8 | block size, u32 LE | 4096 |
| 16 | generation, u32 LE | the higher one is the live slot |
| 28 | features, u32 LE | bit 0x10, "a volume id" |
| 72 | the id, 16 bytes | not all zeros |
| 88 | CRC-32 (zlib's, IEEE) of bytes 0-87 | holds |

- A slot whose CRC does not hold is not trusted. The CRC covers the magic, the version, the generation and the features as well as the id.
- Of two slots that hold, the one with the higher generation wins. An id in only one slot is that slot's.
- Neither the loader nor usbstorage writes the volume.
- Only these published bytes are read; nothing depends on `taajfs`. So this does not wait for `inline-1` and `volid-1` to merge. It agrees with them because the format is written down and both readers are checked against a slot whose CRC Python's `zlib` computed.

**C** (`bootloader/headers/boot/bootdisk.h`):
- `BootDiskCrc32` (a bit at a time: 88 bytes, twice a boot);
- `BootDiskSlotVolumeId(sector, id, &generation)`;
- `BootDiskVolumeId(slot0, slot1, id)`, where either slot may be 0 (not read);
- `TAAJFS_*` names for the bytes, and `TAAJFS_SLOT1_SECTOR`.

**Rust** (`usb/src/disks.rs`, `volume`): `crc32`, `of_slot`, `id(slot0, slot1)` and the same constants. A short read is "none", never a panic.

## Part 2a: the BIOS loader, the kernel, init - and part 3, usbstorage's choice

### Finding the volume

The id is the *volume's*, so the loader must first find the volume on the boot disk. `BootDiskFindVolume` (C, `bootdisk.h`) and `usb::disks::volume::find` (Rust) do it as taajfs's `partition.rs` does:
- a disk that is one volume from sector 0 (the run disk, the test disks): TaajFS's magic in sector 0;
- an MBR (a stick, the hybrid image's table): the first entry of type 0x7F;
- a GPT (an installed disk): the first entry of TaajFS's type GUID (63269D6B-...), at most 128 entries, an entry size of 128, 256 or 512.

A partition too small to hold slot 1 is passed over. The GPT's CRCs are not checked: a wrong start only finds slots whose own CRC fails, which give no id.

`BootDiskVolumeIdOfDisk` / `volume::of_disk` then read the two slots' first sectors (the volume's first sector, and 8 on) through a "read one sector" callback.

### The BIOS loader

`bios_disk.c`'s new `read_disk_sector512` is one 512-byte sector through int 13h. It refuses on a CD (2048-byte sectors) and for a sector past 32 bits. `longmode.c`'s `FillBootDisk`, after the disk's identity, reads the volume id into BootInfo. The buffers are `static`, not on stage 2's stack.

### BootInfo: the offsets (TheBootloader's `taajboot.h`, for checking)

| Offset | Field | |
|---|---|---|
| 176 | `BootDiskKind` | (usb-disk-2) |
| 180 | `BootDiskLength` | (usb-disk-2) |
| 184 | `BootDiskId[16]` | (usb-disk-2) |
| **200** | **`BootVolumeIdLength`** | u32: 16, or 0 for none |
| **204** | **`BootVolumeId[16]`** | |
| **220** | **`BootVolumePadding`** | u32, 0 |

`sizeof(TaajBootInfo_t)` is now **224** (it was 200). It is checked by `taajboot.h`'s size typedef and by `bootdisk_test.c`'s `offsetof` checks.

The kernel reads the new fields with `BootInfo::after` (`bootinfo.rs`, `boot_volume()`), only when the loader's `Size` covers them. So the two directions behave like this:
- **A new kernel with an older loader** (Size 200, or less) never reads past what was written: no volume id. Host-tested with Size 136, 176, 200 and 219.
- **An older kernel with a new loader** reads its fields by offset, as before. The new ones are past them, and Size only grew.

### Kernel → init → usbstorage: the record

`abi`:
- `BOOT_DISK_SIZE` stays 18 (kind, length, 16 bytes);
- new: `BOOT_VOLUME_AT` = 18, `BOOT_VOLUME_SIZE` = 16, `BOOT_RECORD_SIZE` = 35.

The record is the disk's 18 bytes, then a **length byte** (16, or 0 for none), then the id. The kernel's "bootdisk" message is now this record (`bootinfo::boot_record`), sent when the disk or the volume is known. How each side handles the other's version:
- **A kernel of before** sends 18 bytes. The new init keeps a 35-byte record, zero past what came, so the length byte is 0: no volume id (`volume::of_record`).
- **An init of before** keeps 18 bytes: the disk's identity, exactly as before.
- **usbstorage** reads the record from init's page. `of_record` gives an id only when the record reaches it, the length byte is 16, and the id is not all zeros. Host-tested with 18, 34 and 35 bytes, length 4, and zeros.

On AArch64 the loader will put the id in a **property of its own**, `taaj,boot-volume` (16 bytes), and leave `taaj,boot-disk` exactly 18 bytes. A kernel of before passes over a property it does not know; its `BootDisk::from_bytes` takes exactly 18 bytes, so a longer `taaj,boot-disk` would have lost it the disk's identity too. The kernel already reads `taaj,boot-volume`; the loader's half is part 2b.

The kernel logs `  boot volume    TaajFS volume 8-4-4-4-12`, as `tfstool dump` writes it.

### usbstorage's choice (part 3)

When the record has a volume id, each stick's own id is read once when it comes (`read_volume`: its first two sectors, the volume found, the two slots; a sector at a time). `settle` then:
1. **By the volume id** (`disks::choose_by_volume`):
   - one stick bears it: that stick is the system's disk ("the system's disk (it bears the system's TaajFS volume id)");
   - several bear it (copies not yet given their own ids by `tfstool clone-id`): only those go on to step 2;
   - none bears it: every stick bearing *another* volume's id is out, since the system's volume is not on it whatever its disk identity says. Sticks whose id could not be read go on to step 2.
2. **By the disk's identity**, as before, among those left.
3. **By what the stick is**, as before.

A stick bearing the volume id is never given a name of its own while the system's disk is to be chosen, as with the disk identity. usbstorage logs `the system's volume: TaajFS volume ...`.

### stick-test

`kernel64/scripts/volume-id.py IMAGE` reads an image's volume id the loaders' way, in Python with zlib, as a check independent of both readers. `stick-test.sh` reads the stick's id *before* the boot: the file service gives a volume without one its id at its first change, after the loader has looked.
- **The stick has an id:** the BIOS machine must log it as `boot volume`, usbstorage must be lent it, and usbstorage must choose the stick by it.
- **The UEFI machine,** until part 2b, and any stick without an id (made before TaajFS version 20: today's `main`): chosen by the MBR signature, as before.

So the test passes before and after `volid-1` merges.

## Part 2b: the UEFI loaders (x86 and AArch64)

The UEFI loader comes from a partition (the EFI system partition). The firmware's Block I/O for that partition reaches only that partition, so the volume id needs the *whole disk's* Block I/O:
- `BootDiskWholeDiskPath` (`bootdisk.h`, pure, host-tested) copies the loader's device path up to its first hard-drive node and puts an end node after it. A path with no hard-drive node (a whole disk, a CD), a broken node, or too little room gives 0.
- `VolumeIdOfImage` (`uefi/common.h`, both loaders):
  - `LocateDevicePath(BlockIo)` on that path. It must match the whole path, so the handle is the disk itself and not a partition matched part way;
  - the disk must be present, not a logical partition, with 512-byte blocks;
  - its first two blocks are read, then `BootDiskVolumeIdOfDisk` reads through `ReadBlocks`, a block at a time into a page-aligned buffer (any `IoAlign`). Reads only.
- `efi.h` gains `EFI_BLOCK_IO_PROTOCOL` / `EFI_BLOCK_IO_MEDIA`, and `LocateDevicePath`'s type.
- **x86** (`main.c`, `FindBootDisk`): `BootVolumeIdLength`/`BootVolumeId` filled.
- **AArch64** (`aarch64.c`): `/chosen`'s new `taaj,boot-volume` property, 16 bytes, after `taaj,boot-disk`. Its name is added to the strings, and the new tree's capacity is counted with it. The kernel reads it with `bootinfo::volume_from_property`: exactly 16 bytes, not all zeros.

`stick-test` now expects the volume id on both machines (BIOS and UEFI) when the stick has one.

## Bugs

None found in this branch's code so far.

## How I checked it

- **TheBootloader's stage 2 host tests** (`make -C tests`): 301 checks, 0 failed. `bootdisk_test.c`'s `volume_id_tests` covers:
  - zlib's check value ("123456789" → 0xCBF43926);
  - both slots alike;
  - the higher generation winning, in slot 1 and then in slot 0;
  - a bad CRC (a byte of the id flipped, then the generation flipped, which the CRC covers): the other slot is used, even with the lower generation;
  - neither slot holding;
  - no feature bit, version 19, an id of zeros, another block size, not TaajFS: each no id;
  - one slot unread;
  - a later version with other feature bits: read;
  - a slot made by Python's zlib.
- **`usb`'s `cargo test`**: 44 passed. The same cases are in `the_volume_id_is_read_from_the_slot_that_holds_with_the_higher_generation` and `a_slot_checked_by_zlib_is_read`, plus short reads.
- Note for this machine: TheBootloader's host tests need LLVM 18 first on `PATH` outside `~/projects/TheTaaJ*`. The `make` wrapper only does that inside those trees. With this machine's clang 21, the link looks for an i386 `libclang_rt.builtins.a` that is not installed.

## How I checked part 2a and part 3

- **Stage 2's host tests:** 319 checks, 0 failed. New in `volume_on_disk_tests`:
  - a whole-disk volume, an MBR stick, and a GPT disk with the entry on the entries' second sector;
  - a partition too small for two slots; slot 1 unreadable, so slot 0's id; no TaajFS partition;
  - GPT entries of 100 bytes refused; damaged slots give no id;
  - the whole read through stage 2's simulated BIOS (`read_disk_sector512`, no call the BIOS refuses); a CD refused; a sector past 32 bits refused;
  - BootInfo's offsets 200 and 204, and its size, 224.
- **The kernel's host tests** (`cargo test --lib bootinfo`): 3 passed, 2 new: `the_volume_id_is_read_only_when_the_loader_wrote_it` and `the_boot_record_carries_the_disk_then_the_volume`.
- **`usb`'s tests:** 45 passed, 1 new: `the_volume_is_found_on_a_stick_and_the_system_stick_chosen_by_its_id`, covering finding the volume (MBR, whole disk, GPT, too small, bad entry size), the record (18, 34 and 35 bytes, length 4, zeros) and `choose_by_volume`'s three cases.
- **`volume-id.py`:** on a Python-made image it reads slot 1's id (the higher generation), and slot 0's once slot 1's CRC is broken.
- **Builds:** `cargo check` for the kernel (x86_64 and AArch64) and for every user program (both CPUs): clean. Stage 2 built. The UEFI loader (x86) built with `-Werror`, using a stand-in key header and the repository's monocypher; that build is the one TheTaaJ's Makefile runs.

## How I checked part 2b

- **Stage 2's host tests:** 325 checks, 0 failed. New: the device path cut before its hard-drive node (PCI, USB, hard drive, file, end); too little room; a node past the limit; a CD's node; a node shorter than 4.
- **The kernel's host tests:** `the_boot_disk_in_chosen_is_read_back` now also reads `taaj,boot-volume` back through the tree, and checks that 15 bytes or zeros are refused.
- **Builds:** both UEFI loaders (`BOOTX64.EFI` with `-Werror`, and `make aarch64`) built, with a stand-in key header. Kernel `cargo check` for both CPUs: clean.
- Not seen yet: real firmware's `LocateDevicePath` on OVMF and AAVMF. That is the night's `stick64-test` (UEFI machine).

## Testing note

Host tests, done: stage 2's (325 checks), the kernel's `bootinfo`, `usb`'s 45, and `volume-id.py` by hand. Boot tests, for the night:
- `make stick64-test`: until `volid-1` merges, the stick has no id and is chosen by its MBR signature as before. After it, the BIOS machine is chosen by the volume id.
- `make usb64-test`: the record's new bytes; usbstorage's choice with no id.
