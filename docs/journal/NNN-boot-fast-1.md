# boot-fast-1: user space's part of the boot, timed by the system's own clock

*Journal entry · TheJat-WSL, 2026-12-30 (M6, speed). On origin/main (662eef33e; TheKernel 96ce7222). TheTaaJ:
- `user/src/bin/init.rs`: `Keeper::fresh`; `init@` in the start times line, and that line's buffer 1024.
- `user/services/init.conf`: the start order.
- `user/services/fs.service`, `settingsd.service`, `display.service`: `weight 400`.
- `user/src/bin/shell.rs`, `user/src/bin/display.rs`: their ready and painted lines carry the system's time.
- `tools/boot-timeline.py`: "by the system's own clock", and the chart's new rows.
- `documentation/02-booting.md`.

TheKernel: nothing.*

## Why

The boot to a usable desktop should be faster, toward about 1 s from the firmware's hand-off. This lane may change init, the service files and user-space services, not the kernel or the loader. So the first question was how much of the boot is user space's.

The serial stamps could not answer it. The 8250 costs a VM exit per byte, and a boot writes about 19 KB (8.3 KB from the kernel before `boot done`, 10.7 KB from the services after it). So a line reaches the host late, and the shell's `ready` line arrived about 100 ms after the shell printed it. init already stamped its launches with the system's clock. Now init's own start, the desktop's first frame and the shell's prompt are stamped too.

With them, on a UEFI boot of `quick.iso` (selftest=quick, KVM, 2 CPUs, 512 MiB), the boot splits like this:

| Part | Time | Whose |
|---|---|---|
| QEMU start to the loader's first line (OVMF) | about 0.92 s | firmware |
| The loader, reading the kernel from the CD | about 1.2 s | bootloader |
| The kernel's start to init (quick self-tests, devices) | about 420 ms | kernel |
| init's start to the shell's prompt | about 100 ms | **this lane** |

User space is about 5 % of the boot. A 1 s boot needs the loader's read of the kernel and the kernel's 420 ms, which are outside this lane (see Not done).

## What changed

Temporary stamps, not committed, found the critical path inside those 100 ms:
- init's own start was 16 ms, and 7 ms of it was asking keeper for each channel an earlier init might have kept.
- The terminal's first frame waited for settingsd (`kept_zoom` and the rest). settingsd waited for the file service's mount and then for its turn behind the services started before it. In one boot the terminal opened its window at 562 ms, 105 ms after it started.
- The shell waited on the file service too: its two private roots, its history, `/.shrc`.
- The two CPUs were busy throughout (cpupower: CPU 0 halted for 10 ms in all by 2.7 s), partly with the 8250's exits.

Borrowed:
- **Do not ask what cannot be there** (`Keeper::fresh`). An init whose keeper says nothing was STARTED is a first start: nothing can be kept. Until its first starts are done, a TAKE of a name this init has not kept is answered "nothing kept" without the round trip. Every `keep` records its name. A restarted init (STARTED kept), or one whose keeper did not answer, asks for everything as before. The set is dropped after the first starts, so the holds' names do not grow it.
- **Order by the critical path**, as systemd's ordering does. The disk, the file service, tmp, vconsole, the log service, settingsd, swapd, tpmd and the shell with its keyboard are now started before the screen's driver, mnt, efi, dev, proc, packages and the rest. Their first requests are then first in the file service's queue. Nothing waits for a service to start: as before, a request to one not yet started waits in the channel init made for it, as socket activation does (`init.conf` says so).
- The order keeps:
  - `logd` before what it writes through (vconsole, fs, disk, registry); settingsd after it, so settingsd is stopped before the log service;
  - fs then tmp; shell then kbd; power last;
  - registry, fs, logd, swapd and settingsd before the shell (servicefile's order tests).
- **CPU weights for the critical services** (`weight 400`: fs, settingsd, display). This is systemd's StartupCPUWeight, but kept. Each is four times a service's share while others are busy too, and costs nothing when they are not. The shell and the terminal are in the sessions' group already.
- **Measured by the system's own clock**: `[display] painted ...; N ms after the kernel started`, `[shell] ready ...; N ms after the kernel started`, and `init@` first in init's start times. `boot-timeline.py` prints them as "by the system's own clock" (medians over `--runs`), and `--chart` adds "init's own start" and the two moments.

Already there and kept:
- a channel for every service made before any starts (activation);
- nothing waiting for the service before it;
- the network after the shell (boot-6);
- the registry told everything before any client.

## Before and after

`quick.iso` by UEFI on KVM, 2 CPUs, under the perf lock, ten boots of each, before and after alternated. The "after" build is the tree before the review's fixes, which make no difference on a first start: `fresh` is dropped only after the first starts. "Before" is this branch with the speed changes turned off (init.conf, the weights and `fresh`), keeping the new stamps. Medians, with the lowest and highest:

| Moment | Before | After |
|---|---|---|
| init's start, ms after the kernel's start | 421.6 (417-459) | 425.8 (418-599) |
| init's first launch | 437.8 | 433.9 |
| init's own start (to its first launch) | 16.2 ms | 8.1 ms |
| init done launching | 466.7 | 466.0 |
| the desktop's first frame | 474.6 | 481.1 |
| the shell's prompt | 527.3 (483-586) | 503.6 (478-938) |
| **init's start to the shell's prompt** | **101.3 ms** (65-127) | **83.1 ms** (59-340) |
| init's start to the desktop's first frame | 56.5 ms | 54.1 ms |
| QEMU start to the shell's line on the serial port | 2.897 s | 2.776 s |

The serial medians move with the firmware and loader, which differ by tens of ms between boots, and are not this lane's. One "after" boot was slow throughout (init at 599 ms, from the kernel's side), hence the wide ranges. The desktop's frame is no earlier: it waits on its own composition (gui-fast-1, not on this base, takes 15 ms off it).

## Not done

- **The loader's read of the kernel, 1.2 s of a UEFI boot from the CD** (`[stage2] kernel read` to `kernel loaded` is 0.84 s by BIOS). The bootloader is outside this lane. Booting from a disk (`--boot-from virtio`, K259), as an installed system does, was not measured here.
- **The kernel's 420 ms before init.** By the serial stamps of a quick boot, the timer's checks take about 250 ms: 10 ticks counted, 35 ms without interrupts, interrupt time twice. The devices and the platform's checks after them take about 160 ms. This is the kernel, outside this lane (mem-fast-3 is there).
- **The 8250's VM exits.** About 19 KB a boot, a CPU busy with them while the services start. The kernel's console could prefer the virtio console when there is one; kernel again. The services' lines were not cut: the tests read them.
- **The file service's mount** (13 to 36 ms here) and its first answers after it (a read of `/etc/settings` took 11 to 31 ms behind the others). fs is fs-bulk-2's.
- **The terminal not waiting for settingsd**: drawing its first frame with the defaults and taking the kept zoom and panes after would take the settings off the path. It changes what a kept zoom looks like for a frame; not done here.

## Bugs

Found by the reviewer, fixed before the commit:
- `fresh` was turned on when keeper did not answer the STARTED question. Such an init could be a restart, and would have made new channels in place of the kept ones. Now only keeper's "nothing kept" turns it on.
- The set of kept names would have grown for the whole uptime, with each window's and socket's hold name. It is now dropped after the first starts.
- init's start times line, at 768 bytes, was near its end on a machine with many services; with `init@` it could lose `end@`. Now 1024.
- A stale comment said no service file has a weight.

Seen while measuring, not changed:
- Moving settingsd's private root after the requests that waited only moved the wait to the terminal's second request. That change was dropped.
- At shutdown, logind now stops before the console shell, which used to stop first. Nothing uses the other's names, and the shell stops before every service whose names it uses.

## Tests

- `cd servicefile && cargo test --release` (the order tests: logd's stop, fs then tmp, shell then kbd, what starts before the shell).
- `python3 tools/boot-timeline.py --self-test`.
- Boots, on the final tree: boot64-test, inithang64-test (init stopped and started again by keeper: the recovering path), install64-test, update64-test, users64-test. Before the review's fixes, which touch only `fresh` and the start times line: handles64-test, power64-test (shutdown), gui64-test.
- Not run: crashrec64-test and aarch64-test (the host was held quiet for other lanes' measurements). The aarch64 boot shares init.conf and the service files.

## Testing note

`python3 tools/boot-timeline.py build/image64.iso --uefi --runs 5 --chart` (or `make boot-timeline`) prints "by the system's own clock": init, its first launch, its last, the desktop's first frame and the shell's prompt, in ms after the kernel's start. Nothing to set.
