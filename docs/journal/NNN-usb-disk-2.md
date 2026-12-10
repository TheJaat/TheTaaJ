# usb-disk-2: the system's stick by what is written on it - the boot disk's identity in BootInfo (K78, part 4)

Branch `usb-disk-2`, on `usb-disk-1` and `crash-rec-2` (merged in here: BootInfo's fields after 136 bytes are crash-rec-1's and -2's, and these come after them - so this merges after both). MaK-WSL/devices (Track E), 2026-12-10. Repositories: TheTaaJ, TheKernel, TheBootloader (branch `usb-disk-2` in each).

## Why

`usb-disk-1` finds the system's stick by what the stick is (vendor:product and its serial number, else its port), never by order. That is the fallback. The coordinator (2026-12-10): first the boot volume's id, passed by both loaders in BootInfo, which usbstorage prefers when present.

TaajFS has no volume id: its superblock's spare words are taken (the first is the free map's place), and its format is the `taajfs` lane's. So the coordinator chose (2026-12-10) the disk's own identity instead, which needs no format change:

1. A general field: 16 bytes, a kind (the MBR's 4-byte disk signature, or the GPT disk GUID for a later installed GPT disk) and a "present" mark (kind 0 is none).
2. mkiso writes a random non-zero signature into each image.
3. Two sticks with the same signature (a copy made with dd): ambiguous - fall back to `usb-disk-1`'s identity rule, logged.
4. A stick whose sector 0 cannot be read is never chosen by its signature.

A TaajFS volume id in the superblock would be the better long-term key: asked of TheJat-WSL in the mailbox as a request, not a blocker.

## What

TheBootloader:

- `headers/boot/taajboot.h`: `BootDiskKind` (176; `TAAJ_BOOT_DISK_NONE`, `_MBR`, `_GPT`), `BootDiskLength` (180; 4 or 16), `BootDiskId[16]` (184). The structure is 200 bytes; the size check says so.
- `headers/boot/bootdisk.h` (new, pure C, shared by both loaders and the host tests):
  - `BootDiskFromSectors`: a disk's first two sectors. If one of the four MBR entries is type 0xEE and sector 1 holds "EFI PART", the GPT disk GUID; otherwise the MBR signature (bytes 440-443). Without 55 AA, or all zeroes: none.
  - `BootDiskFromDevicePath`: UEFI's device path for the loader's own partition, walked to its "hard drive" node (type 4, subtype 1), which carries the same signature or GUID. A CD's node (subtype 2): none. The walk is bounded, and stops at a node of length 0.
- Stage 2 (BIOS):
  - `bios_disk.c`'s `read_disk_start` reads the boot disk's first two sectors (one int 13h call, retried once), only from a disk of 512-byte sectors. A CD's first sectors are the hybrid image's system area, whose MBR describes a stick, not the CD.
  - `longmode.c`'s `FillBootDisk` hands the identity to BootInfo.
- The UEFI loaders: `common.h`'s `BootDiskOfImage`, from the loaded image's device handle's device path, used by both.
  - The PC's (`main.c`, `FindBootDisk`) puts it in BootInfo.
  - AArch64's (`aarch64.c`) has no BootInfo: its kernel reads a device tree. So, as the coordinator asked (2026-12-10, part 4b), it goes in `/chosen` as `taaj,boot-disk`, 18 bytes: the kind, the length, the 16 bytes of BootInfo's three fields. It is made before ExitBootServices (the firmware is asked for the device path) and written after `taaj,efi-runtime`. Its name joins the strings added, and room for it is in the new tree's capacity.
- `tests/bootdisk_test.c` (new) in the stage 2 host tests:
  - MBR and GPT disks, zeroes, no 55 AA, a protective MBR without a header;
  - stage 2's read through the simulated BIOS: a stick, a CD (none), a first sector that fails (none);
  - device paths: MBR and GUID nodes, a node without a signature, a CD's node, broken paths;
  - the offsets.

TheTaaJ:

- `tools/mkiso`: a hybrid image's MBR gets a disk signature at 0x1B8 (440).
  - `mkiso` makes it random (from `/dev/urandom`; the time and process id where there is none). `--disk-id N` gives one.
  - With `SOURCE_DATE_EPOCH` set (a reproducible build), it comes from the image's bytes, so the library's promise holds: the same files make the same bytes.
  - Test `the_disk_signature_is_given_or_made_from_the_files`.
- `user/src/bin/init.rs`: the kernel's new `bootdisk` message (kind, length, 16 bytes) is written into a page kept as `usbstorage.boot`. It is written each time init starts, since the kernel's messages come to every init, and is all zero when none came.
- `user/services/usbstorage.service`: `grant usbstorage.boot read`, always before the disk's two. After usb-disk-1's part 6 was merged in, it is handle 3 (after `usbstorage.names`, handle 2), and the disk's channels are 4 and 5.
- `usb/src/disks.rs`:
  - `BootDisk` (`from_bytes`, as init lends it; `of_disk`, read off a stick's first two sectors as the loaders read them);
  - `choose_by_boot_disk`: the one stick bearing it; none in, `Nothing`; two, `Ambiguous`;
  - its constants, which equal abi's (usbstorage asserts so when built: `usb` has no dependencies).
- `user/src/bin/usbstorage.rs`:
  - It logs the boot disk it was lent (`[usbstorage] the boot disk: MBR signature 0x...`, or "not known").
  - When the boot disk is known, it reads each stick's first two sectors as the stick comes (`read_identity`). An unreadable stick is said and never chosen by its identity.
  - `settle` chooses the stick bearing the boot disk's identity (`the system's disk (it bears the boot disk's identity)`). Every other stick is named at once, since none of them is the system's disk.
  - Two bearing it: said once, then `choose` among those two by what each stick is.
  - With no identity from the loader (booted from a CD), as `usb-disk-1`: `choose`.
  - A stick bearing the boot disk's identity is never named while the system's disk is still to be chosen.

TheKernel:

- `abi`: `BOOT_DISK_SIZE` (18), `BOOT_DISK_MBR`, `BOOT_DISK_GPT`.
- `kernel64/src/bootinfo.rs`: `boot_disk()`, read past the 136 bytes as `crash_record()` reads its fields, only when `Size` says the loader wrote them; a kind and length that disagree, or zeroes: None. `BootDisk` displays as `MBR signature 0x12345678` (fdisk's number) or `GPT disk` and the GUID's bytes.
- `kernel64/src/main.rs`: `  boot disk      MBR signature 0x...` in the boot log, and the `bootdisk` message to init, before the devices. The boot channel has no limit (`ipc::boot_channel`).
  - AArch64: `/chosen`'s `taaj,boot-disk` is read as `taaj,crash-record` and `taaj,efi-runtime` are. `BootDisk::from_bytes` (shared with the PC's checks through `BootDisk::new`) accepts only 18 bytes, a kind and length that agree, an identity that is not all zero, and zeroes after it. It is logged the same way, and `start_init` sends init the same `bootdisk` message.
  - Host tests: `bootinfo::tests::the_boot_disk_property_is_read_as_the_loader_writes_it` (the bytes, their display, back to bytes, and nine ways of not being one); `devicetree::tests::the_boot_disk_in_chosen_is_read_back` (a /chosen built as the loader writes it, the 18 bytes padded to 20, read back through the tree, and the property after it still found).
- `scripts/stick-test.sh`: on both the BIOS and the UEFI stick boots, the kernel logs the stick image's own signature (read from the image with `od`), usbstorage was lent it, and the stick was chosen as bearing it.

## Bugs

None found in this part's own code by the host tests.

Found while building it: the worktree's `make` was not the LLVM 18 wrapper's (it covers `~/projects/TheTaaJ*` only), so the stage 2 test program linked against LLVM 21's missing i386 runtime. Built with `~/opt/llvm-18.1.3/bin` first on `PATH`. A setup difference only, not a code bug.

1. **usbstorage's list of startup handles was left as before.** The list in the module comment still said the disk's channels were 2 and 3. They had been 3 and 4 since this branch put the boot page at 2.
   - Evidence: found while merging usb-disk-1's part 6, which adds another handle.
   - Cause: the code was changed, and the comment that lists the handles was not.
   - Fix: the list now gives all six handles as they are after the merge: usb, pings, init for names, the boot page, and the disk's two channels.
   - Proof: read against `main()`'s `startup_handle` calls and `usbstorage.service`'s grant order.

## Merged in: usb-disk-1's parts 5 and 6

usb-disk-1 now names its sticks through init, using the registry's new `Withdraw` (see its journal). Merged into this branch:
- `usbstorage.service`: `usbstorage.names` (handle 2) comes before `usbstorage.boot` (handle 3).
- init's `named` table has 111 entries.
- `usb-test.sh`: part 6's checks, with this branch's 16 MiB sticks.
- `usb/src/tests/mod.rs`: both sides' tests.
- Checked: `cargo test` in `usb`, 42 passed; `cargo check --release --bins` for x86_64 and AArch64, clean; `bash -n` on `usb-test.sh`.

## How I checked it

- `make test` in `bootloader` (stage 2's host tests, with LLVM 18.1.3): 286 checks, 0 failed, the new boot disk checks among them.
- Stage 2 and the UEFI loader (`BOOTX64.EFI`) build; `headers/revision.h` restored, not committed.
- `cargo test` in `tools/mkiso`: 13 passed. By hand:
  - two runs of `mkiso` gave two different random signatures;
  - two runs with `SOURCE_DATE_EPOCH=0` gave the same bytes;
  - `--disk-id 0xCAFE` wrote `fe ca 00 00`.
- `cargo test` in `usb`: 41 passed. New: `the_boot_disk_is_read_off_a_stick_as_the_loaders_read_it` and `the_system_stick_is_the_one_bearing_the_boot_disk` (wherever it is; not in, nothing; unreadable, never; a dd copy, ambiguous).
- `cargo test` in `servicefile`: 11 passed.
- `cargo check --release --bin usbstorage --bin init` for x86_64 and AArch64: clean.
- `cargo check` of the kernel for x86_64 and AArch64: clean. A deliberate type error showed that the check reaches the code.
- The kernel's host tests (`cargo test --lib`): 354 passed, 2 new.
- `BOOTX64.EFI` and `BOOTAA64.EFI` build with `-Werror`.
- `bash -n` on `stick-test.sh`.

No boots today: development only, by the coordinator.

## Testing note

Host tests, done: stage 2's (286 checks), mkiso's (13), usb's (41), servicefile's (11); the builds above.

For the next night test, on this branch as pushed, after `crash-rec-2` and `usb-disk-1`:

1. `make stick64-test`: on both the BIOS and the UEFI boots from the stick, `boot disk MBR signature 0x...` is the stick image's own signature; usbstorage logs the same; and the stick is the system's disk "as it bears the boot disk's identity".
2. `make usb64-test`: unchanged from `usb-disk-1`. Its machines boot from a CD, so the boot disk is not known and the identity rule is used.
3. `make stage2-test`: the boot disk checks with the real ISO.
4. Every boot test, since BootInfo grew (200 bytes) and init has one more kept page and named handle.
5. The AArch64 UEFI boots (`aarch64-uefi-test`, `aarch64-menu-test`): unchanged. Their ESP is a FAT file system on the whole virtio disk, with no partition table, so the firmware's path has no hard drive node and no `taaj,boot-disk` is put. No test boots AArch64 from a partitioned disk yet. What a later test night needs to cover it:
   - **The image:** a GPT disk, its ESP a partition of it, with a random disk GUID (`sgdisk -n 1:2048:+8M -t 1:ef00 -G`, or mkiso's hybrid with the ESP appended, which gives an MBR signature). The ESP holds today's files: `EFI/BOOT/BOOTAA64.EFI`, `kernel/Image` and its `.sig`. It is attached as today's whole-disk ESP is (`virtio-blk-pci`), or as a `usb-storage` stick on QEMU's `qemu-xhci` to exercise usbstorage's choice.
   - **The checks:** the loader's AAVMF path then ends in a hard-drive node with signature type 2. The kernel logs `boot disk GPT disk <the GUID's bytes>`, which the test reads back from the image's GPT header (bytes 568-583 of the disk: LBA 1, offset 56). As a stick, usbstorage logs the same identity and "the system's disk (it bears the boot disk's identity)".
   - **Where:** a third boot in `aarch64-uefi-test.sh`, or a `stick-test.sh` variant for AArch64. Both are boot-lane files of this machine.
