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
  - Every byte from either console is stamped as it is read, so a milestone's time is the arrival of its last byte, not the moment the harness looked. COM1 and the virtio console are merged a whole line at a time. A line cut short, such as a prompt, is let in after 20 ms of quiet with its own arrival time, so one console's line never splits another's. If the other console writes a line before the cut line ends, its end follows that line: the cut is kept, not mended. The harness looks only for prompts in cut lines, by text before any cut.
  - The harness's own time at syslinux's prompt and at the login is taken out of Linux's marks. That is from each prompt's arrival to its last key sent, typed at once: 43 ms a boot. This can favour Linux by up to that time, as OpenRC's work may finish during the wait.
- **One program** (`bench/taajbench.c`). It is built static for both: for TheTaaJ with its clang target and libc (the Makefile's `TAAJ_CFLAGS`), and for Linux with `gcc -static`. It prints `taajbench: NAME VALUE UNIT`. The lines are kept and printed together at the end, because on TheTaaJ the terminal and the display draw each printed line, and that drawing would overlap the next measurement on the other CPU. A value that is not a finite number is a `FAILED` line.
  - On TheTaaJ it is a signed package (`make-disks.sh`) with its own manifest: files, `init` (it starts itself), the network, `/system`. A program put in `/bin` gets only a built-in manifest's names, and there is none for it.
  - On Linux it is in `/bin` of an ext4 disk made with `mkfs.ext4 -d`, which needs no root.
- **Fair repetition.**
  - Boots: 1 + 5 boots, the first not counted (it warms the host's cache of the image).
  - Runs: one boot, then `taajbench all` 1 + 5 times, the first not counted (the VM's first touch of its memory, as perf-fresh-vm-memory found).
  - Each table cell is the median of the counted values, with the lowest, the highest and n. The results file warns of any n under 5, and lists every `FAILED` line and any run that stopped with an error. run.py writes what it measured to its JSON even when it stops.
  - Before each boot the disk is copied sparse (`cp --sparse=always`) and fsynced on the host, so the copy's writeback is over before QEMU starts.
- **A quiet host.**
  - `run.sh` holds the host's perf lock (`PERF_LOCK`, flock) for the whole run.
  - Before every timed boot and run, `run.py` waits until no other QEMU runs.
  - During the step, a thread polls for another QEMU every 0.2 s, from QEMU's start to the prompt for a boot and from the first key to the last line for a run. A step another QEMU overlapped, even for a moment, is done again.
  - `--ignore-pid` names a QEMU not to wait for, and the results file says so. It was not used for the table below.
- **Network.** `bench/hostserver.py` on the host's 127.0.0.1, which both guests reach as 10.0.2.2 through the user-mode network. It does sink, source, echo and connect. Both guests' connections set TCP_NODELAY (TheTaaJ's TCP never holds writes back anyway: its `netinet/tcp.h`), and so does the server.

## Measured

TheJat-WSL: Intel Core Ultra 9 275HX, KVM inside WSL2, so both systems are nested guests. QEMU 10.2.1, `-accel kvm -cpu host -smp 2 -m 2G`. Measured late on 2026-12-27 (UTC) under the perf lock, with no other QEMU running at any moment of any counted step: none had to be done again. Median of 5 (lowest-highest, n). Factor is TheTaaJ's time over Linux's, or Linux's rate over TheTaaJ's: above 1, TheTaaJ is slower.

| Measurement | Unit | TheTaaJ median (min-max) | Linux median (min-max) | Factor |
|---|---|---|---|---|
| **Boot** | | | | |
| QEMU start to the shell's prompt (serial) | s | 2.37 (2.14-2.52) n=5 | 3.23 (3.08-3.72) n=5 | 0.74 |
| bytes the boot wrote to COM1 (an 8250: a VM exit a byte) | bytes | 15928 (15564-17868) n=5 | 5808 (5808-5808) n=5 | 2.74 |
| QEMU start to the desktop's first frame | s | 2.33 (2.11-2.50) n=5 | n/a | n/a |
| the same, the default image (all self-tests at boot) | s | 7.52 (7.40-7.83) n=5 | n/a | n/a |
| **File operations** | | | | |
| 4 KiB file: create, write, fsync, close | us | 481 (452-490) n=5 | 475 (360-551) n=5 | 1.01 |
| 4 KiB file: create, write, close (no fsync) | us | 459 (449-507) n=5 | 9.54 (8.23-22.7) n=5 | 48.10 |
| stat of a file (500, mixed order) | us | 22.0 (21.2-23.0) n=5 | 0.60 (0.54-1.20) n=5 | 36.46 |
| 4 KiB file: open, read, close | us | 73.4 (72.8-74.1) n=5 | 1.33 (1.25-2.38) n=5 | 55.33 |
| unlink of a file | us | 257 (246-346) n=5 | 4.68 (4.07-4.80) n=5 | 54.79 |
| 64 MiB file, 64 KiB writes, then fsync | MB/s | 47.4 (43.5-49.9) n=5 | 2533 (953-2890) n=5 | 53.40 |
| 64 MiB file, 1 MiB writes, then fsync | MB/s | 321 (255-332) n=5 | 2610 (959-2815) n=5 | 8.13 |
| 4 MiB file in 4 KiB writes, then fsync: one write | us | 289 (287-374) n=5 | 3.08 (2.82-4.03) n=5 | 93.76 |
| the same, 12 KiB writes (TheTaaJ: in the message) | us | 294 (293-303) n=5 | 10.3 (9.25-13.1) n=5 | 28.47 |
| the same, 20 KiB writes (TheTaaJ: through a memory object) | us | 331 (311-349) n=5 | 11.0 (9.54-13.5) n=5 | 30.13 |
| 64 MiB file read back, as the system caches it | MB/s | 872 (405-897) n=5 | 11923 (11630-15703) n=5 | 13.68 |
| the same after dropping the page cache | MB/s | n/a | 4808 (2668-5090) n=5 | n/a |
| **Program start** | | | | |
| posix_spawnp + waitpid of a static program that exits | us | 1760 (1688-1962) n=5 | 446 (399-868) n=5 | 3.95 |
| **Network (user-mode net, host at 10.0.2.2)** | | | | |
| TCP guest to host, 64 MiB | MB/s | 243 (79.3-263) n=5 | 426 (382-492) n=5 | 1.76 |
| TCP host to guest, 64 MiB | MB/s | 351 (250-359) n=5 | 1042 (892-1124) n=5 | 2.97 |
| 64-byte TCP round trip, median | us | 105 (97.2-128) n=5 | 76.2 (63.1-126) n=5 | 1.38 |
| 64-byte TCP round trip, 99th centile | us | 230 (203-634) n=5 | 260 (196-561) n=5 | 0.89 |
| TCP connect + 1-byte answer + close | us | 546 (333-643) n=5 | 543 (262-568) n=5 | 1.01 |
| **Memory** | | | | |
| anonymous memory, first touch of a 4 KiB page (1 MiB mappings, 4 KiB pages) | ns | 1303 (1160-1980) n=5 | 1248 (1080-1535) n=5 | 1.04 |
| the same as faults a second | faults/s | 767190 (504949-862067) n=5 | 800993 (651341-926019) n=5 | 1.04 |
| the same per 4 KiB, one 256 MiB mapping, big pages allowed | ns | 635 (429-25150) n=5 | 690 (384-7689) n=5 | 0.92 |
| **Task switching** | | | | |
| pipe ping-pong between two processes, round trip | us | 15.1 (14.2-15.2) n=5 | 11.6 (9.90-17.3) n=5 | 1.30 |
| pipe ping-pong between two threads, round trip | us | 14.1 (14.0-15.1) n=5 | 11.8 (9.85-16.1) n=5 | 1.20 |
| sched_yield, one thread alone | ns | 227 (219-242) n=5 | 131 (111-245) n=5 | 1.73 |
| sched_yield, two threads yielding | ns | 304 (298-321) n=5 | 120 (113-249) n=5 | 2.53 |
| **Desktop drawing (TheTaaJ's display bench; no desktop on Linux)** | | | | |
| one composition of the 1024x768 screen, median | us | 4342 (4165-4600) n=5 | n/a | n/a |
| a window dragged a pixel at a time | frames/s | 357 (354-374) n=5 | n/a | n/a |
| the display's CPU for one pointer move | ns | 15960 (15099-21634) n=5 | n/a | n/a |
| **System call** | | | | |
| getpid round trip | ns | 129 (126-606) n=5 | 41.1 (38.7-48.4) n=5 | 3.14 |

### Reading it

- **Boot.** TheTaaJ's boot for use (`selftest=quick`) reaches its shell, desktop included, in 2.4 s. Alpine reaches root's prompt in 3.2 s.
  - Of TheTaaJ's 2.4 s, about 1.2-2.0 s is the firmware and the loader before the kernel's first line.
  - The default image, which runs every kernel self-test at boot, takes 7.5 s: the self-tests are about 5.2 s of it.
  - TheTaaJ writes 15.9 KB to COM1 during its boot and Linux 5.8 KB. On an emulated 8250 each byte is a VM exit, so TheTaaJ's boot pays for about 10,000 more of them.
- **Memory.** A 4 KiB first touch costs the same on both (1.30 against 1.25 us). That is about half of fault-cost-1's 2.7 us (2026-12-25, `memuser touch`); this step did not look into why.
  - The big-page row is unstable on both: TheTaaJ 429-25150 ns, Linux 384-7689 ns, and the first counted run is the slow one on both.
  - Each run touches 256 MiB of guest memory that the nested host may not have backed yet, so the host's own first touch decides it. Its median should not be read as a result.
- **Switching and system calls.** A pipe round trip between processes is 1.3 times Linux's (15.1 against 11.6 us). Between threads it is 1.2 times (14.1 against 11.8 us).
  - Both cross TheTaaJ's channels through libc.
  - The process row also pays TheTaaJ's IBPB at each switch between programs (Mitigations, below). Linux's is conditional.
  - The floor is the system call itself: getpid is 129 ns against 41 ns (3.1 times), and sched_yield alone 227 against 131 ns.
- **Files.** With fsync on both, creating a small file costs the same (481 against 475 us). Everything else on files is 14 to 94 times slower, because of how TaajFS works:
  - every write is a durable commit of its own (Finding 1), and so is every unlink and every create;
  - every lookup is a message to the file service: stat is 22 us, about one IPC round trip; open, read and close are 73 us, about four;
  - Linux answers all of these from its page cache and dentry cache.
- **Program start.** posix_spawn is 1.76 ms against 0.45 ms, 3.9 times Linux's.
- **Network.** Through the same user-mode network: 1.8 times slower out, 3.0 times slower in, and 1.4 times the round trip. A connect costs the same. The 99th centile of a round trip is the same on both: slirp's.
- **Desktop.** One composition of the 1024x768 screen takes 4.3 ms. A window is dragged at 357 frames/s. The display spends 16 us of CPU per pointer move.
- **The host.** Only other QEMUs were waited for. Other lanes' builds may have run. Two earlier full runs the same evening, before the review's fixes, put most rows within 20% of these, and a few within 35% (Linux's small_create, TheTaaJ's small_read). Treat differences under about a third as noise; the factors that matter here are 2 to 90.

## Bugs

No bug in TheTaaJ that this step can prove. Three findings are for their owners. None is fixed here: this step changes no OS code.

### Finding 1 (files): each write() is a durable commit of its own

- **Evidence.**
  - Each of 4 KiB, 12 KiB and 20 KiB appends to a new file costs 289, 294 and 331 us. A whole durable small create (open, write, fsync, close) costs 481 us.
  - fsync adds nothing to a create: 459 us without it against 481 us with it.
  - 64 KiB writes to the 64 MiB file cost 1383 us each (47.4 MB/s), and 1 MiB writes cost 3267 us each (321 MB/s).
- **How libc splits a write (read in the code, then measured).** libc's `write()` (libc/src/descriptors.rs) calls `File::write_at` (user/src/files.rs) once.
  - Up to one message's room (`protocol::write_max`: 16 KiB less the header) it is one WRITE with the bytes in it.
  - Above that, `write_through_memory` puts the bytes in one memory object: copied in up to `MEMORY_COPY_MAX` (128 KiB), mapped above it. It then sends one WRITE_FROM for each 1 MiB (`WRITE_FROM_MAX`), up to 8 in flight at once.
  - So a 4, 12, 20 or 64 KiB write, and a 1 MiB write, are each **one request**. libc does not split them, and it waits for the answer.
  - The two paths cost nearly the same: 294 us at 12 KiB (in the message) against 331 us at 20 KiB (memory object).
- **Verified cause.** The file service commits the requests it finds waiting together as one group (J71, `Store::hold` and `commit_held`, fileserver/src/lib.rs). libc sends one request a write and waits for its answer, so each write is a group of one: one commit, about 290 us. That is why a create without fsync costs what one with it costs, and why each write in a program that writes in pieces costs about 290 us whatever its size.
- **Not explained by the split.** A 64 KiB write to the growing 64 MiB file costs 1383 us, about 4 times a 20 KiB write to a 5 MiB file. Bytes alone do not explain it: a 1 MiB write costs only 2.4 times as much as a 64 KiB one. The three sizes fit a commit that grows with the size of the file it is written to (about 280 us + 2 us a KiB written + 30 us a MiB already in the file), but that is a fit to three points, not a measurement. The next step is 4 KiB appends to a 64 MiB file.
- **Asked.** This is a design question for the files lane, not a bug fix: either libc coalesces a file's writes until fsync, close or a size, or TaajFS gets a "durable at fsync" mode for C programs. Also, why a commit's cost grows with the file, if it does.

### Finding 2 (kernel): the system call floor is 3.1 times Linux's

- **Evidence.** getpid 129 ns against 41 ns, and sched_yield alone 227 against 131 ns, on the same CPU model (`-cpu host`) and nested KVM. TheTaaJ's kernel says `verw` is not needed on this CPU, so the return path does not empty buffers.
- **Not taken apart here.** Profiling the system call path (the trace point, the register save, mitigations with `-cpu host`) would say where the 100 ns go. Every IPC row pays it several times.

### Finding 3 (memory): first touches are about twice as fast as fault-cost-1 measured

1.30 us here against 2.7 us there (2026-12-25, `memuser touch`). It may be a change since then, or the 1 MiB mappings. It is not a regression, but the owner of fault-cost-1's numbers may want to know.

### The harness's own, found by its trial runs

1. **posix_spawn's error printed as "no error".** posix_spawnp returns its error rather than setting errno. The first TheTaaJ trial said `FAILED posix_spawnp: no error`. Fixed: errno is set from the returned value. Then the real cause showed: the program could not see `/system/bin` to find itself. Fixed with `uses packages` in its manifest.
2. **Linux's prompt never matched.** busybox ash writes `ESC [6n` (a cursor position query) after `localhost:~# `, so `# $` never matched. The prompt is now matched as `:~# `.
3. **sync() on the host.** The first local run of `taajbench files` hung in `sync()` before drop_caches: on WSL it flushes the whole host. The file is fsynced already, so `sync()` is gone, and drop_caches drops its clean pages.
4. **A run overlapped by another QEMU was kept.** The first full run checked for other QEMUs only before each step, so one started during run 4 went unseen. A check at each step's end came next, and it misses a QEMU that came and went within the step. The review's fix: a thread polls through the whole step.
5. **The memory row compared big pages with small.** The first full run gave TheTaaJ 410 ns a page against Linux's 1024. TheTaaJ fills an empty 2 MiB window of a reservation with one big page at its first fault (K91). Linux had been told MADV_NOHUGEPAGE. The row now uses 1 MiB mappings (no whole window, so 4 KiB faults on both), and a second row allows big pages on both.
6. **A milestone's time was when the harness looked, not when it came.** Milestones were looked for one after another, so a later one already in the log was stamped late. Every chunk read is now stamped, and a match takes its last byte's stamp.

The review of 250255334 (an independent reader, not the author) found no wrong numbers, but asked for these, all done in this branch's second commit:

7. **Printed lines drawn during the next measurement.** Each `result()` line was printed at once. On TheTaaJ the terminal and the display then drew it on the other CPU while the next short measurement ran. Fixed: the lines are kept and printed together at the end, on both systems.
8. **TCP_NODELAY was said to be missing.** TheTaaJ's `netinet/tcp.h` names it, and says its TCP never holds writes back. Fixed: both guests set it, and the claims are corrected.
9. **The disk copy's writeback overlapped the boot.** `shutil.copyfile` did not keep the copy sparse and did not flush it, so the host could still be writing it back while the next boot was timed. Fixed: a sparse copy, fsynced before QEMU starts.
10. **The serial line and the console merged by chunks.** A chunk from one could split a line of the other. Fixed: merged a line at a time (Design).
11. **The harness's typing counted in Linux's boot.** Fixed: taken out (43 ms a boot) and shown.
12. **Small things.** The JSON is now written even when a run stops. `get-linux.sh` checks the download before it takes the ISO's name, and follows redirects. `make-disks.sh` refuses an empty or unsafe directory. The report gives each side's boot count, n in every cell, failures, and a warning for n under 5, and it leaves out inf and nan. The second yielding thread is running before the clock starts. Descriptors left open on taajbench's failure paths are closed.

## What is not apples to apples

- **Every TaajFS request is durable.** A C program's `write()` is one request to the file service, and the file service commits it before it answers (Finding 1). So on TheTaaJ a create without fsync costs what one with fsync costs, and a big file written 64 KiB at a time pays a commit every 64 KiB. ext4 keeps writes in the page cache until fsync. The row to compare is `small_create` (fsync on both). `small_create_nosync` and `big_write` against `big_write_1m` show the cost of the policy.
- **Caches.** Linux's page cache holds the 64 MiB file after it is written, so `big_read` there is a memory copy. TheTaaJ's reads cross to the file service and its block cache. `big_read_cold` is Linux from the disk. TheTaaJ has no way to drop its cache.
- **A microkernel.** Files, pipes, sockets and program starts on TheTaaJ are messages to services (fs, net, init, imaged). Each row includes that IPC: it is the design under test.
- **Program start.** Linux's posix_spawn is clone(CLONE_VFORK) and execve of a file in the page cache. TheTaaJ's asks init, which asks imaged, after the signed package's check.
- **The network.** QEMU's user-mode network and the host's Python server are the same for both and cap both. The TCP stacks are each system's own. Both set TCP_NODELAY.
- **Boots.** Linux's boot includes the live ISO's OpenRC services and the login. TheTaaJ's includes its desktop. Each is booted as it ships, to a prompt.
  - Both write their boot's log to COM1, an emulated 8250 that costs a VM exit a byte: Linux 5.8 KB (OpenRC's lines; the kernel's own are `quiet`), TheTaaJ 15.9 KB (its kernel's lines before logd moves to the virtio console).
  - The harness's typing at Linux's two prompts (43 ms) is taken out.
- **Mitigations.** Each kernel runs its defaults, and the results file lists what each said.
  - TheTaaJ (K110): enhanced IBRS, an IBPB at every switch from one program to another, and no `verw` (the CPU says MDS_NO, or has no MD_CLEAR). It has no retpolines, and none is needed with enhanced IBRS. It keeps one set of tables (the CPU does not leak: K94 off).
  - Linux 7.3.9: enhanced/automatic IBRS, IBPB only for tasks that ask (`IBPB: conditional`), BHI_DIS_S, PBRSB's software sequence, speculative store bypass off by prctl, the spectre_v1 barriers, retbleed covered by enhanced IBRS; everything else "Not affected".
  - TheTaaJ's IBPB at each program switch is the one large difference. It is paid in the process ping-pong, and with every message to a service.
- **Nested virtualization.** KVM here runs under Hyper-V, so VM exits and EPT faults cost several times what they cost on bare metal. A design that takes more exits (more IPC, more faults) pays more of that.

## What could not be measured

- **Desktop drawing on Linux.** Alpine's virt image has no desktop, and a framebuffer blit is not the work TheTaaJ's display does. TheTaaJ's own `display bench` numbers are in the table without a Linux figure.
- **A cold read on TheTaaJ.** There is no way to drop the file service's cache from a program.
- **fork.** TheTaaJ has no fork (`fork` is ENOSYS by design), so program start is posix_spawn on both.

## What is next

1. A rerun on a host with no nested virtualization (bare-metal KVM), where exits are cheap: the IPC rows would then show the design's own cost rather than Hyper-V's.
2. An apples-to-apples big write: the same row with write coalescing in libc (one request per N KiB), or a TaajFS "commit at fsync" mode. That is a design question for the files lane (Bugs, 1).
3. Finding 1's open half: 4 KiB appends to a file that already holds 64 MiB, against a new file, to see whether a commit grows with the file.
4. The Linux half of deskbench, if a Wayland compositor on Alpine is ever wanted: weston's own benchmark on the same VGA.

## Testing note

A measurement, not a test, so it is not in test64. It boots its own VMs and needs about 70 MB for Alpine's ISO (downloaded once into `build/bench-linux/iso`, its SHA-256 checked) and 1 GiB of sparse disks in `build/bench`.

```
make bench64 PERF_LOCK=/path/to/perf.lock    # about 6 minutes on a quiet host; waits for other QEMUs to end
make bench64 BENCH_ARGS="--no-wait"          # a trial on a busy host: the results file says "noisy"
BOOTS=1 RUNS=1 make bench64 BENCH_ARGS="--no-wait"   # a quick check that every step still runs
```

The results land in `bench/results/DATE.md` and `.json`. The checks are that every run printed all of its values (25 on TheTaaJ with the display's three, 26 on Linux with its cold read), that no `taajbench: FAILED` line came, and that the results file has no warning.
