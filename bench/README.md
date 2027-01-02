# bench: TheTaaJ against Linux on one QEMU machine

A reproducible comparison of TheTaaJ with a current Linux distribution,
Alpine Linux's virt ISO, booted the same way on the same virtual machine.
The same C program runs the measurements on both.

```
make bench64                                  # build, boot both, write bench/results/DATE.md
make bench64 PERF_LOCK=/path/to/perf.lock     # hold the host's perf lock for the timed part
make bench64 BENCH_ARGS="--no-wait"           # a trial on a busy host (marked noisy)
make bench64 BENCH_ARGS="--what switch"       # only the pipe, yield and getpid rows (or mem)
BOOTS=5 RUNS=5 make bench64                   # how many are counted (the defaults)
```

## What is in here

| File | What it is |
|---|---|
| `taajbench.c` | The in-guest program. One C source, built static for both systems (TheTaaJ: its clang target and libc; Linux: `gcc -static`). Prints `taajbench: NAME VALUE UNIT`. |
| `taajbench.manifest` | Its manifest on TheTaaJ: files, programs (`init`), the network, `/system`. |
| `hostserver.py` | The host's side of the network measurements: sink, source, echo, connect. |
| `make-disks.sh` | The two 512 MiB disks: TaajFS with taajbench as a signed package, and ext4 with taajbench in `/bin`. |
| `get-linux.sh` | Downloads Alpine's virt ISO once into `build/bench-linux/iso` and checks its pinned SHA-256. |
| `run.py` | Boots one system, times the boots, types `taajbench all` into its shell, and writes JSON. |
| `run.sh` | Runs everything (Linux, TheTaaJ, TheTaaJ's default image), then `report.py`. |
| `report.py` | The JSON results as `results/DATE.md` and `results/DATE.json`. |

## The machine

`run.py`'s `machine_args` gives both systems the same command line. Only the CD and the disk's contents differ:

```
qemu-system-x86_64 -accel kvm -cpu host -m 2G -smp 2 -display none -no-reboot
  -vga std -global VGA.xres=1024 -global VGA.yres=768
  -cdrom SYSTEM.iso -boot d
  -drive file=disk.img,format=raw,if=none,cache=unsafe,id=disk0 -device virtio-blk-pci,drive=disk0
  -netdev user,id=n0 -device virtio-net-pci,netdev=n0
  -chardev socket,id=com1,... -serial chardev:com1
  -chardev file,id=vcon,... -device virtio-serial-pci,id=vserial -device virtconsole,chardev=vcon,...
  -qmp unix:...
```

- If `/dev/kvm` cannot be opened, both systems use TCG with `-cpu max`.
- Both boot from their own ISO with their own BIOS loader. TheTaaJ uses stage1/stage2. Linux uses syslinux, whose `boot:` prompt is typed `virt console=ttyS0,115200` over COM1, so the kernel's console is the serial line. Nothing else on the command line changes.
- `cache=unsafe` on both: a guest's flush is not turned into an fsync on the host. That is what TheTaaJ's own tests use (`qemu-boot.sh`), and the host's disk would otherwise be measured instead.
- TheTaaJ is driven through its keyboard (QMP `input-send-event`), because its shell is the desktop's terminal. Linux is driven through root's login shell on COM1.
- The disk is copied (`cp --sparse=always`) and fsynced on the host before each boot, so the copy's writeback is over before the clock starts.

## How it measures

- **Boots.** 1 + BOOTS boots of each system. The first is not counted, because it warms the host's cache of the image. A boot is timed from QEMU's start to the shell's prompt, read from the serial line as it arrives (within a few ms).
  - TheTaaJ's prompt is `[shell] ready`, and its desktop is `[display] painted`.
  - Linux's prompt is root's `:~#` after the login. The harness's own time at syslinux's prompt and the login (from each prompt's arrival to its last key sent, about 20-50 ms) is taken out of Linux's marks and shown as `typed`. This can favour Linux by up to that time, as OpenRC's work may finish during the wait.
  - Every byte from COM1 and the virtio console is stamped as it is read. The two are merged a whole line at a time (a line cut short, such as a prompt, after 20 ms of quiet), keeping each line's arrival time. If the other console writes a line before such a cut line ends, its end comes after that line: the cut is kept, not mended. The harness looks only for prompts in cut lines, each by text before any cut.
  - TheTaaJ is booted twice over: with the boot for use (`selftest=quick`, as `make boot-timeline`'s quick ISO) and with the default image, which runs every kernel self-test at boot.
- **Benchmarks.** One boot, then `taajbench all` 1 + RUNS times. The first run is not counted, because it pays the VM's first touch of its memory. taajbench keeps its result lines and prints them all at the end, so drawing them (TheTaaJ's terminal and display) overlaps no measurement. Each table cell is the median of RUNS runs, with the lowest and highest in brackets and n, the values counted; the results file warns of any n under 5 and lists every `FAILED` line.
- **Quiet host.** Before every timed boot and run, `run.py` waits until no other QEMU runs on the host. A thread then polls for one every 0.2 s through the whole step, and a step another QEMU overlapped is done again. `run.sh` holds `PERF_LOCK` (flock) for the whole run when it is given.

## The measurements (taajbench.c)

| Name | What |
|---|---|
| small_create | 500 files of 4 KiB: open(O_CREAT\|O_TRUNC), write, fsync, close |
| small_create_nosync | the same without fsync |
| small_stat | stat of each, in a mixed order |
| small_read | open, read 4 KiB, close |
| small_reopen | the same, of one file again and again, 500 times |
| small_unlink | unlink of each |
| big_write, big_write_1m | 64 MiB in 64 KiB (or 1 MiB) writes, then fsync |
| append_4k | 4 MiB in 4 KiB writes to a new file: microseconds a write, the writes alone (the clock stops before the fsync) |
| append_12k, append_20k | 256 writes of 12 KiB (3 MiB), of 20 KiB (5 MiB), the same way: on TheTaaJ, either side of a one-message write |
| append_4k_fsync, append_12k_fsync, append_20k_fsync | the fsync after each of those, on its own: microseconds |
| big_read | the file read back in 64 KiB reads, as the system cached it |
| big_read_cold | Linux only: the same after `drop_caches` |
| spawn | posix_spawnp of `taajbench exit`, and waitpid |
| mem_touch | 256 mappings of 1 MiB, anonymous, one byte written in each 4 KiB page: a 4 KiB first-touch fault each (Linux: MADV_NOHUGEPAGE) |
| mem_touch_big | one 256 MiB mapping touched the same way, big pages allowed (Linux: MADV_HUGEPAGE), per 4 KiB page |
| mem_touch_read | mem_touch read instead of written: what a read of untouched memory costs (Linux maps its zero page) |
| mem_file_first_touch | mem_file_touch's first mapping: on TheTaaJ each page asked of the file service and supplied (read-ahead of 32 pages, in one call), on Linux the page cache's pages mapped |
| mem_file_touch | a 16 MiB file, written, fsynced and read whole once, mapped private read-only: one byte read in each 4 KiB page, the second of two mappings (fault-around maps a fault's neighbours on Linux) |
| mmap_munmap | mmap and munmap of 1 MiB anonymous, never touched |
| mmap_munmap_many | the same while 2000 other mappings of a page each are there, read-only and writable in turn (Linux merges neighbours alike): what finding room and keeping the record cost with many |
| munmap_touched, mprotect_touched | munmap, and mprotect to read-only and back, of 1 MiB all touched, while a second thread spins on the other CPU in the same process: each change must reach its TLB (a shootdown) |
| malloc_small, malloc_small_2t | malloc(64) and free in a loop, one thread, then two threads at once: ns a pair |
| malloc_mixed | 2000 blocks of 16-1024 bytes made, then freed in another order, over and over: ns a block |
| memcpy_4k, memcpy_big, memset_big | memcpy of 4 KiB in the cache, memcpy and memset of 16 MiB: GB/s |
| strlen_4k | strlen of a 4095-byte string in the cache |
| pipe_proc, pipe_thread | a byte back and forth through two pipes, between two processes or two threads: one round trip |
| pipe_twowrite | pipe_thread with two 1-byte writes before each read, each echoed: one round trip of the two |
| pipe_compute | 4 KiB chunks through a pipe whose writer and reader each compute 50 us a chunk: us a chunk, 50 if they run at once, 100 if they take turns |
| pipe_latency, pipe_latency_slow | a writer that computes 200 us (5 ms) before each stamped 4 KiB write, a reader that waits for each: us from the write to the read's return |
| yield, yield_2threads | sched_yield in a loop, alone and with a second thread yielding |
| getpid | getpid in a loop: the library's answer (TheTaaJ's libc keeps the number after the first ask, as glibc did before 2.25; Alpine's musl asks the kernel each time) |
| getpid_syscall | the same as the system call itself, never a library's copy (Linux: `syscall(SYS_getpid)`; TheTaaJ: PROCESS_ID by the `syscall` instruction): the floor of every call |
| clock_gettime | clock_gettime(CLOCK_MONOTONIC) in a loop |
| tcp_out, tcp_in | 64 MiB guest to host and host to guest, on the user-mode network |
| tcp_rtt | 64 bytes to the host's echo and back: median and 99th centile |

`taajbench loop WHAT DIR SECONDS` (fs-pages-1) is not part of the table. It repeats one file operation for SECONDS, so a profiler can watch it: append (4 KiB writes, the file cut back every 4 MiB), create (create, write, close, unlink), stat, read (open, read, close) or unlink (create, close, unlink). It prints the count and the microseconds each.
| tcp_connect | connect, a one-byte answer, close |
| compose, drag_fps, pointer_move | TheTaaJ only: the display's own `display bench` (K114) |

## What is not apples to apples

- **Durability.** TaajFS makes every request durable before it answers. Requests waiting together share one commit (J71's group commits), but libc sends each `write()` as one request (inline up to one message, about 16 KiB; above that one WRITE_FROM from a memory object for each 1 MiB) and waits for its answer, so each write is a group of one and pays a commit of its own. A create without fsync therefore costs the same as one with it. Linux's ext4 keeps writes in its page cache until fsync. Compare `small_create` (fsync on both), and read `small_create_nosync` and `big_write` against `big_write_1m`.
- **Caches.** Linux's page cache holds the whole 64 MiB file after writing it, so `big_read` there is a memory copy. TheTaaJ's file service keeps a block cache, and its reads cross the IPC to the file service. `big_read_cold` (Linux only) is the read from the virtio disk. TheTaaJ has no "drop caches".
- **Microkernel.** On TheTaaJ, files, pipes, the network and program starts are messages to services (file service, network service, init, imaged), not calls into one kernel. Every such row includes that IPC. That is the design under test, not something to subtract.
- **Program start.** Linux's posix_spawn is clone(CLONE_VFORK) and execve of a binary in the page cache. TheTaaJ's goes through init and imaged, with the signed-package check of `/system/bin/taajbench`.
- **Network.** QEMU's user-mode network (slirp) is the same on both and caps both. The host's server is a Python program. Each guest's TCP stack is its own (TheTaaJ's net service, Linux's kernel). Both set TCP_NODELAY on their connections, and so does the host's server. TheTaaJ's TCP never holds writes back anyway (its netinet/tcp.h).
- **Linux's boot** includes OpenRC's services from the live ISO (modloop, hardware scan, syslog) and the login. TheTaaJ's includes starting its desktop. Each is the system as it ships, booted to a prompt.
- **Consoles at boot.** Both write their boot's log to COM1, an emulated 8250 that costs a VM exit a byte: Linux its OpenRC lines (the kernel's own are `quiet`), TheTaaJ its kernel's early lines before logd moves to the virtio console. The results give each boot's COM1 bytes.
- **Mitigations.** Each kernel runs its defaults; the results list what each said. TheTaaJ (K110) sets enhanced IBRS where the CPU has it, does an IBPB at every switch from one program to another, and `verw` on every return to a program unless the CPU says MDS_NO; it has no retpolines. Linux applies its own defaults (`/sys/devices/system/cpu/vulnerabilities`), which by default do an IBPB only for tasks that ask for it. An IBPB at each switch costs TheTaaJ's pipe ping-pong between processes, and nothing between threads.
- **Huge pages.** TheTaaJ fills an empty 2 MiB window of a reservation with one big page at its first fault (K91), so one large mapping is mostly big pages. `mem_touch` uses 1 MiB mappings, which hold no whole window, so it gets 4 KiB faults on both (Linux: MADV_NOHUGEPAGE). `mem_touch_big` allows big pages on both (Linux: MADV_HUGEPAGE). Whether Linux has THP on is printed in the results (`thp`).
- **Desktop.** Alpine's virt image has no desktop, and a framebuffer blit is not the work TheTaaJ's display does (composition of windows), so desktop drawing has no Linux figure.
- **The host.** Only other QEMUs are waited for. Other work's builds may still load the host, so differences under about a third are noise on a shared machine. On a nested host, `mem_touch_big` is decided by the host's own first touch of guest memory and varies tenfold between runs.
- **Nested virtualization.** On a WSL host, KVM itself runs under Hyper-V: VM exits and EPT faults cost several times what they do on bare metal. Both systems pay that, but a design that takes more exits (more IPC, more faults) pays more of it.

## Results

`results/DATE.md` holds each run's table, the machine, and both QEMU command lines. `results/DATE.json` holds every value.
