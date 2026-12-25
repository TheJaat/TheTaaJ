# j67-taajfs-1 (J67): a second TaajFS disk written, and the system disk's EFI partition at /efi

*Journal entry · TheJat-WSL, 2026-12-25. On main 831046758, branch j67-taajfs-1. TheTaaJ only: mnt, kernels, init's channels, taaj's mounts and session lists, the efi service's file, three manifests, taajfs's devices, two new test scripts, J67's row. TheKernel unchanged. J67's row had two things left: "writing to one" (a second TaajFS disk) and "the system disk's EFI partition". This entry builds both.*

## What was there already (looked for first)

- **J67 and J68's rows** (docs/items/era-14.md): J67 done in steps - `mnt` for a FAT volume on another disk (entry 320, `files-1`), USB sticks at /mnt/usb (entry 644, `mnt-usb-1`), installed TaajFS disks at /mnt/disk, `.2`, `.3`, only read (entry 825, `mnt-disks-1`). J68 (the FAT crate and FatStore) done in entry 320.
- **Branches**: `j67-mnt`, `files-1`'s parts, `mnt-usb-1` and `mnt-disks-1` are all in main. No other branch names J67, mnt, a second disk or the EFI partition. Nothing unmerged to build on.
- **Encrypted volumes on a second disk** were already written: k184-rest-2 (entry 1132) mounts an encrypted TaajFS volume on install.disk.N read-write at /mnt/disk.N (keyd's key or the key file), and `mkvol` makes one. Nothing new was needed for them here, and no crypto was touched.
- **Why /mnt/disk was only read** (entry 825): a hibernated system trusts that its disk does not change, and the installer may write the disk at any time. Its table of alternatives already named the way on: "writing, after looking for a hibernation image".
- **Why the EFI partition was left out** (entry 320's decisions): `kernels` writes it (K132, entry 258) through its own channel, and "two writers that do not know of each other is how a FAT is damaged". Entry 258 says the same from the other side: kernels reaches the partition as a `Region` of the system disk.
- **Not touched**: the file service's paging (fileserver MAP/FILL, files.rs), which another lane is changing. Nothing here needed it: mnt serves both volumes through the request loop as it was.

## Why

A second disk made for files - a data disk beside the system's, or a disk tfstool made - could be read at /mnt/disk but not written. And the EFI partition, where the kernels, their signatures, `boot.state` and `menu.cfg` live, could be changed only by `kernels`, and seen by nobody.

## The design

### A second TaajFS disk, written

`mnt` (OtherDisks::arrive) mounts a plain TaajFS volume on another disk only to be read first (`Look`, as before), and then decides (`only_read`):

| The disk | Mounted | Why |
|---|---|---|
| Its driver says read-only | read only | |
| Has an EFI system partition | read only | An installed system's (install made it, or another machine's installer): it starts by itself. Entry 825's reasons stand for it |
| Its volume holds `var/hibernate` | read only | A system hibernated there trusts that nothing on its disk changes until it wakes (hibernate's image file) |
| Anything else: a disk of files | **read-write** | |

The read-only ones log the same `ready ... read only` line as before (stickinstall64-test looks for it), and a second line with the reason: `[mnt] disk 1: only read - ...`.

A disk of files is mounted again on a `taajfs::device::Guard` over its `Region`. The installer and mkvol may still take the disk while it is mounted (mkvol refuses a disk with a TaajFS volume on it, but the installer does not ask). So the guard keeps the two superblocks' first sectors as mnt last saw them (`Watched`): at the mount, then as mnt itself wrote them. It reads the medium's superblocks again:

- before the first write after each flush (a commit's first write), and
- before every write of a superblock (the write that makes a commit count).

If they differ, the write is refused, and so is every later one. A commit that started before an install and ends after it is refused at its superblock at the latest. Usually it is refused at its first write, before any of its blocks land. The listing's `present` compares the same `Watched` with the disk: a disk taken over is dropped from /mnt and looked at again, and after an install it then has an EFI partition and is mounted read only.

FAT's `DiskSectors` already did the same for FAT volumes (the boot sector read before each write, entry 320). The guard is its TaajFS form. It costs two block reads per commit.

### The EFI system partition at /efi

- **One writer.** `mnt` started as a new service, `efi` (user/services/efi.service: `program mnt`, its one name `boot.disk`), serves the system disk's EFI system partition on FatStore. It is the only writer of that partition while the system runs. mnt sees that it is `efi` by listing its names (`Services::list`), not by looking one up: a lookup that misses is logged by the registry at every start.
- **kernels goes through it.** `kernels` no longer mounts the FAT itself on `boot.disk`. It uses the efi service's files (`uses efi` in its manifest; init's namespace for it is `efi` instead of `boot.disk`). Every FAT change ends with the disk's FLUSH (fat's `finish`), so a change is on the disk when the service answers. kernels' `finish` has nothing left to do. Its output is unchanged.
- **Who gets it** (the grant model as it is: manifests and the shell's namespace):
  - `efi` (to change): `kernels`, and the machine's shell. With efi the shell can hand it to kernels, and its own lines reach /efi: `cd /efi`, `> /efi/kernel/menu.cfg`. The shell already holds `boot.disk` itself.
  - `efi.look` (to read): ls and cat (`uses efi from efi.look`).
  - No other program names it: `cp`, `write`, `rm` and the rest have no /efi, so a path under /efi reaches nothing for them.
  - `efi` is in `taaj::session::ADMIN_ONLY`: the const assertions keep it out of a user's session (login's USER_NAMES) and out of SSH (logind's REMOTE_NAMES). An administrator's session has it, as it has `boot.disk`.
- **/efi in every namespace that has the name**: `taaj::MOUNTS` gains `("/efi", "efi", "efi.look")`. init makes the service's two channels (`efi.in`, `efi.look.in`) as it does for mnt's and lets them be delegated (DELEGABLE_HANDLES), and init.conf starts `efi` after `mnt`.
- **No partition** (a disk started from a CD, every test disk): `[efi] the system disk has no EFI system partition (not an installed disk): /efi is empty`. The service then serves an empty directory that cannot be changed. kernels says "the system disk has no EFI system partition with kernels".
- **The loaders write `boot.state` too**, but before the system runs. After a resume from hibernation, efi is started again with everything that uses the disk (init's `restart_after_resume`: it uses `boot.disk`). So what it holds of the partition is read again after the loader may have written it.

## Alternatives

| | Taken | Not taken |
|---|---|---|
| An installed system's disk | Only read, as in entry 825 | Writing it from a stick, for a repair: the installer's writes and a system's own files are the risk, and the item did not ask for it |
| Telling a disk of files from a system's | An EFI system partition on the disk, or a hibernation image in the volume | A marker file written by the installer: older installs have none, and another machine's installer would not write it |
| The installer racing mnt | Guard: the superblocks looked at before each commit's first write and before its superblock | A lock between install and mnt: the installer would have to ask a service it does not know of. mkvol already refuses a disk with a volume on it |
| The EFI partition's writer | One service, efi; kernels goes through it | /efi served beside kernels' own FAT mount: two writers of one FAT |
| Where /efi is | A mount of its own, given by name | Under /mnt: cp, write and every program given /tmp has /mnt |
| efi's program | mnt, started as another service (its code for FAT and its request loop) | A new program: the kernel embeds the services' programs, so it would have needed a TheKernel change |

## Bugs

1. **init's table of named handles had a fixed length** (199). With efi's four channels it is 203. The build said so (a type mismatch), not a boot.
2. **A slip in the new test, found by its first run**: mnt-taajfs-test failed "ls still lists gone.txt". The first `ls /mnt/disk`, before the rm, lists it, and the check read the whole log. Now it counts one listing. Everything else in that run had passed: the rm had worked.
3. **boot64-test's listing of /**: "no output matching ^12 directories". ls shows the root's mount points as directories (dev, mnt, proc, system, tmp), and ls is now given /efi to read, so `efi/` is one more: 13. The expectation was changed, with the reason beside it. /efi shows for ls only where efi.look is given, so a user's session sees 12 as before.

## Tests

- **Host** (`cd taajfs && cargo test --release guarded`), three tests:
  - its own commits keep the guard's superblocks the same as the medium's, through twenty files, a write in place and a delete, and the volume mounts again with everything there;
  - another volume put on the disk: the commit is refused and the other's blocks are not touched;
  - only the superblocks another's: refused at the commit's first write, with not a block of it written, and for good;
  - a data block written, then another writes a superblock: the next superblock write (A by `write_block`, B by `write_runs`) is refused.
- **Hand mutants** of the guard, eleven, each run against the three tests (a copy of taajfs): ten killed - no look before a superblock; a flush that leaves "checked"; mnt's own superblocks not noted; `still` not tripping; `still` always true; superblock B not counted as one; "replaced" not sticky; `write_runs` unchecked; `write_block` unchecked; only slot A noted after a write. One survived: "checked" never set (every write looks at the superblocks). That only costs time, never safety: it is the guard doing more than it must.
- **`cd servicefile && cargo test --release`**: 54 + 5 pass (efi.service in list.rs, in byte order).
- **Boots** (x86_64, on KVM), all passed:
  - `make mnt64-test`: FAT whole and in a partition, exFAT, ext4 and NTFS as before, then tools/mnt-taajfs-test.sh. `[mnt] ready: disk 1's TaajFS at sectors 0 to 65535, at /mnt/disk, read-write`; a file written and read back, a directory made, files copied (ls's 65048 bytes among them), moved and removed; on the host tfstool reads every one as written, and `tfstool fsck` finds the volume clean. With var/hibernate put on it: `read only`, `[mnt] disk 1: only read - a system hibernated on it (/var/hibernate is there)`, write and rm refused ("the files are read-only here"), the disk byte for byte as before. (The first run stopped at Bug 2. Its fixed step was run again on its own, with the same image and disk.)
  - `make efi64-test` (new): `[efi] ready: the system disk's EFI system partition, Fat16 at sectors 2048 to 67583, ...`, `[registry] kernels may ask for: efi`, `[kernels] kernel B came up`, ls and cat given `efi=efi.look`, the shell's note read back, write, cp and rm answered "no such file or directory" (no /efi in their namespaces), `kernels` listing A and B. Then on the host: the note there, w.txt and copy.txt not, boot.state `good=b try=- left=0`, fsck.fat clean.
  - `make ab64-test`: kernels through efi - B marked good, `kernels try` replacing A (14 MiB written through the service), A given up on, the recovery start, and the BIOS steps.
  - `make stickinstall64-test`: the installed disk at /mnt/disk.2 still `read only`, now with `only read - an installed system's (its disk has an EFI system partition)`, the two writes refused.
  - `make quickboot64-test` (1.44 s to the shell), `make boot64-test` (after Bug 3).
  - AArch64 (TCG): mnt-taajfs-test's step of `aarch64-mnt-test` on its own (the same disk recipe and arguments as the target, from a scratch makefile added on the command line): written, `tfstool fsck` clean; the hibernated disk only read and unchanged. aarch64-mnt-test's FAT, exFAT, ext4 and NTFS steps were not run again here: the boot slots were shared by eight lanes, and their x86_64 forms passed with this mnt.

## What is still missing

- **A plain volume made on TheTaaJ.** `mkvol` makes only encrypted ones. Its plain mode was taken out because mnt would only have read it (entry 1132), and tfscrypt-test looks for that refusal. A plain mode can now come back, with tfscrypt-test's step changed. Until then a disk of files is made by tfstool or another TheTaaJ.
- **Writing an installed system's disk** from a stick, for a repair (above).
- **Who may write /mnt/disk** is the same as for /mnt: every program given `mnt`. A disk of files has no owner of its own.
- **AArch64's efi**: the service and /efi are the same there, but no AArch64 boot of an installed disk runs efi64-test's steps.

## Testing note

- Automated: `cd taajfs && cargo test --release guarded`; `cd servicefile && cargo test --release`; `make mnt64-test` and `make aarch64-mnt-test` (tools/mnt-taajfs-test.sh: a disk of files written at /mnt/disk, `tfstool fsck` clean; with var/hibernate, only read and unchanged); `make efi64-test` (an installed disk started by UEFI: /efi read by ls and cat, written by the shell, refused to write, cp and rm; kernels marks B good through efi; mtools and fsck.fat afterwards); `make ab64-test` (kernels through efi); `make stickinstall64-test` (an installed disk still only read).
- By hand: on an installed machine, `ls /efi`, `cat /efi/kernel/menu.cfg`, `kernels`; a second disk made by `tfstool mkfs`, then `write /mnt/disk/x hello` and `tfstool fsck` on the host.
