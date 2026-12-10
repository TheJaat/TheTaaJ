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

## Bugs

None found so far.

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

## Testing note

Part 1 is host-tested only: stage 2's host tests and `usb`'s. Nothing that boots changes until part 2.
