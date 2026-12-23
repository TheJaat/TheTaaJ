# selfbuild-6 (J97, J25 step 6): TheTaaJ makes its own images - esptool (TheTaaJ's FAT code, mkfs.fat and mtools' bytes) and mkiso for TheTaaJ, both EFI partitions and the ISO the same as make's

*Journal entry #1197 · Written on MaK-WSL, 2026-12-22. On `selfbuild-4`; TheKernel 7443fb2 and TheBootloader untouched. Step 6 of the plan in repro-2's "What is still missing" (`1190-repro-2.md`). A development day: the boot test is written and checked with `sh -n` and `make -n`, not booted. Files: `tools/esptool/` (new), `fat/src/{boot,name,volume,lib}.rs`, `tools/selfbuild-image.py`, `tools/image-build-host-test.sh`, `tools/image-build-test.sh` (new), `tools/selfbuild-compare.py`, `Makefile`.*

## Why

The image TheTaaJ boots from is an ISO with an EFI partition in it (and AArch64's is an EFI partition on its own). The host makes the partitions with dosfstools' `mkfs.fat` and mtools' `mmd` and `mcopy`, the ISO with TheTaaJ's own mkiso (J24). mkiso is std Rust, so it builds for TheTaaJ as tfstool did (selfbuild-5). TheTaaJ has no mkfs.fat or mtools; it has its own FAT code, the `fat` crate, which `install` writes an EFI partition with and the file service reads. The plan asked for a small tool on that code giving the host's partition byte for byte, or, if that cannot be, a reason and another way.

## It can be: what it took

The first try - the crate as it is, formatting with its own `fat::format` and writing the files with a clock at `SOURCE_DATE_EPOCH` - differed from make's 16 MiB partition in 11773388 bytes, in 24645 sectors: `format` lays a volume out its own way (1 reserved sector, not mkfs.fat's 4, so everything after moves). Given mkfs.fat's empty volume instead, the crate's writing differed in 192 bytes in two sectors only: the root directory and `kernel/`. mtools writes `kernel` and `kernel.elf` as short names with Windows NT's case flags (byte 12: 0x08 the name in small letters, 0x10 the extension), the crate as a short name and a long one. The directories' dates, the clusters chosen, the FAT and the data were the same. So two things, both in the crate, and both left off for everything that used it before:

- **`fat::format_as_mkfs_fat`** (`boot.rs`): a FAT16 volume as dosfstools 4.2's mkfs.fat makes one in an image file. Its choices, for 16 to 128 MiB (the sizes measured; others are refused):
  - clusters of 4 sectors, two FATs, 512 root entries;
  - the FAT as long as its count of clusters needs (dosfstools' own formula), rounded up to whole clusters, and the reserved sectors rounded up the same way, so the data starts on a cluster;
  - the volume whole tracks of 32 sectors (anything past the last left out);
  - a made-up geometry of 32 sectors a track and 2, 4 or 8 heads by the image's size (before that rounding);
  - its OEM name, boot code and message, the volume id given, the label as given (small letters too, as mkfs.fat keeps them), and the label's root entry dated.
  `fat::format` (TheTaaJ's own layout, used by `install`) is unchanged.
- **`Volume::set_case_flags`** (`volume.rs`, with `name::cased_short`): a new name that is a short name but for small letters, each part all small or all capitals and ASCII, gets the short name and the flags, no long name - what mtools and Windows write. Off by default: the file service and `install` write as before; esptool turns it on.

## What changed

- **`fat`**: the two above; `unix_to_fat` public (esptool dates the label with it).
- **`tools/esptool`** (new, std Rust over the `fat` crate): `esptool IMAGE KIB LABEL ITEM...`, ITEM `DIR/` for an `mmd`, `FILE=PATH` for an `mcopy`, in order; `SOURCE_DATE_EPOCH` must be set (the volume id and every date). Every date UTC (bug 1). A file already there is refused, as mcopy without `-o` does.
- **`Makefile`**:
  - `esptool` (the host's build);
  - the EFI partitions' contents as lists - `ESP_LABEL`, `ESP_DIRS`, `ESP64_KIB`, `ESP64_FILES`, `A64_ESP_KIB`, `A64_ESP_FILES` and `esp-files` - which iso64's and aarch64-esp's recipes now use (the same commands as before, but `TZ=UTC0`), and `HYBRID64_OPTIONS` for hybrid64's mkiso options;
  - `TZ=UTC0` before every `mmd` and `mcopy` of the images (iso64, aarch64-esp, big64-test, run64's and the quick image's menus);
  - `DISK_TOOLS`: disktools64 and disktools-aarch64 build mkiso and esptool for TheTaaJ too, checked by `tools/disktools-check.sh` with tfstool and pkgtool;
  - `selfbuild-image-scripts`, `image-build-host-test`, `image-build-test` (the boot).
- **`tools/selfbuild-image.py`** (new): the script for TheTaaJ's sh, from those lists - the stamps copied in (as selfbuild-3's), esptool for each EFI partition, mkiso with hybrid64's options.
- **`tools/image-build-host-test.sh`** (new): the ISO's tree as iso64 leaves it but its partition, the MBR, both loaders, AArch64's image and both signatures copied to `/var/tmp/taaj-image-host-test`; the script run there by TheTaaJ's sh language with the host's esptool and mkiso, in an empty environment; the three images compared with make's.
- **`tools/image-build-test.sh`** (new): the boot. The host test first (kept: what TheTaaJ must match); esptool and mkiso for TheTaaJ in `/bin`; the tree at `/var/tmp/taaj-image-build`; typed `time with programs sh image-build.sh`; the three images taken off and compared with the host's run. `SMP=2 MEMORY=1G`, 600 s.
- **`tools/selfbuild-compare.py`**: the kind `image`.

## Bugs

1. **The host's EFI partitions depended on the builder's time zone.**
   - Evidence: `SOURCE_DATE_EPOCH=1797929671`, `mkfs.fat` then `mmd ::/EFI`, once with no TZ (this machine's UTC) and once with `TZ=Asia/Kolkata`: the label's entry is the same (`cf46 965d`: mkfs.fat writes UTC), `EFI`'s is not (`cf46` against `0f73`, 05:30 later).
   - Cause: mtools writes `SOURCE_DATE_EPOCH` in local time. repro-1's check builds twice on one machine, one zone, so it could not see it; TheTaaJ, or a builder elsewhere, would make other bytes.
   - Fix: `TZ=UTC0` for every mtools command of the images (Makefile), and esptool writes UTC.
   - Proof: the host test's images are make's, made with `TZ=UTC0`; this machine is UTC, so make's images did not change here.
2. **The crate's `format` and writing were not mkfs.fat's and mtools'** (above, "It can be"): 11773388 bytes apart, then 192. Fix: `format_as_mkfs_fat`, `set_case_flags`. Proof: below.
3. **Mine, on the way to the layout** (each found by comparing with mkfs.fat at many sizes): sizes not a whole number of tracks (17000 KiB: 1 byte, the sector count); the heads by the rounded size, not the image's (16385 KiB: 1 byte); the label put in capitals where mkfs.fat keeps small letters. Each fixed, then all sizes the same.

## Tests

- **`format_as_mkfs_fat` against mkfs.fat** (`SOURCE_DATE_EPOCH=1797929671 mkfs.fat -C -n TAAJESP IMAGE KIB` and the crate's, through a small program): 251 sizes from 16384 to 131072 KiB (every 997 KiB and every 4999 KiB, every KiB around 16, 32 and 64 MiB, and the powers of two): the whole image the same, byte for byte, at every one. Four epochs (1980, 2001, the commit's, 2099) and four labels (`abc`, `TAAJESP`, `A B`, `ABCDEFGHIJK`): the same. Below 16 MiB and above 128 MiB it refuses.
- **esptool against mkfs.fat, mmd and mcopy**: make's 16 MiB partition's commands and esptool's, the same loader, kernel and signature: the same 16777216 bytes. `fsck.fat -n` on esptool's: "7 files, 6123/8167 clusters", nothing wrong.
- **The fat crate**: 53 tests (3 new: `cased_short`'s names and flags; the case flags on and off in a volume, through a rename; `format_as_mkfs_fat`'s boot sector and label entry as mkfs.fat wrote them, and its refusals); `make fatcheck`: "fat-check: 70 checks, mtools and fsck.fat agree", "exfat-check: 261 checks".
- **`make image-build-host-test`**: "TheTaaJ's esptool and mkiso, run by the script, made make's images - 3 files the same, byte for byte (3 image)" - efiboot.img (16777216 bytes), esp.img (33554432), image64.iso (46137344).
- **It can fail**: the script with `SOURCE_DATE_EPOCH=1700000000`: all three differ (both partitions at offset 39, the volume id; the ISO at 440, the disk signature).
- **`make disktools64`**: "disktools-check: 4 programs for TheTaaJ (x86_64), none says where it was built" - esptool 1110232 bytes, mkiso 1132304. `make disktools-aarch64`: the same for AArch64 - esptool 1168720 bytes, mkiso 1181912.
- `sh -n` on both test scripts; `make -n image-build-test` with its prerequisites assumed: exit 0.

## Not done

- **The boot** (`make image-build-test`): for the night. What only it shows: esptool and mkiso running on TheTaaJ, reading 12 and 10 MB through the file service and writing 16, 32 and 46 MB images there, the same bytes as the host's.
- **AArch64's boot**: both tools build for `aarch64-unknown-taaj`; the same script, run on AArch64, would make the same three images - no AArch64 boot runs it.
- **Other sizes**: `format_as_mkfs_fat` knows mkfs.fat's layout from 16 to 128 MiB (FAT16, 4-sector clusters); the images use 16 and 32. FAT12, FAT32 and larger clusters would need their own measurements.
- **`install`** still formats with `fat::format` and writes long names: its partition is its own, not the image's, and nothing compares it.

## The goals

- **Self-hosting:** the last host-only tools of the image (mkfs.fat, mtools) have TheTaaJ's own in their place, built from the FAT code TheTaaJ already trusts with its EFI partition; the plan's steps 1-6 are now all built.
- **Reproducible:** the time zone was a hole in "the same commit gives the same image anywhere": closed for the host, and esptool cannot have it.
- **Microkernel:** no kernel or file service behaviour changed; the crate's new paths are opt-in.
- **Quality:** the layout is proven against mkfs.fat at 251 sizes, not only the two used, and refuses the sizes it was not proven at.

## Testing note

- **Host, by hand** (2026-12-22, MaK-WSL): the crate's first try against make's partition (11773388 bytes apart; given mkfs.fat's empty volume, 192 bytes in sectors 68 and 108). The TZ check (bug 1). The sweep of 251 sizes, then 4 epochs and 4 labels: "sizes 251, failures 0". esptool against the Makefile's commands: `cmp` the same, 16777216 bytes; `fsck.fat -n`: "7 files, 6123/8167 clusters".
- **`make fatcheck`**: the crate's tests passed; "fat-check: 70 checks, mtools and fsck.fat agree"; "exfat-check: 261 checks, fsck.exfat and dump.exfat agree".
- **`make image-build-host-test`**: "image-build-host-test: TheTaaJ's esptool and mkiso, run by the script, made make's images - 3 files the same, byte for byte (3 image)", "image-build-host-test passed" (iso64 and aarch64-esp made again first).
- **It can fail**: with `SOURCE_DATE_EPOCH=1700000000` in the script: "selfbuild-compare: 3 of 3 files differ (3 image)".
- **`make disktools64`**: "disktools-check: 4 programs for TheTaaJ (x86_64), none says where it was built". **`make disktools-aarch64`**: "disktools-check: 4 programs for TheTaaJ (aarch64), none says where it was built".
- `sh -n tools/image-build-test.sh tools/image-build-host-test.sh`; `make -n image-build-test -o iso64 -o aarch64-esp -o user64 -o cprogs64 -o tfstool-rs -o disktools64 -o mkiso -o esptool -o selfbuild-image-scripts`: exit 0.
- `python3 tools/lanes-check.py`, `python3 tools/journal-check.py`: pass.
- **Not run:** any boot (a development day): `make image-build-test` is for the night - one x86_64 boot of up to 10 minutes, `SMP=2 MEMORY=1G`. Not in test64.
