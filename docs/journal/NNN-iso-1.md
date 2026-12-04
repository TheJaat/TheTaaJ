# Our own ISO writer

*Journal entry #NNN · J24, in a branch (`iso-1`) stacked on `ci-2`. Written on TheJat-WSL/ci, the night of 2026-12-04, the user asleep: TheJat-VM's lane (Era 9, the road to TheTaaJ building itself), taken on at the user's word.*

## Why

Every TheTaaJ image was made by xorriso. For J25, TheTaaJ building itself, everything the build runs must be something TheTaaJ can run - and xorriso, with libisofs, libburn and libjte behind it, is a large C program for a small job. Ours writes what TheTaaJ's images need: a bootable CD that is also a bootable disk.

## What it is

`tools/mkiso`: a library (`lib.rs`, everything host-tested) and a program.

```
mkiso -o OUT [-V VOLUME] [-b BIOS_IMAGE] [-e EFI_IMAGE] [--mbr MBR [--append N TYPE FILE]...] DIR
```

In 2 KiB blocks:

- **0-15, the system area**: zeros, or for a hybrid image the bootloader's `mbr.bin`. Its first 432 bytes are kept; at 0x1B0 goes the BIOS image's place in 512-byte sectors (what `mbr.asm` reads), and then the partition table.
- **16 on, the volume descriptors**: the primary one, El Torito's boot record, the terminator.
- **For a hybrid image, a second set at partition 1's own block 16** (absolute 32), with its own path tables and directories addressed from the partition's start, as xorriso's `-partition_offset 16` writes them. Partition 1 is itself a file system another system can mount.
- **The boot catalog**, also the file `/BOOT.CAT`:
  - the BIOS entry: no emulation, 4 sectors loaded, as stage1 wants;
  - the UEFI section, platform 0xEF, whose entry is the FAT image, its size in sectors.
- The path tables, the directories (a record never crossing a block), then each file on blocks of its own, in path order.
- **The partition table**:
  - partition 1 the ISO, active, type 0x17, from 32 KiB, ending on 1 MiB;
  - each appended image after it, from a 1 MiB boundary: the ESP (0xEF) as partition 2, a stick's TaajFS (0x7F) as 3;
  - CHS from 64 heads and 32 sectors, as xorriso does.
- **Names are ISO 9660's**: upper case, `A-Z 0-9 _` and one dot, a file's ending in `;1`. TheTaaJ's BIOS loader looks for `STAGE2.BIN` and `KERNEL/KERNEL.ELF` by exactly those. A name that cannot be written so, or two that become one (`Kernel` and `KERNEL`, a file `A` and a directory `A`), is refused - never changed into something else.
- **Reproducible**: no date unless SOURCE_DATE_EPOCH gives one, and the same files give the same bytes - what J25's "builds itself again to the same bytes" needs.

**Every image is mkiso's now**:
- the Makefile's: the 32-bit ISO, `image64.iso` (hybrid), the stick's, the big kernel's;
- the five scripts that make their own: crash, gdb, fault, the UEFI menu, the UEFI placement.

xorriso is still on the host only to *read* images in a host test, as a second opinion.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What it reads | The primary names (ISO 9660 level 3, upper case) | Rock Ridge and Joliet, as xorriso's `-R -J`: nothing of TheTaaJ reads them - the BIOS loader reads primary names, UEFI reads the FAT image - and each is another directory tree to write |
| Partition 1's own descriptors | Written, as xorriso does | Left out: TheTaaJ never mounts partition 1 (its loader reads from the disk's start), but another system mounting the stick's first partition would find nothing |
| A name ISO 9660 cannot hold | Refused, naming the path | Mapped (`a-b` to `A_B`), as mkisofs does: two files could become one, silently - the kind of failure this project fails loudly on |
| Dates | None, or SOURCE_DATE_EPOCH's | The clock: two builds of the same tree would differ |

## Bugs

None reached a boot: the host tests and xorriso's reading of the result came first.

## How I checked it

- Host, `cargo test` in `tools/mkiso` (11 tests):
  - read back as the loader reads, from the disk's start and from partition 1's;
  - El Torito's validation checksum, BIOS entry and UEFI section;
  - the MBR's code, stage1's place and the partitions and their alignment;
  - the same bytes twice, and a date written only when given;
  - 300 files spanning directory blocks; eight levels deep and refused at nine;
  - every refusal;
  - partitions 2, 3 and a gap;
  - dates;
  - **xorriso reading mkiso's image**: the files, both El Torito entries, the partition offset, the ESP.
- `make iso64`, reported by xorriso: BIOS and UEFI entries, partition 1 at 64 for 26,560 sectors and the ESP at 26,624 for 16,384 - xorriso's own image's numbers.
- The boot tests that boot these images: `boot64-test`, `boot64-uefi-test`, `stick64-test` (BIOS and UEFI from a USB stick), `install64-test`, `ab64-test`, `big64-test`, `crash64-test`, `gdb64-test`, the fault parts, `uefi-menu64-test`, `uefi-place64-test`; then `make test64`.

## Not done

- **Running on TheTaaJ.** It is std Rust, for the host today; on TheTaaJ with Rust's std for TheTaaJ (J15).
- **Rock Ridge and Joliet**, if something ever needs the long names.

## Testing note

Start: on the host, after `make mkiso`

| Type | You should see |
|---|---|
| `tools/mkiso/target/release/mkiso -b stage1.bin -o /tmp/t.iso build/iso64` | nothing, and `/tmp/t.iso` |
| `xorriso -indev /tmp/t.iso -find /` | `'/STAGE1.BIN'`, `'/KERNEL/KERNEL.ELF'`, ... |
| `make run64` | TheTaaJ booting from `image64.iso`, made by mkiso |

Automated: `cargo test` in `tools/mkiso`; `make boot64-test stick64-test install64-test`.
