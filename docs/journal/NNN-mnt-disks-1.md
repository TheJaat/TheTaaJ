# The PC's own disk, seen from the stick: installed systems, and Windows' files (mnt-disks-1: J67, J119)

*Journal entry #NNN · MaK-WSL, 2026-12-14. On `usb-net-two-1`. Milestone 1 part A: what a real PC needs, built and tested in the simulated one.*

## Why

Started from a USB stick beside a disk TheTaaJ is installed on, `/mnt` showed that disk's small EFI partition (FAT) and nothing else. The files themselves - the log of a start that failed, a document to save - could not be reached. On a real PC that is the first thing the stick is wanted for after the installation. J67 had "a second TaajFS disk" left.

## What it is

`/mnt/disk`, `/mnt/disk.2`, `/mnt/disk.3`: the TaajFS volume on each disk besides the system's, by its number in `install --list`. `/mnt` itself is as it was: the first FAT, exFAT, ext4, NTFS or encrypted volume.

- **The same mounts as the sticks'.** `fileserver::mounts` routes `usb` ... `usb.7`; the disks are three slots after them. A disk is looked for when it is asked for, so `mnt`'s start is no longer for them.
- **Only read.** Twice over: the mount refuses every change, and the volume is on a `taajfs::device::Look`, which refuses every write whatever the volume above it does.
- **Installed over.** Nobody writes such a disk but the installer. So the two superblocks are kept as they were at the mount, and looked at again by a listing of `/mnt` and after any error: changed, and the volume is mounted anew. Straight after `install`, the copy is there.
- **A volume that does not mount** is said once, not at each listing.

**Which partition `/mnt` itself is** (bug 1). `taajfs::partition::find_data` gives every partition of files, the biggest first; `mnt` takes the first that mounts. After them TheTaaJ's own volume (encrypted; on a stick, any). The EFI partition only on a disk that has no partition of files at all.

## Alternatives

| | Taken | Not taken |
|---|---|---|
| Writing | Only read. A hibernated system trusts that nothing on its disk has changed: a file written from the stick would damage it when it wakes. And the installer may write the disk at any time | Writing, after looking for a hibernation image: to be built when a repair from the stick needs it |
| Where | A directory for each disk | At `/mnt` itself when nothing else is there: the same files would move when a FAT partition is made |

## Bugs

1. **On a PC with Windows or Linux, `/mnt` showed the EFI partition, to be written, and never the files.**
   - Evidence: in the code (`find_fat` took the first partition of the EFI or the basic data type, and nearly every PC's disk starts with the EFI one; Linux's was looked for only where there was neither). Every test's disk had one partition only, so none saw it.
   - Cause: the first partition found was the only one tried.
   - Fix: "Which partition", above. A partition encrypted by Windows (BitLocker) is named as that in the log and passed over. If no partition of files can be mounted, `/mnt` stays empty with the reason in the log: the boot loaders are not shown instead.
   - Proof: `mnt64-test`'s NTFS disk is now laid out as Windows does it: EFI, Microsoft's reserved partition, the files', and a bigger encrypted one. The files are read and written, and every byte of the EFI partition is as it was.
2. **An encrypted TheTaaJ on a disk with an EFI partition was never mounted**: the EFI partition came first. By the same fix it now comes last. Seen in the code; not tried in a boot.

## Not done

- **Writing** to an installed disk from the stick (above).
- **The system disk's own EFI partition** (J67's other rest).
- **One volume for each disk made elsewhere**, and only the first such disk's: a PC's D: is not shown beside its C:.
- **Windows with "fast startup" on** leaves its disk as a hibernated one at every shutdown: not mounted, and the log says why. Restarting Windows, not shutting it down, leaves it whole.
- A second encrypted disk: only the first is mounted, at `/mnt`.
- Who may read: what `/mnt` gives is the same for every user, as for a stick.

## Testing note

- Automated: `cd taajfs && cargo test --release only_looked_at` (nothing on the disk changes); `cd fileserver && cargo test mounts` (the names, refused changes, installed over); `cd taajfs && cargo test --release partition` (the order, the EFI partition left out); `make mnt64-test` (the disk laid out as Windows does); `make stickinstall64-test` and `make satainstall64-test`: the marker file is read from the disk straight after the install and from the stick's next start, two writes are refused, and the superblocks are as they were.
- By hand: started from the stick beside an installed disk, `ls /mnt`, `ls /mnt/disk`.
