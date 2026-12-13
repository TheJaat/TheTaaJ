# USB sticks at /mnt as they come and go (mnt-usb-1)

*Journal entry #644 · mnt-usb-1, written on TheJat-WSL, 2026-12-10. The services lane's half of MaK-WSL's mailbox 98 (K78's rest). Based on MaK-WSL's `usb-disk-1` (TheTaaJ a2c8de91, TheKernel 03653e1: the registry's `Withdraw`, usbstorage's stick names, `mnt.service`'s `uses usb.disk...` lines) with `longnames-stores-1` merged in, so that mnt's readers - FAT, exFAT, ext4, NTFS - are there. In TheKernel, `fcac0dc`: usb-disk-1's `usb-test.sh` checks at the test disks' 16 MiB.*

## Why

usb-disk-1 serves every stick but the system's under `usb.disk`, `usb.disk.2` ... `usb.disk.7` (and `.look`). It registers the names through init when a stick comes, and withdraws them when it is pulled out. The names are in mnt's namespace (`mnt.service`), but mnt looked up its disks once, at start (`install.disk*`, from J67). A stick plugged in later was never seen. Mailbox 98 asked for mnt to look the names up on demand, with a name not found meaning "no stick", and a stick pulled out answering "nothing in the drive".

## What it is

**How mnt runs, and when it looks.** mnt is a service: init starts it at boot, and again if it dies. It has no "run" of its own to look up at. So it looks when it is asked, the house way:

- a listing of /mnt looks at every slot;
- a path into `usb`, `usb.2` ... looks at its own slot;
- a listing looks for an empty slot at most once a second, because the registry logs every lookup it does not find (Bug 2). A path into a slot always looks.

The other disk (`install.disk*`) is still looked up once, at start: it is there from the boot or not at all.

**Where.** The other disk's volume stays at /mnt itself, as since J67. Sticks are at `/mnt/usb`, `/mnt/usb.2` ... `/mnt/usb.7`: usbstorage's own naming (`usb.disk`, `usb.disk.2`), less the `.disk`. A mount point hides a name of the other disk's of the same name.

**`fileserver::mounts`** (new, host-tested) routes and decides; mnt says how sticks are found:

- `Mounts<K: Sticks>` is a `Store`: the base store at the root, up to seven sticks' (`Box<dyn Store>`). Each path goes to its volume, less its mount point.
- `Sticks` (mnt's `UsbSticks`):
  - `arrive(slot, listing)`: the stick's volume, if one is there;
  - `present(slot)`: whether a mounted stick still is;
  - `left(slot)`: its mount dropped.
- **A stick pulled out.**
  - A request on it fails. If `present` says it is gone, the answer is the protocol's new **NoMedium** (status 28 - 26 and 27 are locks-1's - "nothing in the drive", libc's ENOMEDIUM, 123), and the mount goes.
  - Every request into that mount point is then answered NoMedium too, like an empty drive's, until a listing of /mnt has shown it gone or a stick arrives (Bug 1).
  - A listing checks every mounted stick first, so a gone one is not listed.
  - A group commit that a gone stick cannot make drops that stick, not the group. Otherwise a stick pulled out mid-write would end mnt, since the request loop ends on a failed commit.
- **Read only when the medium is:** a stick found only by its `.look` name, or one whose driver says it is write-protected, has every change refused with ReadOnly, and its files' write bits taken off. FAT on such a stick is mounted to be read, where the other disk's read-only FAT is not mounted (as before).
- A change from one volume to another (rename, link) is CrossMount. A mount point itself (removed, renamed) is MountPoint.

**mnt** (`UsbSticks`):

- **Looking a stick up.** It looks up `usb.disk.N`, or else `usb.disk.N.look`. A name not found is "no stick", quietly.
- **What it mounts.** It opens what is there as before: FAT, exFAT, ext4, NTFS, and TaajFS too, which on a stick is TheTaaJ's own (`DiskStore` on `taaj::disk::Region`). It says `[mnt] ready: usb.disk's Fat32 ... at /mnt/usb`.
- **A stick with no volume mnt knows** is said once and kept as it is (its channel held), not looked at again until it is taken out.
- **Its channel.** It is held while the stick is mounted. "Nothing in the drive" or a closed channel is "gone" (`in_drive`), and its handle is closed when its mount goes: `[mnt] usb.disk: nothing in the drive - /mnt/usb gone`.
- **The system's own stick** is usbstorage's to keep from mnt. It serves that stick as `disk`, never as `usb.disk` (usb-disk-1, -2), so mnt cannot reach it.

**Tests**

- `fileserver::mounts`, six host tests:
  - mount points named as usbstorage names its sticks;
  - a stick found when asked for, not before; read and written; pulled out, then NoMedium, then NoMedium again; then gone after a listing; put back and mounted again;
  - a listing finds every stick and leaves out the gone ones, and `from` counts them;
  - read-only sticks, mount points and crossings refused;
  - a stick gone in the middle of a group is dropped, and the group commits;
  - the same through `serve`.
- **`mntusb64-test`** (`tools/mnt-usb-test.sh`, new, in test64). One boot of the PC with an empty USB 3 controller, MaK-WSL's hotstick boot's way of driving QEMU's monitor, in a script of its own:
  1. a FAT stick plugged in (`device_add`): `ls /mnt` mounts it at /mnt/usb; a file is read and one written;
  2. pulled out (`device_del`): `cat` says "nothing in the drive" and mnt says the mount is gone; `ls /mnt` shows no `usb`; `cat` again says "no such file";
  3. another plugged in: mounted at /mnt/usb again, its file read.

  On the host, the first stick is whole to fsck.fat and holds what was written.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When to look | When asked: a listing of /mnt, a path into a slot | At start (a stick plugged in later never seen); a timer (mnt would wake for nothing, and still answer stale between) |
| Where | /mnt/usb, /mnt/usb.2 ... beside the other disk at /mnt | Each its own service: a namespace change per stick, and mnt.service's uses are already the names |
| A pulled stick | NoMedium, a status of its own; sticky until a listing | DiskError (a stick pulled out is not a broken disk); NoMedium once (the file client's second request got "no such file", Bug 1) |
| A listing's lookups | At most once a second per empty slot | Every listing: each miss is a registry log line - twelve per `ls` |
| A gone stick in a commit | Dropped, the group committed | The group failed: mnt would end and restart for a pulled stick |
| TaajFS on a stick | Mounted (`DiskStore`) | Not: a stick of TheTaaJ's own is the first a user carries |

## Bugs

1. **A pulled stick's file said "no such file", not "nothing in the drive"** (mntusb64-test's second run).
   - The file client's `read` sends one READ first, to look for a link on the way (`follow_if`), and takes no answer from it but Link.
   - That first READ found the stick gone, was answered NoMedium, and the mount went. The real READ then found no mount: NotFound.
   - Fix: a mount point whose stick was found gone answers NoMedium until a listing has shown it gone, or a stick is there again.
   - Proof: `a_stick_is_found_when_asked_for_and_gone_when_pulled_out` asks twice; mntusb64-test's `cat`.
2. **Every `ls /mnt` cost twelve registry log lines** ("mnt asked for usb.disk.2: nothing is registered under that name"), on the first run: a listing looked at all seven slots, the writing name and then the `.look` one. Fix: a listing looks at an empty slot at most once a second; a path into the slot still looks at once. (The registry's logging is MaK-WSL's; see Not done.)
3. **mntusb64-test ran a mnt older than its source** (its third run, with Bug 1's fix written, failed as the second had). `iso64` does not build the user programs, so mnt was the one last built by hand, before the fix. Fix: the target depends on `user64`, as `longnames64-test` does. Proof: the fourth run, with mnt built from the tree, passed.
4. **In the test: the log's lines end in a carriage return**, so a check anchored at `$` missed `at /mnt/usb`. Fix: `.?$`, as the other mnt tests.

## How I checked it

- `cd fileserver && cargo test`: 120 passed, 6 of them new (`mounts`). `make idl-check` passes (status 28).
- `make mntusb64-test`: passed (its fourth run; Bugs 1-3 the first three). `[mnt] ready: usb.disk's Fat32 ... at /mnt/usb`, the stick's file read and one written; pulled out, `cat: /mnt/usb/hello.txt: nothing in the drive` and `[mnt] usb.disk: nothing in the drive - /mnt/usb gone`; after `ls /mnt`, "no such file"; another stick, mounted at /mnt/usb again and read. On the host, fsck.fat clean and made.txt there.
- `make fatcheck`, `ext4check`, `ntfscheck`: as on longnames-stores-1 (261, 21279 and 6120 checks). `coverage`: fileserver 88.3% (floor 88), fat 95.5%, ext4 87.9%, ntfs 90.9%.
- touched-parts' boots, one at a time under the lock, all passed: usb64 (usb-disk-1's own, with the merged usb-test.sh), mnt64, aarch64-mnt, boot64, aarch64, ahci64, nvme64, ab64, aarch64-pci, aarch64-noncoherent, aarch64-its, discard64, trimdisk64, longnames64, pipe64, aarch64-pipe, schedbench64, query64 and live64 (most of them for the two merges).
- `tools/lanes-check.py`: OK.

## Not done

- **The registry logs every lookup it does not find**, which a service that looks for names that come and go makes often. A quiet lookup, or no line for a namespace's own names, is MaK-WSL's to choose (the registry is theirs).
- **AArch64**: no USB boot test there (usb64-test is the PC's too).
- **The shell's wildcards do not reach into /mnt's mounts** (longnames-stores-1's Not done).

## Testing note

- Automated: `make mntusb64-test` (a USB stick shown under `/mnt`, read and written, pulled out, another put in), and `cd fileserver && cargo test mounts`.
- By hand: `make run64` with a FAT stick (`-device usb-storage`), then `ls /mnt` and `cat` a file under `/mnt/usb`; pull the stick, and the same `cat` says "nothing in the drive".
