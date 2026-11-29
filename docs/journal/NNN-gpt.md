# GPT: TaajFS in a partition of its own type, as on a PC's own disk

*Journal entry #NNN · K11, the `devices` lane's (MaK-WSL's), done by TheJat-WSL at the user's word while MaK-WSL builds the desktop: the `files` lane's J67 (a second disk) waits for it. Written by day, with quick checks only. The item: "GPT partitions, and finding the TaajFS partition on a real disk".*

## Why

TheTaaJ found its volume at the start of a disk, or in an MBR partition of type 0x7F: the USB stick's layout (entry 145). A PC's own disk, and nearly every disk partitioned since about 2010, has a GUID partition table instead. Its first sector is a "protective" MBR, one entry of type 0xEE covering the whole disk, so `fs` saw no 0x7F partition there and took the whole disk for the volume. A second disk (J67) and installing TheTaaJ onto a disk (K12) both need the partition found.

## What it is

**`taajfs::partition::find_volume`**: where on a disk the volume is, read through a function that reads a sector. `fs` reads through the disk driver; tfstool reads from the image file.
1. An MBR partition of type 0x7F, as before: it comes first.
2. Else, if the MBR is a protective one (an 0xEE entry), the GPT in sector 1:
   - the header: "EFI PART", its size, its CRC32 (computed with that field zero), and that it says it is in sector 1;
   - its entries: their count and size are sensible (entries of 128 bytes or more, at most 4 MiB of them, on the disk), and their CRC32 matches;
   - the first entry of **TaajFS's type GUID, `63269D6B-DB35-4854-9CD8-787AF848B87B`**, that lies within the sectors the header gives partitions.
3. Else, if that table is damaged, the copy at the disk's last sector, as the UEFI specification says.

A table is believed only when both its CRCs say it is whole. A header that claims entries past the disk, or a million of them, is not read at all.

TaajFS's GUID is a random version-4 GUID made for it, as Linux, Windows and every other system have their own. On the disk the first three of its fields are little-endian, as all GPT GUIDs are.

**`tfstool gpt DISK IMAGE`** makes a GPT disk whose one partition holds a volume image. The partition starts 1 MiB in, as partitioning tools align them, and the disk has a protective MBR, both headers and both copies of the entries. The disk's and the partition's GUIDs are random. The other tfstool commands (`ls`, `get`, `put` and the rest) find the volume in it.

CRC32 is the one zlib and Ethernet use, in `partition.rs`: twenty lines, checked against the standard check value (`123456789` gives `CBF43926`).

## Checked

- **`cargo test` in taajfs:** six new tests:
  - CRC32's check value;
  - a GPT disk written is found;
  - a damaged primary header, or primary entries, is passed over for the copy; both damaged, nothing is found; the copy missing, the primary is enough;
  - no protective MBR, another partition type, a header claiming entries past the disk, a million entries, or entries too small: not believed;
  - a partition outside the usable sectors is refused, and not written;
  - an MBR's 0x7F partition is still found first, and a disk with no table is the volume.
- **`make tfscheck`** runs a new `tools/tfstool-rs/gpt-check.sh`, against two other implementations:
  - `sgdisk -v` (gdisk) finds no problem in a disk tfstool made; sgdisk and `sfdisk` (util-linux) see the partition at 2048, of TaajFS's type, named "TaajFS";
  - a disk sgdisk partitioned, the volume written into its partition: tfstool finds it;
  - the same disk with its primary table wiped: found through the copy.
  A machine without sgdisk or sfdisk skips those, and says so.
- **`gpt64-test`**, new: the test disk wrapped by `tfstool gpt`, booted on both CPUs. `fs` says `TaajFS partition: sectors 2048 to 18431`, mounts it, and `cat welcome` reads a file from it.
- **`stick64-test`** (the MBR partition, found by the same function now), **`boot64-test`** and **`make kernel64-test`**: pass.
- The full `make test64` is for the night.

## Not done

- **A real disk.** The devices lane's K11 is one of its "real PC" items. The parsing is held to sgdisk's and sfdisk's tables, but the PC's own disk is for K3, the day on the real PC.
- **Disks of 4096-byte sectors.** On those a GPT's sectors are 4096 bytes; TheTaaJ's block interface is 512-byte sectors (`abi::block::SECTOR`), as are QEMU's and most disks'. Such a disk is for the devices lane when one is at hand.
- **The partition's GUID and name** are read but not used: nothing asks for a partition by them yet. J67 (a second `fs` for a second disk) is the first that might.

## Testing note

| Do | You should see |
|---|---|
| `make tfscheck` | `gpt-check passed` (or a `skip` line without sgdisk) |
| `make gpt64-test` | `GPT (x86_64): fs found the TaajFS partition at sectors 2048 to 18431 ...` and the same for aarch64 |
| `tfstool gpt disk.img volume.img`, then `sgdisk -p disk.img` | one partition from 2048, code `63269D6B-...`, named TaajFS |

Automated: `make tfscheck` (taajfs' tests in `make kernel64-test`); `gpt64-test` (part of `make test64`).
