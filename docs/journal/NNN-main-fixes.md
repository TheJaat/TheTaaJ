# Three faults on main: a disk nobody serves, devices lost at boot on a machine with many, and a disk too small (main-fixes)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04. On branch `sched-yield`, which goes first in the night test, so that every branch after it is tested with both. Found by `sched-yield`'s test64, and by the user booting main in VMware Workstation.*

## 1. `mnt` waited for ever on a second disk with no driver (K76's)

### Evidence

`sched-yield`'s `make test64` failed `usb64-test` on its q35 machine: `[init] mnt has not answered for 2 s - stopping it`. It failed again run alone, with the host idle, and again on plain `main` (089c935f, entry 323) - so not `sched-yield`'s.

The q35's log:

```
[init] the second disk (ahci, 00:1f.2): for the installer, as "install.disk"
[ahci] the controller would not start: no disk is attached
[process] 45 "ahci" exited with code 5
...
[init] mnt has not answered for 2 s - stopping it
```

### Cause

A q35 has its own AHCI controller (00:1f.2), here with no disk on it. init starts a driver for every disk controller besides the system's, for the installer, under "install.disk" (K12, K76). `ahci` finds no disk and exits. But the reading end of its request channel was still open: init closed its own copy, and keeper kept another, for an init started again (K147). A request sent to "install.disk" then waited in a channel that nobody would ever read.

Nothing asked for "install.disk" at boot until `mnt` (entry 320) - it looks for a FAT volume on the other disks before it serves anything. So it waited, did not answer init, and init stopped it, every boot of a q35 with a USB stick. Why `files-1`'s own test64 did not meet it is not known here: a question for TheJat-WSL.

### Fix (`user/src/bin/init.rs`)

Once a disk's driver is started, keeper keeps only the sending end of its request channel, as it already did for a missing disk (`close_end`). The driver's copy is then the only reading end: a driver that ends closes the channel, and whoever asks for that disk - `mnt`, the installer - is told at once that nobody is there. An init started again finds the same record (`pair` gives the reading end as 0), as for a missing disk.

### Proof

`usb64-test` passed with the fix; its q35 says `[mnt] no FAT volume on another disk: /mnt is empty` at once. `install64-test`, `mnt64-test` and `ahci64-test`, which use the second disk, passed too.

## 2. Devices lost at boot on a machine with more than 32 PCI functions

### Evidence

The user booted main (entry 323) from its ISO in VMware Workstation, with a TaajFS disk on SATA. `ls` was "unknown command". The serial log:

```
[pci] 00:17.7: could not hand it to init: QueueFull
...
[pci] 02:01.0 8086:100f class 02.00.00
[pci] 02:01.0: could not hand it to init: QueueFull
...
[pci] 02:04.0 15ad:07e0 class 01.06.01
[pci] 02:04.0: could not hand it to init: QueueFull
[pci] 03:00.0: could not hand it to init: QueueFull
[pci] 31 of 46 functions handed to init, ...
[acpi] power: could not hand it to init: QueueFull
[kernel] could not hand the system log to init: QueueFull
[kernel] could not hand tracing to init: QueueFull
...
[fs] no disk (no disk (or its driver stopped)): files in memory only
```

### Cause

The kernel hands init everything it found - the framebuffer, the command line, each PCI function, power, the log, tracing - as messages on one channel, all before init runs. A channel holds 32 messages (CHANNEL_QUEUE_MAX). VMware's virtual machine has 32 PCI Express root ports (15ad:07a0) besides its devices: the first 32 messages filled the channel, and the SATA controller with the disk, the network card, the USB controllers, the power button, the log and tracing were dropped. No disk: `fs` kept files in memory, and `ls`, a program on the disk, was not there. No machine in the tests had more than 32 messages to hand over, so none met it.

keeper had the same limit, and a worse end. It sends init the kernel's messages again on a channel of its own each time it starts init (K147), all before starting it. With more than 32 the 33rd send failed, and keeper did not start init at all.

### Fix

- **The kernel** (`ipc::boot_channel`, used for that channel on both CPUs): room for every message it sends there. The kernel sends a known set, once, before anyone can read: a full queue there could only lose a device. Programs' channels keep the limit.
- **keeper** (`start_init`): starts init first, then sends the messages as init reads them, waiting for room when the queue is full. While it waits it serves init's requests - init asks keeper for each driver's DMA memory as it reads the devices, and would otherwise wait for keeper while keeper waited for room. If init ends while reading, keeper stops sending, and starts it again as before.

### Proof

`manydev64-test` (new, in `make test64`): a q35 under UEFI with 40 PCI Express root ports and the test disk - 47 functions. It checks that every function reaches init, that the disk is the system's and `ls` lists it, and that after `service restart init` (keeper sends every message again) `ls` lists it again.

- With both halves: `47 of 47 functions handed to init`, `[fs] ready: TaajFS on the disk`, init started again, the files listed twice. Passed.
- Without either: `31 of 47 functions handed to init`, as in VMware. Failed: "something the kernel found did not reach init".
- With the kernel's half alone: `47 of 47`, then `[keeper] could not start init: QueueFull` - no init. Failed: "the steps did not all run". Both halves are needed.

`boot64-test` (which starts init again, EXPECT_KEEPER) passed.

`manydev64-test` is declared phony beside its rule, not on the `.PHONY` list at the Makefile's top: `sched-6` added `vector64-test` at the same place in that line, and the two branches did not merge.

## 3. `make run-disk` made a disk too small for main

### Evidence

The user, making a disk for VMware (`make run-disk RUN_DISK=build/vmware-disk.img`):

```
Made a new disk: build/vmware-disk.img
put-zoneinfo: 58 zones in /share/zoneinfo
put-fonts: 11 fonts in /fonts
put: no free blocks
put-tcc: cannot put lib/libc.a on build/vmware-disk.img
```

### Cause

`RUN_DISK_BLOCKS` was 4096 - 16 MiB, set when the programs fitted in it. Main's programs, time zones, fonts, the site and TCC with its C library no longer do. A disk made before (`build/taaj-disk.img`, the user's, from 2026-11-25) is filled again in place, so only a new one shows it: a fresh tree's first `make run64` fails the same way.

### Fix (`Makefile`)

`RUN_DISK_BLOCKS` is 32768 (128 MiB). Measured: what `run-disk` puts on a new disk took 7230 blocks (28 MiB). The disk file is sparse, so the room costs nothing until it is used.

### Proof

`make run-disk RUN_DISK=build/vmware-disk.img` with the new default made the disk whole: `tfstool fsck`: `33 directories, 525 files ... 7230 of 32768 blocks in use`, clean. That disk, with this branch's ISO, is the one given to the user for VMware.

## Testing note

- `manydev64-test` (new): a q35 with 40 root ports - more PCI functions than a channel holds; every one must reach init, at boot and when keeper starts init again.
- A machine to try by hand: VMware Workstation, the ISO as a SATA CD under UEFI, a TaajFS disk (`make run-disk RUN_DISK=build/vmware-disk.img`, then `qemu-img convert -f raw -O vmdk`) on SATA. Its log should say `[pci] N of N functions handed to init` and `[fs] ready: TaajFS on the disk`, and `ls` list the files.
