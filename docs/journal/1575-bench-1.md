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

TheJat-WSL: Intel Core Ultra 9 275HX, KVM inside WSL2, so both systems are nested guests. QEMU 10.2.1, `-accel kvm -cpu host -smp 2 -m 2G`. Measured late on 2026-12-27 (UTC) under the perf lock, with no other QEMU running at any moment of any counted step: none had to be done again. This is the run after the second review's fixes, which split each append row's fsync into a row of its own. Median of 5 (lowest-highest, n). Factor is TheTaaJ's time over Linux's, or Linux's rate over TheTaaJ's: above 1, TheTaaJ is slower.

| Measurement | Unit | TheTaaJ median (min-max) | Linux median (min-max) | Factor |
|---|---|---|---|---|
| **Boot** | | | | |
| QEMU start to the shell's prompt (serial) | s | 2.06 (1.89-2.22) n=5 | 3.25 (3.18-4.28) n=5 | 0.63 |
| bytes the boot wrote to COM1 (an 8250: a VM exit a byte) | bytes | 17496 (12189-17635) n=5 | 5808 (5808-5808) n=5 | n/a |
| QEMU start to the desktop's first frame | s | 2.03 (1.89-2.19) n=5 | n/a | n/a |
| the same, the default image (all self-tests at boot) | s | 7.48 (7.42-7.52) n=5 | n/a | n/a |
| **File operations** | | | | |
| 4 KiB file: create, write, fsync, close | us | 471 (461-800) n=5 | 408 (395-449) n=5 | 1.15 |
| 4 KiB file: create, write, close (no fsync) | us | 443 (438-483) n=5 | 8.09 (7.75-12.9) n=5 | 54.76 |
| stat of a file (500, mixed order) | us | 22.0 (21.7-22.5) n=5 | 0.60 (0.55-0.70) n=5 | 36.54 |
| 4 KiB file: open, read, close | us | 73.3 (69.0-74.6) n=5 | 1.20 (1.13-1.51) n=5 | 61.07 |
| unlink of a file | us | 239 (235-256) n=5 | 3.81 (3.73-3.89) n=5 | 62.80 |
| 64 MiB file, 64 KiB writes, then fsync | MB/s | 47.7 (43.1-48.7) n=5 | 2443 (1575-2668) n=5 | 51.25 |
| 64 MiB file, 1 MiB writes, then fsync | MB/s | 313 (257-336) n=5 | 2540 (1506-2655) n=5 | 8.12 |
| 4 KiB appends to a new 4 MiB file: one write (fsync not in it) | us | 290 (284-353) n=5 | 0.96 (0.92-1.00) n=5 | 302.45 |
| the same, 12 KiB appends, 3 MiB (TheTaaJ: in the message) | us | 289 (268-312) n=5 | 2.54 (2.37-2.90) n=5 | 113.69 |
| the same, 20 KiB appends, 5 MiB (TheTaaJ: through a memory object) | us | 326 (316-331) n=5 | 3.35 (3.24-3.38) n=5 | 97.32 |
| the fsync after the 4 KiB appends (4 MiB) | us | 30.9 (24.6-37.5) n=5 | 2247 (1935-2848) n=5 | 0.01 |
| the fsync after the 12 KiB appends (3 MiB) | us | 25.8 (23.5-31.8) n=5 | 2307 (1448-2960) n=5 | 0.01 |
| the fsync after the 20 KiB appends (5 MiB) | us | 28.9 (27.0-38.7) n=5 | 2064 (1799-2967) n=5 | 0.01 |
| 64 MiB file read back, as the system caches it | MB/s | 877 (867-883) n=5 | 15024 (12351-15451) n=5 | 17.13 |
| the same after dropping the page cache | MB/s | n/a | 4449 (4251-4763) n=5 | n/a |
| **Program start** | | | | |
| posix_spawnp + waitpid of a static program that exits | us | 1782 (1675-1794) n=5 | 386 (383-931) n=5 | 4.62 |
| **Network (user-mode net, host at 10.0.2.2)** | | | | |
| TCP guest to host, 64 MiB | MB/s | 244 (185-259) n=5 | 447 (356-488) n=5 | 1.84 |
| TCP host to guest, 64 MiB | MB/s | 341 (335-376) n=5 | 1087 (1032-1150) n=5 | 3.18 |
| 64-byte TCP round trip, median | us | 97.8 (90.2-109) n=5 | 102 (92.4-107) n=5 | 0.96 |
| 64-byte TCP round trip, 99th centile | us | 190 (177-289) n=5 | 211 (173-262) n=5 | 0.90 |
| TCP connect + 1-byte answer + close | us | 475 (352-567) n=5 | 394 (362-599) n=5 | 1.21 |
| **Memory** | | | | |
| anonymous memory, first touch of a 4 KiB page (1 MiB mappings, 4 KiB pages) | ns | 1160 (1062-1626) n=5 | 1026 (952-1117) n=5 | 1.13 |
| the same as faults a second | faults/s | 861749 (615105-941399) n=5 | 974707 (895617-1050336) n=5 | 1.13 |
| the same per 4 KiB, one 256 MiB mapping, big pages allowed | ns | 415 (345-1189) n=5 | 352 (344-4824) n=5 | 1.18 |
| **Task switching** | | | | |
| pipe ping-pong between two processes, round trip | us | 14.5 (14.3-14.6) n=5 | 9.74 (7.24-11.7) n=5 | 1.49 |
| pipe ping-pong between two threads, round trip | us | 14.0 (13.8-14.4) n=5 | 9.24 (8.78-10.5) n=5 | 1.52 |
| sched_yield, one thread alone | ns | 242 (219-432) n=5 | 121 (104-134) n=5 | 2.00 |
| sched_yield, two threads yielding | ns | 293 (288-304) n=5 | 112 (105-124) n=5 | 2.61 |
| **Desktop drawing (TheTaaJ's display bench; no desktop on Linux)** | | | | |
| one composition of the 1024x768 screen, median | us | 4504 (4109-4577) n=5 | n/a | n/a |
| a window dragged a pixel at a time | frames/s | 353 (315-381) n=5 | n/a | n/a |
| the display's CPU for one pointer move | ns | 23732 (13518-29085) n=5 | n/a | n/a |
| **System call** | | | | |
| getpid round trip | ns | 129 (126-132) n=5 | 40.0 (38.5-42.6) n=5 | 3.22 |

### Reading it

- **Boot.** TheTaaJ's boot for use (`selftest=quick`) reaches its shell, desktop included, in 2.1 s. Alpine reaches root's prompt in 3.3 s.
  - Of TheTaaJ's 2.1 s, about 1.2-2.0 s is the firmware and the loader before the kernel's first line.
  - The default image, which runs every kernel self-test at boot, takes 7.5 s: the self-tests are about 5.4 s of it.
  - TheTaaJ writes 17.5 KB to COM1 during its boot (12.2-17.6 KB) and Linux 5.8 KB. On an emulated 8250 each byte is a VM exit, so TheTaaJ's boot pays for about 11,700 more of them. It is a count, so it has no factor.
- **Memory.** A 4 KiB first touch costs about the same on both (1.16 against 1.03 us). That is about half of fault-cost-1's 2.7 us (2026-12-25, `memuser touch`); this step did not look into why.
  - The big-page row is unstable on both: TheTaaJ 345-1189 ns, Linux 344-4824 ns, and in the earlier runs the first counted run was the slow one on both.
  - Each run touches 256 MiB of guest memory that the nested host may not have backed yet, so the host's own first touch decides it. Its median should not be read as a result.
- **Switching and system calls.** A pipe round trip between processes is 1.5 times Linux's (14.5 against 9.74 us). Between threads it is 1.5 times too (14.0 against 9.24 us).
  - Both cross TheTaaJ's channels through libc.
  - The process row also pays TheTaaJ's IBPB at each switch between programs (Mitigations, below). Linux's is conditional.
  - The floor is the system call itself: getpid is 129 ns against 40 ns (3.2 times), and sched_yield alone 242 against 121 ns.
- **Files.** With fsync on both, creating a small file costs about the same (471 against 408 us). Everything else on files is 17 to 300 times slower, because of how TaajFS works:
  - every write is a durable commit of its own (Finding 1), and so is every unlink and every create;
  - so an append costs TheTaaJ about 290 us and Linux 1-3 us, but the fsync after them costs Linux about 2.1-2.3 ms (its writeback of 3-5 MiB and the journal's commit) and TheTaaJ 26-31 us (nothing is left to commit). Writes and fsync together, 4 MiB in 4 KiB appends is about 297 ms against 3.2 ms (92 times); 3 MiB in 12 KiB appends 74 against 3.0 ms (25 times); 5 MiB in 20 KiB appends 84 against 2.9 ms (29 times);
  - every lookup is a message to the file service: stat is 22 us, about one IPC round trip; open, read and close are 73 us, about four;
  - Linux answers all of these from its page cache and dentry cache.
- **Program start.** posix_spawn is 1.78 ms against 0.39 ms, 4.6 times Linux's.
- **Network.** Through the same user-mode network: 1.8 times slower out, 3.2 times slower in. A round trip costs the same (98 against 102 us), and so does its 99th centile: slirp's. A connect is 1.2 times.
- **Desktop.** One composition of the 1024x768 screen takes 4.5 ms. A window is dragged at 353 frames/s. The display spends 24 us of CPU per pointer move (13.5-29.1 us; the run before had 16 us).
- **The host.** Only other QEMUs were waited for. Other lanes' builds may have run. Three earlier full runs the same day put most rows within 20% of these, and a few within 50% (Linux's small_create, pipes and spawn, TheTaaJ's boot and pointer move). Treat differences under about a half as noise; the factors that matter here are 2 to 300.

## Bugs

No bug in TheTaaJ that this step can prove. Three findings are for their owners. None is fixed here: this step changes no OS code.

### Finding 1 (files): each write() is a durable commit of its own

- **Evidence.**
  - Each of 4 KiB, 12 KiB and 20 KiB appends to a new file costs 290, 289 and 326 us, the fsync not counted. A whole durable small create (open, write, fsync, close) costs 471 us.
  - The fsync after the appends costs 26-31 us: there is nothing left to commit. Linux's costs 2.1-2.3 ms.
  - fsync adds almost nothing to a create: 443 us without it against 471 us with it.
  - 64 KiB writes to the 64 MiB file cost 1374 us each (47.7 MB/s), and 1 MiB writes cost 3350 us each (313 MB/s).
- **How libc splits a write (read in the code, then measured).** libc's `write()` (libc/src/descriptors.rs) calls `File::write_at` (user/src/files.rs) once.
  - Up to one message's room (`protocol::write_max`: 16 KiB less the header) it is one WRITE with the bytes in it.
  - Above that, `write_through_memory` puts the bytes in one memory object: copied in up to `MEMORY_COPY_MAX` (128 KiB), mapped above it. It then sends one WRITE_FROM for each 1 MiB (`WRITE_FROM_MAX`), up to 8 in flight at once.
  - So a 4, 12, 20 or 64 KiB write, and a 1 MiB write, are each **one request**. libc does not split them, and it waits for the answer.
  - The two paths cost nearly the same: 289 us at 12 KiB (in the message) against 326 us at 20 KiB (memory object).
- **Verified cause.** The file service commits the requests it finds waiting together as one group (J71, `Store::hold` and `commit_held`, fileserver/src/lib.rs). libc sends one request a write and waits for its answer, so each write is a group of one: one commit, about 290 us. That is why a create without fsync costs what one with it costs, and why each write in a program that writes in pieces costs about 290 us whatever its size.
- **Not explained by the split.** A 64 KiB write to the growing 64 MiB file costs 1374 us, about 4 times a 20 KiB write to a 5 MiB file. Bytes alone do not explain it: a 1 MiB write costs only 2.4 times as much as a 64 KiB one. The three sizes fit a commit that grows with the size of the file it is written to (about 280 us + 2 us a KiB written + 30 us a MiB already in the file), but that is a fit to three points, not a measurement. The next step is 4 KiB appends to a 64 MiB file.
- **Asked.** This is a design question for the files lane, not a bug fix: either libc coalesces a file's writes until fsync, close or a size, or TaajFS gets a "durable at fsync" mode for C programs. Also, why a commit's cost grows with the file, if it does.

### Finding 2 (kernel): the system call floor is 3.2 times Linux's

- **Evidence.** getpid 129 ns against 40 ns, and sched_yield alone 242 against 121 ns, on the same CPU model (`-cpu host`) and nested KVM. TheTaaJ's kernel says `verw` is not needed on this CPU, so the return path does not empty buffers.
- **Not taken apart here.** Profiling the system call path (the trace point, the register save, mitigations with `-cpu host`) would say where the 100 ns go. Every IPC row pays it several times.

### Finding 3 (memory): first touches are about twice as fast as fault-cost-1 measured

1.16 us here against 2.7 us there (2026-12-25, `memuser touch`). It may be a change since then, or the 1 MiB mappings. It is not a regression, but the owner of fault-cost-1's numbers may want to know.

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

The second review, of the rerun (7bd9cc343), found no wrong numbers either, but asked for these, done in the branch's fourth commit:

13. **Linux's append rows were mostly its fsync.** The clock ran from the first write to the end of the fsync and was divided by the write count, so Linux's 3-11 us a write was mostly its 2 ms fsync spread over 256 or 1024 writes. Fixed: the clock stops before the fsync, and each fsync is a row of its own on both systems. The labels now give each file's size (4, 3 and 5 MiB).
14. **The watch thread could hang or die unseen.** Fixed: pgrep has a 5 s timeout, a failed look counts as an overlap (the step is done again), and a watch thread that does not end within 10 s counts as one too.
15. **The typing subtraction's bias, and the cut line's corner, unsaid.** Both are now said (Design).
16. **A factor for a byte count.** The COM1 row has none now.

## What is not apples to apples

- **Every TaajFS request is durable.** A C program's `write()` is one request to the file service, and the file service commits it before it answers (Finding 1). So on TheTaaJ a create without fsync costs what one with fsync costs, and a big file written 64 KiB at a time pays a commit every 64 KiB. ext4 keeps writes in the page cache until fsync. The row to compare is `small_create` (fsync on both). The append rows time the writes alone, and each fsync after them is a row of its own: Linux pays at the fsync what TheTaaJ pays at each write. `small_create_nosync` and `big_write` against `big_write_1m` show the cost of the policy.
- **Caches.** Linux's page cache holds the 64 MiB file after it is written, so `big_read` there is a memory copy. TheTaaJ's reads cross to the file service and its block cache. `big_read_cold` is Linux from the disk. TheTaaJ has no way to drop its cache.
- **A microkernel.** Files, pipes, sockets and program starts on TheTaaJ are messages to services (fs, net, init, imaged). Each row includes that IPC: it is the design under test.
- **Program start.** Linux's posix_spawn is clone(CLONE_VFORK) and execve of a file in the page cache. TheTaaJ's asks init, which asks imaged, after the signed package's check.
- **The network.** QEMU's user-mode network and the host's Python server are the same for both and cap both. The TCP stacks are each system's own. Both set TCP_NODELAY.
- **Boots.** Linux's boot includes the live ISO's OpenRC services and the login. TheTaaJ's includes its desktop. Each is booted as it ships, to a prompt.
  - Both write their boot's log to COM1, an emulated 8250 that costs a VM exit a byte: Linux 5.8 KB (OpenRC's lines; the kernel's own are `quiet`), TheTaaJ 17.5 KB (its kernel's lines before logd moves to the virtio console).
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

The results land in `bench/results/DATE.md` and `.json`. The checks are that every run printed all of its values (28 on TheTaaJ with the display's three, 29 on Linux with its cold read), that no `taajbench: FAILED` line came, and that the results file has no warning.
