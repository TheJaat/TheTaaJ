# bench-1: TheTaaJ against Linux on one QEMU machine - boots, files, program starts, the network, memory, switching, system calls

*Journal entry · TheJat-WSL, 2026-12-27. On `ui-polish-1` (345585991: stack-night-3 and the UI polish); TheKernel as that commit pins it. New: `bench/` (taajbench.c, taajbench.manifest, hostserver.py, make-disks.sh, get-linux.sh, run.py, run.sh, report.py, README.md, results/2026-12-27.md and .json); the Makefile's `bench64`. No OS code changed.*

## Why

TheTaaJ has a benchmark for each part, and each part's journal entries compare it with what came before: fsbench (J70), ipcbench, schedbench (K67, with a Linux half since K252), netbench (K53), deskbench (K114), fault-bench (fault-cost-1), boot-timeline (K23, K259). Two of them have a Linux figure: schedbench's (K252) and J115's small files. Both boot the host's own WSL kernel with a hand-made initramfs. Nothing put TheTaaJ beside a Linux distribution as it ships, on the same machine, for all of it at once.

This step builds one harness for that, and the table it measured.

## Design

- **One machine** (`bench/run.py`, `machine_args`). Both systems get the same command line except the CD and the disk's contents.
  - Accelerator and CPU: KVM with `-cpu host` (TCG with `-cpu max` when `/dev/kvm` cannot be opened).
  - 2 CPUs and 2 GiB, and the standard VGA at 1024x768.
  - Disk: a 512 MiB raw disk as virtio-blk-pci with `cache=unsafe`, as TheTaaJ's own tests use.
  - Network: a virtio-net-pci card on QEMU's user-mode network.
  - Consoles: COM1, and a virtio console (TheTaaJ's logd writes there; Linux ignores it).
  - The exact command lines are in the results file.
- **Booted the same way.** Each system boots its own ISO through its own BIOS loader. For Linux that is Alpine's virt ISO (3.25.1, kernel 7.3.9-virt, 71 MB, its SHA-256 pinned in `get-linux.sh`) through syslinux. Syslinux reads COM1 too, so the harness types `virt console=ttyS0,115200` at its `boot:` prompt. That is the only change to Linux's boot.
- **Driven.**
  - TheTaaJ is driven through its keyboard (QMP `input-send-event`), as `qemu-boot.sh` does, since its shell is the desktop's terminal.
  - Linux is driven through root's login on COM1.
  - Every byte from either console is stamped as it is read, so a milestone's time is the arrival of its last byte, not the moment the harness looked.
- **One program** (`bench/taajbench.c`). It is built static for both: for TheTaaJ with its clang target and libc (the Makefile's `TAAJ_CFLAGS`), and for Linux with `gcc -static`. It prints `taajbench: NAME VALUE UNIT`.
  - On TheTaaJ it is a signed package (`make-disks.sh`) with its own manifest: files, `init` (it starts itself), the network, `/system`. A program put in `/bin` gets only a built-in manifest's names, and there is none for it.
  - On Linux it is in `/bin` of an ext4 disk made with `mkfs.ext4 -d`, which needs no root.
- **Fair repetition.**
  - Boots: 1 + 5 boots, the first not counted (it warms the host's cache of the image).
  - Runs: one boot, then `taajbench all` 1 + 5 times, the first not counted (the VM's first touch of its memory, as perf-fresh-vm-memory found).
  - Each table cell is the median of the counted values, with the lowest and highest.
- **A quiet host.**
  - `run.sh` holds the host's perf lock (`PERF_LOCK`, flock) for the whole run.
  - Before every timed boot and run, `run.py` waits until no other QEMU runs.
  - A boot or run that another QEMU overlapped is done again.
  - `--ignore-pid` names a QEMU not to wait for, and the results file says so.
- **Network.** `bench/hostserver.py` on the host's 127.0.0.1, which both guests reach as 10.0.2.2 through the user-mode network. It does sink, source, echo and connect.

## Measured

TheJat-WSL: Intel Core Ultra 9 275HX, KVM inside WSL2, so both systems are nested guests. QEMU 10.2.1, `-accel kvm -cpu host -smp 2 -m 2G`. Measured on 2026-12-27 under the perf lock, with no other QEMU running except one, which was idle and never ending (below). Median of 5 (lowest-highest). Factor is TheTaaJ's time over Linux's, or Linux's rate over TheTaaJ's: above 1, TheTaaJ is slower.

| Measurement | Unit | TheTaaJ median (min-max) | Linux median (min-max) | Factor |
|---|---|---|---|---|
| **Boot** | | | | |
| QEMU start to the shell's prompt (serial) | s | 2.34 (2.04-2.45) | 3.49 (3.11-3.55) | 0.67 |
| QEMU start to the desktop's first frame | s | 2.29 (2.01-2.45) | n/a | n/a |
| the same, the default image (all self-tests at boot) | s | 7.78 (7.59-7.79) | n/a | n/a |
| **File operations** | | | | |
| 4 KiB file: create, write, fsync, close | us | 511 (486-579) | 461 (386-562) | 1.11 |
| 4 KiB file: create, write, close (no fsync) | us | 507 (489-534) | 10.7 (8.22-12.8) | 47.25 |
| stat of a file (500, mixed order) | us | 18.4 (17.1-21.8) | 0.76 (0.57-0.82) | 24.22 |
| 4 KiB file: open, read, close | us | 56.2 (53.6-75.4) | 1.66 (1.29-1.82) | 33.81 |
| unlink of a file | us | 304 (287-450) | 6.56 (3.77-6.73) | 46.32 |
| 64 MiB file, 64 KiB writes, then fsync | MB/s | 42.1 (40.8-44.5) | 2087 (1937-2367) | 49.55 |
| 64 MiB file, 1 MiB writes, then fsync | MB/s | 287 (199-292) | 2425 (1833-2613) | 8.46 |
| 64 MiB file read back, as the system caches it | MB/s | 848 (752-995) | 14416 (10767-15470) | 17.01 |
| the same after dropping the page cache | MB/s | n/a | 4348 (3990-4904) | n/a |
| **Program start** | | | | |
| posix_spawnp + waitpid of a static program that exits | us | 2010 (1844-2094) | 453 (358-477) | 4.43 |
| **Network (user-mode net, host at 10.0.2.2)** | | | | |
| TCP guest to host, 64 MiB | MB/s | 192 (163-196) | 404 (338-417) | 2.11 |
| TCP host to guest, 64 MiB | MB/s | 312 (290-321) | 912 (676-959) | 2.92 |
| 64-byte TCP round trip, median | us | 122 (117-154) | 73.8 (70.5-113) | 1.65 |
| 64-byte TCP round trip, 99th centile | us | 316 (246-722) | 319 (228-933) | 0.99 |
| TCP connect + 1-byte answer + close | us | 582 (399-1247) | 443 (417-592) | 1.31 |
| **Memory** | | | | |
| anonymous memory, first touch of a 4 KiB page (1 MiB mappings, 4 KiB pages) | ns | 1170 (1124-1281) | 1267 (985-1416) | 0.92 |
| the same as faults a second | faults/s | 854557 (780788-889303) | 789187 (705983-1015729) | 0.92 |
| the same per 4 KiB, one 256 MiB mapping, big pages allowed | ns | 2017 (525-12228) | 1237 (357-5575) | 1.63 |
| **Task switching** | | | | |
| pipe ping-pong between two processes, round trip | us | 14.3 (13.4-15.8) | 11.7 (10.7-12.6) | 1.22 |
| pipe ping-pong between two threads, round trip | us | 14.8 (14.7-16.4) | 9.68 (9.18-11.8) | 1.53 |
| sched_yield, one thread alone | ns | 265 (231-322) | 107 (104-134) | 2.48 |
| sched_yield, two threads yielding | ns | 340 (336-431) | 123 (105-172) | 2.76 |
| **Desktop drawing (TheTaaJ's display bench; no desktop on Linux)** | | | | |
| one composition of the 1024x768 screen, median | us | 4325 (4149-5097) | n/a | n/a |
| a window dragged a pixel at a time | frames/s | 350 (331-380) | n/a | n/a |
| the display's CPU for one pointer move | ns | 18931 (14000-45275) | n/a | n/a |
| **System call** | | | | |
| getpid round trip | ns | 139 (128-302) | 40.1 (38.4-75.7) | 3.46 |

### Reading it

- **Boot.** TheTaaJ's boot for use (`selftest=quick`) reaches its shell, desktop included, in 2.3 s. Alpine reaches root's prompt in 3.5 s. Of TheTaaJ's 2.3 s, about 1.3 s is the firmware and the loader before the kernel's first line. The default image, which runs every kernel self-test at boot, takes 7.8 s: the self-tests are 5.4 s of it.
- **Memory.** A 4 KiB first touch costs about the same on both (1.17 against 1.27 us). That is about 2.3 times faster than fault-cost-1's 2.7 us (2026-12-25, `memuser touch`); this step did not look into why. The big-page row is unstable on both (TheTaaJ 525-12228 ns, Linux 357-5575 ns). Each run touches 256 MiB of guest memory that the nested host may not have backed yet, so the host's own first touch decides it. Its median should not be read as a result.
- **Switching and system calls.** A pipe round trip between processes is 1.2 times Linux's (14.3 against 11.7 us). Between threads it is 1.5 times (14.8 against 9.7 us). Both cross TheTaaJ's channels through libc. The floor is the system call itself: getpid is 139 ns against 40 ns (3.5 times), and sched_yield 265 against 107 ns.
- **Files.** With fsync on both, creating a small file costs about the same (511 against 461 us). Everything else on files is 17 to 50 times slower, because of how TaajFS works:
  - every request is a durable commit, so a create without fsync, an unlink, and each 64 KiB write pay one;
  - every lookup is a message to the file service: stat is 18 us, about one IPC round trip; open, read and close are 56 us, about four;
  - Linux answers all of these from its page cache and dentry cache.
  Written 1 MiB at a time, a big file goes at 287 MB/s, 6.8 times what 64 KiB writes get.
- **Program start.** posix_spawn is 2.0 ms against 0.45 ms, 4.4 times Linux's.
- **Network.** Through the same user-mode network: 2.1 times slower out, 2.9 times slower in, 1.65 times the round trip, 1.3 times the connect. The 99th centile of a round trip is the same on both: slirp's.
- **Desktop.** One composition of the 1024x768 screen takes 4.3 ms. A window is dragged at 350 frames/s. The display spends 19 us of CPU per pointer move (14-45 us; the run not counted, the VM's first, took 465 us).
- **The host.** Only other QEMUs were waited for. Builds of other lanes ran (load average 8-14), and two steps were done again because another QEMU started during them. An earlier full run, about an hour before and with the old memory rows, gave boots of 1.98 s (TheTaaJ) and 3.65 s (Linux), and most other rows within 20% of these (a few up to 35%: Linux's small_create, TheTaaJ's small_read). Treat differences under about a third as noise; the factors that matter here are 2 to 50.

## Bugs

No bug in TheTaaJ that this step can prove. Three findings are for their owners. None is fixed here: this step changes no OS code.

### Finding 1 (files): a C program's write() is a durable commit each

- **Evidence.** `big_write` 42 MB/s in 64 KiB writes against `big_write_1m` 287 MB/s in 1 MiB writes, the same file and fsync. `small_create_nosync` 507 us against `small_create` 511 us: fsync adds nothing because every write was already durable.
- **Cause.** TaajFS commits each request before it answers (by design: J115's `smallfiles.c` says so), and libc sends each `write()` as one request. A Unix program that writes in small pieces, such as stdio's 4 KiB buffers, a compiler's object file, or tar, pays one commit for each.
- **Asked.** Either libc coalesces a file's writes until fsync, close or a size, or TaajFS gets a "durable at fsync" mode for C programs. That is a design question for the files lane, not a bug fix.

### Finding 2 (kernel): the system call floor is 3.5 times Linux's

- **Evidence.** getpid 139 ns against 40 ns, and sched_yield alone 265 against 107 ns, on the same CPU model (`-cpu host`) and nested KVM.
- **Not taken apart here.** Profiling the system call path (the trace point, the register save, mitigations with `-cpu host`) would say where the 100 ns go. Every IPC row pays it several times.

### Finding 3 (memory): first touches are 2.3 times faster than fault-cost-1 measured

1.17 us here against 2.7 us there (2026-12-25, `memuser touch`). It may be a change since then, or the 1 MiB mappings. It is not a regression, but the owner of fault-cost-1's numbers may want to know.

### The harness's own, found by its trial runs

1. **posix_spawn's error printed as "no error".** posix_spawnp returns its error rather than setting errno. The first TheTaaJ trial said `FAILED posix_spawnp: no error`. Fixed: errno is set from the returned value. Then the real cause showed: the program could not see `/system/bin` to find itself. Fixed with `uses packages` in its manifest.
2. **Linux's prompt never matched.** busybox ash writes `ESC [6n` (a cursor position query) after `localhost:~# `, so `# $` never matched. The prompt is now matched as `:~# `.
3. **sync() on the host.** The first local run of `taajbench files` hung in `sync()` before drop_caches: on WSL it flushes the whole host. The file is fsynced already, so `sync()` is gone, and drop_caches drops its clean pages.
4. **A run overlapped by another QEMU was kept.** The first full run checked for other QEMUs only before each step, so one started during run 4 went unseen. Every boot and run is now checked again at its end and done again if another QEMU ran (two steps were done again in the measured run).
5. **The memory row compared big pages with small.** The first full run gave TheTaaJ 410 ns a page against Linux's 1024. TheTaaJ fills an empty 2 MiB window of a reservation with one big page at its first fault (K91). Linux had been told MADV_NOHUGEPAGE. The row now uses 1 MiB mappings (no whole window, so 4 KiB faults on both), and a second row allows big pages on both.
6. **A milestone's time was when the harness looked, not when it came.** Milestones were looked for one after another, so a later one already in the log was stamped late. Every chunk read is now stamped, and a match takes its last byte's stamp.

## What is not apples to apples

- **Every TaajFS request is durable.** A C program's `write()` is one request to the file service, and the file service commits it before it answers. So on TheTaaJ a create without fsync costs what one with fsync costs, and a big file written 64 KiB at a time pays a commit every 64 KiB. ext4 keeps writes in the page cache until fsync. The row to compare is `small_create` (fsync on both). `small_create_nosync` and `big_write` against `big_write_1m` show the cost of the policy.
- **Caches.** Linux's page cache holds the 64 MiB file after it is written, so `big_read` there is a memory copy. TheTaaJ's reads cross to the file service and its block cache. `big_read_cold` is Linux from the disk. TheTaaJ has no way to drop its cache.
- **A microkernel.** Files, pipes, sockets and program starts on TheTaaJ are messages to services (fs, net, init, imaged). Each row includes that IPC: it is the design under test.
- **Program start.** Linux's posix_spawn is clone(CLONE_VFORK) and execve of a file in the page cache. TheTaaJ's asks init, which asks imaged, after the signed package's check.
- **The network.** QEMU's user-mode network and the host's Python server are the same for both and cap both. The TCP stacks are each system's own. Neither side sets TCP_NODELAY, because TheTaaJ's libc does not name it.
- **Boots.** Linux's boot includes the live ISO's OpenRC services and the login. TheTaaJ's includes its desktop. Each is booted as it ships, to a prompt.
- **Nested virtualization.** KVM here runs under Hyper-V, so VM exits and EPT faults cost several times what they cost on bare metal. A design that takes more exits (more IPC, more faults) pays more of that.

## What could not be measured

- **Desktop drawing on Linux.** Alpine's virt image has no desktop, and a framebuffer blit is not the work TheTaaJ's display does. TheTaaJ's own `display bench` numbers are in the table without a Linux figure.
- **A cold read on TheTaaJ.** There is no way to drop the file service's cache from a program.
- **TCP_NODELAY.** TheTaaJ's libc does not define it, so neither side sets it.
- **fork.** TheTaaJ has no fork (`fork` is ENOSYS by design), so program start is posix_spawn on both.

## What is next

1. A rerun on a host with no nested virtualization (bare-metal KVM), where exits are cheap: the IPC rows would then show the design's own cost rather than Hyper-V's.
2. An apples-to-apples big write: the same row with write coalescing in libc (one request per N KiB), or a TaajFS "commit at fsync" mode. That is a design question for the files lane (Bugs, 1).
3. The Linux half of deskbench, if a Wayland compositor on Alpine is ever wanted: weston's own benchmark on the same VGA.

## Testing note

A measurement, not a test, so it is not in test64. It boots its own VMs and needs about 70 MB for Alpine's ISO (downloaded once into `build/bench-linux/iso`, its SHA-256 checked) and 1 GiB of sparse disks in `build/bench`.

```
make bench64 PERF_LOCK=/path/to/perf.lock    # about 6 minutes on a quiet host; waits for other QEMUs to end
make bench64 BENCH_ARGS="--no-wait"          # a trial on a busy host: the results file says "noisy"
BOOTS=1 RUNS=1 make bench64 BENCH_ARGS="--no-wait"   # a quick check that every step still runs
```

The results land in `bench/results/DATE.md` and `.json`. The checks are that every run printed all of its values (21 on TheTaaJ, 22 on Linux) and no `taajbench: FAILED` line.
