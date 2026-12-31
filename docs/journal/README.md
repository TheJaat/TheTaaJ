# TheTaaJ Journal

The story of building TheTaaJ, one step at a time: what each step is, why it was needed, how it works, what went wrong on the way, and how to test it. Each entry ends with a **testing note** — the exact things to type, and what should appear.

Since entry 027 the Rust kernel and `abi` live in the kernel repository: where an older entry says `kernel64/…` or `abi/…`, the path is now `kernel/kernel64/…` or `kernel/abi/…`.

Entries are numbered in the order the work happened. Entries 002–015 were written after the work, from the code and the commit history; each is listed with the commit that holds the work.

| # | Entry | Status | Commit |
|---|---|---|---|
| 001 | [Where it is, where it's going — vision and architecture](001-vision-and-architecture.md) | written | `0ccd11e` |
| 002 | [The 64-bit Rust kernel, booted by the same bootloader](002-the-64-bit-rust-kernel.md) | written | `e1b9aae` |
| 003 | [Own GDT, TSS and IDT; exception handlers](003-gdt-tss-idt-and-exceptions.md) | written | `379ce73` |
| 004 | [Page tables, the frame allocator and the heap — tested in three layers](004-memory-page-tables-frames-heap.md) | written | `eb2e6e3` |
| 005 | [Booting via UEFI too, and boot tests that stop when the kernel is done](005-uefi-boot-and-boot-tests.md) | written | `d8f978b`, `633fa10` |
| 006 | [Interrupts: ACPI, the APIC timer, the I/O APIC and the keyboard](006-interrupts.md) | written | `ab7e2cd` |
| 007 | [Threads: context switch, preemptive round-robin, wait queues](007-threads.md) | written | `531371a` |
| 008 | [User mode: ring 3 processes, system calls, ELF loading](008-user-mode.md) | written | `ed9f9c5` |
| 009 | [IPC: capabilities, handle tables and channels](009-ipc-capabilities-and-channels.md) | written | `7546291` |
| 010 | [The keyboard driver moves to user mode; init, a supervisor that restarts crashed services](010-user-mode-keyboard-driver-and-init.md) | written | `f5a92b1`, `598114a` |
| 011 | [Memory objects, and a text console drawn in ring 3](011-memory-objects-and-a-ring-3-console.md) | written | `004600a`, `3490095` |
| 012 | [A shell with commands](012-a-shell-with-commands.md) | written | `5e971db` |
| 013 | [A heap for user programs, and a file service in memory](013-a-user-heap-and-a-file-service.md) | written | `779ff6d` |
| 014 | [The disk: PCI, MSI-X, DMA memory and a virtio block driver in user space](014-the-disk.md) | written | `f0d7718` |
| 015 | [Files on the disk (TaajFS in the file service), and programs loaded from it](015-files-on-the-disk-and-programs-from-it.md) | written | `9d1702b`, `3fc4bf1` |
| 016 | [Programs that take arguments and use files](016-programs-with-arguments-and-files.md) | written | `ca4ac6d`, `ceb5780` |
| 017 | [Kill: ending a program from outside](017-kill.md) | written | `5755c9e` |
| 018 | [A faster disk: shared memory and a block cache](018-a-faster-disk.md) | written | `f11bbb2` |
| 019 | [Faster text: a display that draws only what changed](019-faster-text.md) | written | `fb49716` |
| 020 | [The console fills the screen](020-the-console-fills-the-screen.md) | written | `d6beacd` |
| 021 | [What a program is given, and a client that does not wait forever](021-what-a-program-is-given.md) | written | `9039a12` |
| 022 | [Read-only files, a service stalled on purpose, and a kernel too big to boot](022-read-only-files-a-stalled-service-and-a-kernel-too-big-to-boot.md) | written | `4fe68a7` |
| 023 | [A watchdog: replacing a service that has stopped answering](023-a-watchdog.md) | written | `d4ff7ed` |
| 024 | [Every service watched: pings for the display and the keyboard driver, and four hangs on purpose](024-every-service-watched.md) | written | `6dc5831` |
| 025 | [Last words: the kernel says why it stopped, and a screen that survives its display](025-last-words.md) | written | `5d8c055` |
| 026 | [Directories: a tree of names, changed without ever writing over anything](026-directories.md) | written | `34c5aca` |
| 027 | [The kernel goes home: three repositories, each with its own work](027-the-kernel-goes-home.md) | written | `9a9a52c` |
| 028 | [The current directory: a place to stand that the file service never hears about](028-the-current-directory.md) | written | `09caaef` (TheKernel `73b2ab2`) |
| 029 | [Moving and copying: one is a single commit, the other cannot be](029-moving-and-copying.md) | written | `bdb77dc` (TheKernel `4a18915`) |
| 030 | [Quoting: who decides where one argument ends](030-quoting.md) | written | `6a1d21d` (TheKernel `9ec61a9`) |
| 031 | [Standard output, standard input, and redirection: a program that does not know where its words go](031-standard-output-input-and-redirection.md) | written | `7bb1162` (TheKernel `4330b55`) |
| 032 | [Pipes: two programs, one channel, and a shell that lets go](032-pipes.md) | written | `7a2e05d` (TheKernel `36b4ffd`) |
| 033 | [Background jobs: everything the shell runs is a job, and one loop looks after them all](033-background-jobs.md) | written | `f79925e` (TheKernel `41dd0ba`) |
| 034 | [The service registry: asking for a service by name, on a channel that decides what names exist](034-the-service-registry.md) | written | `2206f6b` (TheKernel `8e3ff1c`) |
| 035 | [Namespaces for programs: `ls` asks for "files", and the shell decides what that means](035-namespaces-for-programs.md) | written | `3b02b2f` (TheKernel `fab4327`) |
| 036 | [The first C program: what has to exist before `main`](036-the-first-c-program.md) | written | `fc11db8` (TheKernel `055c353`) |
| 037 | [Standard error: a second way out](037-standard-error.md) | written | `e85dc51` (TheKernel `2142a4a`) |
| 038 | [Memory and strings: `malloc`, `free`, and the sixteen bytes in front](038-memory-and-strings.md) | written | `a78fa19` |
| 039 | [`printf`: the first C in the C library](039-printf.md) | written | `78c7404` (TheKernel `ca699d7`) |
| 040 | [File descriptors: where an open file lives when nobody keeps it](040-file-descriptors.md) | written | `5c5c43c` (TheKernel `895dc42`) |
| 041 | [Streams: a buffer in front of a descriptor](041-stdio-on-files.md) | written | `69d763e` (TheKernel `8145921`) |
| 042 | [A real C program, and the recipe](042-a-real-c-program.md) | written | `ef1220a` (TheKernel `b1ac017`) |
| 043 | [The keyboard as standard input: whose key is it?](043-the-keyboard-as-standard-input.md) | written | `a848c27` (TheKernel `47b346d`) |
| 044 | [Waking the other CPUs](044-waking-the-other-cpus.md) | written | `7a9b600` (TheKernel `a0f67aa`) |
| 045 | [Each CPU finds itself: GS and `swapgs`](045-each-cpu-finds-itself.md) | written | `17ea055` (TheKernel `c11bcb3`) |
| 046 | [Threads on every CPU: one queue, four rules, and stopping together](046-threads-on-every-cpu.md) | written | `f1260f6` (TheKernel `b75611a`) |
| 047 | [One CPU taps another on the shoulder: the reschedule interrupt](047-one-cpu-taps-another.md) | written | `38db795` (TheKernel `5235c30`) |
| 048 | [The kernel outgrows its megabyte: moving the loader's wall, and a kernel too big on purpose](048-the-kernel-outgrows-its-megabyte.md) | written | `aa75f2e` (TheKernel `a337b13`, TheBootloader `22eb961`) |
| 049 | [The milestone: a C program on four CPUs](049-the-milestone.md) | written | `718088e` (TheKernel `e9db648`) |
| 050 | [First words on AArch64: the start of Era 3](050-first-words-on-aarch64.md) | written | `f573e40` (TheKernel `aba03fc`) |
| 051 | [The device tree: a machine describes itself](051-the-device-tree.md) | written | `d2dc665` (TheKernel `90aac86`) |
| 052 | [Page tables in two dialects: one implementation for x86_64 and AArch64](052-page-tables-in-two-dialects.md) | written | `1165c82` (TheKernel `0f16d00`) |
| 053 | [One memory manager, two CPUs: frames, tables and a heap on AArch64](053-one-memory-manager-two-cpus.md) | written | `33ee694` (TheKernel `c642b04`) |
| 054 | [Interrupts and a tick on AArch64: the GIC and the CPU's timer](054-interrupts-and-a-tick-on-aarch64.md) | written | `4702c2b` (TheKernel `21fbb23`) |
| 055 | [Threads on AArch64: a context switch, and a stack that has run out](055-threads-on-aarch64.md) | written | `973e354` (TheKernel `b754d65`) |
| 056 | [Programs on AArch64: `eret`, `svc`, and a second root register](056-programs-on-aarch64.md) | written | `ddb9940` (TheKernel `3fd6ee7`) |
| 057 | [C on AArch64: a library with nothing to port, and what `char` means](057-c-on-aarch64.md) | written | `1f254e3` (TheKernel `897b1ac`) |
| 058 | [Devices without a bus: thirty-two places, and what each says about itself](058-devices-without-a-bus.md) | written | `fd4ec19` (TheKernel `ae1d7a6`) |
| 059 | [One driver, two machines: a disk handed to a program on AArch64, and an interrupt that is a wire](059-one-driver-two-machines.md) | written | `f0b13cd` (TheKernel `a8ea35b`) |
| 060 | [The same system on the other CPU: a serial port for a keyboard and a screen, the PC's session typed at it, and a terminal that froze when a program computed](060-the-same-system-on-the-other-cpu.md) | written | `fb5255d` (TheKernel `81529a7`) |
| 061 | [Every CPU, and a loader of my own: the other CPUs started through the firmware (PSCI) and running threads, a log merged by line because four CPUs tore the terminal's lines apart, and a UEFI loader for AArch64](061-every-cpu-and-a-loader-of-my-own.md) | written | `610765b` (TheKernel `a978488`, TheBootloader `bf7e473`) |
| 062 | [A network card: a driver for the virtio card on both machines, Ethernet frames between programs in one or two messages, who waits for whom, and a test with a second computer - a program on the host - on the other end of the cable](062-a-network-card.md) | written | `6b341d7` (TheKernel `7997f4d`) |
| 063 | [On the network: the protocols (Ethernet, ARP, IPv4, ICMP, UDP) as a crate with no machine in it, a network service that gives programs ping and UDP ports, the card shared by frame type, and tests against a router made by hand and QEMU's own network](063-on-the-network.md) | written | `62c30a2` (TheKernel `04a41ab`) |
| 064 | [Connections: TCP as a connection with no machine in it, tested over a simulated network that loses, doubles and delays; each connection a channel to its program, with the program's speed carried back as TCP's window; and the Berkeley socket calls for C](064-connections.md) | written | `6c756e4` (TheKernel `b92f307`) |
| 065 | [A page from TheTaaJ: a web server on the disk, with the HTTP parser as a module of the `net` crate with no machine in it; it is given the network and the files to read only, and serves a page that `curl` and a browser on the host fetch](065-a-page-from-taaj.md) | written | `9b98da9` (TheKernel `205957c`) |
| 066 | [A screen and a pointer: a screen for AArch64 through QEMU's firmware configuration device, a driver for virtio keyboards, mice and tablets, the PC's PS/2 mouse, and a drawing crate with no machine in it; the display draws the arrow and says where each click lands](066-a-screen-and-a-pointer.md) | written | `5a1b808` (TheKernel `f9504ab`) |
| 067 | [Windows: the display becomes a window server - programs' windows in shared memory, composed through a back buffer, clicks and keys routed by a window manager with no machine in it (the `gui` crate, with a small toolkit); the console becomes the terminal window, and `counter` is the first program with a window](067-windows.md) | written | `671a897` (TheKernel `a9bda0f`) |
| 068 | [A text editor: `edit FILE` in a window of its own - type, delete, move, scroll a page at a time, click to place the cursor, save with Ctrl+S, and a warning before unsaved changes are dropped; the editing in `gui::text`, tested on the host, and a boot test that reads the saved files back off the disk](068-text-editor.md) | written | `5ed6a68` (TheKernel `8f315b1`) |
| 069 | [A C compiler on TheTaaJ: TCC runs there and compiles, links and runs C programs, its output byte for byte the cross compiler's; underneath, each thread's floating-point registers saved on every switch, the C library grown to what a compiler needs (strtod, setjmp, the calendar, realpath, exact `%f %e %g`), and libc.a cut from 12.9 MB to 208 KB](069-tcc.md) | written | `c081890` (TheKernel `16fe1e3`) |
| 070 | [TheTaaJ builds its C library and C programs: `source FILE` runs a script in the shell and stops at the first failing line; `/src/build` compiles the C half of the C library with tcc, joins it to the Rust half shipped as `libc-rust.o`, and builds all 11 C programs, 28 files byte for byte the cross compiler's; a program typed into `edit` is compiled and run there](070-building-on-taaj.md) | written | `8988a39` (TheKernel `3b4f1a2`) |
| 071 | [TCC builds itself on TheTaaJ: tcc compiles tcc.c into tcc2, tcc2 compiles it into tcc3, and the two are the same file, byte for byte, and the cross compiler's; tcc3 rebuilds TCC's library exactly as shipped](071-tcc-builds-itself.md) | written | `0ad4006` (TheKernel `8d0f1c8`) |
| 072 | [C++ on TheTaaJ: LLVM's libunwind, libc++abi and libc++ (18.1.3) in `ports/llvm`, cross-compiled into one libc++.a; exceptions, run-time types, global constructors and destructors, iostream, `<format>` and `<regex>` work on both machines; the C library gains math.h, sscanf, locale.h, strftime, aligned_alloc and atexit](072-cxx-on-taaj.md) | written | `b2be784` (TheKernel `e312e91`; import `61c5905`) |
| 073 | [LLVM on TheTaaJ: LLVM 18.1.3 in `ports/llvm/llvm`, built by `tools/build-llvm.py`; `llvm-tblgen` writes the value types and every target's intrinsics byte for byte as the host's, on both machines; the C library gains stat, directories, a one-thread pthread, emulated thread_local, signals, mmap and size-classed malloc](073-llvm-on-taaj.md) | written | `013f201` (TheKernel `4639bfa`; import `a28d8ed`, patches `3b0b782`) |
| 074 | [LLVM code generation on TheTaaJ: `llc` and `llvm-mc` on both machines, byte for byte as the host's LLVM 18.1.3; programs up to 128 MiB loaded from their memory object with their own stack; TaajFS version 3 (files to 256 MiB); READ_INTO; musl's libm](074-llvm-code-generation.md) | written | `dd3e2f4` (TheKernel `6c5cfb5`; import `0cb7d68`) |
| 075 | [Clang on TheTaaJ: `clang -c` compiles TheTaaJ's eleven C programs on both machines, byte for byte as the host's clang 18.1.3; a program is told its name and its file (`argv[0]`, `__taaj_executable`), and clang finds its headers from it](075-clang-on-taaj.md) | written | `f89b919` (TheKernel `24a02e6`; import `dbbc93e`, patches `de465b5`) |
| 076 | [lld on TheTaaJ: `ld.lld` links the objects clang wrote there into TheTaaJ's eleven C programs, byte for byte the build's own, on both machines, and one runs; build-llvm.py rebuilds when a command changes; a boot slot for QEMU's disk thread](076-lld-on-taaj.md) | written | `df22bb5` (TheKernel `7c10f51`; import `9724df0`, patches `63c70ad`) |
| 077 | [A program starts a program: `posix_spawn` and `waitpid` through init, with a reply channel of the asker's own and handles a child can be given copies of; `with programs`; clang starts ld.lld itself, so `clang x.c -o x` makes the build's chello byte for byte on both machines](077-a-program-starts-a-program.md) | written | `5e5d795` (TheKernel `3e5d3a5`; patch `e679dbc`) |
| 078 | [make on TheTaaJ: TaajFS change stamps (version 4, the commit's generation), `system` without a shell, getopt, an environment and glob in the C library, and pdpmake, which builds with tcc and then only what each change put out of date, on both machines](078-make-on-taaj.md) | written | `b58cd40` (TheKernel `d79aa54`; port `9042f66`, patch `b70ca44`) |
| 079 | [Pipes and redirections: `pipe`, posix_spawn's file actions, the file service's streams into and out of files, an environment for a started program, and `system` and `popen` running pipelines with `<`, `>`, `\|` and `2>&1`, which make's recipes use, on both machines](079-pipes-and-redirections.md) | written | `0d5f7fa` (TheKernel `43b80e0`) |
| 080 | [Fast tests: TaajFS keeps its free map up to date instead of walking the whole disk at every write, the file service reads files in runs of 128 KiB, and the long parts of `make test64` start first and run side by side - over an hour down to a quarter of one](080-fast-tests.md) | written | `125c3b6` (TheKernel `a3323eb`) |
| 081 | [A small shell: `sh -c`, with lists, variables, `$(...)`, quoting, wildcards and the builtins a recipe uses, so that `system`, `popen` and make run commands as POSIX says](081-a-small-shell.md) | written | `1ed43ab` (TheKernel `2c68306`) |
| 082 | [Control flow in sh: `if`, `while`, `until`, `for`, `case`, `{ }`, `( )`, functions, `${X%.c}` and `$((...))`, a compound command in a pipeline or redirected run by a copy of sh](082-control-flow-in-sh.md) | written | `aed6f3d` (TheKernel `b2eccff`) |
| 083 | [The C library by make: TheTaaJ's C library and its 12 C programs, `sh` among them, built by make on TheTaaJ with tcc, again only what a change puts out of date, byte for byte what the host's tcc writes](083-the-c-library-by-make.md) | written | `ef5c184` (TheKernel `b421b9e`) |
| 084 | [SATA disks: the kernel hands on any AHCI controller with memory registers and an MSI interrupt, a new `ahci` driver serves its first disk with the same protocol as `blk`, on a PC's added controller and a q35's own](084-sata-disks.md) | written | `9b47e24` (TheKernel `cb01e7d`) |
| 085 | [NVMe disks: the kernel hands on any NVMe controller, its BAR cut short of the MSI-X table, and a new `nvme` driver sets up its queues and serves its first namespace with the same protocol as `blk` and `ahci`, on a PC and on a q35 with a 16 KiB transfer limit](085-nvme-disks.md) | written | `1c9cd98` (TheKernel `17c2015`) |
| 086 | [Power-off and reboot: the kernel hands the FADT's ports and the DSDT (read-only) to a new `power` program, which reads `\_S5` from the AML in user space; init stops the services in order first; PSCI on AArch64; and fs no longer waits for ever on a disk driver init gave up on](086-poweroff-and-reboot.md) | written | `16eb595` (TheKernel `e290b8a`) |
| 087 | [Intel Ethernet: an `e1000` driver for the 82540EM (polled) and the 82574L (MSI), beside the virtio `nic`; both now share one service module (`nic_service`), so `net` cannot tell them apart; and init picks the driver by the card it finds](087-e1000-intel-ethernet.md) | written | `a552197` (TheKernel `2de24cd`) |
| 088 | [USB: an xHCI driver, `usb`, for the controller and the boot-protocol keyboards and mice on it - keys through the PS/2 decoder, repeat for held keys, the mouse to the display, devices plugged in and out while running; the kernel gives the controller MSI, else MSI-X with its BAR cut at the table](088-usb-xhci-keyboard-mouse.md) | written | `d2d0a69` (TheKernel `3770f7c`) |
| 089 | [USB sticks: SCSI over the Bulk-Only Transport in the `usb` crate (stalls cleared, reset recovery, READ/WRITE(16) past 2^32); with no other disk, init gives `usb` the disk's channels and fs finds TaajFS on the stick - through a watchdog restart, stopped after fs at poweroff](089-usb-sticks.md) | written | `92cc35c` (TheKernel `2b973ce`) |
| 090 | [Booting from a USB stick: `make stick64` - a hybrid image (our own MBR, the ISO, the EFI system partition, a TaajFS partition of type 0x7F); stage1/stage2 read through int 13h at 512 or 2048 bytes in place of the ATAPI driver (a SATA CD boots too); fs and tfstool find TaajFS in a partition](090-booting-from-a-usb-stick.md) | written | `91bd9a8` (TheKernel `a9ae49b`, TheBootloader `2080000`) |
| 091 | [First boot outside QEMU, in VMware (R7, first part): the loader read the video BIOS's mode list through its far pointer's segment (VMware keeps it in ROM: no screen, so no keyboard); the APIC timer and TSC frequencies from the hypervisor (CPUID 0x40000010) instead of the PIT, which VMware makes unreliable](091-first-boot-in-vmware.md) | written | `cf5a075` (TheKernel `1663d6a`, TheBootloader `03f663c`) |
| 092 | [Descriptors for a child (Era 6, step E11): a program gets every descriptor not marked close-on-exec - a file at 3 and up by name and offset, a pipe's end as itself, in one channel (abi::startup::DESCRIPTORS); file actions reach any descriptor; dup shares one offset; sh has here-documents, `<>`, `exec`, and runs builtins and loops with redirections in itself](092-descriptors-for-a-child.md) | written | `8a76c5a` (TheKernel `c53460a`) |
| 093 | [Faster writes (Era 6): a write bigger than a message goes to fs in a memory object (WRITE_FROM), one commit per MiB; fs gathers the messages waiting on an output stream into one commit; fopen's files get a 64 KB buffer; cp copies a megabyte per commit - a megabyte in 0.24 s instead of 2.4 s](093-faster-writes.md) | written | `2a0ea7a` (TheKernel `e26f8d5`) |
| 094 | [Long names (Era 6): TaajFS names up to 64 bytes - a long name takes a second directory slot (version 5); short-name directories unchanged; NAME_MAX 64 and ENAMETOOLONG in libc; every clang header on the disk now](094-long-names.md) | written | `d2c7ea2` (TheKernel `c0fdb1d`) |
| 095 | [Threads (Era 9, R2): a program may have many threads on every CPU - THREAD_CREATE, thread pointers, futexes; real pthreads in libc (mutexes, conditions, rwlocks, once, keys, errno and _Thread_local per thread); the file table, stdio and the heap safe for threads; std::thread in C++, spawn and Mutex in Rust - 4 threads 3.6 times as fast as 1](095-threads.md) | written | `2f14798` (TheKernel `e99a3d5`) |
| 096 | [A bigger machine (Era 9, R0 and R1): rustc 1.100.0 measured as one 182 MB program peaking at 426 MB, same bytes as rustup's, toolchain pinned; reserved memory filled as it is touched, a memory limit per process (setrlimit), mmap for real, 8 MiB stacks, 512 MiB programs; a TLB shootdown on x86 - 3 GiB touched and given back at 4 GB](096-bigger-machine.md) | written | `c5e4d3c` (TheKernel `1da538d`) |
| 097 | [The core basics: the date from the real-time clock (CMOS, PL031) and a clock to the nanosecond from the CPU's counter (CLOCK 34); signals from the kernel - handlers on the program's stack with every register given back, through every wait, alarms, faults as SIGSEGV, Ctrl+C as SIGINT, abort as SIGABRT; disk flushes in all four drivers and TaajFS commits ordered by them - writes 1.9 times as fast with the disk's cache](097-core-basics.md) | written | `615b735` (TheKernel `d8780ca`) |
| 098 | [Two machines: The-Jat (VMware, no KVM) and MaK (the real PC, WSL2 + KVM), who does what and the rules for working side by side (docs/who-does-what.md); make run64 with KVM when it's there, setup-wsl.sh; the three bugs KVM found at once - the bootloader's triple fault between setting CR0.PE and the far jump, check-boot.sh missing cprimes answers on a fast machine, sscanf reading the 0 of a bare 0x](098-two-machines.md) | `cb39c6e` |
| 099 | [Std's ground, part 1 (The-Jat's step B): random numbers from the kernel - ChaCha20 seeded from RDSEED/RDRAND/RNDR and loop timings, getrandom, getentropy, arc4random; real thread-local storage - PT_TLS from the kernel (PROGRAM_HEADERS), each thread's block beside its TCB as each CPU's ABI lays it out, C without -femulated-tls; signal stacks (sigaltstack, SA_ONSTACK) and a stack overflow caught; SIGCHLD for a program's children (PROCESS_NOTIFY) and waitid](099-std-ground-1.md) | `47af356` (TheKernel `83fb409`) |
| 100 | [Std's ground, part 2 (The-Jat's step C): poll and select in libc - each descriptor asked, waiting messages taken in, the read ends' channels waited on, EINTR on a signal, timeouts on the CPU's counter; dl_iterate_phdr and getauxval from the kernel's program headers; dlopen/dlsym stubs that say no; pthread_attr_t as glibc's 56 bytes with pthread_attr_setstack and pthread_getattr_np (abi::stack shared with the kernel); the exec family as spawn-and-wait passing the exact exit code on, a PATH search (/ then /bin without one); O_DIRECTORY opens, fchdir, fdopendir, dirfd; zlib 1.3.2 ported; ground2-64-test and aarch64-ground2-test](100-std-ground-2.md) | `2b581a8` (TheKernel `258a021`) |
| 101 | [TaajFS version 6 (The-Jat's step D): file times - a timed inode with nanoseconds since 1970, from TheTaaJ's clock or the host's, never going backwards on a volume; stat's st_mtim real for timed files, the stamp in seconds for older ones; volumes up to 4 GiB (2^20 blocks) and files just under 4 GiB; rename replaces as POSIX says (a file over a file, a directory over an empty one, in one commit); ls -l with UTC dates; the shell finds programs in /bin; tfstool writes host times on version 6 volumes; times64-test and aarch64-times-test on a 320 MiB disk with a 301 MiB file](101-taajfs-6.md) | `c9b97e5` (TheKernel `b943249`) |
| 102 | [Memory for big programs, part 1 (The-Jat's step G): mprotect for real - each reservation's protections (one usual access and the ranges that differ), touched pages' flags changed in place, PROT_NONE as mapped-for-the-kernel-only so bytes survive and system calls refuse it (MEMORY_PROTECT); MADV_DONTNEED and munmap of part of a mapping give memory back (MEMORY_DISCARD); the heap gives back frees of 64 KiB and up, libc's small blocks in per-size 64 KiB pieces that go back when empty; system calls copy with the mappings lock held (the unmap race from entry 096 closed); pages64-test and aarch64-pages-test; step E waits on cmake and ninja for a host LLVM 23](102-pages.md) | `9617876` (TheKernel `f81a3df`) |
| 103 | [Memory for big programs, part 2 (The-Jat's step G): MAP_SHARED file mappings written back - each remembers a dup of its descriptor, its offset and the bytes that came from the file, written back with pwrite on msync, munmap and exit (atexit), never making the file longer; pread and pwrite; J29 (programs not loaded twice) left for a sealed-memory-object design, since sharing a writable object's frames as code would break W^X across processes](103-shared-mappings.md) | 2a56970 |
| 104 | [Tests at full speed (MaK's step A, K19, first part): the Makefile chooses the accelerator once (TAAJ_ACCEL: kvm when /dev/kvm can be opened, else tcg) and qemu-boot.sh passes it, so every x86_64 test boot uses KVM where there is one - no machine-local wrapper; the typed boot test's two typing races fixed - cfloat's lines matched anywhere in a line, and a cprimes limit typed from one variable, 48000000 for the x86_64 boot tests under KVM (the CPUs worked 3.3 times the waited time, 1.26 before); tools/testing-notes.py collects entries from 100 on](104-tests-at-full-speed.md) | written | `bf56dfc` (TheKernel `0016b7f`) |
| 105 | [The race hunt (MaK's step A, K19, second part): the x86_64 half of test64 twenty times under KVM - 16 clean rounds, 4 failures; a real kernel bug, a parent's waitid returning before its SIGCHLD handler ran (end_current now publishes the exit code after the watchers' signals; a hundred children in ground.c show it, 5 of 5 runs before, 0 of 6 after); four checks with tight upper time limits that timed the host too (now retried, lower limits strict: 40 of 40 boots under full load); one bigmem64-test failure unexplained, its log lost (K50); tools/race-hunt.sh keeps a failed round's files; qemu-boot.sh's limit counts silence, as its usage says, and the silent firmware and loader get FIRMWARE_SECONDS - emulated boots on a busy host took 52-79 s and were stopped at 20 (K51: the BIOS loader's 14 s)](105-the-race-hunt.md) | written | `fa1e79e` (TheKernel `fbb7220`, `da83ca1`) |
| 106 | [How we work: every change a pull request, one reviewer (in WSL on the laptop with KVM, either account) who reviews them against docs/review.md and is the only one who merges, after the user's merge-ok label; journal numbers given at merge; only the project's own branches built, since the repositories are public](106-how-we-work.md) | written | `6d2dcee` |
| 107 | [Back to branches: no pull requests and no reviewer - the one who did the work tests, asks the user and merges; anything numbered or added to a shared list (journal numbers and rows, new K/J items, testing notes) done at merge; a Now table per machine; rules for submodules, sessions and public repositories; the Before merging checklist; three machines named TheJat-VM, MaK-WSL and TheJat-WSL; TEST64_PARTS one part per line, read through make test64-list](107-back-to-branches.md) | written | `2a82680` |
| 108 | [The 20-CPU boot first: smp64-test's request for 20 boot slots held boot-slots.sh's gate behind boot64-test's 450-second typed boot, and the suite stood still for 6 minutes with boot64-uefi-test queued behind; now the typed boots wait for smp64-test (order-only) and its 20-CPU boot comes first - test64's parts 573 s instead of 940 on TheJat-WSL](108-smp-boot-first.md) | written | `b04d247` |
| 109 | [The typed boots wait for the right thing: their waits could only end by running out - "/" after F12 counted the keyboard's ready lines after a restart that KVM had already finished (90 s), "~" and "~~" waited for as many ran lines as Enters, which lines typed into programs never reach; now each waits for the line just entered by its own text (typed_line.py), "/" counts before the key, and Ctrl+C on the serial port waits for a started program - make test64 389 s instead of 626 on TheJat-WSL](109-typed-boots.md) | written | `0b3fe6a` (TheKernel `b544ca5`) |
| 110 | [The IPC items: the design sound and secure by construction, its cost never measured - four system calls and two copies through a kernel allocation per request and reply, 1 KiB messages, and channel cycles that leak; seven items, a benchmark first, then channel_call with a direct switch, one copy, bigger messages or rings, waiting until a channel can be sent to, priority inheritance across a call, the cycle leak (K60-K66)](110-ipc-items.md) | written | `43fa78be`, numbered in `69d12a3a` |
| 111 | [The TaajFS items: crash-proof by design (copy-on-write, two superblocks, tested by simulated power loss) but a starter for speed and scale - a synchronous commit per request, directories read from the start, the whole tree walked at mount, no checksums, 4 GiB limits, no owners, permissions or links; ten items, a benchmark first, six of them one format change, TaajFS version 7 (J70-J79)](111-fs-items.md) | written | `2885ff0d`, numbered in `69d12a3a` |
| 112 | [Goals, and Eras 13 to 29: the project's goals written down (a pure microkernel, secure, reliable, modular, scalable, portable to every architecture with an MMU, maintainable, extensible, performant, stable) with a Before-merging check that the kernel stays pure; every part of TheTaaJ reviewed against the code - IPC and threads, files and a VFS with no file code in the kernel, devices, memory, scheduling, security, the desktop, the command line and libc, boot, observability, services, protocols, build and tests, packages, time and power, portability, cryptography - and given an era with a milestone (178 items, K53-K185 and J59-J103); the assistant moves to Era 30](112-new-eras.md) | written | `69d12a3a` |
| 113 | [Fourteen lanes: the eras worked in parallel, and a brief for every new session](113-lanes.md) | written | `a312654f`, numbered in `6d4e5d1f` |
| 114 | [CPU time per process (MaK-WSL/sched, K21): the kernel counts each process's CPU time at every switch and tick (clock::PROCESS_CPU, ProcessEntry's fifth word); ps has a CPU column; libc's clock() is the program's CPU time, not the time since boot, and clock_gettime has CLOCK_PROCESS_CPUTIME_ID; aarch64-keys-test builds the image it boots](114-cpu-time.md) | written | `02745f6` (TheKernel `0cf7233`) |
| 115 | [Open files as handles (TheJat-VM/files, J60 and J61, with J36): OPEN gives a channel per file or directory, served by fs's nodes; the service keeps their paths through renames and keeps a removed open file in a hidden .taaj-removed until its last close; every channel speaks one file protocol, the root's two included; taaj::files::File; libc's descriptors, fstat, ftruncate, futimens and posix_spawn use the file's channel; WAIT_HANDLES_MAX 32 to 256 (K?-port is the way past it); handles64-test and aarch64-handles-test, 45 checks](115-file-handles.md) | written | `23fdee8`, `6a4f633` (TheKernel `5e71c21`) |
| 116 | [The threads and scheduling benchmark (MaK-WSL/sched, K67 and K95): schedbench on 1, 2 and 4 CPUs, under KVM and emulated - a switch, a futex hand-off, thread and program creation, wake-to-run latency, scaling, and the fairness of four busy programs over one common window; make schedbench64-test in test64; a wake-up across CPUs costs ten times one on the same CPU; fscheck's silent service checked as "not sooner, and not never"](116-sched-bench.md) | written | `5d5e6da0` (TheKernel `f76a8cb`) |
| 117 | [A faster make test64, part 3 (TheJat-WSL/ci's J94): what test64-shared built is not built again in the test phase (make -o), so LLVM's tools are linked once a run, not twice - 22% less CPU; smp64-test alone first; test disks cache=unsafe, so a slow host fsync no longer gets the disk driver stopped as hung mid-test (entry 115's failures too), and Ctrl+C waits for a started program; K186 for what files look like after such a restart](117-faster-test64.md) | written | `14f5dc5a` (TheKernel `5bf52e7`) |
| 118 | [A namespace per process (TheJat-VM/files, J62): taaj_mount and taaj_unmount (taaj.h) see a directory at a path of the program's own; the table is taaj::files::Files's (the deepest mount wins, .. by name, EXDEV between mounts, EBUSY on a mount point, mounts listed); posix_spawn hands the mounts down (abi::descriptors' MOUNT); no kernel or file-service change; namespace.c's 38 checks in the files lane's one boot](118-namespaces.md) | written | `bae222e`, `eb6d5ba` (TheKernel `f5e337d`) |
| 119 | [Rules 1 and 3 of threads.rs tested (TheJat-WSL/ci's J52): broken on purpose they passed every boot in entry 046; now rule 1 is checked at every switch (the lock still held where it is released) and rule 3 by the threads self-test (a waiter woken before it waits is still in its queue), and each broken rule panics. Found with them: a panic on a machine with more CPUs than the kernel uses was a triple fault - the stopping NMI reached the CPUs left asleep - now sent to each started CPU (fault-test.sh's page@20); the timer self-test's tick count had no margin; start-here: branch TheKernel from the commit TheTaaJ points to](119-thread-rules.md) | written | `dda4bc9f` (TheKernel `db6c15f`) |
| 120 | [Names from a directory, and a program given one directory (TheJat-VM/files, J63): openat, fstatat, mkdirat, unlinkat, renameat, faccessat, utimensat and the rest, a plain name on the directory's own channel (it follows the directory); the path calls are the *at calls with AT_FDCWD; a directory descriptor carries the program's rights; posix_spawn_file_actions_addroot_np gives a child one directory as its whole tree and a registry without the files; at.c's 30 checks in the files lane's one boot](120-openat.md) | written | `7a538a7` (TheKernel `4e3c446`) |
| 121 | [Every unsafe with a reason, checked (TheJat-WSL/ci's K112): make unsafe-check, in make test64 - clippy's undocumented_unsafe_blocks and missing_safety_doc as errors, over every crate and CPU, with the Rust the kernel pins; the 68 places without a reason the lint could read given one - a Safety section for each pthread function, the two heaps' GlobalAlloc; Miri is K187](121-unsafe-reasons.md) | written | `f0eb227c` (TheKernel `94e55e3`) |
| 122 | [A panic that says where (TheJat-WSL/ci's K137, first part): panics and CPU exceptions print the thread and a backtrace in words - kernel64::selftest::threads+0x603, not an address - on both CPUs; frame pointers, a walk that reads only the stack it started on, and the kernel's own symbol table, filled in after linking (scripts/fill-symbols.py); the fault tests require it; big64-test's ballast 256 KiB; the crash record is K188](122-backtrace.md) | written | `98c87610` (TheKernel `af3438c`) |
| 123 | [A system-call fuzzer (TheJat-WSL/ci's K104, first part): fuzz starts programs with no handles that make random system calls from a seed - 100 programs of 3000 calls in each make test64, on both CPUs (fuzz64-test, aarch64-fuzz-test); the kernel took them all; the bugs found were the fuzzer's own (children ending themselves, a random write over their own state); cargo fuzz on the host is K189](123-fuzz.md) | written | `30b8894d` (TheKernel `36b7a28`) |
| 124 | [Priorities and affinity (MaK-WSL/sched, K20 with J80): a priority (-20 to 19) and the CPUs each thread may run on; strict priorities, and a thread made ready takes a CPU from a less important one at once (2 us instead of a 20 ms slice); a ceiling per process, init's the highest; SCHED_SET and SCHED_GET; init puts the keyboard-to-screen services first; nice, setpriority, sched_setaffinity and the rest in libc; the switch path's bookkeeping cut from 130 ns to 45](124-priorities.md) | written | `d2f240ce` (TheKernel `3490013`) |
| 125 | [A merge script, after a merge that went half wrong (TheJat-WSL/ci): tools/merge-item.py does start-here's steps 6 to 8 - the numbers, the README row, the testing notes, TheKernel merged and pushed first, TheTaaJ pointed at it, the row's commits, the branches deleted - and stops, undoing its own commit, when a push is refused; only the lines a branch added are renumbered; tools/merge-item-test.sh tests it on local copies (a clean merge, both refusals, the run after); entry 123's merge, which went on after TheKernel's push was refused, is why](125-merge-script.md) | written | `e1f3491e` |
| 126 | [/tmp in memory (TheJat-VM/files, J64): init starts the file service a second time as tmp, with no disk, its files in memory; tmp and tmp.look in the registry; every program given tmp has it mounted at /tmp, the shell grants it with files, a program in a box gets none; a rename out of /tmp is EXDEV](126-tmp.md) | written | `d1ecf823` (TheKernel `0682bea`) |
| 127 | [/dev (TheJat-VM/files, J65): a dev service of its own - null, zero, full, random, urandom (DevStore, host-tested; the request loop shared with fs) - mounted at /dev in every program given files, the shell's own included; /dev/stdin, /dev/stdout, /dev/stderr and /dev/tty are libc's, the program's own descriptors; a box gets no /dev](127-dev.md) | written | `7566ca61` (TheKernel `f68c797`) |
| 128 | [Timers finer than a tick (MaK-WSL/sched, K24 with K96 and J53): each CPU's timer one-shot, set for its next tick or its first sleeper; sleepers in sorted sets per CPU, a tick looking only at those due; SLEEP_UNTIL, ALARM's interval; nanosleep to the nanosecond (1 ms takes 1.0 ms, not a 10 ms tick), clock_nanosleep, setitimer, timer_create; a self-test that makes interrupts late, catching entry 097's mutation; cross-CPU wake-ups slower under KVM, K192](128-timers.md) | written | `1322cdeb` (TheKernel `e261e00`) |
| 129 | [A run queue per CPU, part 1 (MaK-WSL/sched, K68, with half of K101): a woken thread waits at the CPU that takes it, or the idle one it last ran on, or the home with fewest waiting; choosing strict and FIFO across all queues, so an idle CPU takes work from a busy one and four busy programs on two CPUs get 998-999 ms each; own-queue-first was unfair (one got 1497 ms) and was taken out; the lock per queue is K193](129-run-queues.md) | written | `f42de356` (TheKernel `b5fc3b3`) |
| 130 | [A child takes its parent's nice (MaK-WSL/sched, K190): a memory object records its maker's priority, and a program started from it takes that priority, as it takes its memory limit (entry 096); clamped to the child's ceiling, so the shell's -5 is not passed on](130-nice-inherit.md) | written | `4198dbab` (TheKernel `63a5492`) |
| 131 | [One commit per merge: the README row's commits written in the merge itself (TheJat-WSL/ci, merged after its night test)](131-one-merge-commit.md) | written | `ced87562` |
| 132 | [The work list split: the rules in one file, the items a file per era, rows merged one at a time (TheJat-WSL/ci, merged after its night test)](132-work-list-split.md) | written | `d9e48d03` |
| 133 | [A clean build from a fresh clone, in a container, with one command (TheJat-WSL/ci, merged after its night test)](133-clean-build.md) | written | `7333563d` |
| 134 | [Miri over the host tests: undefined behaviour in three simulators (TheJat-WSL/ci, merged after its night test)](134-miri.md) | written | `2011ffe8` (TheKernel `36083d5`) |
| 135 | [Night tests: develop by day, run the full test at night (TheJat-WSL/ci, merged after its night test)](135-night-test.md) | written | `74f7f93f` |
| 136 | [Our own CI: every branch of ours tested, the result beside it on GitHub; night tests that wait for the fix (TheJat-WSL/ci, merged after its night test)](136-ci.md) | written | `86a7e98e` |
| 137 | [Coverage of the host tests, and a floor that only rises; make test64 reports every failure, make test64-again runs only those (TheJat-WSL/ci, merged after its night test)](137-coverage.md) | written | `0d4468d3` |
| 138 | [make test64 no longer rebuilds what has not changed: 51 s to 17 s (TheJat-WSL/ci, merged after its night test)](138-no-rebuild.md) | written | `fc1fe91f` |
| 139 | [Stacks kept stacked, merges rehearsed by day, and the night runner merges what passed (TheJat-WSL/ci, merged after its night test)](139-merge-tools.md) | written | `4f46b182` |
| 140 | [The first night: nine items tested and merged, and what it found (TheJat-WSL/ci, merged after its night test)](140-night-2026-11-27.md) | written | `3019b5e1` |
| 141 | [Other sessions' finished branches in the night queue (TheJat-WSL/ci, merged after its night test)](141-queue-sessions.md) | written | `ad3ee12f` |
| 142 | [Stage 2 on the host: tests for the ISO reader, the ELF loader and the page tables (MaK-WSL/boot, merged after its night test)](142-stage2-tests.md) | written | `482cbf57` |
| 143 | [A fast BIOS read: sixteen sectors per trip to real mode (MaK-WSL/boot, merged after its night test)](143-fast-bios-read.md) | written | `1911f6b8` |
| 144 | [Boot time, measured and cut: the loader was copying a byte at a time and talking to the screen (MaK-WSL/boot, merged after its night test)](144-boot-time.md) | written | `06bfc620` |
| 145 | [Using TheTaaJ: a page for the people who run it (MaK-WSL/docs, merged after its night test)](145-using-taaj.md) | written | `a71af1cc` |
| 146 | [A kernel of any size: the 3 MiB wall is gone (MaK-WSL/boot, merged after its night test)](146-any-size-kernel.md) | written | `7dc49b94` (TheKernel `6b19986`) |
| 147 | [The desktop benchmark: what a frame costs, and how long a key takes to show (MaK-WSL/desktop, merged after its night test)](147-desktop-bench.md) | written | `1827859f` (TheKernel `7ae486f`) |
| 148 | [The night tree builds TheBootloader from nothing when its commit changes (TheJat-WSL/ci, merged after its night test)](148-bootloader-fresh.md) | written | `43e46740` |
| 149 | [The night, faster and fairer: parts ordered by their times, a retry before a failure, --from, and the rehearsal's toolchain link (TheJat-WSL/ci, merged after its night test)](149-night-speed.md) | written | `3679761a` |
| 150 | [The second night: MaK-WSL's finished branches through TheJat-WSL's queue (TheJat-WSL/ci, merged after its night test)](150-night-2.md) | written | `a9f3f1d2` |
| 151 | [Keys, not only bytes: a window is told when Shift goes down (MaK-WSL/desktop, merged after its night test)](151-key-events.md) | written | `8f2dab41` (TheKernel `ea502e4`) |
| 152 | [The scroll wheel, and two more buttons (MaK-WSL/desktop, merged after its night test)](152-wheel.md) | written | `96948410` (TheKernel `50ab775`) |
| 153 | [A lock per CPU's run queue: the switch stops waiting for the other CPUs (MaK-WSL/sched, merged after its night test)](153-cpu-locks.md) | written | `30f24e64` (TheKernel `c21c947`) |
| 154 | [TheBootloader rebuilds what an edited include file touches: the cause of entry 148's stale build (MaK-WSL/boot, merged after its night test)](154-bootloader-deps.md) | written | `2ec8be26` |
| 155 | [The third night: four branches, four passes, and the first parts ordered by their times (TheJat-WSL/ci, merged after its night test)](155-night-3.md) | written | `1e2567e6` |
| 156 | [No flaky tests, part one: the q35's power test fixed, the TCP test's packets kept, and a race hunt night after night (TheJat-WSL/ci, merged after its night test)](156-no-flaky.md) | written | `b342c218` (TheKernel `84889a9`) |
| 157 | [Real keys: one keyboard, its layout and its repeat, in the display (MaK-WSL/desktop, merged after its make test64)](157-real-keys.md) | written | `39c12ef4` (TheKernel `d8fb51f`) |
| 158 | [The fourth night: two branches merged, and the race hunt's first ten rounds, all passed (TheJat-WSL/ci, merged after its night test)](158-night-4.md) | written | `b58747f8` |
| 159 | [The two longest parts split into twelve, and the race hunt measured (TheJat-WSL/ci, merged after its night test)](159-split-long-parts.md) | written | `0c79ed5b` (TheKernel `c17ccbc`) |
| 160 | [Drivers killed mid-I/O: each disk driver three times mid-write, the network card's mid-download - every acknowledged write on the disk, the download whole (MaK-WSL/devices, merged after its make test64)](160-kill-drivers.md) | written | `c9383961` (TheKernel `1190f85`) |
| 161 | [The fifth night: the split parts merged, a 20-CPU boot that held up the others, and race-hunt rounds 11 to 20 (TheJat-WSL/ci, merged after its night test)](161-night-5.md) | written | `d9fe795b` (TheKernel `32f6a02`) |
| 162 | [Fuzzing the parsers on the host: nine targets, LLVM's libFuzzer, and two bugs in the first minute (TheJat-WSL/ci, merged after its night test)](162-fuzzing.md) | written | `b865cbc9` |
| 163 | [The system log: the kernel's ring, logd, and a `log` command (TheJat-WSL/ci, merged after its night test)](163-log-service.md) | written | `74fcff5d` (TheKernel `0f5ad59`) |
| 164 | [The crash record: a kernel's last words, found by the next boot (TheJat-WSL/ci, merged after its night test)](164-crash-record.md) | written | `a2931a7e` (TheKernel `ce861ab`) |
| 165 | [A crash report per program (TheJat-WSL/ci, merged after its night test)](165-crash-report.md) | written | `5ab6f47b` (TheKernel `17d9848`) |
| 166 | [The sixth night: five branches merged, the 20-CPU boot fixed, and the first retry's finding (TheJat-WSL/ci, merged after its night test)](166-night-6.md) | written | `26a2e423` |
| 167 | [top (TheJat-WSL/ci, merged after its night test)](167-top.md) | written | `cc1d0f8d` (TheKernel `177bb78`) |
| 168 | [Tracing: what the kernel does, on every CPU, as it does it (TheJat-WSL/ci, merged after its night test)](168-tracing.md) | written | `7185eee7` (TheKernel `bbfd29a`) |
| 169 | [A profiler: where the CPUs spend their time (TheJat-WSL/ci, merged after its night test)](169-profiler.md) | written | `6b7c2e5c` (TheKernel `f596c37`) |
| 170 | [A debugger: stop a program, read its registers and memory, catch it at a breakpoint (TheJat-WSL/ci, merged after its night test)](170-debugger.md) | written | `cf434513` (TheKernel `a2d7a6e`) |
| 171 | [Every device handed out the same way: a device handle for each PCI function and virtio place, which drivers ask for their BAR, interrupt and DMA memory; the kernel's lists of device kinds, vendors and DMA sizes gone (MaK-WSL/devices, merged after its make test64)](171-devices-alike.md) | written | `b0471ac0` (TheKernel `64284fe`) |
| 172 | [Bus mastering tied to a handle: a device may do DMA only while its driver holds a bus-master handle; the last closed - the driver ended - the kernel switches it off; kill64-test checks it after every kill (MaK-WSL/devices, merged after its make test64)](172-bus-master.md) | written | `e77fbe32` (TheKernel `2d0cae4`) |
| 173 | [ps shows each process's handles, and when aarch64-keys-test's first and last ps differ the test prints both tables, so the next channel leak (K75's bug 6, seen on main too) says whose it is (MaK-WSL/devices, merged with the user's yes: its make test64 runs failed only in parts main also fails under load)](173-ps-handles.md) | written | `3cb501f1` (TheKernel `8ed160a`) |
| 174 | [Deaths at fixed places again for kill64-test: `disk crash at SECTOR` makes the disk driver die in the next write to that sector, so the test kills each driver in the first superblock's write (sector 0) and the second's (sector 8), whatever logd writes meanwhile (MaK-WSL/desktop, merged after its make test64)](174-kill-points.md) | written | `6355c2c0` (TheKernel `5f8397e`) |
| 175 | [The terminal a program of its own: `term` draws the console in a window like any other program's, the display composes it; a crash in it closes one window and leaves the screen, and init starts a new one that shows the text again (MaK-WSL/desktop, merged in the night test after its make test64)](175-display-split.md) | written | `410c91ed` (TheKernel `cdeec2a`) |
| 176 | [The terminal's own channel: the shell's screen, and every program's it gives it to, goes straight to `term`, not through the display; the terminal answers its size (`stty size`; abi::display::SIZE), and key to screen is timed by what it says it drew - K44's first part (MaK-WSL/desktop, merged in the night test after its make test64)](176-terminal-channel.md) | written | `03f47522` (TheKernel `93aedfc`) |
| 177 | [Keys held, not dropped: a keyboard driver whose reader's queue is full keeps the key and sends it on its next turn (input::held, taaj::keys), and so do the display for a lagging window and the terminal for the shell; `display deaf` and the boot tests prove it - with the old driver a dropped key-up repeated a key and an Enter was lost, as under make test64's load (MaK-WSL/sched, merged in the night test after its make test64)](177-held-keys.md) | written | `6afc08c4` (TheKernel `e508485`) |
| 178 | [Copy and paste: the window server holds the clipboard and moves text only on the user's keys - Ctrl+Shift+C asks the window with the focus for its selection, Ctrl+Shift+V hands that window a read-only copy; the terminal selects with the pointer and types a paste to the shell, counter copies what it shows, the editor takes a paste (MaK-WSL/desktop's K120 and K41, merged in the night test after its make test64)](178-clipboard.md) | written | `60ad2a28` (TheKernel `82d7504`) |
| 179 | [Channels counted while the log is written: the two `ps` tables showed logd's periodic write passing through logd, fs and the disk's driver at one `ps` and not the other; check-boot lets exactly that difference through, and says so, and still fails any other (MaK-WSL/sched's K?-ps-channels, merged in the night test after its make test64)](179-ps-log-write.md) | written | `d20f784f` (TheKernel `f0c6bc6`) |
| 180 | [virtio's modern interface: virtio::modern finds a PCI device's structures in its capability list and sets a device up the 1.x way on both transports (PCI structures, version 2 places), tested on the host against simulated devices; blk, nic and hid speak it; virtio-modern64-test drives modern-only devices on both machines (MaK-WSL/devices' K81, merged in the night test after its make test64)](180-virtio-modern.md) | written | `109b353a` (TheKernel `ac53502`) |
| 181 | [Waking a thread on another CPU under KVM, measured: idle polling before a halt does not help; on this nested KVM a wake that crosses CPUs costs 25-56 us before K24 and after, so K24's two-CPU change is most likely where the wake runs - no code changed; K192 left open, wave 2, with the next step (MaK-WSL/sched's K192, merged in the night test)](181-kvm-wake.md) | written | `1177cde6` |
| 182 | [The night of 2026-11-29 (TheJat-WSL/ci, merged after its night test)](182-night-2026-11-29.md) | written | `c791e821` |
| 183 | [The seventh night: five branches merged, and logd's writes caught by a leak check (TheJat-WSL/ci, merged after its night test)](183-night-7.md) | written | `9fcc742a` |
| 184 | [A gdb stub: gdb debugging the kernel through a serial line (TheJat-WSL/ci, merged after its night test)](184-gdb-stub.md) | written | `6ed5bcb2` (TheKernel `1e284ea`) |
| 185 | [SMEP, SMAP and PAN: the kernel cannot run or touch a program's memory by mistake (TheJat-WSL/ci, merged after its night test)](185-smep-smap-pan.md) | written | `c9776a21` (TheKernel `751ca7a`) |
| 186 | [The IPC benchmark: what a message costs, and where the time goes on two CPUs (TheJat-WSL/ci, merged after its night test)](186-ipc-benchmark.md) | written | `64a15d38` (TheKernel `6dd9c0a`) |
| 187 | [Programs in /bin (TheJat-WSL/files, merged after its night test)](187-bin.md) | written | `d9bd1b2f` (TheKernel `8ca7b5c`) |
| 188 | [/proc (TheJat-WSL/files, merged after its night test)](188-proc.md) | written | `d4e2f3c1` (TheKernel `838c4fa`) |
| 189 | [Our crypto library (TheJat-WSL/crypto, merged after its night test)](189-crypto.md) | written | `48278400` (TheKernel `39113f4`) |
| 190 | [The file-system benchmark: what file work costs, and where TaajFS spends it (TheJat-WSL/taajfs, merged after its night test)](190-fsbench.md) | written | `47dc8fbe` (TheKernel `6635a87`) |
| 191 | [libc's overview brought up to date (TheJat-WSL/libc, merged after its night test)](191-libc-overview.md) | written | `57c3dfea` |
| 192 | [The port contract written down (TheJat-WSL/arch, merged after its night test)](192-port-contract.md) | written | `c8be836f` (TheKernel `4e74b93`) |
| 193 | [The night of 2026-11-29, continued: the kernel after merge-main (TheJat-WSL/ci, merged after its night test)](193-night-2026-11-29b.md) | written | `0b29ef20` |
| 194 | [The audited libraries beside ours: Monocypher and BearSSL (TheJat-WSL/crypto, merged after its night test)](194-audited-crypto.md) | written | `c1accb97` (TheKernel `0705513`) |
| 195 | [Differential tests: ours against the audited libraries, on random inputs (TheJat-WSL/crypto, merged after its night test)](195-differential.md) | written | `17fd1872` |
| 196 | [Constant time and wiping, checked: a branch on the secret bit, found and fixed (TheJat-WSL/crypto, merged after its night test)](196-constant-time.md) | written | `0fcc2eb4` |
| 197 | [libc-test on TheTaaJ: the C library's first pass rate (TheJat-WSL/libc, merged after its night test)](197-conformance.md) | written | `44fb47de` (TheKernel `5530a43`) |
| 198 | [fenv.h: the floating-point environment, and libc-test from 13% to 28% and 40% (TheJat-WSL/libc, merged after its night test)](198-fenv.md) | written | `19a28a68` (TheKernel `9610ba9`) |
| 199 | [Hexadecimal floating point: %a, and 0x1.8p3 read back (TheJat-WSL/libc, merged after its night test)](199-hex-float.md) | written | `85f4949f` |
| 200 | [math.h's exception flags and edge cases: libc-test from 29% to 38% and 49% (TheJat-WSL/libc, merged after its night test)](200-math-flags.md) | written | `b24d943e` |
| 201 | [The rest of math.h: libc-test's math from half to 96% (TheJat-WSL/libc, merged after its night test)](201-math-rest.md) | written | `6edf76db` (TheKernel `f7f51f6`) |
| 202 | [Keys typed while the display is being replaced: a new display keeps the keys from before its INFO and takes them once its screen is set up, each key kept whole (MaK-WSL/desktop)](202-replaced-display-keys.md) | written | `efbe273d` (TheKernel `6a9f4da`) |
| 203 | [The terminal edits the line: term and the serial driver share one line discipline (input::discipline) - Backspace, Ctrl+U, Ctrl+C, Ctrl+D, paste - and send the shell whole lines when it asks (READ); a raw mode for programs (abi::display::MODE, stty raw N), termios's ground (MaK-WSL/desktop)](203-line-discipline.md) | written | `9eba70f6` (TheKernel `45cf9eb`) |
| 204 | [The small missing pieces: search.h, temporary files, strtok and the rest (TheJat-WSL/libc, merged after its night test)](204-missing-small.md) | written | `096fa150` |
| 205 | [Wide characters and a UTF-8 locale (TheJat-WSL/libc, merged after its night test)](205-wide-utf8.md) | written | `089ddda3` |
| 206 | [scanf from streams, and numbers read as C reads them (TheJat-WSL/libc, merged after its night test)](206-fscanf.md) | written | `5f73dfb3` |
| 207 | [More than one terminal: `terminal` opens another terminal window with a shell of its own - term and shell started for the shell, joined by two channels; exit ends it, its close box too (MaK-WSL/desktop)](207-more-terminals.md) | written | `d1f415db` (TheKernel `45461f9`) |
| 208 | [A faster malloc: size classes to 8 KiB, a cache per thread, and mistakes caught (TheJat-WSL/libc, merged after its night test)](208-malloc.md) | written | `c4ba42da` (TheKernel `78f5628`) |
| 209 | [Long doubles to the last bit: decimal strtold and %Lf (TheJat-WSL/libc, merged after its night test)](209-long-double.md) | written | `b43bda9f` |
| 210 | [The window manager, a program of its own: wm decides what the pointer does to the windows (gui::wm, a Desktop on each side), display draws what it decides; a crashed manager is started again and told the windows as they are (MaK-WSL/desktop)](210-window-manager.md) | written | `6b9af44b` (TheKernel `b35661f`) |
| 211 | [The stack protector and stack probes in C programs (TheJat-WSL/libc, merged after its night test)](211-stack-protector.md) | written | `17a2a29b` (TheKernel `7304dec`) |
| 212 | [Regular expressions and iconv (TheJat-WSL/libc, merged after its night test)](212-regex-iconv.md) | written | `4d5e96e0` |
| 213 | [Minimise, and a task bar (K40's first part): a minimise box in every title bar, and a button for every window in the band at the top - decided by wm, drawn by display (MaK-WSL/desktop)](213-minimise-task-bar.md) | written | `7d67a11e` (TheKernel `8f4b2bd`) |
| 214 | [The tests' disk: 8 MiB (TheJat-WSL/libc, merged after its night test)](214-test-disk-8m.md) | written | `ecf51495` (TheKernel `aaf99c9`) |
| 215 | [C11 threads, nftw, syslog and ioctl (TheJat-WSL/libc, merged after its night test)](215-more-headers.md) | written | `fdbbc289` |
| 216 | [complex.h, complex arithmetic, and AArch64's long double functions (TheJat-WSL/libc, merged after its night test)](216-complex.md) | written | `0127a5e9` (TheKernel `a9f71c3`) |
| 217 | [wordexp, and J86 done (TheJat-WSL/libc, merged after its night test)](217-wordexp.md) | written | `1cc4c0a0` (TheKernel `cde6620`) |
| 218 | [Time zones: TZ as POSIX writes it (TheJat-WSL/libc, merged after its night test)](218-time-zones.md) | written | `c4aacaf9` |
| 219 | [Zone files: TZ=Asia/Kolkata, and J103 done (TheJat-WSL/libc, merged after its night test)](219-zone-files.md) | written | `796bed54` |
| 220 | [Windows resized by their corner (K40's second part): a grip in each window's bottom-right corner; the program is asked to draw at the new size and answers with new memory - terminals take more or fewer cells, counter lays itself out again; a restarted window manager carries on the cascade; the shell's READ no longer lost on a full serial queue (MaK-WSL/desktop)](220-resize.md) | written | `96254cad` (TheKernel `ae22971`) |
| 221 | [The shell's words: braces, ${NAME?word}, and set -u (TheJat-WSL/libc, merged after its night test)](221-shell-words.md) | written | `8cc5c813` |
| 222 | [What tcc can compile: time.c's lock, clib's complex numbers (TheJat-WSL/libc, merged after its night test)](222-tcc-compat.md) | written | `293749ee` |
| 223 | [tcc builds the C library again (TheJat-WSL/libc, merged after its night test)](223-tcc-builds-libc.md) | written | `9a217bce` (TheKernel `ff93d2c`) |
| 224 | [The night of 2026-11-29, continued: the network, and what the TCC tests found (TheJat-WSL/ci, merged after its night test)](224-night-2026-11-29c.md) | written | `59987732` |
| 225 | [libc++'s headers kept: LLVM compiled again only for a real change (TheJat-WSL/ci, merged after its night test)](225-cxx-headers-kept.md) | written | `19de108b` |
| 226 | [Group commits: the requests waiting together, on the disk together (TheJat-WSL/ci, merged after its night test)](226-group-commits.md) | written | `f3879289` (TheKernel `4a76251`) |
| 227 | [A faster pointer and the screen at its own size: pointer acceleration, display accel (K46); the loaders take the screen's own size from its EDID (K39); a screen of 2560x1440 or more drawn at half its size, each pixel a 2x2 square (K124) (MaK-WSL/desktop)](227-pointer-and-screen.md) | written | `17088d47` (TheKernel `a9d4232`) |
| 228 | [The editor grows up, and text beyond ASCII: undo and redo, selection, cut, copy and paste, find, go to line, line wrap (J49); the terminal and the editor draw UTF-8 - accents, Greek, Cyrillic, Hebrew, symbols - with a TrueType rasteriser of our own and DejaVu subsets, tried in turn (K43, K117's first part) (MaK-WSL/desktop)](228-editor-and-text.md) | written | `448c1714` (TheKernel `8065583`) |
| 229 | [The panel, notifications, and keys the system keeps: a menu of programs, a clock and a maximise box (K119); notifications and a window asking for attention (K126); Ctrl+Alt+Delete always the system's, the screen lock, the panel never covered (K125's first part); keys for everything the pointer does to windows, high contrast, a magnifier (K127's first part) (MaK-WSL/desktop)](229-panel-and-trusted-path.md) | written | `309c9035` (TheKernel `39715fb`) |
| 230 | [TaajFS version 7: the free map on the disk, and hashed directories (TheJat-WSL/ci, merged after its night test)](230-taajfs-7.md) | written | `a3b9202d` (TheKernel `63cd050`) |
| 231 | [A toolkit, pictures, and the first applications: layout, a text field, a list and its scroll bar, a menu, a dialog, a form that moves the focus (K118); PNG and JPEG decoders of our own, fuzzed (K122); calc, settings, view and fileman, edit drawing through the toolkit (K121) (MaK-WSL/desktop)](231-toolkit-and-applications.md) | written | `54f9eb60` (TheKernel `96d2ad3`) |
| 232 | [Byte order: every device's structures little-endian, and a big-endian CPU to prove it (TheJat-WSL/ci, merged after its night test)](232-byte-order.md) | written | `4a953430` (TheKernel `8f86b59`) |
| 233 | [Change notification: a channel that is told what changed (TheJat-WSL/ci, merged after its night test)](233-watch.md) | written | `99e19805` (TheKernel `fba6d23`) |
| 234 | [The everyday tools: grep, find, diff, sort, head, tail; cp -r, rm -r (TheJat-WSL/ci, merged after its night test)](234-tools.md) | written | `f05fdfc1` (TheKernel `26270ef`) |
| 235 | [A virtio GPU for a screen: the gpu driver makes a 2D resource in its DMA memory and shows it on the scanout, as the framebuffer of a machine whose firmware gives none; the display tells it what changed, flushed and fenced at the host's pace (K123) (MaK-WSL/desktop)](235-virtio-gpu.md) | written | `4519b448` (TheKernel `6c0e373`) |
| 236 | [GPT: TaajFS in a partition of its own type, as on a PC's own disk (TheJat-WSL/ci, merged after its night test)](236-gpt.md) | written | `48ecca38` (TheKernel `8154f79`) |
| 237 | [The shell's words, second part: a case in $( ), and arithmetic expanded first (TheJat-WSL/ci, merged after its night test)](237-shell-words-2.md) | written | `d6d5467c` |
| 238 | [sed, awk, tar and xargs (TheJat-WSL/ci, merged after its night test)](238-text-tools.md) | written | `0de8d4eb` (TheKernel `b8d4c17`) |
| 239 | [Windows moved and resized by keys (Alt+F7, Alt+F8, the arrows, Enter, Escape: the window manager's); the toolkit's menu bar and tree, and a dialog that asks for a line - edit's menu bar, its find and go-to asked in dialogs; icons drawn from PNGs beside fileman's entries (K127, K118, K121, K122) (MaK-WSL/desktop)](239-keys-and-toolkit.md) | written | `a4259a58` (TheKernel `bdc9092`) |
| 240 | [High contrast inside the windows: the display tells every window (Event::Contrast), and the toolkit's applications, edit and counter draw in black, white and yellow, the terminal on black (K127) (MaK-WSL/desktop)](240-app-contrast.md) | written | `1ad2827e` (TheKernel `07d9f9b`) |
| 241 | [The web-site test disks 4096 blocks: at 2048 they started with 37 blocks free, the crash reports and logs a test writes filled them, fs ended in the middle of a download, and kill64-test and http64-test failed (broken since entry 239, bisected by TheJat-WSL); entry 240's 'load' corrected (MaK-WSL/desktop)](241-fix-kill64.md) | written | `e6692935` |
| 242 | [Pictures taken before, or during, the drawing: the magnifier's check takes three pictures, any one whole (a copy of the zoomed screen caught half done); edit says what menu or dialog it has drawn, and edit-test's pictures wait for it (MaK-WSL/desktop)](242-zoom-tear.md) | written | `f841dda4` (TheKernel `1ac353d`) |
| 243 | [Text in every language: CJK in two-cell characters, the Indian scripts shaped, Hebrew and Arabic right to left and joined, accents as marks - in the terminal, the editor and the toolkit; eleven Noto fonts on TaajFS (/fonts), loaded when a character needs them; the test disks 12 MiB, the big-image ballast 3 MiB (K117) (MaK-WSL/desktop)](243-k117-scripts.md) | written | `6070fc9d` (TheKernel `5a2dcd1`) |
| 244 | [A thread on its last CPU (K101): not needed - main's rule already keeps threads on their CPUs; entry 129's unfairness explained (services woken on one CPU kept its queue from emptying) and kept as a host test; the rule written down for when a need is shown](244-k101-last-cpu.md) | written | `cdee560c` (TheKernel `4c02679`) |
| 245 | [make install on TheTaaJ, and J45 closed (TheJat-WSL/ci, merged after its night test)](245-make-install.md) | written | `5a87aa09` (TheKernel `4120082`) |
| 246 | [C++: <filesystem>, std::random_device and wide characters (TheJat-WSL/ci, merged after its night test)](246-cxx-files.md) | written | `bd3925e2` (TheKernel `ba40a1d`) |
| 247 | [Interrupt controllers and timers behind one interface (TheJat-WSL/ci, merged after its night test)](247-interrupt-controllers.md) | written | `2db69bc1` (TheKernel `5896f3c`) |
| 248 | [FAT: USB sticks made elsewhere, and the EFI partition (TheJat-WSL/ci, merged after its night test)](248-fat.md) | written | `ae858e57` |
| 249 | [Wake-ups without the directory lock (K194): wait queues keep each waiter's Waker (its scheduler record) and the sleeper sets keep records, so no wake-up by a queue or the clock looks in the scheduler's shared directory; waking by number stays for signals and kills; no speed difference measured on 1-8 CPUs](249-k194-wake-lockless.md) | written | `f28bef5a` (TheKernel `a76e651`) |
| 250 | [Tests that pass under load: typing, fscheck, kills, the disk's interrupts, blk (MaK-WSL/sched, merged after its night test)](250-sched-under-load.md) | written | `ab74f982` (TheKernel `4c6bc77`) |
| 251 | [More CPUs: 256, sets of any size, and the x2APIC (MaK-WSL/sched, merged after its night test)](251-sched-cpus.md) | written | `89a5435c` (TheKernel `84e3328`) |
| 252 | [Idle CPUs stop ticking (MaK-WSL/sched, merged after its night test)](252-sched-wake-idle.md) | written | `e91405e6` (TheKernel `d3f788f`) |
| 253 | [Futexes by bucket, a broadcast that moves waiters, semaphores and barriers, and timed waits to the nanosecond (MaK-WSL/sched, merged after its night test)](253-sched-posix.md) | written | `081d942a` (TheKernel `1050560`) |
| 254 | [Budgets, classes and fair shares, tested before they schedule anything (MaK-WSL/sched, merged after its night test)](254-sched-contexts.md) | written | `fda51b17` (TheKernel `14d8c2a`) |
| 255 | [ASLR: a program's stack and memory at random places (MaK-WSL/sched, merged after its night test)](255-boot-aslr.md) | written | `6d03e440` (TheKernel `69d36eb`) |
| 256 | [A boot menu in the UEFI loader (MaK-WSL/sched, merged after its night test)](256-boot-menu.md) | written | `2fc26c75` (TheKernel `9b171b0`) |
| 257 | [The installer, and the kernel on the EFI system partition (MaK-WSL/sched, merged after its night test)](257-boot-install.md) | written | `a4c796fe` (TheKernel `4f1701c`) |
| 258 | [Two kernels, A and B, and the rest of the boot menu (MaK-WSL/sched, merged after its night test)](258-boot-ab.md) | written | `24bad0cc` (TheKernel `bf1b610`) |
| 259 | [The BIOS loader built with clang (MaK-WSL/sched, merged after its night test)](259-boot-secure.md) | written | `5e0be5d4` |
| 260 | [The device manager's table, USB hubs, and two of the fuzzer's finds (MaK-WSL/sched, merged after its night test)](260-devices-manager.md) | written | `8c359a8b` (TheKernel `88f106e`) |
| 261 | [Devices plugged into a USB hub while the system runs (MaK-WSL/sched, merged after its night test)](261-devices-usb-hub.md) | written | `860af171` (TheKernel `1636004`) |
| 262 | [Disks told before the power goes, and NVMe disks of 4 KiB blocks (MaK-WSL/sched, merged after its night test)](262-devices-storage.md) | written | `0ba65612` (TheKernel `a1f8000`) |
| 263 | [Programs' output on a busy AArch64 machine, no longer 3200 bytes a second (MaK-WSL/sched, merged after its night test)](263-devices-interrupts.md) | written | `52242f61` (TheKernel `88d8723`) |
| 264 | [The power button (MaK-WSL/sched, merged after its night test)](264-devices-acpi.md) | written | `2ad9558c` (TheKernel `54b38c8`) |
| 265 | [Sound: an Intel HD Audio driver (MaK-WSL/sched, merged after its night test)](265-devices-audio.md) | written | `9ee2d8c8` (TheKernel `208bb2d`) |
| 266 | [Keys typed before the shell's greeting (MaK-WSL/sched, merged after its night test)](266-term-first-keys.md) | written | `875c58a9` |
| 267 | [ab64-test and uefi-menu64-test under load: a boot's time counted from QEMU's start (MaK-WSL/sched, merged after its night test)](267-ab-test-slots.md) | written | `f7ad7604` (TheKernel `c9303c7`) |
| 268 | [Memory: no panic for want of it, objects counted, and a signal before it runs out (TheJat-WSL/ci, merged after its night test)](268-memory-1.md) | written | `0a1a4edc` (TheKernel `b37a9c4`) |
| 269 | [Channels: a call in one step, a wait for room, and no cycles (TheJat-WSL/ci, merged after its night test)](269-ipc-1.md) | written | `3a1f5e00` (TheKernel `1da4a3a`) |
| 270 | [Sealed memory, and programs that share their code with their file (TheJat-WSL/ci, merged after its night test)](270-memory-2.md) | written | `4492a08f` (TheKernel `b277b23`) |
| 271 | [A buddy allocator, each CPU's own frames, and 2 MiB pages (TheJat-WSL/ci, merged after its night test)](271-memory-3.md) | written | `47320572` (TheKernel `3b3129a`) |
| 272 | [Memory objects up to 4 GiB, and a program's data copied only when written (TheJat-WSL/ci, merged after its night test)](272-memory-4.md) | written | `7d7f53c6` (TheKernel `9d2f294`) |
| 273 | [The shared zero page, and a TLB that survives a switch (TheJat-WSL/ci, merged after its night test)](273-memory-5.md) | written | `4cb650c5` (TheKernel `8e6cbf7`) |
| 274 | [Speculation mitigations, and separate tables for programs (TheJat-WSL/ci, merged after its night test)](274-memory-6.md) | written | `92085e8a` (TheKernel `79dd39d`) |
| 275 | [Ports, and services with several threads (TheJat-WSL/ci, merged after its night test)](275-ipc-2.md) | written | `0f8cf826` (TheKernel `aeb84f2`) |
| 276 | [Messages of 16 KiB (TheJat-WSL/ci, merged after its night test)](276-ipc-3.md) | written | `072a0cf8` (TheKernel `ab4273d`) |
| 277 | [The rest of wordexp, and AArch64's long double to its last bits (TheJat-WSL/ci, merged after its night test)](277-libc-1.md) | written | `428c7b11` |
| 278 | [Loopback, UDP and non-blocking sockets from C, poll on sockets, more sockets (TheJat-WSL/ci, merged after its night test)](278-net-1.md) | written | `3c508902` (TheKernel `1f923b0`) |
| 279 | [DHCP, DNS, and the network measured (TheJat-WSL/ci, merged after its night test)](279-net-2.md) | written | `99945866` (TheKernel `fb98ea7`) |
| 280 | [Random first numbers, IP fragments and ICMP errors, and who may listen where (TheJat-WSL/ci, merged after its night test)](280-net-3.md) | written | `a2197ffc` (TheKernel `f530ffe`) |
| 281 | [The card's own work, and the time from the network (TheJat-WSL/ci, merged after its night test)](281-net-4.md) | written | `08a26d52` (TheKernel `de037c6`) |
| 282 | [TaajFS version 8: checked blocks, big files, owners and symbolic links (TheJat-WSL/ci, merged after its night test)](282-taajfs-8.md) | written | `e58cbf6b` (TheKernel `ad43729`) |
| 283 | [What 2026-12-01's night tests taught: half the time was waste (MaK-WSL/sched, merged after its night test)](283-test-lessons.md) | written | `0e348ddc` (TheKernel `9470816`) |
| 284 | [The desktop lane's last items: not built, and why (MaK-WSL/sched, merged after its night test)](284-desktop-rest.md) | written | `ca53fe73` |
| 285 | [K?-blk-stall measured: gone since K91, and a fix that made no difference (MaK-WSL/sched, merged after its night test)](285-blk-stall.md) | written | `b1000359` |
| 286 | [K?-watchdog-under-load's cause: a new memory object's frames were zeroed inside the frame allocator's IrqLock, so bigobj's 1.5 GiB held CPU 0's interrupts off for 0.5-3 s and a service pinged then missed init's watchdog. Zeroed after the lock now; the kernel says when CPU 0 goes 250 ms without a tick. Measured against the kernel without it.](286-watchdog-under-load.md) | written | `a1ec34a9` (TheKernel `ae1c9b6`) |
| 287 | [K10: several disk requests at once. The block protocol lets a driver answer in any order (each request has its own reply channel; FLUSH waits for the writes before it; INFO says the depth), and `blk` and `nvme` take 8 at a time through `serve_queued`. 8 reads sent together took 8.8 ms against 10.7 ms one at a time under QEMU. K8 done with it; AHCI's NCQ left as K9. K?-watchdog-under-load's leftovers measured and closed.](287-disk-queue.md) | written | `b846cbef` (TheKernel `ad706f1`) |
| 288 | [K9: NCQ - a SATA disk with 8 commands in flight (MaK-WSL/sched, merged after its night test)](288-ahci-ncq.md) | written | `00020c99` (TheKernel `24947ab`) |
| 289 | [K?-night-keep-logs: a failed try's logs kept before the retry (MaK-WSL/sched, merged after its night test)](289-night-keep-logs.md) | written | `aa0bb81a` |
| 290 | [K76, K12: several disks, and the installer chooses among them (MaK-WSL/sched, merged after its night test)](290-devices-disks.md) | written | `47af8d16` (TheKernel `93a215a`) |
| 291 | [K195 measured and closed; K191's several timers (MaK-WSL/sched, merged after its night test)](291-sched-2.md) | written | `fbe569c2` (TheKernel `9863fc3`) |
| 292 | [K48's microphone and K47's audio service: recording, and several programs at once (MaK-WSL/sched, merged after its night test)](292-audio-2.md) | written | `1d0262e0` (TheKernel `393e649`) |
| 293 | [K191's last part: `poll` and `select` wait to the nanosecond (MaK-WSL/sched, merged after its night test)](293-poll-ns.md) | written | `961d2092` (TheKernel `98f215f`) |
| 294 | [K133 on AArch64: the boot menu, its command line through the device tree (MaK-WSL/sched, merged after its night test)](294-boot-menu-a64.md) | written | `9cdbf4e6` (TheKernel `2985373`) |
| 295 | [The night of 2026-12-01: fifteen grouped branches, and what only the night's checks saw (TheJat-WSL/ci, merged after its night test)](295-night-2026-12-01.md) | written | `58b94908` (TheKernel `70bc919`) |
| 296 | [Services described in files, `service`, and shutdown in order (TheJat-WSL/ci, merged after its night test)](296-services-1.md) | written | `29968db5` (TheKernel `975b2c4`) |
| 297 | [Every service watched, and a request that kills one refused (TheJat-WSL/ci, merged after its night test)](297-services-2.md) | written | `190156f1` |
| 298 | [Switching off asked apart, and a manifest per program (TheJat-WSL/ci, merged after its night test)](298-services-3.md) | written | `515f1c6b` (TheKernel `707289b`) |
| 299 | [init started again: keeper, the first process (TheJat-WSL/ci, merged after its night test)](299-services-4.md) | written | `a8e4a821` (TheKernel `fd5f5f9`) |
| 300 | [Open files and watches outlive the file service (TheJat-WSL/ci, merged after its night test)](300-services-5.md) | written | `4d3dd1c2` (TheKernel `8b63d87`) |
| 301 | [The machine's settings, and an audit log (TheJat-WSL/ci, merged after its night test)](301-services-6.md) | written | `f10da784` (TheKernel `386eb0a`) |
| 302 | [The kernel's log behind a right, and one copy per message (TheJat-WSL/ci, merged after its night test)](302-ipc-4.md) | written | `8a9de830` (TheKernel `4f320b8`) |
| 303 | [An interface description language, versions, an ABI check, and pages (TheJat-WSL/ci, merged after its night test)](303-ipc-5.md) | written | `fecdd3e1` (TheKernel `f342817`) |
| 304 | [Every protocol described (TheJat-WSL/ci, merged after its night test)](304-ipc-6.md) | written | `d26ed3f5` |
| 305 | [Each CPU's own small blocks in the kernel heap, and private mappings copied on write (TheJat-WSL/ci, merged after its night test)](305-memory-7.md) | written | `90bcbe72` (TheKernel `1237e2b`) |
| 306 | [Page tables of any shape, the page size asked, PCI Express on AArch64, and DMA that does not see the caches (TheJat-WSL/ci, merged after its night test)](306-arch-2.md) | written | `7c02f42a` (TheKernel `627c8e4`) |
| 307 | [A generic pager, pages given back when memory is short, and swap (TheJat-WSL/ci, merged after its night test)](307-memory-8.md) | written | `983d7701` (TheKernel `75a7fe8`) |
| 308 | [K65: a server lent its client's priority for a call (MaK-WSL/sched, merged after its night test)](308-lent-priority.md) | written | `9e4cae6f` (TheKernel `e9071d8`) |
| 309 | [The night test's lessons of 2026-12-03: a part's mark after the prompt, and the menu test's slot (ci/ci, merged after its night test)](309-test-lessons.md) | written | `bcd53eff` (TheKernel `0b3ba3d`) |
| 310 | [The link noticed, a web server for more than one at a time, and a routing table (TheJat-WSL/ci, merged after its night test)](310-net-5.md) | written | `cad3e023` (TheKernel `9196963`) |
| 311 | [TCP's window scale, timestamps, selective acknowledgments and keepalive (TheJat-WSL/ci, merged after its night test)](311-net-6.md) | written | `2806024b` (TheKernel `e7c912e`) |
| 312 | [Frames through shared rings (TheJat-WSL/ci, merged after its night test)](312-net-6b.md) | written | `abdc33f2` (TheKernel `25887be`) |
| 313 | [Swap, encrypted (TheJat-WSL/ci, merged after its night test)](313-crypto-2.md) | written | `927f6ef7` (TheKernel `551cb3b`) |
| 314 | [A call on the caller's CPU both ways (K192, K199), the night's stalls explained, and the firmware that hangs (MaK-WSL/sched, merged after its night test)](314-sched-5.md) | written | `22322ba1` (TheKernel `daba821`) |
| 315 | [Scheduling contexts, classes and shares between processes (K97-K100) (MaK-WSL/sched, merged after its night test)](315-sched-contexts-2.md) | written | `df658b57` (TheKernel `41ec9fc`) |
| 316 | [A kernel that runs where it is put, programs at random places, and installed disks that boot by BIOS (K135, K25, K132/K134) (MaK-WSL/sched, merged after its night test)](316-boot-3.md) | written | `bc018e28` (TheKernel `7c8e450`) |
| 317 | [The serial port's own interrupt, a queue per CPU, and an IOMMU (K22, K79, K27, K80) (MaK-WSL/sched, merged after its night test)](317-devices-irq-dma.md) | written | `caa6c601` (TheKernel `23ea7a8`) |
| 318 | [USB as a bus, and USB 3 hubs (K78, K2) (MaK-WSL/sched, merged after its night test)](318-devices-usb-2.md) | written | `14ee9245` (TheKernel `bcdd79f`) |
| 319 | [IPv6 (TheJat-WSL/ci, merged after its night test)](319-net-7.md) | written | `4095ac6f` (TheKernel `7eb422c`) |
| 320 | [/mnt: a FAT volume on a second disk (TheJat-WSL/ci, merged after its night test)](320-files-1.md) | written | `0e359dd6` (TheKernel `1c25c77`) |
| 321 | [Hard links: TaajFS version 9 (TheJat-WSL/ci, merged after its night test)](321-taajfs-9.md) | written | `cefd0c3b` |
| 322 | [Several disk requests in flight, and a page cache shared with programs (TheJat-WSL/ci, merged after its night test)](322-taajfs-10.md) | written | `0498784b` (TheKernel `e09f3f4`) |
| 323 | [Sockets that outlive the network service, and TLS 1.3 (TheJat-WSL/ci, merged after its night test)](323-net-8.md) | written | `e0461ca1` (TheKernel `66fc875`) |
| 324 | [Packages: a signed format, and the test disks made of them (TheJat-WSL/ci, merged after its night test)](324-crypto-1.md) | written | `4c310991` |
| 325 | [Tier 1 on both CPUs: the table, and six tests more on AArch64 (TheJat-WSL/ci, merged after its night test)](325-arch-3.md) | written | `1d288a12` (TheKernel `37f6582`) |
| 326 | [What the night of 2026-12-04 taught: a full disk, a sleeping machine, and six parts that failed once (TheJat-WSL/ci, merged after its night test)](326-test-lessons-2.md) | written | `a1771094` (TheKernel `b6dca27`) |
| 327 | [The keyring: keys a program may use but never read (TheJat-WSL/ci, merged after its night test)](327-crypto-2b.md) | written | `4ae5ae36` (TheKernel `d49e7a2`) |
| 328 | [Files while the disk's driver is stopped as hung (TheJat-WSL/ci, merged after its night test)](328-services-7.md) | written | `07935560` (TheKernel `1aa9ece`) |
| 329 | [Flaky parts found before the night does, and a night that slept (TheJat-WSL/ci, merged after its night test)](329-ci-2.md) | written | `912a632e` |
| 330 | [Our own ISO writer (TheJat-WSL/ci, merged after its night test)](330-iso-1.md) | written | `455306b8` (TheKernel `3246dc3`) |
| 331 | [A yield gives the CPU away again, three faults on main, and a race in the log test (sched-yield) (MaK-WSL/sched, merged after its night test)](331-sched-yield.md) | written | `6eb2f770` (TheKernel `ed2cad1`) |
| 332 | [What the night's test64 runs found (2026-12-03) (MaK-WSL/sched, merged after its night test)](332-test-day-fixes.md) | written | `ffdcac0e` (TheKernel `e7862f7`) |
| 333 | [zlib on TheTaaJ's disk, for programs compiled there (TheJat-WSL/ci, merged after its night test)](333-ports-zlib.md) | written | `7da84556` (TheKernel `a873341`) |
| 334 | [NASM on TheTaaJ: the BIOS loader's assembler runs there (TheJat-WSL/ci, merged after its night test)](334-ports-nasm.md) | written | `3affcd03` (TheKernel `9365e17`) |
| 335 | [patch: a diff applied, on TheTaaJ (TheJat-WSL/ci, merged after its night test)](335-ports-patch.md) | written | `c4e3db90` (TheKernel `252f125`) |
| 336 | [Rust's std on TheTaaJ (TheJat-WSL/ci, merged after its night test)](336-std-1.md) | written | `e19e3996` (TheKernel `d2a8acd`) |
| 337 | [Panics that unwind, in Rust and C++ alike (TheJat-WSL/ci, merged after its night test)](337-std-2.md) | written | `76e0ccbe` |
| 338 | [keyd's lines after the shell's prompt (TheJat-WSL/ci, merged after its night test)](338-keyring-test-2.md) | written | `cdc0f470` (TheKernel `b9b4197`) |
| 339 | [One shell language: the keyboard's shell reads sh (J82) (MaK-WSL/sched, merged after its night test)](339-shell-1.md) | written | `780cd8a9` (TheKernel `2511085`) |
| 340 | [LLVM 23 on TheTaaJ, for rustc (TheJat-WSL/ci, merged after its night test)](340-llvm-23b.md) | written | `6b4edda4` (TheKernel `e5be72e`) |
| 341 | [termios: a C program sets the terminal's modes and asks its size (J85) (MaK-WSL/sched, merged after its night test)](341-shell-2.md) | written | `b611b923` (TheKernel `e66f822`) |
| 342 | [A pager, and help a command at a time (J48) (MaK-WSL/sched, merged after its night test)](342-shell-3.md) | written | `3ccd4867` |
| 343 | [httpd and fileman, started in another directory, looked for their files there (whole-paths) (MaK-WSL/sched, merged after its night test)](343-whole-paths.md) | written | `8501bd9a` (TheKernel `72ae22b`) |
| 344 | [The vector registers kept per thread: XSAVE (sched-6) (ci/ci, merged after its night test)](344-sched-6.md) | written | `642ff6a9` (TheKernel `8b7f74f`) |
| 345 | [An event being written was counted lost by `trace`; the kill test's kills landed in logd's writes (trace-read) (ci/ci, merged after its night test)](345-trace-read.md) | written | `883fdc45` (TheKernel `42e8ca8`) |
| 346 | [PCI on AArch64: bridges, messages through GICv3's ITS, and I/O ports; DMA memory uncached for devices that do not see the caches (arch-k207) (ci/ci, merged after its night test)](346-arch-k207.md) | written | `883e5617` (TheKernel `1376357`) |
| 347 | [rustc on TheTaaJ (TheJat-WSL/ci, merged after its night test)](347-rustc-1.md) | written | `459b1082` (TheKernel `2ea85d4`) |
| 348 | [Upstream's code numbered at a merge, and a test that depended on rust-src (TheJat-WSL/ci, merged after its night test)](348-fix-rustc-patch.md) | written | `838ec68d` (TheKernel `5e3f5d3`) |
| 349 | [Secure Boot's second half and measured boot (boot-4, K107) (ci/ci, merged after its night test)](349-boot-4.md) | written | `918aaa39` (TheKernel `4e6a222`) |
| 350 | [Five-level paging, and AArch64's bigger pages (arch-k205, K205) (ci/ci, merged after its night test)](350-arch-k205.md) | written | `fd8b6c5f` (TheKernel `e6d9ea7`) |
| 351 | [What boot-4's test64 found: a self-test that judged a busy machine, and sound behind the disk (test-day-fixes-2) (ci/ci, merged after its night test)](351-test-day-fixes-2.md) | written | `34bfb776` (TheKernel `3c99c7f`) |
| 352 | [A voice, and the screen reader (desktop-2, K127) (ci/ci, merged after its night test)](352-desktop-2.md) | written | `2daac977` (TheKernel `b1e4f82`) |
| 353 | [Checks before the night: room on the test disks, and a branch's own parts (night-checks) (ci/ci, merged after its night test)](353-night-checks.md) | written | `5ebb1c21` (TheKernel `02a958c`) |
| 354 | [TheTaaJ, explained: a book of everything built so far (TheJat-WSL/ci, merged after its night test)](354-documentation.md) | written | `cd4413f9` |
| 355 | [The layers on one page, and the stale lines the book found (TheJat-WSL/files, merged after its night test)](355-docs-fixes.md) | written | `9ad2c469` (TheKernel `4f79486`) |
| 356 | [Moving by words at the shell's prompt (word-move) (ci/ci, merged after its night test)](356-word-move.md) | written | `3dd10165` (TheKernel `8a73d0c`) |
| 357 | [Packages kept whole and shown read-only at /system: packagefs (pkgfs-1) (TheJat-WSL/files, merged after its night test)](357-pkgfs-1.md) | written | `796b7d1c` (TheKernel `330b839`) |
| 358 | [Attributes: small typed values kept with a file, TaajFS version 10 (attrs-1) (TheJat-WSL/files, merged after its night test)](358-attrs-1.md) | written | `5d2a728d` (TheKernel `f077e10`) |
| 359 | [No conflict markers left by a merge (merge-marker-check) (MaK-WSL/night, merged after its night test)](359-merge-marker-check.md) | written | `784f6df0` (TheKernel `d150543`) |
| 360 | [Night batches: merge-item.py --batch, journal-check, the runner (night-batch-tools) (MaK-WSL/night, merged after its night test)](360-night-batch-tools.md) | written | `1768144c` (TheKernel `d150543`) |
| 361 | [The night runner survives GitHub dropping it; queue-check runs the tests that type a changed program (night-checks-2) (MaK-WSL/night, merged after its night test)](361-night-checks-2.md) | written | `4abec14c` (TheKernel `d150543`) |
| 362 | [The night's master order (night-order) (MaK-WSL/night, merged after its night test)](362-night-order.md) | written | `266bfac5` (TheKernel `d150543`) |
| 363 | [A cheaper save of the vector registers at a switch: xsavec64 (sched-15, K254's next step) (MaK-WSL/night, merged after its night test)](363-sched-15.md) | written | `fea204c6` (TheKernel `d150543`) |
| 364 | [A kernel thread's vector registers neither saved nor loaded at a switch (sched-16, K254) (MaK-WSL/night, merged after its night test)](364-sched-16.md) | written | `2a768d59` (TheKernel `d150543`) |
| 365 | [Groups of processes sharing one share (sched-17, K100) (MaK-WSL/night, merged after its night test)](365-sched-17.md) | written | `1abe966e` (TheKernel `d150543`) |
| 366 | [Groups of processes made and handed over: SCHED_GROUP_CREATE and startup's GROUP (sched-18, K100) (MaK-WSL/night, merged after its night test)](366-sched-18.md) | written | `510d5f6e` (TheKernel `d150543`) |
| 367 | [init's services and sessions groups, the shell's job groups (sched-20, K100) (MaK-WSL/night, merged after its night test)](367-sched-20.md) | written | `12d915bd` (TheKernel `d150543`) |
| 368 | [Overflow checks in the kernel's release build (sched-19, K277) (MaK-WSL/night, merged after its night test)](368-sched-19.md) | written | `334aeadc` (TheKernel `d150543`) |
| 369 | [Spectre v1 gadgets in the system-call paths: surveyed, masked, and checked for (sched-21, K278) (MaK-WSL/night, merged after its night test)](369-sched-21.md) | written | `40416a62` (TheKernel `d150543`) |
| 370 | [CPUs past 64 named by programs: SCHED_AFFINITY with a buffer (sched-22, K258) (MaK-WSL/night, merged after its night test)](370-sched-22.md) | written | `fe293e8a` (TheKernel `d150543`) |
| 371 | [Futexes in shared memory (sched-7, K211) (MaK-WSL/night, merged after its night test)](371-sched-7.md) | written | `0eca81de` (TheKernel `d150543`) |
| 372 | [Robust mutexes between programs: the kernel walks a dying thread's list (sched-23, K211) (MaK-WSL/night, merged after its night test)](372-sched-23.md) | written | `38e4a37a` (TheKernel `d150543`) |
| 373 | [The smp self-test says which CPU was missing, and whether it was stuck or late (smp-selftest) (MaK-WSL/night, merged after its night test)](373-smp-selftest.md) | written | `df681f5b` (TheKernel `d150543`) |
| 374 | [A program's start taken apart, and big tools' load timed (spawn-1, K212 step 1, K265) (MaK-WSL/night, merged after its night test)](374-spawn-1.md) | written | `6321b433` (TheKernel `141857e`) |
| 375 | [The user's items of 2026-12-09 in TheJat-WSL's lanes (lanes-1) (MaK-WSL/night, merged after its night test)](375-lanes-1.md) | written | `e04af67d` (TheKernel `141857e`) |
| 376 | [trap, alias, the rest of POSIX's builtins, local and pipefail (sh-1) (MaK-WSL/night, merged after its night test)](376-sh-1.md) | written | `c33d0069` (TheKernel `141857e`) |
| 377 | [printf's octal escapes as bytes, and rename's documentation as it is (sh-fixes-1) (MaK-WSL/night, merged after its night test)](377-sh-fixes-1.md) | written | `0d6ef149` (TheKernel `141857e`) |
| 378 | [A command substitution keeps its bytes (sh-fixes-2) (MaK-WSL/night, merged after its night test)](378-sh-fixes-2.md) | written | `35563c4d` (TheKernel `141857e`) |
| 379 | [A round trip taken apart, and a call's handle looked up once (ipc-fast-1) (MaK-WSL/night, merged after its night test)](379-ipc-fast-1.md) | written | `e63379a1` (TheKernel `141857e`) |
| 380 | [A wait whose deadline is gone answers at once (portwait-1) (MaK-WSL/night, merged after its night test)](380-portwait-1.md) | written | `05faa93a` (TheKernel `141857e`) |
| 381 | [A sandbox-escape fuzzer, and Linux's bug kinds checked against TheTaaJ (escape-1) (MaK-WSL/night, merged after its night test)](381-escape-1.md) | written | `f6d10c4b` (TheKernel `141857e`) |
| 382 | [A soak test, faults at random moments, and the same faults on Linux (soak-1) (MaK-WSL/night, merged after its night test)](382-soak-1.md) | written | `2641c59e` (TheKernel `141857e`) |
| 383 | [settingsd's log leaves out private values (settings-private-1) (MaK-WSL/night, merged after its night test)](383-settings-private-1.md) | written | `2a2da1c7` (TheKernel `141857e`) |
| 384 | [posix_spawn sends a group of processes (spawn-group-1, K100) (MaK-WSL/night, merged after its night test)](384-spawn-group-1.md) | written | `13e203bd` (TheKernel `141857e`) |
| 385 | [Ninja on TheTaaJ (ninja-1) (MaK-WSL/night, merged after its night test)](385-ninja-1.md) | written | `a7c00fcd` (TheKernel `141857e`) |
| 386 | [Git on TheTaaJ: upstream git 2.56.1, built for it, making repositories any git reads (git-1, K260 first step) (MaK-WSL/night, merged after its night test)](386-git-1.md) | written | `f25bea21` (TheKernel `141857e`) |
| 387 | [The night's batch 3, its test failures fixed (night-b3) (MaK-WSL/night, merged after its night test)](387-night-b3.md) | written | `fa22970e` (TheKernel `141857e`) |
| 388 | [Where a boot's time goes, again, and the self-tests only when asked for (boot-5, K259 steps 1-2) (MaK-WSL/night, merged after its night test)](388-boot-5.md) | written | `73c59e38` (TheKernel `494834f`) |
| 389 | [What the system is and runs on: sysinfo, lsdev and an About page (sysinfo-1, K227) (MaK-WSL/night, merged after its night test)](389-sysinfo-1.md) | written | `c9a78e05` (TheKernel `494834f`) |
| 390 | [The last boot's crash, kept through a power-off: the loader's side (crash-rec-1, K224) (MaK-WSL/night, merged after its night test)](390-crash-rec-1.md) | written | `7e6055d1` (TheKernel `494834f`) |
| 391 | [A panic's last words, kept by the firmware (crash-words-1) (MaK-WSL/night, merged after its night test)](391-crash-words-1.md) | written | `b8f2421e` (TheKernel `494834f`) |
| 392 | [Every way the kernel stops leaves its last words in the firmware (crash-words-2, K224) (MaK-WSL/night, merged after its night test)](392-crash-words-2.md) | written | `92f340df` (TheKernel `494834f`) |
| 393 | [The AArch64 kernel writes its crash record to the firmware too (crash-rec-2, K224) (MaK-WSL/night, merged after its night test)](393-crash-rec-2.md) | written | `dae74720` (TheKernel `494834f`) |
| 394 | [The debugger's kernel side, 1: stable thread ids, a thread list, start stopped, detach (debug-kernel-1) (MaK-WSL/night, merged after its night test)](394-debug-kernel-1.md) | written | `f762ce9e` (TheKernel `494834f`) |
| 395 | [Starting a program stopped through init, and the debugger-ends test (debug-init-stopped) (MaK-WSL/night, merged after its night test)](395-debug-init-stopped.md) | written | `655db393` (TheKernel `494834f`) |
| 396 | [The debugger's kernel side, 2: hardware single-step, breakpoints and watchpoints (debug-kernel-2) (MaK-WSL/night, merged after its night test)](396-debug-kernel-2.md) | written | `e1268760` (TheKernel `494834f`) |
| 397 | [Exec that keeps the pid, step 1: the rules, host-tested (j57-1) (MaK-WSL/night, merged after its night test)](397-j57-1.md) | written | `52ddbc61` (TheKernel `494834f`) |
| 398 | [Exec that keeps the pid, step 2: the process record on the rules (j57-2) (MaK-WSL/night, merged after its night test)](398-j57-2.md) | written | `45798549` (TheKernel `494834f`) |
| 399 | [Exec that keeps the pid, step 3: PROCESS_PREPARE (j57-3) (MaK-WSL/night, merged after its night test)](399-j57-3.md) | written | `54e2fab0` (TheKernel `494834f`) |
| 400 | [Exec that keeps the pid, step 4: PROCESS_EXEC (j57-4) (MaK-WSL/night, merged after its night test)](400-j57-4.md) | written | `47092928` (TheKernel `494834f`) |
| 401 | [Exec that keeps the pid, step 5: init, libc and a boot test (j57-5) (MaK-WSL/night, merged after its night test)](401-j57-5.md) | written | `39c2ac55` (TheKernel `494834f`) |
| 402 | [Exec that keeps the pid, step 6: init can read an exec's request (j57-6) (MaK-WSL/night, merged after its night test)](402-j57-6.md) | written | `7f263498` (TheKernel `494834f`) |
| 403 | [The debugger and exec, joined (debug-kernel-2-j57) (MaK-WSL/night, merged after its night test)](403-debug-kernel-2-j57.md) | written | `efc6c595` (TheKernel `494834f`) |
| 404 | [Windows that outlive the display, and 32 of them (desktop-3, K204) (MaK-WSL/night, merged after its night test)](404-desktop-3.md) | written | `7ad996fa` (TheKernel `494834f`) |
| 405 | [What the GPU is sent: only what changed, in one go (gpu-2, K229's first step) (MaK-WSL/night, merged after its night test)](405-gpu-2.md) | written | `83a967b7` (TheKernel `494834f`) |
| 406 | [A light theme, snapping, virtual desktops (desktop-4, K231 and K233's first steps) (MaK-WSL/night, merged after its night test)](406-desktop-4.md) | written | `2b1f5e76` (TheKernel `494834f`) |
| 407 | [German and French keyboards, dead keys; a media player; the browser's design; two screens measured (desktop-5, K234, K236, K235, K232) (MaK-WSL/night, merged after its night test)](407-desktop-5.md) | written | `4bee9c0a` (TheKernel `494834f`) |
| 408 | [Two monitors on one GPU, a scale each; the screens' memory in pieces (desktop-6, K232) (MaK-WSL/night, merged after its night test)](408-desktop-6.md) | written | `8ca4dee2` (TheKernel `494834f`) |
| 409 | [Input methods: Chinese typed as pinyin, through a window of its own (ime-1, K234) (MaK-WSL/night, merged after its night test)](409-ime-1.md) | written | `411a3dd4` (TheKernel `494834f`) |
| 410 | [A software rasteriser with OpenGL ES 2's model, and the paths to a GPU (gl-1, K230) (MaK-WSL/night, merged after its night test)](410-gl-1.md) | written | `ad6dfcd2` (TheKernel `494834f`) |
| 411 | [HTML read and laid out: `browse`, a reader of local pages (browse-1, K235) (MaK-WSL/night, merged after its night test)](411-browse-1.md) | written | `4b116c9e` (TheKernel `494834f`) |
| 412 | [desktop-7: the lost "/" and "." found (a test's), a GPU's screens' memory sized by its outputs, and a clock and a calendar (K232, K236) (MaK-WSL/night, merged after its night test)](412-desktop-7.md) | written | `91628abf` (TheKernel `494834f`) |
| 413 | [desktop-8: a display controller's screens' budget given back when freed, and a GPU driver started again on the same screen (K232) (MaK-WSL/night, merged after its night test)](413-desktop-8.md) | written | `978fa281` (TheKernel `494834f`) |
| 414 | [A stable toolkit, its lock, and a guide for app makers (toolkit-1) (MaK-WSL/night, merged after its night test)](414-toolkit-1.md) | written | `634af93f` (TheKernel `494834f`) |
| 415 | [desktop-9: the toolkit's gaps filled - a grid, a large label, attention and notices, a timed wait (toolkit 1.1); clock and calendar on them (K236, K275) (MaK-WSL/night, merged after its night test)](415-desktop-9.md) | written | `812ee234` (TheKernel `494834f`) |
| 416 | [browse-2: a CSS subset, pictures and forward for TheTaaJ's own reader (K235) (MaK-WSL/night, merged after its night test)](416-browse-2.md) | written | `35ad6a61` (TheKernel `494834f`) |
| 417 | [ime-2: a second input method - Devanagari by transliteration, its words shaped as HarfBuzz shapes them (K234) (MaK-WSL/night, merged after its night test)](417-ime-2.md) | written | `1db9112c` (TheKernel `494834f`) |
| 418 | [browse-3: pages from the web, and forms, for TheTaaJ's own reader (K235) (MaK-WSL/night, merged after its night test)](418-browse-3.md) | written | `c9e17de7` (TheKernel `494834f`) |
| 419 | [text-1: small TrueType text drawn better (K231) (MaK-WSL/night, merged after its night test)](419-text-1.md) | written | `f22ba1df` (TheKernel `494834f`) |
| 420 | [Programs and GL ES 2's API for the software rasteriser (gl-2, K230) (MaK-WSL/night, merged after its night test)](420-gl-2.md) | written | `0d23c4f3` (TheKernel `494834f`) |
| 421 | [Hard float for every program (hardfloat-1) (MaK-WSL/night, merged after its night test)](421-hardfloat-1.md) | written | `29d8ca4a` (TheKernel `494834f`) |
| 422 | [Chapter 15's code quotes brought back to the code (docs-ch15-quotes) (MaK-WSL/night, merged after its night test)](422-docs-ch15-quotes.md) | written | `dd029da1` (TheKernel `494834f`) |
| 423 | [RISC-V 64: the third architecture, as far as threads (arch-riscv64) (MaK-WSL/night, merged after its night test)](423-arch-riscv64.md) | written | `11e14d96` (TheKernel `494834f`) |
| 424 | [RISC-V 64: the other harts (arch-riscv64-2) (MaK-WSL/night, merged after its night test)](424-arch-riscv64-2.md) | written | `0a9ffaec` (TheKernel `494834f`) |
| 425 | [RISC-V 64: a stack for running out, per hart (arch-riscv64-3) (MaK-WSL/night, merged after its night test)](425-arch-riscv64-3.md) | written | `f8d3d67e` (TheKernel `494834f`) |
| 426 | [RISC-V 64: user mode, the kernel's half (arch-riscv64-4) (MaK-WSL/night, merged after its night test)](426-arch-riscv64-4.md) | written | `8871afac` (TheKernel `494834f`) |
| 427 | [RISC-V 64: a program's floating-point registers, and the idle loop's halt (arch-riscv64-5) (MaK-WSL/night, merged after its night test)](427-arch-riscv64-5.md) | written | `56f9f3fe` (TheKernel `494834f`) |
| 428 | [RISC-V 64: the programs and the C library built for it (user-riscv64-1) (MaK-WSL/night, merged after its night test)](428-user-riscv64-1.md) | written | `0da09517` (TheKernel `494834f`) |
| 429 | [RISC-V 64: the first programs, built into the kernel (user-riscv64-2) (MaK-WSL/night, merged after its night test)](429-user-riscv64-2.md) | written | `53bc4bed` (TheKernel `494834f`) |
| 430 | [RISC-V 64: the virtio devices, and a disk driven from user mode (rv-devices-1) (MaK-WSL/night, merged after its night test)](430-rv-devices-1.md) | written | `1bd02507` (TheKernel `494834f`) |
| 431 | [RISC-V 64: init, the serial terminal and the shell (rv-devices-2) (MaK-WSL/night, merged after its night test)](431-rv-devices-2.md) | written | `37aa7705` (TheKernel `494834f`) |
| 432 | [RISC-V 64, a screen, input and power (rv-screen-1) (MaK-WSL/night, merged after its night test)](432-rv-screen-1.md) | written | `909d5bce` (TheKernel `494834f`) |
| 433 | [RISC-V 64, a disk of its own programs (rv-disk-1) (MaK-WSL/night, merged after its night test)](433-rv-disk-1.md) | written | `4e54883d` (TheKernel `494834f`) |
| 434 | [RISC-V 64, the AIA: device messages for PCI (rv-aia-1) (MaK-WSL/night, merged after its night test)](434-rv-aia-1.md) | written | `4adc2335` (TheKernel `494834f`) |
| 435 | [The IOMMU everywhere: AMD-Vi, ARM's SMMUv3, several VT-d units, and the disk drivers on clients' memory (iommu-2: K221, K80's rest) (MaK-WSL/night, merged after its night test)](435-iommu-2.md) | written | `e78dd7ec` (TheKernel `494834f`) |
| 436 | [VT-d's scopes followed through bridges: the graphics unit, RMRRs behind root ports (iommu-3: K27/K221's rest for Intel GPUs) (MaK-WSL/night, merged after its night test)](436-iommu-3.md) | written | `0f60212e` (TheKernel `494834f`) |
| 437 | [iommu-4: what only the superseded branches had - edu on AArch64, the GICv2m line, AHCI's PRD limits (K27, K80) (MaK-WSL/night, merged after its night test)](437-iommu-4.md) | written | `65efb692` (TheKernel `494834f`) |
| 438 | [RISC-V 64, the IOMMU: each PCI device's DMA and messages confined (rv-iommu-1) (MaK-WSL/night, merged after its night test)](438-rv-iommu-1.md) | written | `ee767b71` (TheKernel `494834f`) |
| 439 | [RISC-V 64, the IOMMU as a PCI function (rv-iommu-2) (MaK-WSL/night, merged after its night test)](439-rv-iommu-2.md) | written | `d457aca6` (TheKernel `494834f`) |
| 440 | [RISC-V 64, address-space tags (rv-asid-1) (MaK-WSL/night, merged after its night test)](440-rv-asid-1.md) | written | `3031d2b6` (TheKernel `494834f`) |
| 441 | [RISC-V 64, a page given to a program fences one hart (rv-fill-fence-1) (MaK-WSL/night, merged after its night test)](441-rv-fill-fence-1.md) | written | `09b42a16` (TheKernel `494834f`) |
| 442 | [LoongArch64, the first step: exceptions, the TLB refill, the timer, threads (arch-loongarch64) (MaK-WSL/night, merged after its night test)](442-arch-loongarch64.md) | written | `682f389b` (TheKernel `494834f`) |
| 443 | [The boot lane and Era 28's ports, joined for the night (boot-arch-join) (MaK-WSL/night, merged after its night test)](443-boot-arch-join.md) | written | `3b11e3dd` (TheKernel `494834f`) |
| 444 | [K45's job control on RISC-V and LoongArch: checked, and the RISC-V test ready (boot-arch-join) (MaK-WSL/night, merged after its night test)](444-k45-rv.md) | written | `f526ac30` (TheKernel `494834f`) |
| 445 | [K?-blk-stall's close-out: not seen since entry 314 - every stop of `blk` came after the machine stood still (MaK-WSL/night, merged after its night test)](445-blk-stall-2.md) | written | `be45fb30` (TheKernel `494834f`) |
| 446 | [K?-oom-stall: one `mmap(PROT_NONE)` of 64 GiB walked 16M pages with interrupts off (MaK-WSL/night, merged after its night test)](446-oom-stall-1.md) | written | `b9a4aa33` (TheKernel `494834f`) |
| 447 | [K?-long-unmap: `munmap` gives up its locks between chunks, its addresses held back meanwhile (MaK-WSL/night, merged after its night test)](447-long-unmap-1.md) | written | `906bbe9f` (TheKernel `494834f`) |
| 448 | [K?-long-unmap, the rest: `mprotect` and `MADV_DONTNEED` walk in chunks, the part walked marked (MaK-WSL/night, merged after its night test)](448-long-unmap-2.md) | written | `c3651acc` (TheKernel `494834f`) |
| 449 | [The shell before the network (boot-6, K259 steps 3-4) (MaK-WSL/night, merged after its night test)](449-boot-6.md) | written | `b54d6702` (TheKernel `494834f`) |
| 450 | [The BIOS loader moves the kernel too (boot-7, K135's BIOS half) (MaK-WSL/night, merged after its night test)](450-boot-7.md) | written | `d18b0985` (TheKernel `494834f`) |
| 451 | [A boot as a chart: init's start times, and boot-timeline.py's chart, saved boots and self-test (boot-8, K259 step 1) (MaK-WSL/night, merged after its night test)](451-boot-8.md) | written | `2d4ae2ec` (TheKernel `494834f`) |
| 452 | [sysinfo-1's follow-up: the whole text, two keys listed, and the commit's day (sysinfo-1b, K227) (MaK-WSL/night, merged after its night test)](452-sysinfo-1b.md) | written | `e3ea6f92` (TheKernel `494834f`) |
| 453 | [The system log never takes the last of the disk (logd-space-1) (MaK-WSL/night, merged after its night test)](453-logd-space-1.md) | written | `9f4ea8ca` (TheKernel `494834f`) |
| 454 | [The AArch64 timer self-tests held to what a correct kernel prints after a host stall (MaK-WSL/night, merged after its night test)](454-selftest-bounds-1.md) | written | `2affa561` (TheKernel `494834f`) |
| 455 | [Job control, first part: job specs, `fg`, and Ctrl+Z sent (k45-prep-1) (MaK-WSL/night, merged after its night test)](455-k45-prep-1.md) | written | `399337f8` (TheKernel `494834f`) |
| 456 | [Job control, the kernel half: a process held stopped (k45-kernel-1) (MaK-WSL/night, merged after its night test)](456-k45-kernel-1.md) | written | `765c6f47` (TheKernel `494834f`) |
| 457 | [Job control: a wait that never waits - NOHANG (k45-kernel-2) (MaK-WSL/night, merged after its night test)](457-k45-kernel-2.md) | written | `2f60f5e2` (TheKernel `494834f`) |
| 458 | [Job control, the shell's half: Ctrl+Z, `fg`, `bg` (k45-shell-1) (MaK-WSL/night, merged after its night test)](458-k45-shell-1.md) | written | `85e067a2` (TheKernel `494834f`) |
| 459 | [What the machine is, as files: /proc/cpuinfo, /proc/devices and /proc/version (sysinfo-2) (MaK-WSL/night, merged after its night test)](459-sysinfo-2.md) | written | `4130f6f6` (TheKernel `494834f`) |
| 460 | [The host's gdb debugging a program on TheTaaJ (debug-server-1) (MaK-WSL/night, merged after its night test)](460-debug-server-1.md) | written | `685de82a` (TheKernel `494834f`) |
| 461 | [A program started by debug or debugserver prints where it should (start-stdout-1) (MaK-WSL/night, merged after its night test)](461-start-stdout-1.md) | written | `c7a9e5fb` (TheKernel `494834f`) |
| 462 | [debugserver on the kernel's new debugging calls (debug-server-2) (MaK-WSL/night, merged after its night test)](462-debug-server-2.md) | written | `bb00ed5a` (TheKernel `494834f`) |
| 463 | [waitpid reports stopped and continued children (waitpid-events-1, K45) (MaK-WSL/night, merged after its night test)](463-waitpid-events-1.md) | written | `550fdaf5` (TheKernel `494834f`) |
| 464 | [The night's batch 2, built (night-b2) (MaK-WSL/night, merged after its night test)](464-night-b2.md) | written | `fda8e0f4` (TheKernel `494834f`) |
| 465 | [ctest's lost child: a signal handler that waited for its own thread's lock, and an end told in the wrong order (wake-lost-1) (MaK-WSL/night, merged after its night test)](465-wake-lost-1.md) | written | `fc3d1004` (TheKernel `c1e2647`) |
| 466 | [Indexes and queries: files found by their attributes, TaajFS version 11 (query-1) (MaK-WSL/night, merged after its night test)](466-query-1.md) | written | `a2ccea1a` (TheKernel `a5ae96e`) |
| 467 | [Live queries: a query that stays open (live-1) (MaK-WSL/night, merged after its night test)](467-live-1.md) | written | `8324060e` (TheKernel `a5ae96e`) |
| 468 | [Queries from C: fs_query.h, fs_index.h and fs_attr.h (query-c-1) (MaK-WSL/night, merged after its night test)](468-query-c-1.md) | written | `b0db95dc` (TheKernel `a5ae96e`) |
| 469 | [Indexes as B+trees: TaajFS version 12 (index-tree-1) (MaK-WSL/night, merged after its night test)](469-index-tree-1.md) | written | `83c5b438` (TheKernel `a5ae96e`) |
| 470 | [The names map by directory: TaajFS version 13 (names-tree-1) (MaK-WSL/night, merged after its night test)](470-names-tree-1.md) | written | `6cbd9e79` (TheKernel `a5ae96e`) |
| 471 | [A file's own name, size and time indexed: TaajFS version 14 (own-index-1) (MaK-WSL/night, merged after its night test)](471-own-index-1.md) | written | `c7bef5a1` (TheKernel `a5ae96e`) |
| 472 | [Snapshots of a TaajFS volume (snap-1) (MaK-WSL/night, merged after its night test)](472-snap-1.md) | written | `3c5d74d6` (TheKernel `a5ae96e`) |
| 473 | [A copy of every metadata block, and mending from it (copies-1) (MaK-WSL/night, merged after its night test)](473-copies-1.md) | written | `e4687f18` (TheKernel `a5ae96e`) |
| 474 | [Names of 255 bytes, a free map of two levels, and resizing (names255-1) (MaK-WSL/night, merged after its night test)](474-names255-1.md) | written | `ebc17ac7` (TheKernel `a5ae96e`) |
| 475 | [TRIM, quotas per owner, and compressed files (trim-1) (MaK-WSL/night, merged after its night test)](475-trim-1.md) | written | `895c403d` (TheKernel `a5ae96e`) |
| 476 | [DISCARD in the block protocol: TRIM through virtio-blk, NVMe and AHCI (blk-discard-1, for J117) (MaK-WSL/night, merged after its night test)](476-blk-discard-1.md) | written | `9207bec4` (TheKernel `a5ae96e`) |
| 477 | [TRIM on TheTaaJ's own disks (trim-2) (MaK-WSL/night, merged after its night test)](477-trim-2.md) | written | `d020d197` (TheKernel `a5ae96e`) |
| 478 | [Names of 255 bytes for programs: the file protocol's version 2 (names255-2) (MaK-WSL/night, merged after its night test)](478-names255-2.md) | written | `06a2998b` (TheKernel `a5ae96e`) |
| 479 | [How full a volume is: SPACE, statvfs and df (df-1) (MaK-WSL/night, merged after its night test)](479-df-1.md) | written | `0df49d81` (TheKernel `a5ae96e`) |
| 480 | [A scrub on TheTaaJ: the file service reads every metadata block with its copy, and mends (copies-2) (MaK-WSL/night, merged after its night test)](480-copies-2.md) | written | `1baaeb88` (TheKernel `a5ae96e`) |
| 481 | [TRIM, quotas and growth on TheTaaJ (fstools-1) (MaK-WSL/night, merged after its night test)](481-fstools-1.md) | written | `7767761f` (TheKernel `a5ae96e`) |
| 482 | [Small files in their inodes - TaajFS version 19 (inline-1) (MaK-WSL/night, merged after its night test)](482-inline-1.md) | written | `ec25994d` (TheKernel `a5ae96e`) |
| 483 | [A TaajFS volume id - version 20 (volid-1) (MaK-WSL/night, merged after its night test)](483-volid-1.md) | written | `8dd74a2c` (TheKernel `a5ae96e`) |
| 484 | [The scrub's walk in steps (scrub-steps-1) (MaK-WSL/night, merged after its night test)](484-scrub-steps-1.md) | written | `77c6674e` (TheKernel `a5ae96e`) |
| 485 | [The night's batch 4, built (night-b4) (MaK-WSL/night, merged after its night test)](485-night-b4.md) | written | `52d239e2` (TheKernel `a5ae96e`) |
| 486 | [exFAT, read only (exfat-1) (MaK-WSL/night, merged after its night test)](486-exfat-1.md) | written | `e91bd4f9` (TheKernel `6774e82`) |
| 487 | [exFAT at /mnt, read only (exfat-2) (MaK-WSL/night, merged after its night test)](487-exfat-2.md) | written | `9819314f` (TheKernel `6774e82`) |
| 488 | [exFAT written (exfat-3) (MaK-WSL/night, merged after its night test)](488-exfat-3.md) | written | `8116f373` (TheKernel `6774e82`) |
| 489 | [ext4, read only (ext4-1) (MaK-WSL/night, merged after its night test)](489-ext4-1.md) | written | `52fa1777` (TheKernel `6774e82`) |
| 490 | [NTFS, read only (ntfs-1) (MaK-WSL/night, merged after its night test)](490-ntfs-1.md) | written | `19838e74` (TheKernel `6774e82`) |
| 491 | [Long names on other systems' volumes (longnames-stores-1) (MaK-WSL/night, merged after its night test)](491-longnames-stores-1.md) | written | `7cbadc35` (TheKernel `6774e82`) |
| 492 | [Small files measured beside Linux's ext4, and TaajFS's block check made four times faster (smallfiles-1) (MaK-WSL/night, merged after its night test)](492-smallfiles-1.md) | written | `b65571a7` (TheKernel `6774e82`) |
| 493 | [Where a file request's time goes in the file service, and a lookup six times faster (smallfiles-2) (MaK-WSL/night, merged after its night test)](493-smallfiles-2.md) | written | `119f6742` (TheKernel `6774e82`) |
| 494 | [A file made by OPEN, answered before its commit - built, measured, and left off (smallfiles-3) (MaK-WSL/night, merged after its night test)](494-smallfiles-3.md) | written | `b09379bc` (TheKernel `6774e82`) |
| 495 | [A closed watch let go when it is closed (watch-sweep-1) (MaK-WSL/night, merged after its night test)](495-watch-sweep-1.md) | written | `c807af5f` (TheKernel `6774e82`) |
| 496 | [The deferred create's slowdown, bisected to its one commit - and left off (smallfiles-4) (MaK-WSL/night, merged after its night test)](496-smallfiles-4.md) | written | `ccda3524` (TheKernel `6774e82`) |
| 497 | [A file's whole contents in one request (write-whole-1) (MaK-WSL/night, merged after its night test)](497-write-whole-1.md) | written | `b39db71b` (TheKernel `6774e82`) |
| 498 | [A big copy in few commits (cp-big-1) (MaK-WSL/night, merged after its night test)](498-cp-big-1.md) | written | `4fb81380` (TheKernel `6774e82`) |
| 499 | [A big read in few requests (cp-big-2) (MaK-WSL/night, merged after its night test)](499-cp-big-2.md) | written | `649591e9` (TheKernel `6774e82`) |
| 500 | [C's big reads in few requests (fread-big-1) (MaK-WSL/night, merged after its night test)](500-fread-big-1.md) | written | `47e14d6e` (TheKernel `6774e82`) |
| 501 | [Every clib run adds up to the same whole (clib-count-1) (MaK-WSL/night, merged after its night test)](501-clib-count-1.md) | written | `541cdba7` (TheKernel `6774e82`) |
| 502 | [The night's batch 5, built (night-b5) (MaK-WSL/night, merged after its night test)](502-night-b5.md) | written | `54338699` (TheKernel `6774e82`) |
| 503 | [A stream's bytes through shared rings (net-rings-1) (MaK-WSL/night, merged after its night test)](503-net-rings-1.md) | written | `30a8606d` (TheKernel `4cf1520`) |
| 504 | [/etc/hosts and localhost before DNS (hosts-1) (MaK-WSL/night, merged after its night test)](504-hosts-1.md) | written | `0a11603c` (TheKernel `4cf1520`) |
| 505 | [IPv6's addresses, names of addresses, and DNS over TCP (dns6-1) (MaK-WSL/night, merged after its night test)](505-dns6-1.md) | written | `4cdd23a8` (TheKernel `4cf1520`) |
| 506 | [Wi-Fi above the card: frames, WPA2's handshake and CCMP (wifi-1) (MaK-WSL/night, merged after its night test)](506-wifi-1.md) | written | `598f6557` (TheKernel `4cf1520`) |
| 507 | [WPA3's SAE: commit and confirm on P-256 (wifi-2) (MaK-WSL/night, merged after its night test)](507-wifi-2.md) | written | `5bbd3ef0` (TheKernel `4cf1520`) |
| 508 | [TLS with the public web's certificates: RSA and ECDSA (tls-2) (MaK-WSL/night, merged after its night test)](508-tls-2.md) | written | `05eb1e72` (TheKernel `4cf1520`) |
| 509 | [TLS servers with ECDSA P-256 keys (tls-3) (MaK-WSL/night, merged after its night test)](509-tls-3.md) | written | `cd1f766b` (TheKernel `4cf1520`) |
| 510 | [ECDH on P-256 (p256-ecdh-1) (MaK-WSL/night, merged after its night test)](510-p256-ecdh-1.md) | written | `222320c5` (TheKernel `4cf1520`) |
| 511 | [P-256 points in SEC 1's formats, and key pairs (p256-points-1) (MaK-WSL/night, merged after its night test)](511-p256-points-1.md) | written | `409db9bc` (TheKernel `4cf1520`) |
| 512 | [The night's batch 6, built (night-b6) (MaK-WSL/night, merged after its night test)](512-night-b6.md) | written | `7fd1fba1` (TheKernel `4cf1520`) |
| 513 | [Python on TheTaaJ: CPython 3.14.4, built in one program (MaK-WSL/night, merged after its night test)](513-python-1.md) | written | `edcc45f8` (TheKernel `0e3b75d`) |
| 514 | [CMake on TheTaaJ (cmake-1) (MaK-WSL/night, merged after its night test)](514-cmake-1.md) | written | `98db3557` (TheKernel `0e3b75d`) |
| 515 | [cargo on TheTaaJ (cargo-1) (MaK-WSL/night, merged after its night test)](515-cargo-1.md) | written | `120ad40e` (TheKernel `0e3b75d`) |
| 516 | [Advisory file locks (locks-1) (MaK-WSL/night, merged after its night test)](516-locks-1.md) | written | `298696e7` (TheKernel `0e3b75d`) |
| 517 | [Locks: hard links, and EINTR (locks-2) (MaK-WSL/night, merged after its night test)](517-locks-2.md) | written | `d0faa6ad` (TheKernel `0e3b75d`) |
| 518 | [WNOHANG tells stops and continues too (waitpid-events-2, K45) (MaK-WSL/night, merged after its night test)](518-waitpid-events-2.md) | written | `4d38bcbe` (TheKernel `0e3b75d`) |
| 519 | [LLDB debugs TheTaaJ programs (lldb-1) (MaK-WSL/night, merged after its night test)](519-lldb-1.md) | written | `03360fb1` (TheKernel `0e3b75d`) |
| 520 | [The night's batch 7, built (night-b7) (MaK-WSL/night, merged after its night test)](520-night-b7.md) | written | `7b432d70` (TheKernel `0e3b75d`) |
| 521 | [The terminal speaks xterm: control codes, colours, the history (term-1) (MaK-WSL/night, merged after its night test)](521-term-1.md) | written | `c66d7f9b` (TheKernel `e7a1f6f`) |
| 522 | [A prompt of one's own, and a shell in colour (shell-5) (MaK-WSL/night, merged after its night test)](522-shell-5.md) | written | `b6cb8906` (TheKernel `e7a1f6f`) |
| 523 | [The terminal zooms, finds and follows links (term-2) (MaK-WSL/night, merged after its night test)](523-term-2.md) | written | `83054461` (TheKernel `e7a1f6f`) |
| 524 | [The terminal's tabs, panes and mouse (term-3) (MaK-WSL/night, merged after its night test)](524-term-3.md) | written | `bc7f1f09` (TheKernel `e7a1f6f`) |
| 525 | [The terminal follows the theme, keeps every pane through a crash, and splits again (term-4) (MaK-WSL/night, merged after its night test)](525-term-4.md) | written | `ca1d7274` (TheKernel `e7a1f6f`) |
| 526 | [`exit` closes a pane whose shell opened other panes (term-5) (MaK-WSL/night, merged after its night test)](526-term-5.md) | written | `ef11f6dc` (TheKernel `e7a1f6f`) |
| 527 | [The gui test waits for what comes after its keys, not for what came before (focus-check-1) (MaK-WSL/night, merged after its night test)](527-focus-check-1.md) | written | `948f5878` (TheKernel `e7a1f6f`) |
| 528 | [Completion beyond names, and sh-1's language at the keyboard (shell-6) (MaK-WSL/night, merged after its night test)](528-shell-6.md) | written | `a8c61cfc` (TheKernel `e7a1f6f`) |
| 529 | [`trap` at the keyboard on the kernel's signals (shell-7) (MaK-WSL/night, merged after its night test)](529-shell-7.md) | written | `6f8c024d` (TheKernel `e7a1f6f`) |
| 530 | [Init stops with SIGTERM before SIGKILL; a closed terminal is a hang-up (stop-1) (MaK-WSL/night, merged after its night test)](530-stop-1.md) | written | `1fc304bd` (TheKernel `e7a1f6f`) |
| 531 | [The terminal answers reports, and has the application modes (term-6) (MaK-WSL/night, merged after its night test)](531-term-6.md) | written | `0e50be8c` (TheKernel `e7a1f6f`) |
| 532 | [At the session's end, SIGTERM reaches what the shell started (stop-2) (MaK-WSL/night, merged after its night test)](532-stop-2.md) | written | `28c37c92` (TheKernel `e7a1f6f`) |
| 533 | [24-bit colour, exact (term-7) (MaK-WSL/night, merged after its night test)](533-term-7.md) | written | `3e1b963f` (TheKernel `e7a1f6f`) |
| 534 | [The keys move between panes by the keyboard (term-9) (MaK-WSL/night, merged after its night test)](534-term-9.md) | written | `0a469b19` (TheKernel `e7a1f6f`) |
| 535 | [Every match of the search highlighted (term-10) (MaK-WSL/night, merged after its night test)](535-term-10.md) | written | `869945da` (TheKernel `e7a1f6f`) |
| 536 | [`$VARIABLES` in PS1 (shell-8) (MaK-WSL/night, merged after its night test)](536-shell-8.md) | written | `b6db46f6` (TheKernel `e7a1f6f`) |
| 537 | [desktop-10: window shadows (K231) (MaK-WSL/night, merged after its night test)](537-desktop-10.md) | written | `18908c84` (TheKernel `e7a1f6f`) |
| 538 | [desktop-11: pointer moves for windows that ask (any-motion, hover) (MaK-WSL/night, merged after its night test)](538-desktop-11.md) | written | `25fa2bbe` (TheKernel `e7a1f6f`) |
| 539 | [Hover moves for 1003, and links under the pointer (term-8) (MaK-WSL/night, merged after its night test)](539-term-8.md) | written | `ae1ba043` (TheKernel `e7a1f6f`) |
| 540 | [A split's halves resized, by keys and by dragging (term-11) (MaK-WSL/night, merged after its night test)](540-term-11.md) | written | `5ac744af` (TheKernel `e7a1f6f`) |
| 541 | [Tab says what options do; subcommands have their own arguments (shell-9) (MaK-WSL/night, merged after its night test)](541-shell-9.md) | written | `455a23b5` (TheKernel `e7a1f6f`) |
| 542 | [The highlighting reads quotes (shell-10) (MaK-WSL/night, merged after its night test)](542-shell-10.md) | written | `c6f1ab21` (TheKernel `e7a1f6f`) |
| 543 | [Tab inside quotes, and names put in inert (shell-11) (MaK-WSL/night, merged after its night test)](543-shell-11.md) | written | `e6cb8a3b` (TheKernel `e7a1f6f`) |
| 544 | [The keypad's Enter and slash in the application's form (term-12) (MaK-WSL/night, merged after its night test)](544-term-12.md) | written | `66fedf64` (TheKernel `e7a1f6f`) |
| 545 | [Syntax errors marked as the line is typed (shell-12) (MaK-WSL/night, merged after its night test)](545-shell-12.md) | written | `ed2547c8` (TheKernel `e7a1f6f`) |
| 546 | [Installed packages, subcommands' notes, and /bin watched (shell-13) (MaK-WSL/night, merged after its night test)](546-shell-13.md) | written | `feb11b66` (TheKernel `e7a1f6f`) |
| 547 | [Why a line is wrong, shown before Enter (shell-14) (MaK-WSL/night, merged after its night test)](547-shell-14.md) | written | `dfd5d72c` (TheKernel `e7a1f6f`) |
| 548 | [The terminal's zoom kept for the next start (term-13) (MaK-WSL/night, merged after its night test)](548-term-13.md) | written | `49f268b8` (TheKernel `e7a1f6f`) |
| 549 | [The terminal's own bold and italic faces (term-14) (MaK-WSL/night, merged after its night test)](549-term-14.md) | written | `dba3a47e` (TheKernel `e7a1f6f`) |
| 550 | [The terminal's tabs and panes kept for the next start (term-15) (MaK-WSL/night, merged after its night test)](550-term-15.md) | written | `d8b83723` (TheKernel `e7a1f6f`) |
| 551 | [The root watched too, for programs put there (shell-15) (MaK-WSL/night, merged after its night test)](551-shell-15.md) | written | `bad45418` (TheKernel `e7a1f6f`) |
| 552 | [The voice's settings: rate, pitch and volume (voice-1) (MaK-WSL/night, merged after its night test)](552-voice-1.md) | written | `343bb258` (TheKernel `e7a1f6f`) |
| 553 | [Find and replace in the editor (edit-1) (MaK-WSL/night, merged after its night test)](553-edit-1.md) | written | `cd3eea84` (TheKernel `e7a1f6f`) |
| 554 | [Smart case in the editor's find and replace (edit-2) (MaK-WSL/night, merged after its night test)](554-edit-2.md) | written | `999ec1d6` (TheKernel `e7a1f6f`) |
| 555 | [The editor opened at a place, and Ctrl+click on `file:line` (edit-3) (MaK-WSL/night, merged after its night test)](555-edit-3.md) | written | `0a01e917` (TheKernel `e7a1f6f`) |
| 556 | [Bracketed paste at the shell's prompt (term-16) (MaK-WSL/night, merged after its night test)](556-term-16.md) | written | `67aa9048` (TheKernel `e7a1f6f`) |
| 557 | [Titles and the clipboard from programs: OSC 0, 2 and 52 (term-17) (MaK-WSL/night, merged after its night test)](557-term-17.md) | written | `f6d99f10` (TheKernel `e7a1f6f`) |
| 558 | [A new tab or pane starts where its shell was (shell-16) (MaK-WSL/night, merged after its night test)](558-shell-16.md) | written | `4356a6b8` (TheKernel `e7a1f6f`) |
| 559 | [Indentation in the editor (edit-4) (MaK-WSL/night, merged after its night test)](559-edit-4.md) | written | `dc00a622` (TheKernel `e7a1f6f`) |
| 560 | [Home to the text, Backspace a stop (edit-5) (MaK-WSL/night, merged after its night test)](560-edit-5.md) | written | `30e2a6e5` (TheKernel `e7a1f6f`) |
| 561 | [The `history` command (shell-17) (MaK-WSL/night, merged after its night test)](561-shell-17.md) | written | `489c0626` (TheKernel `e7a1f6f`) |
| 562 | [The kept layout keeps each pane's directory (term-18) (MaK-WSL/night, merged after its night test)](562-term-18.md) | written | `11689299` (TheKernel `e7a1f6f`) |
| 563 | [Words for edit's keys (edit-6) (MaK-WSL/night, merged after its night test)](563-edit-6.md) | written | `08ad6577` (TheKernel `e7a1f6f`) |
| 564 | [One rule for words, in edit and at the shell's prompt (lineedit-words) (MaK-WSL/night, merged after its night test)](564-lineedit-words.md) | written | `8d803414` (TheKernel `e7a1f6f`) |
| 565 | [Lines moved and copied with Alt (edit-7) (MaK-WSL/night, merged after its night test)](565-edit-7.md) | written | `ae30ef3d` (TheKernel `e7a1f6f`) |
| 566 | [The text wrapped again when the terminal's width changes (term-19) (MaK-WSL/night, merged after its night test)](566-term-19.md) | written | `92baa7d6` (TheKernel `e7a1f6f`) |
| 567 | [A kept layout's first pane starts in its directory too (term-20) (MaK-WSL/night, merged after its night test)](567-term-20.md) | written | `41733a6b` (TheKernel `e7a1f6f`) |
| 568 | [The main screen wrapped again after a full-screen program (term-21) (MaK-WSL/night, merged after its night test)](568-term-21.md) | written | `182f9e00` (TheKernel `e7a1f6f`) |
| 569 | [Programs may ask the terminal's colours (term-22) (MaK-WSL/night, merged after its night test)](569-term-22.md) | written | `36460086` (TheKernel `e7a1f6f`) |
| 570 | [A program may say where it is (term-23, OSC 7) (MaK-WSL/night, merged after its night test)](570-term-23.md) | written | `0df4c4f7` (TheKernel `e7a1f6f`) |
| 571 | [Links a program writes (term-24, OSC 8) (MaK-WSL/night, merged after its night test)](571-term-24.md) | written | `c173fbbe` (TheKernel `e7a1f6f`) |
| 572 | [Find and replace with patterns, in linear time (edit-8) (MaK-WSL/night, merged after its night test)](572-edit-8.md) | written | `56ad10b4` (TheKernel `e7a1f6f`) |
| 573 | [Patterns: a work budget, and Unicode (edit-9) (MaK-WSL/night, merged after its night test)](573-edit-9.md) | written | `674aef5c` (TheKernel `e7a1f6f`) |
| 574 | [SH1_KEYS without mailbox 83's workaround (sh1-keys-1) (MaK-WSL/night, merged after its night test)](574-sh1-keys-1.md) | written | `3f529a86` (TheKernel `e7a1f6f`) |
| 575 | [term-18's boot check sees a directory as private (term-18-private) (MaK-WSL/night, merged after its night test)](575-term-18-private.md) | written | `10b5eba1` (TheKernel `e7a1f6f`) |
| 576 | [desktop-12: the panel menu's search (K233's search launcher) (MaK-WSL/night, merged after its night test)](576-desktop-12.md) | written | `9184c546` (TheKernel `e7a1f6f`) |
| 577 | [search-1: files and settings found by name (K233's search launcher, its second part) (MaK-WSL/night, merged after its night test)](577-search-1.md) | written | `d513a8f6` (TheKernel `e7a1f6f`) |
| 578 | [desktop-13: a wallpaper (K231) (MaK-WSL/night, merged after its night test)](578-desktop-13.md) | written | `e998f742` (TheKernel `e7a1f6f`) |
| 579 | [browse-plan-1: browse's next steps, planned (K235) (MaK-WSL/night, merged after its night test)](579-browse-plan-1.md) | written | `3d6db39b` (TheKernel `e7a1f6f`) |
| 580 | [desktop-14: drag and drop (K233) (MaK-WSL/night, merged after its night test)](580-desktop-14.md) | written | `56f24985` (TheKernel `e7a1f6f`) |
| 581 | [desktop-15: the Super key, and snapping by keys (K233) (MaK-WSL/night, merged after its night test)](581-desktop-15.md) | written | `b7f44f06` (TheKernel `e7a1f6f`) |
| 582 | [desktop-16: what a display restart lost - the wallpaper, and the windows' desktops (K231, K233) (MaK-WSL/night, merged after its night test)](582-desktop-16.md) | written | `2e4a6364` (TheKernel `e7a1f6f`) |
| 583 | [desktop-17: translucent windows (K231) (MaK-WSL/night, merged after its night test)](583-desktop-17.md) | written | `2f3224b5` (TheKernel `e7a1f6f`) |
| 584 | [desktop-18: window animations, and reduce motion (K231) (MaK-WSL/night, merged after its night test)](584-desktop-18.md) | written | `dc3c8102` (TheKernel `e7a1f6f`) |
| 585 | [desktop-19: the display's own state survives its restart, and kept windows draw again (K204's rest) (MaK-WSL/night, merged after its night test)](585-desktop-19.md) | written | `c2d2d29c` (TheKernel `e7a1f6f`) |
| 586 | [ime-3: Korean typed on the two-set layout (K234) (MaK-WSL/night, merged after its night test)](586-ime-3.md) | written | `92dbce76` (TheKernel `e7a1f6f`) |
| 587 | [ime-4: Japanese kana typed in romaji (K234) (MaK-WSL/night, merged after its night test)](587-ime-4.md) | written | `16a1358c` (TheKernel `e7a1f6f`) |
| 588 | [touch-1: a touchscreen's gestures (K232) (MaK-WSL/night, merged after its night test)](588-touch-1.md) | written | `3e66f26d` (TheKernel `e7a1f6f`) |
| 589 | [reader-queue-1: the display's own words first (K127) (MaK-WSL/night, merged after its night test)](589-reader-queue-1.md) | written | `25f23237` (TheKernel `e7a1f6f`) |
| 590 | [The terminal says a window's own text after the display's (reader-queue-term-1) (MaK-WSL/night, merged after its night test)](590-reader-queue-term-1.md) | written | `f55a7058` (TheKernel `e7a1f6f`) |
| 591 | [layouts-1: UK, Spanish and Italian keyboards (K234) (MaK-WSL/night, merged after its night test)](591-layouts-1.md) | written | `1eee4cdb` (TheKernel `e7a1f6f`) |
| 592 | [video-1: films in a window (K236) (MaK-WSL/night, merged after its night test)](592-video-1.md) | written | `6a07a283` (TheKernel `e7a1f6f`) |
| 593 | [paint-1: a drawing program (K236) (MaK-WSL/night, merged after its night test)](593-paint-1.md) | written | `1475eb7f` (TheKernel `e7a1f6f`) |
| 594 | [chooser-1: a file chooser for every application (K279) (MaK-WSL/night, merged after its night test)](594-chooser-1.md) | written | `902b6fc2` (TheKernel `e7a1f6f`) |
| 595 | [chooser-edit-1: the editor on the file chooser (K279's rest, for `edit`) (MaK-WSL/night, merged after its night test)](595-chooser-edit-1.md) | written | `aaeb9a2b` (TheKernel `e7a1f6f`) |
| 596 | [The next stall leaves evidence (cat-stall-1, K?-cat-stall) (MaK-WSL/night, merged after its night test)](596-cat-stall-1.md) | written | `1ac11470` (TheKernel `e7a1f6f`) |
| 597 | [AArch64's typed boots leave evidence too (cat-stall-2, K?-cat-stall) (MaK-WSL/night, merged after its night test)](597-cat-stall-2.md) | written | `86e56b62` (TheKernel `e7a1f6f`) |
| 598 | [A typed line no longer lost when its program ends first (cat-stall-3, K?-cat-stall) (MaK-WSL/night, merged after its night test)](598-cat-stall-3.md) | written | `8a32e0d8` (TheKernel `e7a1f6f`) |
| 599 | [The shell's wildcards and cd reach into /mnt (shell-glob-1) (MaK-WSL/night, merged after its night test)](599-shell-glob-1.md) | written | `a05bb369` (TheKernel `e7a1f6f`) |
| 600 | [Jobs in scripts, as at the keyboard (shell-4b, J84) (MaK-WSL/night, merged after its night test)](600-shell-4.md) | written | `28758ecc` (TheKernel `e7a1f6f`) |
| 601 | [The shell at the keyboard writes and captures bytes (shell-bytes-1) (MaK-WSL/night, merged after its night test)](601-shell-bytes-1.md) | written | `047b515b` (TheKernel `e7a1f6f`) |
| 602 | [The night's batch 8, built (night-b8) (MaK-WSL/night, merged after its night test)](602-night-b8.md) | written | `3625171b` (TheKernel `e7a1f6f`) |
| 603 | [chooser-view-1: `view` through the file chooser (K279's rest)](603-chooser-view-1.md) | written | `66c35d1d` (TheKernel `8d1afaa`) |
| 604 | [chooser-media-1: `player` and `video` through the file chooser (K279's rest)](604-chooser-media-1.md) | written | `9390085e` (TheKernel `8d1afaa`) |
| 605 | [ime-5: several input methods in one ime, switched by F8 (K234)](605-ime-5.md) | written | `61f22170` (TheKernel `8d1afaa`) |
| 606 | [ime-6: kanji for the Japanese method - a small dictionary, offered as numbered candidates (K234)](606-ime-6.md) | written | `805219a3` (TheKernel `8d1afaa`) |
| 607 | [The theme in the settings window (theme-1, K231)](607-theme-1.md) | written | `243c89e0` (TheKernel `8d1afaa`) |
| 608 | [settings-layouts-1: every keyboard layout in the settings window (K234)](608-settings-layouts-1.md) | written | `d615f95f` (TheKernel `8d1afaa`) |
| 609 | [touch-2: hid sends a virtio touchscreen's fingers to the display, and the touchscreen boot test (K232)](609-touch-2.md) | written | `5f2c6064` (TheKernel `8d1afaa`) |
| 610 | [The night's batch 9, built (night-b9)](610-night-b9.md) | written | `e8e9371f` (TheKernel `8d1afaa`) |
| 611 | [Which display controller, and what the firmware left it (gfx-intel-1: K217's first step)](611-gfx-intel-1.md) | written | `9c55f75b` (TheKernel `8d1afaa`) |
| 612 | [The screen's mode changed: QEMU's standard VGA (gfx-bochs-1: K217's first modesetting driver)](612-gfx-bochs-1.md) | written | `8468f197` (TheKernel `8d1afaa`) |
| 613 | [The first Wi-Fi card's driver: which chip, its firmware, and how its frames reach `wifi` (wifi-card-1: K218's driver half, design only)](613-wifi-card-1.md) | written | `330c31a0` (TheKernel `8d1afaa`) |
| 614 | [An AML interpreter: the firmware's tables read into a namespace, its methods run with a budget (acpi-aml-1)](614-acpi-aml-1.md) | written | `d1a892f0` (TheKernel `8d1afaa`) |
| 615 | [The clock's rate: stated where the platform states it, measured well where it does not (tsc-1)](615-tsc-1.md) | written | `a4f9873d` (TheKernel `8d1afaa`) |
| 616 | [The clock's rate: kvmclock's scale under KVM, refined against the CMOS clock elsewhere (tsc-2)](616-tsc-2.md) | written | `1f315383` (TheKernel `8d1afaa`) |
| 617 | [The PIT's windows that a stopped vCPU spoilt, seen and set aside (tsc-3)](617-tsc-3.md) | written | `a1c64125` (TheKernel `8d1afaa`) |
| 618 | [Kernel lines no longer wait for the serial port (console-fast-1)](618-console-fast-1.md) | written | `3b6b7546` (TheKernel `8d1afaa`) |
| 619 | [USB 3's debug port: the xHCI Debug Capability, host-tested (dbc-1: K226's first part)](619-dbc-1.md) | written | `52b2feee` (TheKernel `8d1afaa`) |
| 620 | [The SD card reader: SDHCI, and an SD card as a disk (devices-sd-1: K220's first part)](620-devices-sd-1.md) | written | `e6fe9591` (TheKernel `8d1afaa`) |
| 621 | [devices-sd-2: eMMC behind the SD host controller (K220)](621-devices-sd-2.md) | written | `81b73076` (TheKernel `8d1afaa`) |
| 622 | [The night's batch 10, built (night-b10)](622-night-b10.md) | written | `d3e4168e` (TheKernel `8d1afaa`) |
| 623 | [VT-d interrupt remapping, per unit: a device raises only its own interrupts (K27)](623-vtd-ir-2.md) | written | `3a9d3b70` (TheKernel `8d1afaa`) |
| 624 | [AMD-Vi interrupt remapping (K27)](624-amdvi-ir-1.md) | written | `04460ba3` (TheKernel `8d1afaa`) |
| 625 | [The SD card's ADMA2 at the client's memory (sdhci-k80-1)](625-sdhci-k80-1.md) | written | `e770270c` (TheKernel `8d1afaa`) |
| 626 | [Bluetooth's HCI over USB: commands, events, a controller started, devices found (bt-1: K219's first step)](626-bt-1.md) | written | `6a76c601` (TheKernel `8d1afaa`) |
| 627 | [Bluetooth radios driven: usbbt, the usb bus handing them over, L2CAP's basics (bt-2: K219's second step)](627-bt-2.md) | written | `7a8f73bd` (TheKernel `8d1afaa`) |
| 628 | [Touchpads over I2C and webcams, read on the host (devices-input-1: the rest of K220)](628-devices-input-1.md) | written | `bb7cc79b` (TheKernel `8d1afaa`) |
| 629 | [usbserial-1: USB serial adapters, a class driver of their own (K78's classes)](629-usbserial-1.md) | written | `a0e3fd4d` (TheKernel `8d1afaa`) |
| 630 | [usb-hid-report-1: USB HID devices beyond the boot protocol - tablets, touchscreens, report-protocol mice (K78's classes)](630-usb-hid-report-1.md) | written | `476863d0` (TheKernel `8d1afaa`) |
| 631 | [USB selective suspend, step 1: the bus suspends root ports whose device nobody drives, when power's policy allows (usb-suspend-1: K83)](631-usb-suspend-1.md) | written | `e7023e8a` (TheKernel `8d1afaa`) |
| 632 | [USB selective suspend behind hubs (hub-suspend-1: K83)](632-hub-suspend-1.md) | written | `86f73fae` (TheKernel `8d1afaa`) |
| 633 | [usbnet-1: USB network adapters (CDC-ECM), served as a network card](633-usbnet-1.md) | written | `836f5254` (TheKernel `8d1afaa`) |
| 634 | [usbnet-2: phone tethering over USB - CDC-NCM, its blocks checked whole](634-usbnet-2.md) | written | `077d8981` (TheKernel `8d1afaa`) |
| 635 | [usbnet-3: RNDIS, the last choice, on an allow-list](635-usbnet-3.md) | written | `a30ba6fd` (TheKernel `8d1afaa`) |
| 636 | [bt-3: Bluetooth split in two - usbbt the transport, btd the host; ACL data over USB](636-bt-3.md) | written | `be26687a` (TheKernel `8d1afaa`) |
| 637 | [bt-4: L2CAP's state machines in btd, the host's defaults, the `bluetooth` protocol and `bt`](637-bt-4.md) | written | `1ba6ae0c` (TheKernel `8d1afaa`) |
| 638 | [bt-sdp-1: SDP read strictly - a classic HID device's record, and a fuzz target](638-bt-sdp-1.md) | written | `58bdf7b5` (TheKernel `8d1afaa`) |
| 639 | [bt-adv-1: what a search finds - bounded, discoverable only, names safe to show, kinds named](639-bt-adv-1.md) | written | `4ddbb01c` (TheKernel `8d1afaa`) |
| 640 | [usb-disk-1: sticks besides the system disk, served as disks of their own (K78's rest)](640-usb-disk-1.md) | written | `3873d39d` (TheKernel `8d1afaa`) |
| 641 | [usb-touch-1: USB touchscreens, their fingers to the display as Touch frames (K232)](641-usb-touch-1.md) | written | `ff0104df` (TheKernel `8d1afaa`) |
| 642 | [usb-disk-2: the system's stick by what is written on it - the boot disk's identity in BootInfo (K78, part 4)](642-usb-disk-2.md) | written | `3eac0268` (TheKernel `8d1afaa`) |
| 643 | [usb-volid-1: the system's stick known by its TaajFS volume id (K78)](643-usb-volid-1.md) | written | `4fbbc4ad` (TheKernel `8d1afaa`) |
| 644 | [USB sticks at /mnt as they come and go (mnt-usb-1)](644-mnt-usb-1.md) | written | `7be5e100` (TheKernel `8d1afaa`) |
| 645 | [FAT's names are one name in any case, past ASCII too (fat-case-1)](645-fat-case-1.md) | written | `cac0ffd0` (TheKernel `8d1afaa`) |
| 646 | [An unclean ext4, read through its journal in memory (ext4-2)](646-ext4-2.md) | written | `6aba2c9f` (TheKernel `8d1afaa`) |
| 647 | [Two blockers for TheJat-WSL's net-usb-1 and the usb batch (usbnet-fix-1)](647-usbnet-fix-1.md) | written | `adc65546` (TheKernel `8d1afaa`) |
| 648 | [A USB network adapter that comes and goes (net-usb-1)](648-net-usb-1.md) | written | `7ce23a75` (TheKernel `8d1afaa`) |
| 649 | [Short names past ASCII in code page 437 (fat-short-1)](649-fat-short-1.md) | written | `56b52892` (TheKernel `8d1afaa`) |
| 650 | [NTFS written: files changed, grown, cut, made and removed (ntfs-2)](650-ntfs-2.md) | written | `81649bec` (TheKernel `8d1afaa`) |
| 651 | [NTFS directories as B+ trees: splits, merges, directories, renames (ntfs-3)](651-ntfs-3.md) | written | `962ee782` (TheKernel `8d1afaa`) |
| 652 | [NTFS names one at a time, trees that shrink, big directories (ntfs-4)](652-ntfs-4.md) | written | `92c18632` (TheKernel `8d1afaa`) |
| 653 | [The night's batch 11, built (night-b11)](653-night-b11.md) | written | `ca379c4c` (TheKernel `8d1afaa`) |
| 654 | [The screen off when idle; the CPU's temperature (power-1: K244, K243)](654-power-1.md) | written | `aad8a7cb` (TheKernel `8d1afaa`) |
| 655 | [Power profiles and measuring power (power-2: K246, K247)](655-power-2.md) | written | `5875ec40` (TheKernel `8d1afaa`) |
| 656 | [Hibernation's first step: an image of memory written, sealed and checked on the next boot (power-3: K245)](656-power-3.md) | written | `0936ef1b` (TheKernel `8d1afaa`) |
| 657 | [Hibernation resumes (power-4: K245's second half)](657-power-4.md) | written | `c9e2e6c6` (TheKernel `8d1afaa`) |
| 658 | [After a resume, the drivers start again (power-5: K245)](658-power-5.md) | written | `76a05b40` (TheKernel `8d1afaa`) |
| 659 | [The firmware's thermal zones (thermal-1: K243)](659-thermal-1.md) | written | `d69a09f5` (TheKernel `8d1afaa`) |
| 660 | [The battery and the AC adapter (battery-1: K17, K246)](660-battery-1.md) | written | `c68e7ec9` (TheKernel `8d1afaa`) |
| 661 | [The embedded controller (ec-1)](661-ec-1.md) | written | `503dec4f` (TheKernel `8d1afaa`) |
| 662 | [General-purpose events by the SCI (gpe-1)](662-gpe-1.md) | written | `263a5a77` (TheKernel `8d1afaa`) |
| 663 | [The lid switch (lid-1: K17's rest)](663-lid-1.md) | written | `f5a0949e` (TheKernel `8d1afaa`) |
| 664 | [Suspend to RAM: ACPI S3 (suspend-1: K18)](664-suspend-1.md) | written | `b1429dae` (TheKernel `8d1afaa`) |
| 665 | [Suspend with every CPU: the others parked and started again (suspend-2: K18)](665-suspend-2.md) | written | `728e714a` (TheKernel `8d1afaa`) |
| 666 | [Device power states (devpower-1: K83)](666-devpower-1.md) | written | `f6bb7912` (TheKernel `8d1afaa`) |
| 667 | [Devices' ACPI power and wake around S3 (devpower-2: K83 with K18)](667-devpower-2.md) | written | `b07f1b4c` (TheKernel `8d1afaa`) |
| 668 | [The shell's `battery`: the BATTERY request on power's protocol (battery-2: K17)](668-battery-2.md) | written | `c34059ff` (TheKernel `8d1afaa`) |
| 669 | [Power events for any program that asks (power-events-1: K159)](669-power-events-1.md) | written | `f0c4ed72` (TheKernel `8d1afaa`) |
| 670 | [Programs waited for before a suspend, with a time limit (suspend-3: K158's other half)](670-suspend-3.md) | written | `9fcf737a` (TheKernel `8d1afaa`) |
| 671 | [The lid's action as a setting that lasts (lid-setting-1: K159's leftover)](671-lid-setting-1.md) | written | `1fa4aa5c` (TheKernel `8d1afaa`) |
| 672 | [The power button's action as a setting, and settingsd watched again after a restart (power-setting-2)](672-power-setting-2.md) | written | `eeb7cf37` (TheKernel `8d1afaa`) |
| 673 | [The night's batch 12, built (night-b12)](673-night-b12.md) | written | `89c5d5b7` (TheKernel `8d1afaa`) |
| 674 | [The processors' idle states read from the firmware (cst-1: K157's first step)](674-cst-1.md) | written | `13ac029e` (TheKernel `8d1afaa`) |
| 675 | [The kernel takes the CPUs' idle states from the power service (idle-states-1: K157 step 2, our half)](675-idle-states-1.md) | written | `83a4f60b` (TheKernel `8d1afaa`) |
| 676 | [The processors' P-states read and said (pss-1: K157's P-states, first step)](676-pss-1.md) | written | `5e9f95c3` (TheKernel `8d1afaa`) |
| 677 | [The firmware's processor Notifys acted on, and the Notify list no longer grows (cpu-notify-1: K157)](677-cpu-notify-1.md) | written | `12582f04` (TheKernel `8d1afaa`) |
| 678 | [P-states handed to the kernel: PERF_STATES, its checks, and power's side (pss-2: K157)](678-pss-2.md) | written | `e4dc3865` (TheKernel `8d1afaa`) |
| 679 | [Device op POWER made 9 (devices-ops-renumber-power)](679-devices-ops-renumber-power.md) | written | `663ebbcd` (TheKernel `8d1afaa`) |
| 680 | [The hibernate key from the keyring: the image's version 3, and the lid's keyring run (hibernate-key-1: K245)](680-hibernate-key-1.md) | written | `fe6110b7` (TheKernel `8d1afaa`) |
| 681 | [keyd: the hibernation image's key on a channel of its own (keyd-hibernate-1: K245)](681-keyd-hibernate-1.md) | written | `19bb03d9` (TheKernel `8d1afaa`) |
| 682 | [USB selective suspend, power's side: the policy sent to the bus (power-usb-1: K83)](682-power-usb-1.md) | written | `47364584` (TheKernel `8d1afaa`) |
| 683 | [The file service holds a suspend until its data is safe (fs-suspend-1)](683-fs-suspend-1.md) | written | `0463709e` (TheKernel `8d1afaa`) |
| 684 | [The night's batch 13, built (night-b13)](684-night-b13.md) | written | `e4dd1714` (TheKernel `8d1afaa`) |
| 685 | [A call's switches taken apart: the scheduler entered, the next thread chosen, its address space loaded; 2 KiB less written per choice (sched-11, K254 with K251)](685-sched-11.md) | written | `7c7e65a9` (TheKernel `8d1afaa`) |
| 686 | [A wait that need not wait answers at once, inside the scheduler's own wait (sched-12, K254 with TheJat-WSL's portwait-1)](686-sched-12.md) | written | `6aaf0439` (TheKernel `8d1afaa`) |
| 687 | [An idle CPU never halts claimed (sched-13, K?-cpu2-idle)](687-sched-13.md) | written | `5a76c314` (TheKernel `8d1afaa`) |
| 688 | [POSIX's real-time calls, and where a loaded wake-up's time goes (sched-8, K253, K252)](688-sched-8.md) | written | `e8a5b125` (TheKernel `8d1afaa`) |
| 689 | [Where a thread switch's time goes (K254), and hyper-threads seen by the scheduler (K256's first step)](689-sched-9.md) | written | `2117bd6c` (TheKernel `8d1afaa`) |
| 690 | [Where CPUs sit: AArch64's cores, NUMA nodes from the SRAT, hybrid CPUs seen; the SMP self-test's patience (sched-10, K255/K256's next steps, K258 measured)](690-sched-10.md) | written | `9a8467f8` (TheKernel `8d1afaa`) |
| 691 | [K228 step 0 can start: the tap device is ready on TheJat-WSL (a note in the work list)](691-k228-step0-note.md) | written | `9e706fb1` (TheKernel `8d1afaa`) |
| 692 | [The idle loop enters the power service's idle states (idle-loop-1, K157 step 2, the scheduler's half)](692-idle-loop-1.md) | written | `af550a78` (TheKernel `8d1afaa`) |
| 693 | [K252's loaded wake: the x2APIC when asked for, to compare at night (sched-14)](693-sched-14.md) | written | `bc9ba98f` (TheKernel `8d1afaa`) |
| 694 | [The idle states' counters, through ENERGY_INFO's longer reply (idle-stats-1: K157)](694-idle-stats-1.md) | written | `62de265a` (TheKernel `8d1afaa`) |
| 695 | [Each CPU's speed chosen from its load (perf-loop-1, K157's P-states, step 2: the scheduler's half)](695-perf-loop-1.md) | written | `33930eaf` (TheKernel `8d1afaa`) |
| 696 | [sysinfo shows power (sysinfo-power: K246, K247 with K227)](696-sysinfo-power.md) | written | `8ce3b7a1` (TheKernel `8d1afaa`) |
| 697 | [The night's batch 14, built (night-b14)](697-night-b14.md) | written | `455b5f5a` (TheKernel `8d1afaa`) |
| 698 | [Every disk on an AHCI controller found, and each started on its own port (ahci-ports-1: K9's "more than one disk", step 1)](698-ahci-ports-1.md) | written | `e8de5d92` (TheKernel `8d1afaa`) |
| 699 | [The ahci driver serves every disk on its controller (ahci-ports-2: K9's "more than one disk", step 2)](699-ahci-ports-2.md) | written | `9c4463f7` (TheKernel `8d1afaa`) |
| 700 | [init offers the installer's free names to a SATA system disk's controller (ahci-ports-3: K9's "more than one disk", step 3)](700-ahci-ports-3.md) | written | `7b150ff6` (TheKernel `8d1afaa`) |
| 701 | [NVMe disks go to their idle power states by themselves (nvme-apst-1: K83's first device, APST)](701-nvme-apst-1.md) | written | `81d06631` (TheKernel `8d1afaa`) |
| 702 | [SATA links sleep when idle, as Linux's laptop default (ahci-alpm-1: K83's second device, ALPM)](702-ahci-alpm-1.md) | written | `5e6c466c` (TheKernel `8d1afaa`) |
| 703 | [Machine-keyed disk quirks: the machine's SMBIOS names reach the drivers, and Linux's remaining APST and LPM quirks (dmi-quirks-1: K83)](703-dmi-quirks-1.md) | written | `1af99863` (TheKernel `8d1afaa`) |
| 704 | [AHCI: NCQ's error log - only the failed command fails, the others are sent again (ahci-ncq-log-1: K9)](704-ahci-ncq-log-1.md) | written | `fb3c9f60` (TheKernel `8d1afaa`) |
| 705 | [AHCI: 4Kn disks - sectors of 4096 bytes behind the block protocol's 512 (ahci-4kn-1: K9)](705-ahci-4kn-1.md) | written | `62ed605c` (TheKernel `8d1afaa`) |
| 706 | [Track C's 4Kn AHCI with Track E's TRIM and IOMMU (ahci-4kn-iommu)](706-ahci-4kn-iommu.md) | written | `11f456e6` (TheKernel `8d1afaa`) |
| 707 | [A queued begin_at resent at the client's memory, host-tested (ahci-4kn-iommu-resend)](707-ahci-4kn-iommu-resend.md) | written | `951d2bb3` (TheKernel `8d1afaa`) |
| 708 | [The night's batch 15, built (night-b15)](708-night-b15.md) | written | `8c4dd792` (TheKernel `8d1afaa`) |
| 709 | [PCI interrupt routing from `_PRT`, step 1: worked out by power, applied by the kernel (K14)](709-k14-prt-1.md) | written | `6d234f09` (TheKernel `8d1afaa`) |
| 710 | [PCI interrupt routing from `_PRT`, step 2: init asks power, tells the kernel (K14)](710-k14-prt-2.md) | written | `070b64a5` (TheKernel `8d1afaa`) |
| 711 | [Wired pins behind PCI bridges, and the disk drivers on their pins (k14-prt-3, K14)](711-k14-prt-3.md) | written | `cae87e07` (TheKernel `8d1afaa`) |
| 712 | [A modern virtio disk on its pin, through its ISR structure (blk-pin-1, K14)](712-blk-pin-1.md) | written | `86888d16` (TheKernel `8d1afaa`) |
| 713 | [The virtio GPU ready for its pin, and the ISR's "not ours" (gpu-pin-1, K14)](713-gpu-pin-1.md) | written | `a8a7478f` (TheKernel `8d1afaa`) |
| 714 | [The GPU's pin routed after it starts (gpu-pin-2, K14)](714-gpu-pin-2.md) | written | `d65b2896` (TheKernel `8d1afaa`) |
| 715 | [Device op numbers made unique: ROUTE 10, PIN_AT_ROOT 11 (devices-ops-renumber)](715-devices-ops-renumber.md) | written | `93c31196` (TheKernel `8d1afaa`) |
| 716 | [power's route answers read before its kinds (k14-route-first, K14)](716-k14-route-first.md) | written | `93fff52a` (TheKernel `8d1afaa`) |
| 717 | [power's Route made 12 (k14-power-route-12, K14)](717-k14-power-route-12.md) | written | `d4e356fb` (TheKernel `8d1afaa`) |
| 718 | [usb-pin-1: the xHCI on its pin when it has no MSI (K14)](718-usb-pin-1.md) | written | `82b8a3ea` (TheKernel `8d1afaa`) |
| 719 | [The network cards' rings on MSI-X vectors of their own (k79-nic-msix-1)](719-k79-nic-msix-1.md) | written | `04f57691` (TheKernel `8d1afaa`) |
| 720 | [The modern virtio network card on its pin (nic-pin-1, K14 step 7)](720-nic-pin-1.md) | written | `689ab33b` (TheKernel `8d1afaa`) |
| 721 | [The night's batch 16, built (night-b16)](721-night-b16.md) | written | `7a41c3ad` (TheKernel `8d1afaa`) |
| 722 | [Volume and mute; FLAC files played (sound-2: K237, K238's first part)](722-sound-2.md) | written | `8330b259` (TheKernel `8d1afaa`) |
| 723 | [Less delay for sound: the card's interrupt paces it (sound-3: K239)](723-sound-3.md) | written | `5944d491` (TheKernel `8d1afaa`) |
| 724 | [A USB speaker: isochronous transfers, and its class driver feeding the audio service (usb-iso-1: K240)](724-usb-iso-1.md) | written | `4e77871c` (TheKernel `8d1afaa`) |
| 725 | [The mixer at 48 kHz, a windowed-sinc resampler, 24-bit and multichannel sound, and the codec quirk table (sound-4: K242, K241)](725-sound-4.md) | written | `cfcacd09` (TheKernel `8d1afaa`) |
| 726 | [WAV files of every common encoding: 8-bit, float, A-law and mu-law (sound-5: K48's rest)](726-sound-5.md) | written | `9d8bbd12` (TheKernel `8d1afaa`) |
| 727 | [Dither when the mixer cuts 24 bits to 16 (sound-6)](727-sound-6.md) | written | `e7420b03` (TheKernel `8d1afaa`) |
| 728 | [Recording at 24 bits (sound-7)](728-sound-7.md) | written | `e5a787c0` (TheKernel `8d1afaa`) |
| 729 | [The WAV reader fuzzed (sound-8)](729-sound-8.md) | written | `de561b14` (TheKernel `8d1afaa`) |
| 730 | [Sound through virtio-snd: AArch64's voice (vsound-1)](730-vsound-1.md) | written | `c0eb6c37` (TheKernel `8d1afaa`) |
| 731 | [virtio queues: what the device gives back, checked (virtio-used-1)](731-virtio-used-1.md) | written | `7de68689` (TheKernel `8d1afaa`) |
| 732 | [vsound acts on what its queues found (vsound-2)](732-vsound-2.md) | written | `afb450d6` (TheKernel `8d1afaa`) |
| 733 | [usb-iso-1's numbers made unique: ISO 17, SPEAKER 9 (usb-numbers-1)](733-usb-numbers-1.md) | written | `963e8009` (TheKernel `8d1afaa`) |
| 734 | [Ctrl+Alt+SysRq: the kernel's state on the serial line (debug-1: K222; K224 asked of TheJat-WSL)](734-debug-1.md) | written | `270da41b` (TheKernel `8d1afaa`) |
| 735 | [The watchdog: a hung kernel found, recorded and reset (watchdog-1: K223, K222's rest)](735-watchdog-1.md) | written | `88ef56e8` (TheKernel `8d1afaa`) |
| 736 | [watchdog-1's USB message made unique: DUMP 18 (usb-numbers-2)](736-usb-numbers-2.md) | written | `c6059457` (TheKernel `8d1afaa`) |
| 737 | [Intel's I219, step 1: which one, the ME's semaphore, the NVM read only (i219-1: K5)](737-i219-1.md) | written | `14c5689f` (TheKernel `8d1afaa`) |
| 738 | [Realtek RTL8111/8168: the crate (rtl8168-1: K6) - step 1 of 2](738-rtl8168-1.md) | written | `9c54da28` (TheKernel `8d1afaa`) |
| 739 | [A packet for an outside security review (security-1: K250, MaK-WSL's part)](739-security-1.md) | written | `8c04bd40` (TheKernel `8d1afaa`) |
| 740 | [The installer: not built, and why](740-devices-install.md) | written | `2ac09a36` (TheKernel `8d1afaa`) |
| 741 | [AArch64's message interrupts spread over the CPUs (k79-a64-spread-1)](741-k79-a64-spread-1.md) | written | `9618305e` (TheKernel `8d1afaa`) |
| 742 | [The ITS's LPIs spread over the CPUs (k79-a64-its-1, K79-its)](742-k79-a64-its-1.md) | written | `ceb1fcd7` (TheKernel `8d1afaa`) |
| 743 | [AArch64's log by the PL011's transmit interrupt (k22-a64-tx-1, K22)](743-k22-a64-tx-1.md) | written | `387a75b6` (TheKernel `8d1afaa`) |
| 744 | [Drivers killed at random points, and two at once (k82-kill-2, K82)](744-k82-kill-2.md) | written | `ac5ccef8` (TheKernel `8d1afaa`) |
| 745 | [A race hunt over the kill points (k82-hunt-1, K82)](745-k82-hunt-1.md) | written | `800980b0` (TheKernel `8d1afaa`) |
| 746 | [The night's batch 17, built (night-b17)](746-night-b17.md) | written | `9f6140ac` (TheKernel `8d1afaa`) |
| 747 | [CPUs taken offline and back while running (sched-24, K256's third part)](747-sched-24.md) | written | `fe532417` (TheKernel `8d1afaa`) |
| 748 | [An offline CPU switched off by the firmware, and started again (sched-25, K256's rest on AArch64)](748-sched-25.md) | written | `15285307` (TheKernel `8d1afaa`) |
| 749 | [CPUs offline and back for programs: CPU_STATE (90) behind the power right, and `cpus` (sched-26, K256)](749-sched-26.md) | written | `53e64470` (TheKernel `8d1afaa`) |
| 750 | [Shared libraries and prepared images: the design, and imaged's protocol (shlib-1, K216, J90)](750-shlib-1.md) | written | `729a4baf` (TheKernel `8d1afaa`) |
| 751 | [Inside a program's start: libc's and init's steps timed (spawn-2, K212 step 2's first part)](751-spawn-2.md) | written | `08eaf2f7` (TheKernel `8d1afaa`) |
| 752 | [libc asks imaged for programs linked against shared libraries (spawn-3, K216's first code)](752-spawn-3.md) | written | `86a284e9` (TheKernel `8d1afaa`) |
| 753 | [The first imaged: "not dynamic" answered, a trivial image prepared and started, the rest refused with a reason (imaged-1, K216)](753-imaged-1.md) | written | `9f127dc7` (TheKernel `8d1afaa`) |
| 754 | [Linking ahead of time: imaged links a program with its libraries from /system/lib into one static image; every program says its float ABI, and imaged refuses the other kind (shlib-2, K216 with hardfloat-1)](754-shlib-2.md) | written | `75d62798` (TheKernel `8d1afaa`) |
| 755 | [Every file in /system says its signed SHA-256 (pkgfs-hash, K216 with J99)](755-pkgfs-hash.md) | written | `a303f6d8` (TheKernel `8d1afaa`) |
| 756 | [A program's .bss is charged at load but filled when first touched, not zeroed at every start; a start's page plan in one place, tested on the host (spawn-4, K212)](756-spawn-4.md) | written | `20df07c8` (TheKernel `8d1afaa`) |
| 757 | [libc.so's pages shared between different programs: an image composed of several sealed objects (spawn-5, K212)](757-spawn-5.md) | written | `b2ad37c8` (TheKernel `8d1afaa`) |
| 758 | [The night's batch 18, built (night-b18)](758-night-b18.md) | written | `53d55a82` (TheKernel `8d1afaa`) |
| 759 | [Thread-locals in several objects linked into one block, and TLS descriptors (shlib-3, K216 step 4)](759-shlib-3.md) | written | `ddc12457` (TheKernel `8d1afaa`) |
| 760 | [Every library's constructors and destructors run, in the image's order (shlib-4, K216 step 2)](760-shlib-4.md) | written | `0c859fc9` (TheKernel `8d1afaa`) |
| 761 | [RELRO: a library's GOT and constant pointers read-only once relocated (shlib-5, K216 step 2)](761-shlib-5.md) | written | `85ccab47` (TheKernel `8d1afaa`) |
| 762 | [dl_iterate_phdr once per object: an unwinder finds a library's code (shlib-6, K216 step 4)](762-shlib-6.md) | written | `0c2783f7` (TheKernel `8d1afaa`) |
| 763 | [dlsym, dladdr, and dlopen of what the image holds (shlib-7, K216 step 5's first half)](763-shlib-7.md) | written | `8c9273bb` (TheKernel `8d1afaa`) |
| 764 | [Loading a library later: dlopen over imaged's Load and the kernel's map (shlib-8, K216 step 5's second half)](764-shlib-8.md) | written | `cbb94191` (TheKernel `8d1afaa`) |
| 765 | [dlsym(RTLD_NEXT): the next definition after the caller's object (shlib-10, K216)](765-shlib-10.md) | written | `5cf5b7a2` (TheKernel `8d1afaa`) |
| 766 | [Thread-locals in a library loaded later: a static reserve in every thread (shlib-9, K216)](766-shlib-9.md) | written | `f35868c8` (TheKernel `8d1afaa`) |
| 767 | [libc.so exports its own memcpy, memmove, memset, memcmp, bcmp and strlen (shlib-11)](767-shlib-11.md) | written | `1f31a3a5` (TheKernel `8d1afaa`) |
| 768 | [Frames zeroed ahead by idle CPUs (spawn-6, K212 step 4's rest)](768-spawn-6.md) | written | `d96dde14` (TheKernel `8d1afaa`) |
| 769 | [The book's quotes, in step with main again (docs-quotes-1)](769-docs-quotes-1.md) | written | `935f28c5` (TheKernel `8d1afaa`) |
| 770 | [The night's batch 19, built (night-b19)](770-night-b19.md) | written | `af33c45b` (TheKernel `8d1afaa`) |
| 771 | [A server between two requests, lent nothing, that never ran again (lend-race-1)](771-lend-race-1.md) | written | `cba9d9ed` (TheKernel `8d1afaa`) |
| 772 | [The lossy network test took httpd's patience for a TCP fault (lossy-wait-1)](772-lossy-wait-1.md) | written | `5f40ffe2` (TheKernel `8d1afaa`) |
| 773 | [test-races-1: four tests that could fail by chance](773-test-races-1.md) | written | `4480dc37` (TheKernel `b7618a7`) |
| 774 | [make repeat names a failed part again, and what flakes on main (j95-flaky-1)](774-j95-flaky-1.md) | written | `01bebc1b` (TheKernel `b7618a7`) |
| 775 | [bigmem64-test's rare failures, run again on main (k50-bigmem-1)](775-k50-bigmem-1.md) | written | `a8f3870f` (TheKernel `b7618a7`) |
| 776 | [A test that could not run says so, and coverage shows it (coverage-skip-1)](776-coverage-skip-1.md) | written | `e4bbaeac` (TheKernel `b7618a7`) |
| 777 | [Routes and interfaces from a program (netinfo-1)](777-netinfo-1.md) | written | `c6cf39a3` (TheKernel `b7618a7`) |
| 778 | [Each thread its own signal mask, and _start's stack end found again (sigmask-thread-1)](778-sigmask-thread-1.md) | written | `a14a52df` (TheKernel `b7618a7`) |
| 779 | [Non-blocking pipes (pipe-nonblock-1)](779-pipe-nonblock-1.md) | written | `feb09f40` (TheKernel `b7618a7`) |
| 780 | [sigwait, sigwaitinfo and sigtimedwait (sigwait-1)](780-sigwait-1.md) | written | `84cb438b` (TheKernel `b7618a7`) |
| 781 | [A script's jobs, the rest of J84 (sh-jobs-2)](781-sh-jobs-2.md) | written | `710e9e99` (TheKernel `b7618a7`) |
| 782 | [cargo: incremental builds, and rustc built here (cargo-2)](782-cargo-2.md) | written | `3122978c` (TheKernel `b7618a7`) |
| 783 | [rustc and cargo on AArch64 TheTaaJ (rustc-aarch64-1)](783-rustc-aarch64-1.md) | written | `d8ce4400` (TheKernel `b7618a7`) |
| 784 | [rustc's fixed cost per run on TheTaaJ (rustc-startup-1)](784-rustc-startup-1.md) | written | `69e4c830` (TheKernel `b7618a7`) |
| 785 | [The whole of CMake on TheTaaJ: cmake, ctest and cpack (cmake-2)](785-cmake-2.md) | written | `d2b6d747` (TheKernel `b7618a7`) |
| 786 | [C++ projects under CMake on TheTaaJ, with its own clang++ (cmake-3)](786-cmake-3.md) | written | `7f3d6a07` (TheKernel `b7618a7`) |
| 787 | [night-c1: the branches behind the batches, combined and tested once](787-night-c1.md) | written | `38f5919a` (TheKernel `b7618a7`) |
| 788 | [TLS key shares on P-256, and the HelloRetryRequest (tls-4)](788-tls-4.md) | written | `9bb50873` (TheKernel `b7618a7`) |
| 789 | [ML-KEM-768, and TLS's X25519MLKEM768 (mlkem-1)](789-mlkem-1.md) | written | `d09d1abc` (TheKernel `b7618a7`) |
| 790 | [mlkem-native as the audited suite's ML-KEM-768 (mlkem-2)](790-mlkem-2.md) | written | `2e2d4ece` (TheKernel `b7618a7`) |
| 791 | [ML-DSA-65, post-quantum signatures (mldsa-1)](791-mldsa-1.md) | written | `d26917c5` (TheKernel `b7618a7`) |
| 792 | [mldsa-native as the audited suite's ML-DSA-65 (mldsa-2)](792-mldsa-2.md) | written | `18caa87b` (TheKernel `b7618a7`) |
| 793 | [Hybrid package signatures: Ed25519 and ML-DSA-65 (pkgsig-pq-1)](793-pkgsig-pq-1.md) | written | `cbbee48f` (TheKernel `b7618a7`) |
| 794 | [Hybrid signing keys in the keyring (keyring-pq-1)](794-keyring-pq-1.md) | written | `3dc64abe` (TheKernel `b7618a7`) |
| 795 | [The AVX2 builds of mlkem-native and mldsa-native (pq-avx2-1)](795-pq-avx2-1.md) | written | `253b45b7` (TheKernel `b7618a7`) |
| 796 | [The CPU's own crypto instructions (aes-ni-1)](796-aes-ni-1.md) | written | `86dab9d9` (TheKernel `b7618a7`) |
| 797 | [SSH, the client's first step (ssh-1)](797-ssh-1.md) | written | `6ef38c31` (TheKernel `b7618a7`) |
| 798 | [A signed repository: pkg update and pkg fetch (repo-1)](798-repo-1.md) | written | `4fea8d20` (TheKernel `b7618a7`) |
| 799 | [System updates: a set switched whole, kept, rolled back (update-1)](799-update-1.md) | written | `3739bbf9` (TheKernel `b7618a7`) |
| 800 | [The crypto chain in one branch (crypto-chain-c1)](800-crypto-chain-c1.md) | written | `87dabe37` (TheKernel `b7618a7`) |
| 801 | [The block cache in one arena, and the deferred create on by default (block-arena-1)](801-block-arena-1.md) | written | `a57d10fb` (TheKernel `b7618a7`) |
| 802 | [Encrypted TaajFS volumes, the first slice (tfs-crypt-2, K184)](802-tfs-crypt-2.md) | written | `60d867ab` (TheKernel `b7618a7`) |
| 803 | [Encrypted TaajFS: seal-tree copies, /mnt, rotation (tfs-crypt-3, K184)](803-tfs-crypt-3.md) | written | `fdacf05f` (TheKernel `b7618a7`) |
| 804 | [Encrypted TaajFS: the key ring's key, no key file (tfs-crypt-4, K184)](804-tfs-crypt-4.md) | written | `bdc63a2a` (TheKernel `b7618a7`) |
| 805 | [Writable clones, and a roll back that keeps what it undoes (snap-2, J114)](805-snap-2.md) | written | `7ebc54e8` (TheKernel `b7618a7`) |
| 806 | [Snapshots, clones and roll backs through the file service; the `snap` command (snap-3, J114)](806-snap-3.md) | written | `759ba330` (TheKernel `b7618a7`) |
| 807 | [The TaajFS chain on night-b19: block-arena-1, tfs-crypt-2/3/4, snap-2, snap-3 (taajfs-chain-b19)](807-taajfs-chain-b19.md) | written | `9ae4bc0e` (TheKernel `b7618a7`) |
| 808 | [Writing ext4 through its journal (ext4-3)](808-ext4-3.md) | written | `d52f9506` (TheKernel `b7618a7`) |
| 809 | [Big directories, links, attributes and open files on ext4 (ext4-4)](809-ext4-4.md) | written | `a2478590` (TheKernel `b7618a7`) |
| 810 | [The orphan file and extended attributes on ext4 (ext4-5)](810-ext4-5.md) | written | `70bb0495` (TheKernel `b7618a7`) |
| 811 | [The TaajFS chain and ext4-3/4/5 on main (taajfs-chain-c1)](811-taajfs-chain-c1.md) | written | `5595e1f3` (TheKernel `b7618a7`) |
| 812 | [Shrinking a TaajFS volume over blocks in use, offline and online (shrink-1, J118)](812-shrink-1.md) | written | `7b97ade8` (TheKernel `9c85e60`) |
| 813 | [Shrinking an encrypted TaajFS volume: its seal tree moved inside the old end (shrink-2, J118)](813-shrink-2.md) | written | `c1cdf415` (TheKernel `9c85e60`) |
| 814 | [taajfs's tests: faster under coverage, and the error paths tested (taajfs-tests-1)](814-taajfs-tests-1.md) | written | `b5b877fc` (TheKernel `9c85e60`) |
| 815 | [night-c2: the three shrink branches on main, and what the merge left out](815-night-c2.md) | written | `3885f9e3` (TheKernel `9c85e60`) |
| 816 | [Memory low said at once, and a sound test that knows an underrun (k50-pressure-1)](816-k50-pressure-1.md) | written | `098c19df` (TheKernel `0fb74a2`) |
| 817 | [Six more tests that a busy host could fail (j95-flaky-2)](817-j95-flaky-2.md) | written | `d06c18ed` (TheKernel `0fb74a2`) |
| 818 | [The clock goes before the serial port (serial-tick-1)](818-serial-tick-1.md) | written | `0a974615` (TheKernel `0fb74a2`) |
| 819 | [The serial port gets half a tick, not all of it (serial-share-1)](819-serial-share-1.md) | written | `766db1d1` (TheKernel `acb461d`) |
| 820 | [`mem` counts the machine's memory, not its addresses (mem-count-1)](820-mem-count-1.md) | written | `eb0379ac` (TheKernel `acb461d`) |
| 821 | [The system is on the disk it was started from (boot-stick-1: K1, K12)](821-boot-stick-1.md) | written | `922b1eca` (TheKernel `bff585d`) |
| 822 | [Two USB controllers, and more than 8 devices on each (usb-two-1: K76)](822-usb-two-1.md) | written | `79416353` (TheKernel `bff585d`) |
| 823 | [Any disk on a SATA controller can be the system's (sata-disks-1: K9, K12)](823-sata-disks-1.md) | written | `20779f9e` (TheKernel `bff585d`) |
| 824 | [Big disks: mounted in time, and a commit's work is what it changed (big-mount-1: K259, J118)](824-big-mount-1.md) | written | `f500ab50` (TheKernel `bff585d`) |
| 825 | [The PC's own disk, seen from the stick: installed systems, and Windows' files (mnt-disks-1: J67, J119)](825-mnt-disks-1.md) | written | `4a6baac3` (TheKernel `bff585d`) |
| 826 | [A hung init is started again (init-hang-1: E3, K147's rest)](826-init-hang-1.md) | written | `0c954a17` (TheKernel `bff585d`) |
| 827 | [A running program keeps its services when the registry crashes (registry-hold-1: K147, K148)](827-registry-hold-1.md) | written | `48c00c4a` (TheKernel `bff585d`) |
| 828 | [A soak test that hurts its machine (soak-faults-1: K213, K214)](828-soak-faults-1.md) | written | `756f4f8f` (TheKernel `bff585d`) |
| 829 | [With no memory left, the program that took it ends (memory-manager-1: K86)](829-memory-manager-1.md) | written | `d9ab88fc` (TheKernel `bff585d`) |
| 830 | [A service stopped on purpose did not die of its request (crash-count-1: K148)](830-crash-count-1.md) | written | `f1d3c059` (TheKernel `bff585d`) |
| 831 | [A fault that happens (service-kill-1: K214)](831-service-kill-1.md) | written | `f9c7737b` (TheKernel `bff585d`) |
| 832 | [What Milestone 1's full test found (m1-fixes-1)](832-m1-fixes-1.md) | written | `ec77b116` (TheKernel `bff585d`) |
| 833 | [The watchdog the firmware describes (watchdog-wdat-1: K223)](833-watchdog-wdat-1.md) | written | `b23c25ae` (TheKernel `bff585d`) |
| 834 | [The tests by hand of Milestones 1 and 2, on a simulated PC (m2-manual-test-1)](834-m2-manual-test-1.md) | written | `98eb71ee` (TheKernel `bff585d`) |
| 835 | [A disk that fails under a running machine (disk-gone-1: K215, K214)](835-disk-gone-1.md) | written | `07774e5a` (TheKernel `bff585d`) |
| 836 | [A system call that finds no memory waits for it, as a program's touch does (memory-wait-1: K86's rest)](836-memory-wait-1.md) | written | `d8d8b280` (TheKernel `bff585d`) |
| 837 | [The kernel's log over the network, on a card of its own (netdebug-1: K225's first part)](837-netdebug-1.md) | written | `cca00084` (TheKernel `bff585d`) |
| 838 | [gdb over the network, on the kernel's own card (netdebug-2: K225's second part)](838-netdebug-2.md) | written | `a0a12889` (TheKernel `bff585d`) |
| 839 | [A user's view of the disk (users-1: K108's first step)](839-users-1.md) | written | `f5faea37` (TheKernel `bff585d`) |
| 840 | [Users and login (users-3: K108's third step)](840-users-3.md) | written | `e0426ec5` (TheKernel `bff585d`) |
| 841 | [A session's names: GIVE in the registry (users-2: K108's second step)](841-users-2.md) | written | `8fb6a697` (TheKernel `bff585d`) |
| 842 | [The system disk's user slots (k109-1: K109's first step)](842-k109-1.md) | written | `cf135b4c` (TheKernel `bff585d`) |
| 843 | [The system disk unlocked at the log-in (k109-2: K109's second step)](843-k109-2.md) | written | `1ef83e15` (TheKernel `bff585d`) |
| 844 | [C programs put at random, and debuggers told where (aslr-c-1)](844-aslr-c-1.md) | written | `203aa084` (TheKernel `bff585d`) |
| 845 | [A read during another thread's copy-on-write copy killed the program (cow-race-1)](845-cow-race-1.md) | written | `7faf61c3` (TheKernel `bff585d`) |
| 846 | [Copy-on-write audited for a Dirty COW (cow-audit-1)](846-cow-audit-1.md) | written | `3cfc974e` (TheKernel `bff585d`) |
| 847 | [The terminal waits for the settings service (term-wait-1)](847-term-wait-1.md) | written | `f3ea6be7` (TheKernel `bff585d`) |
| 848 | [Everything unmerged on one branch, for one full test (combined-m2-1)](848-combined-m2-1.md) | written | `26bde10b` (TheKernel `bff585d`) |
| 849 | [An update that does not come up is rolled back by itself (pkg-rollback-1)](849-pkg-rollback-1.md) | written | `dae762a4` (TheKernel `bff585d`) |
| 850 | [System updates, second step: a snapshot before each update, and its record (update-2, J102)](850-update-2.md) | written | `9e41a250` (TheKernel `bff585d`) |
| 851 | [Signed programs, first step: the signed list and the check (k106-1, K106)](851-k106-1.md) | written | `69affaab` (TheKernel `bff585d`) |
| 852 | [A key ring per user (users-4: K108's fourth step)](852-users-4.md) | written | `18f73ac8` (TheKernel `bff585d`) |
| 853 | [M3's branches on one top (combined-m3-1)](853-combined-m3-1.md) | written | `8e452edd` (TheKernel `bff585d`) |
| 854 | [The kernel linked position-independent, and the UEFI loader relocates it (k135-kaslr-1)](854-k135-kaslr-1.md) | written | `00603c4e` (TheKernel `bff585d`) |
| 855 | [The kernel runs where the loader moved it, and the UEFI loader can move it (k135-kaslr-2)](855-k135-kaslr-2.md) | written | `ac85a36f` (TheKernel `bff585d`) |
| 856 | [hibernate64-test: the resume wrote two words into a sleeping thread's stack (hib-fix-1)](856-hib-fix-1.md) | written | `abce210e` (TheKernel `bff585d`) |
| 857 | [The kernel at a random virtual address on every UEFI boot (k135-kaslr-3)](857-k135-kaslr-3.md) | written | `26679eaf` (TheKernel `bff585d`) |
| 858 | [Switching off through the AML interpreter: `\_S5` evaluated, `\_PTS(5)` run (k13-s5-1)](858-k13-s5-1.md) | written | `71e280a3` (TheKernel `bff585d`) |
| 859 | [escape's children may write to the kernel's log, and must (escape-log-1)](859-escape-log-1.md) | written | `cbdf669d` (TheKernel `bff585d`) |
| 860 | [A kept package list that can't be read: settled at every start, and said (pkgboot-kept-1)](860-pkgboot-kept-1.md) | written | `5e2d7a61` (TheKernel `bff585d`) |
| 861 | [Tab completes users' names, for an administrator only (k267-users-1)](861-k267-users-1.md) | written | `6e5be23e` (TheKernel `bff585d`) |
| 862 | [The file chooser kept to the session's own view, and started in its home (chooser-session-1)](862-chooser-session-1.md) | written | `1b93b001` (TheKernel `bff585d`) |
| 863 | [K135 in the BIOS loader: a BIOS boot runs the kernel at a random place too (k135-bios-1)](863-k135-bios-1.md) | written | `8e09d1a1` (TheKernel `bff585d`) |
| 864 | [RISC-V's disk and PCI boots in the regular test list (rv-tests-1)](864-rv-tests-1.md) | written | `8ea8ca43` (TheKernel `bff585d`) |
| 865 | [Two threads racing one call's buffers: the racing-buffers fuzzer (race-1)](865-race-1.md) | written | `6ec09565` (TheKernel `bff585d`) |
| 866 | [A background job that asks for the keyboard is stopped and said (SIGTTIN), and why TheTaaJ needs no kernel process groups (k45-ttin-1)](866-k45-ttin-1.md) | written | `c646c85f` (TheKernel `bff585d`) |
| 867 | [What a flat battery does: `power.critical`, warned, then the action, then off (battery-critical-1)](867-battery-critical-1.md) | written | `5f042eb7` (TheKernel `bff585d`) |
| 868 | [Resuming a keyring image after log-in: why it was not built, and the design proposed (k245-resume-design-1)](868-k245-resume-design-1.md) | written | `d588175d` (TheKernel `bff585d`) |
| 869 | [The screen-off time kept across boots (settings-kept-1: K244), and why the volume is not yet (K237)](869-settings-kept-1.md) | written | `e363acbc` (TheKernel `bff585d`) |
| 870 | [The imaged tests' chello linked at a fixed address again (imaged-fix-1)](870-imaged-fix-1.md) | written | `358286f5` (TheKernel `bff585d`) |
| 871 | [What the full test of the night stack found (full-test-fixes-1)](871-full-test-fixes-1.md) | written | `756f4f8f` (TheKernel `bff585d`) |
| 872 | [What a name was found to be, kept under the bytes it was read from: lookups and reads twice as fast (j115-1)](872-j115-1.md) | written | `85300dd0` (TheKernel `04e8d85`) |
| 873 | [The disk's waits in the file service's timings: a commit is two writes at ~180 µs and two flushes at ~50 (j115-2)](873-j115-2.md) | written | `04f21251` (TheKernel `04e8d85`) |
| 874 | [A commit's record: the superblock goes with its tree, one flush a commit, not two (j115-3)](874-j115-3.md) | written | `7e9deb76` (TheKernel `04e8d85`) |
| 875 | [The browser's protocol in crates: `http` (POST, forms, keep-alive, redirects) and `cookies` (RFC 6265); browse switched to them (k235-1)](875-k235-1.md) | written | `4e1dc7e1` (TheKernel `04e8d85`) |
| 876 | [Git over HTTP and HTTPS: `git-remote-http`, TheTaaJ's own remote helper; the `gitwire` crate; the `http` client streams (k260-1)](876-k260-1.md) | written | `c038c508` (TheKernel `04e8d85`) |
| 877 | [Email: the `mail` crate and the `mail` program - SMTP and IMAP over TLS (k236-1, K236)](877-k236-1.md) | written | `49670e2c` (TheKernel `04e8d85`) |
| 878 | [Opus: the `opus` crate (RFC 6716 with RFC 8251, Ogg Opus by RFC 7845), checked against the RFC's test vectors; `play` plays Ogg Opus files (k238-1)](878-k238-1.md) | written | `1df90e22` (TheKernel `04e8d85`) |
| 879 | [Opus in the boot test: audio-test.sh's last step plays an Ogg Opus file (k238-2, K238)](879-k238-2.md) | written | `df77da1b` (TheKernel `04e8d85`) |
| 880 | [Vorbis and MP3: two decoders, and `play` plays both (k238-3, K238)](880-k238-3.md) | written | `3aee2460` (TheKernel `04e8d85`) |
| 881 | [The input methods' big dictionary: `imedict`, made from Unicode's Unihan (k234-1, K234)](881-k234-1.md) | written | `7eb0d3ee` (TheKernel `04e8d85`) |
| 882 | [The input methods use the big dictionary: `ime` reads `imedict` (k234-2, K234)](882-k234-2.md) | written | `39f5e3b4` (TheKernel `04e8d85`) |
| 883 | [The sandbox-escape fuzzer's file step: a user's view, tried every way out (escape-files-1, K248)](883-escape-files-1.md) | written | `12a5fa94` (TheKernel `04e8d85`) |
| 884 | [The sandbox-escape fuzzer's network step: a connection, a listener and a socket, tried every way out (escape-net-1, K248)](884-escape-net-1.md) | written | `9f7c98b5` (TheKernel `04e8d85`) |
| 885 | [TPM 2.0 sealing: the `tpm2` crate - a secret sealed to PCR values, tested against swtpm (k182-2)](885-k182-2.md) | written | `2f471096` (TheKernel `04e8d85`) |
| 886 | [The TPM, driven: ACPI's TPM2 to `tpmd` and a sealed secret (tpmd-1, K182)](886-tpmd-1.md) | written | `d9e72144` (TheKernel `04e8d85`) |
| 887 | [The system keyring sealed to the TPM (k182-3, K182)](887-k182-3.md) | written | `21e324d6` (TheKernel `04e8d85`) |
| 888 | [keyd's part of K245's resume after log-in (k245-keyd-1)](888-k245-keyd-1.md) | written | `bd7c1b11` (TheKernel `04e8d85`) |
| 889 | [Signed programs, second step: the shell checks before it grants (k106-2, K106)](889-k106-2.md) | written | `58b205dd` (TheKernel `de6d596`) |
| 890 | [Per-user keys: a user's files sealed with their own key (k184-2, K184)](890-k184-2.md) | written | `346655b9` (TheKernel `de6d596`) |
| 891 | [A user's key kept until their last session ends (k184-3, K184)](891-k184-3.md) | written | `78891961` (TheKernel `de6d596`) |
| 892 | [Signed programs on the run disks and the stick (k106-3, K106)](892-k106-3.md) | written | `ed5adf83` (TheKernel `de6d596`) |
| 893 | [Where a small file's time goes after j115-3: one commit, not two, gains nothing (j115-4, J115)](893-j115-4.md) | written | `3d027490` (TheKernel `de6d596`) |
| 894 | [tpm2's swtpm tests no longer cross each other (tpm2-ports-1, K182)](894-tpm2-ports-1.md) | written | `67a4e2d5` (TheKernel `de6d596`) |
| 895 | [The escape fuzzer through the keyring: any program could stop keyd, and now cannot (keyescape-1, K248, K182)](895-keyescape-1.md) | written | `47a5e1a3` (TheKernel `de6d596`) |
| 896 | [The escape fuzzer through the settings: one message from any program stopped settingsd, and now cannot (settingsescape-1, K248, K150)](896-settingsescape-1.md) | written | `4e7fc134` (TheKernel `de6d596`) |
| 897 | [A bad metadata block is mended when it is read, not only by a scrub (j116-mend-1, J116)](897-j116-mend-1.md) | written | `1603fa64` (TheKernel `de6d596`) |
| 898 | [The public web's roots on the disk: browse reads example.com, Wikipedia and GitHub over HTTPS (https-roots-1, K235, K260)](898-https-roots-1.md) | written | `4c24fe92` (TheKernel `de6d596`) |
| 899 | [git logs in over HTTP: the address's `user:password@`, or git's credential helpers (git-login-1, K260)](899-git-login-1.md) | written | `44c7102a` (TheKernel `de6d596`) |
| 900 | [browse takes gzip and deflate: Content-Encoding undone, a bomb refused (browse-gzip-1, K235)](900-browse-gzip-1.md) | written | `c60db78e` (TheKernel `de6d596`) |
| 901 | [A small file's commit on the CPU: a block summed once while the cache keeps it (j115-5, J115)](901-j115-5.md) | written | `d5b53e0e` (TheKernel `de6d596`) |
| 902 | [Discards gathered and sent together: a remove no longer pays a request to the disk (j117-batch-1, J117)](902-j117-batch-1.md) | written | `a79fa25f` (TheKernel `de6d596`) |
| 903 | [Tonight's items' rows made true: J116 and J117 done, J115's and K235's steps noted (rows-true-2)](903-rows-true-2.md) | written | `64481ae1` (TheKernel `de6d596`) |
| 904 | [libc's terminal: getpass reads the keyboard, never a pipe; /dev/tty read-write is the terminal (j65-tty-1, J65)](904-j65-tty-1.md) | written | `d01bcf30` (TheKernel `de6d596`) |
| 905 | [git on the disk a machine runs from: a public repository cloned over HTTPS (git-disk-1, K260)](905-git-disk-1.md) | written | `6352fa0b` (TheKernel `de6d596`) |
| 906 | [Where fs's open(O_CREAT) goes on TheTaaJ, and a parse of a whole directory each 0 B file paid (j115-6, J115)](906-j115-6.md) | written | `9e7a5466` (TheKernel `de6d596`) |
| 907 | [opt-level 3 for the file service measured on TheTaaJ: no faster (j115-7, J115)](907-j115-7.md) | written | `711bec31` (TheKernel `de6d596`) |
| 908 | [Three rows marked Done: K209, J119, E3 (rows-true-3)](908-rows-true-3.md) | written | `b19b7a98` (TheKernel `de6d596`) |
| 909 | [tlsserve and ssh signed on their test disks: four boot tests broken by K106 (k106-tests-1, K106)](909-k106-tests-1.md) | written | `48c889c0` (TheKernel `de6d596`) |
| 910 | [ssh: new key exchanges when the server asks, and the command's bytes as they come (ssh-rekey-1, K185)](910-ssh-rekey-1.md) | written | `af9e3079` (TheKernel `de6d596`) |
| 911 | [ssh: known_hosts' hashed names and patterns (ssh-hosts-1, K185)](911-ssh-hosts-1.md) | written | `5c5bbdf0` (TheKernel `de6d596`) |
| 912 | [K182 marked Done (rows-true-4)](912-rows-true-4.md) | written | `47f58d11` (TheKernel `de6d596`) |
| 913 | [The SSH server's protocol, in the `ssh` crate (sshd-1, K185)](913-sshd-1.md) | written | `72e70963` (TheKernel `de6d596`) |
| 914 | [sshd on TheTaaJ: OpenSSH's ssh logs in from the host (sshd-2, K185)](914-sshd-2.md) | written | `353a3da9` (TheKernel `de6d596`) |
| 915 | [K181's AArch64 half: a program may read the CPU's ID registers (id-regs-1)](915-id-regs-1.md) | written | `edd44e1b` (TheKernel `de6d596`) |
| 916 | [The CPU's crypto instructions on AArch64 (k181-a64-1, K181)](916-k181-a64-1.md) | written | `cb2de474` (TheKernel `de6d596`) |
| 917 | [Rows that say what is built: J114, J101, K262 (rows-true-5)](917-rows-true-5.md) | written | `3ac5b9de` (TheKernel `de6d596`) |
| 918 | [Growing an encrypted TaajFS volume (grow-crypt-1, J118)](918-grow-crypt-1.md) | written | `790e18c4` (TheKernel `de6d596`) |
| 919 | [git over SSH, both ways (git-ssh-1, K260 with K185)](919-git-ssh-1.md) | written | `d3be1a85` (TheKernel `de6d596`) |
| 920 | [K181's AArch64 routines in the constant-time check (k181-ct-1)](920-k181-ct-1.md) | written | `b3daa431` (TheKernel `de6d596`) |
| 921 | [Ours takes over, an algorithm at a time (k180-1, K180)](921-k180-1.md) | written | `775b49b1` (TheKernel `de6d596`) |
| 922 | [read-retry-1: a block whose check fails is read again from the medium before its copy](922-read-retry-1.md) | written | `4caddb64` (TheKernel `de6d596`) |
| 923 | [alloc-runs-1: a file's data in one piece where it can be](923-alloc-runs-1.md) | written | `6693b628` (TheKernel `de6d596`) |
| 924 | [K212: where a start's time goes now - re-reading the program from the disk (spawn-7, measured, no code)](924-spawn-7.md) | written | `49c61d06` (TheKernel `de6d596`) |
| 925 | [K212: TaajFS's cache keeps files' data (cache-data-2)](925-cache-data-2.md) | written | `9348b97d` (TheKernel `de6d596`) |
| 926 | [A request on a shared channel, its answer at another end, in one call (call-reply-1)](926-call-reply-1.md) | written | `5322f18f` (TheKernel `de6d596`) |
| 927 | [Where a program start's time goes on one CPU (onecpu-1)](927-onecpu-1.md) | written | `3af98369` (TheKernel `de6d596`) |
| 928 | [The display's copy to the screen, a row at a time (display-present-1)](928-display-present-1.md) | written | `0675734d` (TheKernel `de6d596`) |
| 929 | [Interrupt time kept apart from threads' CPU time (irq-time-1)](929-irq-time-1.md) | written | `2ddd7780` (TheKernel `de6d596`) |
| 930 | [The terminal moves its drawn rows on a scroll (term-scroll-1)](930-term-scroll-1.md) | written | `59fee8b5` (TheKernel `de6d596`) |
| 931 | [The firmware's framebuffer write-combining on the PC (fb-wc-1)](931-fb-wc-1.md) | written | `e3af7625` (TheKernel `de6d596`) |
| 932 | [The display draws a window's damage at most once a tick (display-frame-1)](932-display-frame-1.md) | written | `d96aa391` (TheKernel `de6d596`) |
| 933 | [A card's video memory write-combining for its driver, named card by card (fb-wc-2)](933-fb-wc-2.md) | written | `b9c273c0` (TheKernel `de6d596`) |
| 934 | [An answered caller held for 10 us, not for one system call (sched-30)](934-sched-30.md) | written | `5629473e` (TheKernel `de6d596`) |
| 935 | [The fuzzer's children make their calls again (fuzz-stops-1)](935-fuzz-stops-1.md) | written | `4c10c452` (TheKernel `de6d596`) |
| 936 | [full-1217-fix-1: the full test's three failures, all in tests, none in a feature](936-full-1217-fix-1.md) | written | `c73d923c` (TheKernel `de6d596`) |
| 937 | [K252: Linux beside TheTaaJ on the same QEMU, and the x2APIC by default (sched-27)](937-sched-27.md) | written | `10a99451` (TheKernel `0c2b8b6`) |
| 938 | [K252: a cross-CPU wake taken apart step by step, and KVM's paravirtual end of interrupt (sched-28)](938-sched-28.md) | written | `e5ea7774` (TheKernel `0c2b8b6`) |
| 939 | [K252: KVM's paravirtual IPI measured - no faster than the command register here (pv-ipi-1, journal only)](939-pv-ipi-1.md) | written | `2c7fc62b` (TheKernel `0c2b8b6`) |
| 940 | [K252: a Linux guest's wake taken apart the same way - where TheTaaJ's 6-8 µs go (linux-wakeparts-1)](940-linux-wakeparts-1.md) | written | `d4200f4f` (TheKernel `0c2b8b6`) |
| 941 | [K252: a woken waiter no longer sets up a second wait to find its first one over (return-path-1)](941-return-path-1.md) | written | `98c27c1d` (TheKernel `0c2b8b6`) |
| 942 | [K257: the saver profile packs woken threads onto awake cores (sched-29)](942-sched-29.md) | written | `c63e2db9` (TheKernel `0c2b8b6`) |
| 943 | [K259: where a boot's time goes, measured from a disk; a quick boot without the PIT (boot-9)](943-boot-9.md) | written | `efb0d4de` (TheKernel `0c2b8b6`) |
| 944 | [K281: a disk request without mapping the client's window (memrw-1)](944-memrw-1.md) | written | `9020383c` (TheKernel `0c2b8b6`) |
| 945 | [K?-long-unmap measured under emulation; AArch64's walks 70 times faster (long-unmap-3)](945-long-unmap-3.md) | written | `c81d3d14` (TheKernel `0c2b8b6`) |
| 946 | [One wait for a chunk's AArch64 TLB flushes (long-unmap-4)](946-long-unmap-4.md) | written | `4532d045` (TheKernel `0c2b8b6`) |
| 947 | [K258: TheTaaJ on 64, 128 and 255 CPUs (scale-1, measured, no code)](947-scale-1.md) | written | `05852349` (TheKernel `0c2b8b6`) |
| 948 | [The volume kept across boots: `audio.volume` and `volumed` (volume-kept-1)](948-volume-kept-1.md) | written | `9da0dc36` (TheKernel `0c2b8b6`) |
| 949 | [The volume keys (volume-keys-1)](949-volume-keys-1.md) | written | `7f60457c` (TheKernel `0c2b8b6`) |
| 950 | [volumed puts the volume back after the mixer returns (volume-kept-2)](950-volume-kept-2.md) | written | `ab6d9a81` (TheKernel `0c2b8b6`) |
| 951 | [zlib's and ninja's objects rebuilt when their flags change (zlib-flags-1)](951-zlib-flags-1.md) | written | `eab16b23` (TheKernel `0c2b8b6`) |
| 952 | [Tests that a slow host failed: the serial self-test, audio64, and failed logs kept (stall-tests-1)](952-stall-tests-1.md) | written | `2e0add36` (TheKernel `0c2b8b6`) |
| 953 | [`ps` and `top` show the CPUs' interrupt time (irq-time-2)](953-irq-time-2.md) | written | `9cc8aa47` (TheKernel `0c2b8b6`) |
| 954 | [A hibernated session resumed only at its own user's log-in (k245-user-1)](954-k245-user-1.md) | written | `f0babea3` (TheKernel `0c2b8b6`) |
| 955 | [next-mak-1: MaK-WSL's branches for the round after full-1217, merged onto full-1217-fix-1](955-next-mak-1.md) | written | `6d28ad7c` (TheKernel `0c2b8b6`) |
| 956 | [Asking the registry's list first makes a start slower, and the refusals no longer cost (with-mounts-1, journal only)](956-with-mounts-1.md) | written | `ca17dff1` (TheKernel `0c2b8b6`) |
| 957 | [A merge refuses an entry without its testing note before anything changes (merge-stop-1)](957-merge-stop-1.md) | written | `bb0a83f1` (TheKernel `0c2b8b6`) |
| 958 | [registry-quiet-1: the registry no longer logs every program's probes of the mounts](958-registry-quiet-1.md) | written | `784963a3` (TheKernel `0c2b8b6`) |
| 959 | [Rows that say what is built: J57, K106, K109, K184, K180 (rows-true-6)](959-rows-true-6.md) | written | `45e581cc` (TheKernel `0c2b8b6`) |
| 960 | [build-lock-1: one build of a port's directory at a time; full-1217's git tests never ran](960-build-lock-1.md) | written | `c73c0fdf` (TheKernel `0c2b8b6`) |
| 961 | [full-1218-fix-1: three of my test scripts fixed after full-1218's night test (browse-test, keyring guards, power-test)](961-full-1218-fix-1.md) | written | `7f3b76ae` (TheKernel `0c2b8b6`) |
| 962 | [privacy-paths-1: no TheTaaJ program says where it was built - rustc's paths remapped, and a check](962-privacy-paths-1.md) | written | `00b80e3a` (TheKernel `0c2b8b6`) |
| 963 | [c-window-1: windows for C programs - taaj/window.h in libc](963-c-window-1.md) | written | `64d662e7` (TheKernel `0c2b8b6`) |
| 964 | [netsurf-1: NetSurf 3.11 on TheTaaJ - it lays out and draws a page, headless (K235, step 1)](964-netsurf-1.md) | written | `03df0f0e` (TheKernel `0c2b8b6`) |
| 965 | [taajfs-read-1: a file's whole blocks read straight into the reader's buffer](965-taajfs-read-1.md) | written | `93766953` (TheKernel `0c2b8b6`) |
| 966 | [Six items' rows made true: K238's four formats, K235's and K169's entry numbers, J99's, K251's and K108's steps (rows-2)](966-rows-2.md) | written | `f5fd99e2` (TheKernel `0c2b8b6`) |
| 967 | [SIGCHLD at a child's stop and continue: job control's last kernel part (k45-chld-1)](967-k45-chld-1.md) | written | `f7eb7c5b` (TheKernel `0c2b8b6`) |
| 968 | [k45-libc-1: SA_NOCLDSTOP reaches the kernel - libc's half of K45's SIGCHLD at a child's stop and continue](968-k45-libc-1.md) | written | `f222c184` (TheKernel `0c2b8b6`) |
| 969 | [k106-imaged-1: the image test's sh in /bin and signed (K106's last test disk)](969-k106-imaged-1.md) | written | `1efcfbd7` (TheKernel `0c2b8b6`) |
| 970 | [clib-chld-wait-1: sigsuspend's lost wake-up fixed; a SIGCHLD that never comes fails clib's check, rather than hanging the test](970-clib-chld-wait-1.md) | written | `6b83995c` (TheKernel `0c2b8b6`) |
| 971 | [taajfs-crc-1: TaajFS's block checksum by carry-less multiplication on x86-64 (K212, fix 2)](971-taajfs-crc-1.md) | written | `fdddf67d` (TheKernel `0c2b8b6`) |
| 972 | [k125-design-1: per-client channels, designed (K125's limit per program)](972-k125-design-1.md) | written | `8a7ceca4` (TheKernel `0c2b8b6`) |
| 973 | [The shell gives programs their environment (shell-env-1)](973-shell-env-1.md) | written | `5fc8c080` (TheKernel `0c2b8b6`) |
| 974 | [The tick kept through short idles: no timer write in a wake-up's path (tick-keep-1)](974-tick-keep-1.md) | written | `fdb3ab73` (TheKernel `0c2b8b6`) |
| 975 | [The choice and the charge taken apart: the own queue looked at once (sched-31)](975-sched-31.md) | written | `c8ac02ea` (TheKernel `0c2b8b6`) |
| 976 | [A switch that pokes nobody reads nothing more (sched-32: K254)](976-sched-32.md) | written | `a085ae1e` (TheKernel `0c2b8b6`) |
| 977 | [A walk's pages forgotten once, by the shootdown (unmap-walk-1)](977-unmap-walk-1.md) | written | `d8a4d9fd` (TheKernel `0c2b8b6`) |
| 978 | [A woken thread is not left behind a CPU that woke for another (sched-33)](978-sched-33.md) | written | `29292b80` (TheKernel `0c2b8b6`) |
| 979 | [The log on a virtio console: the driver and the kernel's handover (vconsole-2)](979-vconsole-2.md) | written | `86dfc66c` (TheKernel `0c2b8b6`) |
| 980 | [The CPU's features for programs: AT_HWCAP and AT_HWCAP2 (hwcap-1)](980-hwcap-1.md) | written | `b9a210b5` (TheKernel `0c2b8b6`) |
| 981 | [USB selective suspend on the second controller too (k83-usb-two-1: K83)](981-k83-usb-two-1.md) | written | `a3eb35d8` (TheKernel `0c2b8b6`) |
| 982 | [full-1219-fix-1: my two failures in full-1219's run (taajfs's PCLMULQDQ on a soft-float target, tcc-test's full disk)](982-full-1219-fix-1.md) | written | `1dd1760a` (TheKernel `0c2b8b6`) |
| 983 | [full-1219-fix-1, MaK-WSL's part: vconsole-2's two bugs (the dump written twice, the virtconsole in QEMU's anonymous places), and two review notes](983-full-1219-fix-1-mak.md) | written | `aec60a4a` (TheKernel `0c2b8b6`) |
| 984 | [A start no longer asks the registry for init each time, and taaj::start loses no handles (spawn-10)](984-spawn-10.md) | written | `8202b333` (TheKernel `48f0b98`) |
| 985 | [K212: init's answer taken apart with both sides' clocks; what an IBPB costs (spawn-9, measured, no code)](985-spawn-9.md) | written | `9386c3ae` (TheKernel `48f0b98`) |
| 986 | [The object wait, unless a word has moved: for ppoll and pselect (wait-unless-1)](986-wait-unless-1.md) | written | `8554706e` (TheKernel `48f0b98`) |
| 987 | [ppoll-1: ppoll, pselect, poll and select wait with OBJECT_WAIT_UNLESS - no handler waited through, no EINTR without one](987-ppoll-1.md) | written | `67f1697c` (TheKernel `48f0b98`) |
| 988 | [Interrupt time by kind: the timer, the serial port, TLB answers (irq-time-3, K282 step 3)](988-irq-time-3.md) | written | `b0975d5d` (TheKernel `48f0b98`) |
| 989 | [A program started again from an unchanged file is not read again (images-1)](989-images-1.md) | written | `26fb65a5` (TheKernel `48f0b98`) |
| 990 | [Bridges' own `_PRT`s: the swizzle stops at a bridge that routes its own slots (k14-bridge-prt-1)](990-k14-bridge-prt-1.md) | written | `5424a308` (TheKernel `48f0b98`) |
| 991 | [PCI interrupt links the firmware left unset are set, not routed to line 0 (prt-1)](991-prt-1.md) | written | `4982bd64` (TheKernel `48f0b98`) |
| 992 | [A configuration window: power may write one range of one PCI function's space, and nothing else (prt-2, K14)](992-prt-2.md) | written | `955ff34b` (TheKernel `48f0b98`) |
| 993 | [A disk's driver told to stop flushes and shuts its disk down first (k16-1, K16)](993-k16-1.md) | written | `72863a4f` (TheKernel `48f0b98`) |
| 994 | [stop-order-1: at a shutdown, each service is stopped before the ones whose names it uses; mnt-usb's stick written, then switched off (MaK-WSL's k16-1 ask)](994-stop-order-1.md) | written | `1c95af3e` (TheKernel `48f0b98`) |
| 995 | [The panel shows the battery: charge and source, left of the clock (battery-panel-1, K159, K17)](995-battery-panel-1.md) | written | `6b6f99d2` (TheKernel `48f0b98`) |
| 996 | [battery-panel-uses-1: the display may ask for the power service's watch (battery-panel-1's ask)](996-battery-panel-uses-1.md) | written | `04abbace` (TheKernel `48f0b98`) |
| 997 | [imaged-test fails when clib fails, not only when the two libcs differ (imaged-test-2)](997-imaged-test-2.md) | written | `f5041fa7` (TheKernel `48f0b98`) |
| 998 | [python-tty-1: sysconf(_SC_TTY_NAME_MAX) - CPython did not build since libc gained ttyname_r](998-python-tty-1.md) | written | `f5cda7ee` (TheKernel `48f0b98`) |
| 999 | [crc32x-1: TaajFS's block checksum by AArch64's CRC32 instructions (K212, fix 2's second half)](999-crc32x-1.md) | written | `9fc80e6a` (TheKernel `48f0b98`) |
| 1000 | [sshd-fsrestart-1: sshd-test restarts the file service under sshd, then logs in again (spawn-10's kept handles, MaK-WSL's ask)](1000-sshd-fsrestart-1.md) | written | `6cce7e4c` (TheKernel `48f0b98`) |
| 1001 | [A switch takes the CPU's scheduler lock once, and writes only what changed (sched-34, K254)](1001-sched-34.md) | written | `17c44224` (TheKernel `48f0b98`) |
| 1002 | [A choice looks only into the queues with a thread waiting (scale-2, K258)](1002-scale-2.md) | written | `38de1d45` (TheKernel `48f0b98`) |
| 1003 | [A woken thread goes to the idle CPU in the shallowest state first (idle-depth-1, K157)](1003-idle-depth-1.md) | written | `0725c9a5` (TheKernel `48f0b98`) |
| 1004 | [No wake interrupt for a CPU asleep in MWAIT on the word that asks it (mwait-poll-1, K157)](1004-mwait-poll-1.md) | written | `d615c2b0` (TheKernel `48f0b98`) |
| 1005 | [Threads placed by core kind on a hybrid CPU: background to efficiency cores, the rest to performance cores (hybrid-place-1, K255)](1005-hybrid-place-1.md) | written | `14099790` (TheKernel `48f0b98`) |
| 1006 | [Woken threads packed onto awake cores under the saver profile (energy-pack-1, K257)](1006-energy-pack-1.md) | written | `5d722d22` (TheKernel `48f0b98`) |
| 1007 | [The self-tests wait less: wake-ups' rounds sleep exactly, idle CPUs watched 20 ticks (boot-10, K259)](1007-boot-10.md) | written | `c087d3f2` (TheKernel `48f0b98`) |
| 1008 | [A function no IOMMU unit claims is said, not silently left untranslated (iommu-unclaimed-1, K27)](1008-iommu-unclaimed-1.md) | written | `a7d20a6b` (TheKernel `48f0b98`) |
| 1009 | [The input method types only answers to the user's keys (ime-credit-1, a hole K248's review found)](1009-ime-credit-1.md) | written | `ede7ab4d` (TheKernel `48f0b98`) |
| 1010 | [displayescape: the escape fuzzer's window step - a program holding only "windows" tries every way to another window (displayescape-1, K248)](1010-displayescape-1.md) | written | `97054375` (TheKernel `48f0b98`) |
| 1011 | [K133's last part: the BIOS loader's boot menu (k133-bios-1)](1011-k133-bios-1.md) | written | `21a322d7` (TheKernel `48f0b98`) |
| 1012 | [Tab describes the system's own tools: top, log, trace, profile, ping, record, debug (k267-tools-1, K267)](1012-k267-tools-1.md) | written | `6da05c4a` (TheKernel `48f0b98`) |
| 1013 | [The theme kept across boots (theme-2, K231)](1013-theme-2.md) | written | `9c8b2977` (TheKernel `48f0b98`) |
| 1014 | [Tabs that move, back tabs, REP and insert mode (term-25)](1014-term-25.md) | written | `c4b7d473` (TheKernel `48f0b98`) |
| 1015 | [term-fit-1: a kept zoom too big for the window starts smaller (K272)](1015-term-fit-1.md) | written | `b132c80f` (TheKernel `48f0b98`) |
| 1016 | [backlight-1: the screen's brightness by ACPI - a panel's levels read, the brightness keys acted on (K220)](1016-backlight-1.md) | written | `d80475cf` (TheKernel `48f0b98`) |
| 1017 | [ls colours by itself on the screen, never into a file or a pipe (colour-auto-1, K268)](1017-colour-auto-1.md) | written | `b4f5799c` (TheKernel `48f0b98`) |
| 1018 | [full-1220-fix-1: a sealed object may be sealed again through any handle - a kept program image was "not signed", and started without its names](1018-full-1220-fix-1.md) | written | `39e22cee` (TheKernel `48f0b98`) |
| 1019 | [full-1220-fix-2: an aml test that read files under Miri, the leak check's late watch of power's settings, devices' coverage floor, and cargo's stale crates after a new std](1019-full-1220-fix-2.md) | written | `957f249f` (TheKernel `48f0b98`) |
| 1020 | [K9 (AHCI: NCQ, more than one disk, 4Kn disks) found done; its rows say so (k9-done-1)](1020-k9-done-1.md) | written | `f78b1ace` (TheKernel `0f0042c`) |
| 1021 | [rows-true-mak-2: fourteen of MaK-WSL's item rows said "left" for work already merged - corrected, each with its entry](1021-rows-true-mak-2.md) | written | `cb2fa58d` (TheKernel `0f0042c`) |
| 1022 | [Two busy threads on one core's two hyper-threads spread to a free core (smt-spread-1)](1022-smt-spread-1.md) | written | `da0c5786` (TheKernel `0f0042c`) |
| 1023 | [The free-core check at a slice's end made linear (smt-spread-2)](1023-smt-spread-2.md) | written | `d4d46e29` (TheKernel `0f0042c`) |
| 1024 | [Round robin said as it is: sched_rr_get_interval, pthread_setschedprio, and SCHED_RR read back (k253-rr-1)](1024-k253-rr-1.md) | written | `64b8dd91` (TheKernel `0f0042c`) |
| 1025 | [irq-share-1: every holder of a shared wired line hears each firing](1025-irq-share-1.md) | written | `22e4112d` (TheKernel `0f0042c`) |
| 1026 | [k249-usercopy-1: system calls' handling of user memory, checked against Linux's bug classes (K249)](1026-k249-usercopy-1.md) | written | `af6990f1` (TheKernel `0f0042c`) |
| 1027 | [k249-lifetime-1: object and handle lifetimes, checked against Linux's bug classes (K249)](1027-k249-lifetime-1.md) | written | `40c626a0` (TheKernel `0f0042c`) |
| 1028 | [s3-msrs-1: every CPU's MSRs as they were after an S3 wake - SPEC_CTRL (the speculation guard) and the HWP request put back, the rest read back and compared (K18, K158)](1028-s3-msrs-1.md) | written | `3e111974` (TheKernel `0f0042c`) |
| 1029 | [s3-perf-1: after an S3 wake each CPU's speed is written again - the governor forgets the P-state its wake reset (K18); the screen after a wake on QEMU's VGA, found dark, proposed for init](1029-s3-perf-1.md) | written | `3c43d7c4` (TheKernel `0f0042c`) |
| 1030 | [s3-steps-1: a sleep's other firmware steps - `\_TTS`, `\_SI._SST`, and what `\_WAK` answers (K18, K158)](1030-s3-steps-1.md) | written | `0dcf8218` (TheKernel `0f0042c`) |
| 1031 | [wake-why-1: why the machine woke from S3 - PM1's wake bits and the wake GPEs, said as `[power] woke by: ...` (K18 step 2)](1031-wake-why-1.md) | written | `f1b502c8` (TheKernel `0f0042c`) |
| 1032 | [backlight-2: the brightness at a change of power source - `_DOS` told, `_BCL`'s defaults applied unless the user moved it; 0x88 and 0x89 said (K220)](1032-backlight-2.md) | written | `6f00e5cd` (TheKernel `0f0042c`) |
| 1033 | [backlight-3: what a refused `_BCM` needed, said exactly - each access noted and named by its AML region and, in Intel's IGD OpRegion, its field; the OpRegion's layout host-tested; the design for serving it (K220)](1033-backlight-3.md) | written | `c67709be` (TheKernel `0f0042c`) |
| 1034 | [term-find-wrap-1: the terminal's search runs across a wrapped line (K274)](1034-term-find-wrap-1.md) | written | `1235163a` (TheKernel `0f0042c`) |
| 1035 | [Tab stops, the soft reset, and search across wide characters (term-26)](1035-term-26.md) | written | `fcedd943` (TheKernel `0f0042c`) |
| 1036 | [Ordinary boots take the quick self-tests: a menu for use on the run CD, the stick and installed disks; every test boot unchanged (boot-11, K259)](1036-boot-11.md) | written | `e6c68859` (TheKernel `0f0042c`) |
| 1037 | [Named semaphores, the half before `/shm` (semopen-1)](1037-semopen-1.md) | written | `41ca58d8` (TheKernel `0f0042c`) |
| 1038 | [A new thread's policy before it runs, and mlock (threads-sched-1)](1038-threads-sched-1.md) | written | `5a80981f` (TheKernel `0f0042c`) |
| 1039 | [raceescape: K248's race step - a wait's list and a dying thread's robust list rewritten while the kernel reads them, their page given back under it (raceescape-1)](1039-raceescape-1.md) | written | `fd94fbfa` (TheKernel `0f0042c`) |
| 1040 | [raceescape's boot test: raceescape-test.sh and its two Make targets, on the ordinary test disk (raceescape-2)](1040-raceescape-2.md) | written | `88724d08` (TheKernel `0f0042c`) |
| 1041 | [A tab with output not yet seen is marked in the bar (term-tabs-1)](1041-term-tabs-1.md) | written | `a431a4d5` (TheKernel `0f0042c`) |
| 1042 | [notes-selftest-1: the collected testing notes say how to see every self-test, now that an ordinary boot runs the quick ones](1042-notes-selftest-1.md) | written | `77073d3f` (TheKernel `0f0042c`) |
| 1043 | [shm-idl-1: shared memory by name - shm_open, shm_unlink, and /shm in the file service](1043-shm-idl-1.md) | written | `4154ad5e` (TheKernel `0f0042c`) |
| 1044 | [device-config-1: init makes the configuration windows a service file asks for, and hands them to the service at each start (K14, init's half of prt-2)](1044-device-config-1.md) | written | `b93efd86` (TheKernel `0f0042c`) |
| 1045 | [test64-memory-1: a test64 part's next line waits while the host is short of memory](1045-test64-memory-1.md) | written | `e5f07537` (TheKernel `0f0042c`) |
| 1046 | [USB sticks moving data in the client's memory (usb-dma-1)](1046-usb-dma-1.md) | written | `ea6e4399` (TheKernel `0f0042c`) |
| 1047 | [The USB stick's lent path booted behind the IOMMU (usb-dma-2)](1047-usb-dma-2.md) | written | `e59f1ee0` (TheKernel `0f0042c`) |
| 1048 | [A Sound page in the settings window (settings-sound-1)](1048-settings-sound-1.md) | written | `32176bdd` (TheKernel `0f0042c`) |
| 1049 | [suspend-wait-1: how long a suspend waits for its holders is a setting - `power.suspend-wait`, 100 to 10000 ms, 2 s when not set (K18 step 5, K158)](1049-suspend-wait-1.md) | written | `8745c5b1` (TheKernel `0f0042c`) |
| 1050 | [full-1221-fix-1: init gave the system's disk to an empty SATA controller, raceescape's waits probe never ran, an empty manifest, and devices' coverage floor](1050-full-1221-fix-1.md) | written | `2cd4e86b` (TheKernel `0f0042c`) |
| 1051 | [A hang of every CPU at once (nmi-watchdog-1: K223's rest)](1051-nmi-watchdog-1.md) | written | `4159856c` (TheKernel `9580f86`) |
| 1052 | [A hang of every CPU at once, booted (nmi-watchdog-2: K223)](1052-nmi-watchdog-2.md) | written | `752769f5` (TheKernel `9580f86`) |
| 1053 | [boot-rng-1: random bytes from the firmware for the kernel's generator - EFI_RNG_PROTOCOL in both UEFI loaders, a device tree's /chosen/rng-seed in the kernel, each zeroed once taken](1053-boot-rng-1.md) | written | `b748b109` (TheKernel `9580f86`) |
| 1054 | [dt-coherent-1: a device's DMA coherence as the devicetree reads it - from the device's node or a bus above it (K206's rest)](1054-dt-coherent-1.md) | written | `878968d2` (TheKernel `9580f86`) |
| 1055 | [The distances between NUMA nodes: ACPI's SLIT (slit-1)](1055-slit-1.md) | written | `b76126f7` (TheKernel `9580f86`) |
| 1056 | [An idle CPU takes equal work from the nearest node (slit-balance-1)](1056-slit-balance-1.md) | written | `08fbc3d3` (TheKernel `9580f86`) |
| 1057 | [AArch64's big and little cores told to the scheduler, from the device tree's capacities (dt-capacity-1, K255)](1057-dt-capacity-1.md) | written | `da9c424a` (TheKernel `9580f86`) |
| 1058 | [A started program's policy before its first instruction (spawn-sched-1)](1058-spawn-sched-1.md) | written | `2c990ed9` (TheKernel `9580f86`) |
| 1059 | [K281: a doorbell only when the disk asks for one - virtio-blk's EVENT_IDX (doorbell-1)](1059-doorbell-1.md) | written | `3b14748a` (TheKernel `9580f86`) |
| 1060 | [K281: NVMe's shadow doorbells - the register only when the controller asks (doorbell-2)](1060-doorbell-2.md) | written | `4ff533ff` (TheKernel `9580f86`) |
| 1061 | [K281: the other services' per-request mappings (memrw-2)](1061-memrw-2.md) | written | `2782bd35` (TheKernel `9580f86`) |
| 1062 | [device-idle-1 (K83/K246): the disks' idle choices by power profile - NVMe's longest wake and SATA's link policy, as the drivers' own option words](1062-device-idle-1.md) | written | `859e898a` (TheKernel `9580f86`) |
| 1063 | [device-idle-2 (K83/K246): a power profile's disk choices reach the running drivers - nvme and ahci take `options` at run time, power sends the profile on `power.profile`](1063-device-idle-2.md) | written | `0260b2e2` (TheKernel `9580f86`) |
| 1064 | [device-idle-3 (K83/K246): USB selective suspend follows the power profile](1064-device-idle-3.md) | written | `b82fe7fc` (TheKernel `9580f86`) |
| 1065 | [The firmware's thermal-zone, battery and adapter Notifys acted on; each zone read at its own `_TZP`; the passive formula worked out (thermal-notify-1)](1065-thermal-notify-1.md) | written | `895244df` (TheKernel `9580f86`) |
| 1066 | [The processors' throttling states read and said: `_TSS`, `_PTC`, `_TPC`, `_TSD`, and the firmware's Notify 0x82 acted on (tstates-1)](1066-tstates-1.md) | written | `bad45843` (TheKernel `9580f86`) |
| 1067 | [The CPU's speed cap: passive cooling and `_TPC` hold the CPU under a share of its fastest (energy-cap-1)](1067-energy-cap-1.md) | written | `31db3eb5` (TheKernel `9580f86`) |
| 1068 | [Variable-speed fans: the active levels choose a speed (fan-speed-1)](1068-fan-speed-1.md) | written | `fda80a36` (TheKernel `9580f86`) |
| 1069 | [usb-hub-deep-1: a slow device behind a full-speed hub behind a high-speed one goes through the high-speed hub's translator (K2)](1069-usb-hub-deep-1.md) | written | `d908f506` (TheKernel `9580f86`) |
| 1070 | [usb-tt-1: a high-speed hub's think time and its translator per port, told to the controller (K2)](1070-usb-tt-1.md) | written | `78914247` (TheKernel `9580f86`) |
| 1071 | [The boot menu's line editor gets a cursor (menu-edit-1)](1071-menu-edit-1.md) | written | `a7d2196c` (TheKernel `9580f86`) |
| 1072 | [The boot menu's line editor gets the readline keys and Escape (menu-edit-2)](1072-menu-edit-2.md) | written | `b4f9c152` (TheKernel `9580f86`) |
| 1073 | [edid-1 (K217): the monitor's EDID read - a parser for every display driver, and `bochs` offers the monitor's modes](1073-edid-1.md) | written | `1f234f41` (TheKernel `9580f86`) |
| 1074 | [edid-2 (K217): virtio-gpu's monitors read with the same EDID parser - GET_EDID for every enabled scanout](1074-edid-2.md) | written | `140fa234` (TheKernel `9580f86`) |
| 1075 | [More windows, and the task bar's "+N" when they do not fit (many-windows-1, K233's rest)](1075-many-windows-1.md) | written | `992c9760` (TheKernel `9580f86`) |
| 1076 | [The list behind the task bar's "+N" (many-windows-2, K233's rest)](1076-many-windows-2.md) | written | `376c33ff` (TheKernel `9580f86`) |
| 1077 | [access-keys-1 (K127): sticky keys and slow keys](1077-access-keys-1.md) | written | `244693d8` (TheKernel `9580f86`) |
| 1078 | [Colemak, Swedish, Finnish, Portuguese, Swiss German and Russian keyboards (layouts-2: K234)](1078-layouts-2.md) | written | `1a2ab087` (TheKernel `9580f86`) |
| 1079 | [Bounce keys and mouse keys (bounce-mouse-keys-1: K127's rest)](1079-bounce-mouse-keys-1.md) | written | `8ae06b1d` (TheKernel `9580f86`) |
| 1080 | [The keyboard layout in use, shown in the panel (layout-shown-1: K234)](1080-layout-shown-1.md) | written | `6c1144d5` (TheKernel `9580f86`) |
| 1081 | [The Sound page keeps the volume without waiting (settings-sound-2)](1081-settings-sound-2.md) | written | `40e7faae` (TheKernel `9580f86`) |
| 1082 | [The window toolkit waits on other handles too (app-wait-1)](1082-app-wait-1.md) | written | `c7456874` (TheKernel `9580f86`) |
| 1083 | [next_until without its old limit; player and video wait through the toolkit (app-wait-2)](1083-app-wait-2.md) | written | `5f75bf91` (TheKernel `9580f86`) |
| 1084 | [The cursor's shape and origin mode (term-27)](1084-term-27.md) | written | `90d4de34` (TheKernel `9580f86`) |
| 1085 | [The find bar counts its matches (term-find-count-1)](1085-term-find-count-1.md) | written | `d85ef026` (TheKernel `9580f86`) |
| 1086 | [Named semaphores: unlink forgets the name, no lock across the wait (semopen-2)](1086-semopen-2.md) | written | `25ed9c25` (TheKernel `9580f86`) |
| 1087 | [aac-1: AAC-LC, step 1 - ADTS frames read to dequantized spectral coefficients (K238's last format)](1087-aac-1.md) | written | `8d71ef46` (TheKernel `9580f86`) |
| 1088 | [aac-2: AAC-LC, step 2 - the samples: stereo tools, noise, TNS, the filterbank, and `play` reading `.aac`](1088-aac-2.md) | written | `6bec7a8d` (TheKernel `9580f86`) |
| 1089 | [MIDI files played: a Standard MIDI File reader and a small integer synthesizer, and `play` takes .mid (midi-1: K242)](1089-midi-1.md) | written | `fc646567` (TheKernel `9580f86`) |
| 1090 | [The mixer's 16-bit hiss shaped, moved to where hearing is dull (noise-shape-1)](1090-noise-shape-1.md) | written | `b3236cba` (TheKernel `9580f86`) |
| 1091 | [A fan two zones list runs as the hotter asks (fan-shared-1)](1091-fan-shared-1.md) | written | `ac874062` (TheKernel `9580f86`) |
| 1092 | [A node's rank in another's list is one load (slit-balance-2)](1092-slit-balance-2.md) | written | `17e7b6dc` (TheKernel `9580f86`) |
| 1093 | [A zone gone quiet, and the fans across a suspend (fan-shared-2)](1093-fan-shared-2.md) | written | `101a9029` (TheKernel `9580f86`) |
| 1094 | [Devices' power resources across a sleep: D3hot and D3cold (devpower-3)](1094-devpower-3.md) | written | `c758e73d` (TheKernel `9580f86`) |
| 1095 | [Each device's D-state for the sleep, from _S3D and _S3W (devpower-4)](1095-devpower-4.md) | written | `3c06ddc6` (TheKernel `9580f86`) |
| 1096 | [m4a-1: `.m4a` - an MP4 reader for AAC, and `play` using it](1096-m4a-1.md) | written | `dac69bff` (TheKernel `9580f86`) |
| 1097 | [The watchdog's start found idle CPUs "hung" 10 s later (watchdog-128, K223)](1097-watchdog-128.md) | written | `f05d31df` (TheKernel `9580f86`) |
| 1098 | [A thread at pthread_create's gate blocks every signal (threads-sched-2)](1098-threads-sched-2.md) | written | `dc75fca1` (TheKernel `9580f86`) |
| 1099 | [MIDI: a song ends at a minute's silence, reading costs what it says, running status across meta events (midi-2: K242)](1099-midi-2.md) | written | `aa415703` (TheKernel `9580f86`) |
| 1100 | [m4a-2: `.m4a` trimmed at both ends, and read by offset at any size](1100-m4a-2.md) | written | `e925f3af` (TheKernel `9580f86`) |
| 1101 | [ahci-build-1: `ahci`'s standalone release build no longer hangs in LLVM 22 - serving_order fills its list in one pass](1101-ahci-build-1.md) | written | `3444d057` (TheKernel `9580f86`) |
| 1102 | [toolchain-pin-1: every host crate built with the repository's Rust, not each machine's default](1102-toolchain-pin-1.md) | written | `5cf7a927` (TheKernel `9580f86`) |
| 1103 | [posix_spawn's scheduling attributes: two review nits (spawn-sched-2)](1103-spawn-sched-2.md) | written | `b5759497` (TheKernel `9580f86`) |
| 1104 | [The terminal's panes: a split refused when it would not fit, and their colours kept through a crash (term-28)](1104-term-28.md) | written | `7017f001` (TheKernel `9580f86`) |
| 1105 | [k229-design-1 (K229): the screen drawn by the GPU - a design note before any code](1105-k229-design-1.md) | written | `1ac3280c` (TheKernel `9580f86`) |
| 1106 | [k229-1 (K229, step 1): the arrow on virtio-gpu's cursor plane, and `idl/gpu.idl`](1106-k229-1.md) | written | `76b05e0d` (TheKernel `9580f86`) |
| 1107 | [What composing the screen costs at 1024x768, 1920x1080 and 2560x1440 (k229-measure-1, K229's step 2)](1107-k229-measure-1.md) | written | `ba0adc9e` (TheKernel `9580f86`) |
| 1108 | [taaj::start drains an answer it didn't take (start-drain-1)](1108-start-drain-1.md) | written | `12f81c3d` (TheKernel `9580f86`) |
| 1109 | [The doubled present a row at a time, and the blend four pixels at a time in SSE2 and NEON (k229-2, K229's step 2)](1109-k229-2.md) | written | `83509374` (TheKernel `9580f86`) |
| 1110 | [One file chooser per session: the design, and the display's routing host-tested (chooser-session-2)](1110-chooser-session-2.md) | written | `5c0b9991` (TheKernel `9580f86`) |
| 1111 | [A buried handle with DEBUG lets its process go (debug-buried-1)](1111-debug-buried-1.md) | written | `9df6c81f` (TheKernel `9580f86`) |
| 1112 | [An administrator's file choices start in their home again (chooser-admin-1)](1112-chooser-admin-1.md) | written | `f854a729` (TheKernel `9580f86`) |
| 1113 | [LLDB on TheTaaJ itself: the design, the libc gaps, the size (k262-1)](1113-k262-1.md) | written | `41de3fbc` (TheKernel `9580f86`) |
| 1114 | [One Rust for the tree: ready-check compares every rust-toolchain.toml (toolchain-check-1)](1114-toolchain-check-1.md) | written | `a8d3e36c` (TheKernel `9580f86`) |
| 1115 | [libc-drain-1: libc's `ask_init` takes init's answer left at its answer channel, and closes the handle it carries, before closing the channel - a child started stopped is no longer left stopped for ever](1115-libc-drain-1.md) | written | `f32d2a5c` (TheKernel `9580f86`) |
| 1116 | [Rows that say what is built: K181 Done, K248's racing merged, K206's first step (rows-true-7)](1116-rows-true-7.md) | written | `f942fa02` (TheKernel `9580f86`) |
| 1117 | [netescape's late datagrams: a child's socket settled before the next child (netescape-1)](1117-netescape-1.md) | written | `a16d867c` (TheKernel `9580f86`) |
| 1118 | [displayescape-test-1: the window step of the escape fuzzer, booted - Ctrl+Space on and off into its victim, every attempt refused](1118-displayescape-test-1.md) | written | `a0b6f75a` (TheKernel `9580f86`) |
| 1119 | [cargo on TheTaaJ from a local crate mirror (cargo-mirror-1: K261)](1119-cargo-mirror-1.md) | written | `204a4844` (TheKernel `9580f86`) |
| 1120 | [A message with handles copied once, and a server's answer and next wait in one system call (k251-1, K251)](1120-k251-1.md) | written | `4eadbc3c` (TheKernel `9580f86`) |
| 1121 | [The slot block checked by fsck, Argon2id's memory shown given back, and a design for keeping the key across an fs restart (k109-rest-1: K109's leftovers)](1121-k109-rest-1.md) | written | `1a5c8260` (TheKernel `9580f86`) |
| 1122 | [The system disk stays open across a restart of the file service: its key kept in fs's hold (k109key-1: K109)](1122-k109key-1.md) | written | `86622c40` (TheKernel `9580f86`) |
| 1123 | [K106's rest: programs a user builds, signed with a developer key an administrator trusts for that user alone (k106-dev-1)](1123-k106-dev-1.md) | written | `9c407151` (TheKernel `9580f86`) |
| 1124 | [K106's rest: every test's own programs through the one signing step; a design for the release key and for programs a user builds (k106-rest-1)](1124-k106-rest-1.md) | written | `ff8cd452` (TheKernel `9580f86`) |
| 1125 | [The network service measured with several connections at once; loopback's sums and frames dropped (K203, k203-1)](1125-k203-1.md) | written | `93ce2b8d` (TheKernel `9580f86`) |
| 1126 | [The network measured beside Linux over a tap, and TCP tuned (k228-1, K228's steps 0 and 5)](1126-k228-1.md) | written | `92ba00f9` (TheKernel `9580f86`) |
| 1127 | [A client's lent memory copied rather than mapped, measured: no faster, so not taken (fs-copy-1)](1127-fs-copy-1.md) | written | `94e1087b` (TheKernel `9580f86`) |
| 1128 | [A small file's commit on the CPU: the copies of directory entries cut (j115-8, J115)](1128-j115-8.md) | written | `75abc246` (TheKernel `9580f86`) |
| 1129 | [fs's block cache grows with use and gives memory back when it runs short (j115-9, J115)](1129-j115-9.md) | written | `9d4bf8fe` (TheKernel `9580f86`) |
| 1130 | [A clone written in on the machine, watches told of a roll back, and when a snapshot was taken (j114-rest-1, J114)](1130-j114-rest-1.md) | written | `a3db3638` (TheKernel `9580f86`) |
| 1131 | [K184's leftovers, part 1: mnt's narrow key channel, a removed key file wiped, a killed session's key let go (k184-rest-1)](1131-k184-rest-1.md) | written | `50c6d626` (TheKernel `9580f86`) |
| 1132 | [K184's leftovers, part 2: a volume made on TheTaaJ through keyd, under the system ring's key derived for it (k184-rest-2)](1132-k184-rest-2.md) | written | `699bddd5` (TheKernel `9580f86`) |
| 1133 | [K184's leftovers, part 3: an administrator's own key (k184-rest-3)](1133-k184-rest-3.md) | written | `e31607c3` (TheKernel `9580f86`) |
| 1134 | [K184's leftovers, part 4: a key file removed and wiped in one call, crash-safe by a record (k184-rest-4)](1134-k184r4-1.md) | written | `ea645532` (TheKernel `9580f86`) |
| 1135 | [CMake's archives, ctest's timeout and ctest ten times on TheTaaJ (k263-1)](1135-k263-1.md) | written | `849fabe8` (TheKernel `9580f86`) |
| 1136 | [A program's heap made of swapd's paged objects, opt-in (k208-1, K208's first step)](1136-k208-1.md) | written | `dea84ec8` (TheKernel `9580f86`) |
| 1137 | [k264-1: TheTaaJ's own Python tools run on TheTaaJ, subprocess's cwd= without fork, and CPython's own tests counted (K264)](1137-k264-1.md) | written | `eef02f36` (TheKernel `9580f86`) |
| 1138 | [RISC-V on the network: a card in memory, the wire and QEMU's network, checked end to end (k169-1, K169)](1138-k169-1.md) | written | `27746d39` (TheKernel `9580f86`) |
| 1139 | [k168-1: every Tier 1 test on both CPUs, or why not - the list rechecked, and the PC's scripts on AArch64 unchanged (K168)](1139-k168-1.md) | written | `8d24cefb` (TheKernel `9580f86`) |
| 1140 | [k168-2: more of the PC's tests on AArch64, unchanged, through tools/on-aarch64.sh (K168)](1140-k168-2.md) | written | `c85bac69` (TheKernel `9580f86`) |
| 1141 | [k180-2: BLAKE2s, ours takes over (K180 step 2) - HACL*'s formally verified BLAKE2s as the audited one to test ours against, BLAKE2's official KAT, RFC 7693's self-test; ML-KEM-768 and ML-DSA-65 left as entry 921 left them](1141-k180-2.md) | written | `39c06a78` (TheKernel `9580f86`) |
| 1142 | [libcgaps-1 (K262): the libc calls LLDB's trial compile found missing](1142-libcgaps-1.md) | written | `dab6bbda` (TheKernel `9580f86`) |
| 1143 | [The network service takes a few messages a socket a turn (net-drain-1)](1143-net-drain-1.md) | written | `eb910bd9` (TheKernel `9580f86`) |
| 1144 | [cargo with no mirror ends with an error, not a panic (cargo-curl-1)](1144-cargo-curl-1.md) | written | `c97e773f` (TheKernel `9580f86`) |
| 1145 | [A read past one message: no READ asked only to find links, no STAT, no object a file (j115-10, J115)](1145-j115-10.md) | written | `7dab8ae0` (TheKernel `9580f86`) |
| 1146 | [k232-design-1 (K232): high-DPI, several monitors, touch - a design note before any code](1146-k232-design-1.md) | written | `3f1591a4` (TheKernel `9580f86`) |
| 1147 | [Every line of `devices/` run by its host tests again (devices-cover-1)](1147-devices-cover-1.md) | written | `b77830a0` (TheKernel `9580f86`) |
| 1148 | [Three test scripts that full-1222 outgrew, and suspend64 left known-failing (fix1222-scripts-1)](1148-fix1222-scripts-1.md) | written | `f7ea6f0f` (TheKernel `9580f86`) |
| 1149 | [open-max-1 (K264, J22): 256 descriptors a program](1149-open-max-1.md) | written | `de97e6bb` (TheKernel `56c36fa`) |
| 1150 | [kernel-build-1 (J22 step 1): TheTaaJ builds its kernel with cargo](1150-kernel-build-1.md) | written | `3e95aa91` (TheKernel `56c36fa`) |
| 1151 | [user-build-1 (J22 step 2): TheTaaJ builds its programs with cargo](1151-user-build-1.md) | written | `3c2ecf74` (TheKernel `56c36fa`) |
| 1152 | [k262-2 (K262 step 2): LLDB runs on TheTaaJ](1152-k262-2.md) | written | `34d3a604` (TheKernel `56c36fa`) |
| 1153 | [j110-1 (J110): AArch64's LLVM and rustc tests back in test64](1153-j110-1.md) | written | `4c0844ec` (TheKernel `56c36fa`) |
| 1154 | [stall64-test's stall in the middle of the writing again: stall-test.sh writes 3000 files on x86_64 (400 on AArch64), killcheck takes up to 10000 - faster small-file writes had finished all 400 before the stall took hold (full-m4a's one failure)](1154-stall-1.md) | written | `e5739ca2` (TheKernel `dd10c87`) |
| 1155 | [k185-design-1 (K185): a terminal for SSH sessions, and logging in as another user - a design note before any code](1155-k185-design-1.md) | written | `23c90a65` (TheKernel `6212584`) |
| 1156 | [pty-1 (K185): the SSH session's terminal, its pure part - `input::pty`](1156-pty-1.md) | written | `f96b181e` (TheKernel `6212584`) |
| 1157 | [pty-2 (K185): the SSH session's terminal on channels - `taaj::pty::Session`](1157-pty-2.md) | written | `866cef04` (TheKernel `6212584`) |
| 1158 | [winch-1 (K185): a terminal's new size told to the shell - `stream::RESIZED`, SIGWINCH, TERM from the environment](1158-winch-1.md) | written | `e46c0e48` (TheKernel `6212584`) |
| 1159 | [sshd-3 (K185 step 2): a terminal and a shell over SSH](1159-sshd-3.md) | written | `7771ba38` (TheKernel `6212584`) |
| 1160 | [logind-1 (K185): logging in as another user over SSH - logind, its proof, the users' key lists, `sshkey`](1160-logind-1.md) | written | `a9a817f2` (TheKernel `6212584`) |
| 1161 | [The wake's log lines kept: vconsole sets up its reset device again and finishes its batch when stopped, and the kernel writes PCI back before the other CPUs run (suspend-lines-1)](1161-suspend-lines-1.md) | written | `8452b34b` (TheKernel `6212584`) |
| 1162 | [A file opened to read and write as a new program's standard input (spawn-stdin-1)](1162-spawn-stdin-1.md) | written | `2e34d309` (TheKernel `6212584`) |
| 1163 | [open-dir-1: a directory opened only to read opens, as on Linux](1163-open-dir-1.md) | written | `e5e59217` (TheKernel `6212584`) |
| 1164 | [named-sem-1: named semaphores working, over `/shm`](1164-named-sem-1.md) | written | `4a95ecec` (TheKernel `6212584`) |
| 1165 | [sigqueue-1: a signal's info, sigqueue, and queued real-time signals](1165-sigqueue-1.md) | written | `102f2b00` (TheKernel `6212584`) |
| 1166 | [Exec that keeps the pid, step 7: the keyboard handed on by an exec (j57-7)](1166-j57-7.md) | written | `92506188` (TheKernel `6212584`) |
| 1167 | [repro-1 (J25, J97): the same bytes from any checkout](1167-repro-1.md) | written | `d8dbad6a` (TheKernel `6212584`) |
| 1168 | [A port dropped under its channel's lock: one CPU spinning on a lock it held (deadlock-1)](1168-deadlock-1.md) | written | `d3fa320d` (TheKernel `6212584`) |
| 1169 | [dump-slot-1: `tfstool dump` takes the live slot as a mount does](1169-dump-slot-1.md) | written | `7093fbbe` (TheKernel `6212584`) |
| 1170 | [init-giveup-1: quick ends paused before a restart, and a refused start said](1170-init-giveup-1.md) | written | `4f811d36` (TheKernel `6212584`) |
| 1171 | [K265: big tools' start measured again - clang 13 s to 0.73 s on AArch64 (big-tools-1, measured, no code)](1171-big-tools-1.md) | written | `29f96a60` (TheKernel `6212584`) |
| 1172 | [logind-2 (K185 step 6): a remote session's key ring and files' key - keyd's Join, the password on the session's terminal, LOCKED for a command](1172-logind-2.md) | written | `a74873ab` (TheKernel `6212584`) |
| 1173 | [keyhost-1 (K185 step 7): the machine's host key in keyd - keyring.host, and Fresh: logind refuses a session id keyd did not sign just now](1173-keyhost-1.md) | written | `7910d2b0` (TheKernel `6212584`) |
| 1174 | [sshd-4 (K185 step 5): the machine's sshd - every user as themselves, through logind](1174-sshd-4.md) | written | `ac3fff51` (TheKernel `6212584`) |
| 1175 | [sshd-k7 (K185 step 7, sshd's half): the machine's sshd signs with a host key kept by keyd, and listens on port 22](1175-sshd-k7.md) | written | `aad5d7a2` (TheKernel `6212584`) |
| 1176 | [users-system-1 (K108, M4): ordinary users see /system, read-only](1176-users-system-1.md) | written | `11d9dcd3` (TheKernel `6212584`) |
| 1177 | [sshd-boot-1 (K185, M4): the machine's sshd off by default, kept on at boot by an administrator](1177-sshd-boot-1.md) | written | `8b11979b` (TheKernel `6212584`) |
| 1178 | [settings-guard-1 (K185 U2, K150): guarded settings - `ssh.admins` changed only on `settings.admin`](1178-settings-guard-1.md) | written | `fc173549` (TheKernel `6212584`) |
| 1179 | [user-settings-1 (K108): ordinary users change the ordinary settings](1179-user-settings-1.md) | written | `55120a5f` (TheKernel `6212584`) |
| 1180 | [audit-long-1: a long audit record stopped the audit log for good](1180-audit-long-1.md) | written | `0f326c18` (TheKernel `6212584`) |
| 1181 | [keycheck-host-1: keyring.host and Fresh checked on the machine](1181-keycheck-host-1.md) | written | `be135708` (TheKernel `6212584`) |
| 1182 | [sigqueue-check-1: finding 1's check misses a hand-off under load](1182-sigqueue-check-1.md) | written | `08213f34` (TheKernel `6212584`) |
| 1183 | [dot-sh-1: `.` and `source` in the sh program](1183-dot-sh-1.md) | written | `e8eb0084` (TheKernel `6212584`) |
| 1184 | [shlib-12 (K216 step 6): the base libc package, and clang on TheTaaJ making dynamic programs and libraries](1184-shlib-12.md) | written | `06a681ec` (TheKernel `6212584`) |
| 1185 | [libc-dev-1 (K216): the libc-dev package, and clang on TheTaaJ with no flags](1185-libc-dev-1.md) | written | `18dd9781` (TheKernel `6212584`) |
| 1186 | [shlib-13 (K216 step 7): imaged restarted, libraries upgraded, images let go when memory runs low](1186-shlib-13.md) | written | `1a18583c` (TheKernel `6212584`) |
| 1187 | [clang-manifest-1 (M4): clang, ld.lld and llvm-ar by name - manifests, /bin, signed](1187-clang-manifest-1.md) | written | `e5cd2eb5` (TheKernel `6212584`) |
| 1188 | [cxx-paths-1: no build-machine paths in the C++ runtime, its programs, or LLVM for TheTaaJ](1188-cxx-paths-1.md) | written | `be3bf47e` (TheKernel `6212584`) |
| 1189 | [k262-3 (K262 step 3): breaking into a running program with lldb on TheTaaJ - `process interrupt`, Ctrl+C, `bt`, `continue`, `process kill`](1189-k262-3.md) | written | `7e91357a` (TheKernel `6212584`) |
| 1190 | [repro-2 (J25, J97): the disks the same bytes](1190-repro-2.md) | written | `4ce3d802` (TheKernel `6212584`) |
| 1191 | [selfbuild-1 (J97, J25): TheTaaJ's build of its programs, make's way](1191-selfbuild-1.md) | written | `a8a09745` (TheKernel `6212584`) |
| 1192 | [selfbuild-5 (J97, J25 step 5): tfstool and pkgtool for TheTaaJ, and a boot test of TheTaaJ making the host's disk](1192-selfbuild-5.md) | written | `c88e50da` (TheKernel `6212584`) |
| 1193 | [buildrs-1 (J97, J25): no build scripts - TheTaaJ's programs are make's own bytes](1193-buildrs-1.md) | written | `91504ee8` (TheKernel `6212584`) |
| 1194 | [selfbuild-2 (J97, J25 step 2): TheTaaJ builds its C library with the Makefile's commands](1194-selfbuild-2.md) | written | `96bceaf0` (TheKernel `6212584`) |
| 1195 | [selfbuild-3 (J97, J25 step 3): TheTaaJ builds its own loaders - stage 1, the MBR, stage 2 and both UEFI loaders, the same bytes as make's](1195-selfbuild-3.md) | written | `99ab828f` (TheKernel `6212584`) |
| 1196 | [selfbuild-4 (J97, J25 step 4): TheTaaJ signs its own kernels - kernel-sign built for TheTaaJ, kernel-key.h and both signatures the same bytes as make's](1196-selfbuild-4.md) | written | `6f507e75` (TheKernel `6212584`) |
| 1197 | [selfbuild-6 (J97, J25 step 6): TheTaaJ makes its own images - esptool (TheTaaJ's FAT code, mkfs.fat and mtools' bytes) and mkiso for TheTaaJ, both EFI partitions and the ISO the same as make's](1197-selfbuild-6.md) | written | `fee499ab` (TheKernel `6212584`) |
| 1198 | [image-strip-1 (J97/J25): the image's kernel stripped by LLVM's tool, not GNU's](1198-image-strip-1.md) | written | `8e35e900` (TheKernel `6212584`) |
| 1199 | [selfbuild-7 (J97, J25 steps 7 and 8): TheTaaJ builds itself - one generated script for its sh builds the PC's whole image and a test disk from a copy of the tree, and on the host, by TheTaaJ's sh language, it is make's build, 246 files of 246, byte for byte](1199-selfbuild-7.md) | written | `14900eb5` (TheKernel `6212584`) |
| 1200 | [selfbuild-a64-1 (J97, J25): TheTaaJ builds itself on AArch64 - the self-build's driver for AArch64's image, 236 files of 236 make's on the host, and the steps' boot tests for AArch64, with limits from the host's measured run](1200-selfbuild-a64-1.md) | written | `4452711d` (TheKernel `6212584`) |
| 1201 | [k264-2: a link from a directory descriptor leads where it should, O_NOFOLLOW, SIGPIPE on every stream, and the next CPython modules (K264)](1201-k264-2.md) | written | `1ceb2696` (TheKernel `6212584`) |
| 1202 | [k264-3: a file is numbered as itself, not by its name; O_NOFOLLOW in the file protocol; a partial count where a stream ends part way (K264)](1202-k264-3.md) | written | `127c5fb4` (TheKernel `6212584`) |
| 1203 | [llvm-manifests-1: llc, llvm-mc and llvm-tblgen run by name](1203-llvm-manifests-1.md) | written | `69f9a57d` (TheKernel `6212584`) |
| 1204 | [K212: where a start's time goes on full-1218 - the read first, then init's answer (spawn-8, measured, no code)](1204-spawn-8.md) | written | `6b4c300b` (TheKernel `6212584`) |
| 1205 | [K?-cpu2-idle closed: 40 four-CPU AArch64 boots, every CPU ran a spinner (cpu2-idle-close)](1205-cpu2-idle-close.md) | written | `da87b585` (TheKernel `6212584`) |
| 1206 | [m4-all-1: every M4 branch in one tree for the night test - and three bugs that only the combination showed](1206-m4-all-1.md) | written | `b7c465ba` (TheKernel `6212584`) |
| 1207 | [kernel-keyring-1: the kernel signed with a key keyd keeps](1207-kernel-keyring-1.md) | written | `88a3a3a2` (TheKernel `6212584`) |
| 1208 | [check-lines-1: two tests find their lines when the serial log puts another one beside them](1208-check-lines-1.md) | written | `c55dd637` (TheKernel `6212584`) |
| 1209 | [rows-m5-1: K201's rest written as a decision with its design, K285 (a key held for ever after kbd restarts), intremap64's leak check explained](1209-rows-m5-1.md) | written | `d238bbed` (TheKernel `6212584`) |
| 1210 | [sigqueue-2 (M4): real-time signals in order - none delivered into another's entry, and none ahead of its own deferred ones](1210-sigqueue-2.md) | written | `8f463da9` (TheKernel `6212584`) |
| 1211 | [swap-default-1 (K208's default): every program and service given names may have its heap swapped, but those swapd works through, each saying why](1211-swap-default-1.md) | written | `43243147` (TheKernel `1779f71`) |
| 1212 | [swapd-safe-1 (K208): a full volume or an unreadable page stops nobody but the program it is lost to; a first touch waits only while reclaim gets somewhere](1212-swapd-safe-1.md) | written | `54b7d13e` (TheKernel `1779f71`) |
| 1213 | [j115-12 (J115): a commit's blocks side by side - one run on the disk, not five to seven](1213-j115-12.md) | written | `1512fd62` (TheKernel `1779f71`) |
| 1214 | [j115-11: a Rust program's small blocks from size-class pieces - and fs's big cache back](1214-j115-11.md) | written | `f56ecedb` (TheKernel `1779f71`) |
| 1215 | [damage-1: a block damaged from the host, for the scrub to mend](1215-damage-1.md) | written | `7b3c874c` (TheKernel `1779f71`) |
| 1216 | [k228-2 (K228 step 1): 64 transmit buffers in the virtio network driver - several cut-up segments in the card at once, not one](1216-k228-2.md) | written | `b4dda316` (TheKernel `1779f71`) |
| 1217 | [pipebench-1 (K251, M6): a pipe's round trip beside Linux's; schedbench builds for Linux again](1217-pipebench-1.md) | written | `6fc7480c` (TheKernel `1779f71`) |
| 1218 | [k293-1 (K293): a slow swapd turns a heap's swap off for a while, not for good; a channel swapd cannot watch again ends what it served](1218-k293-1.md) | written | `99330a43` (TheKernel `1779f71`) |
| 1219 | [k291-1 (K291): MEMORY_DISCARD waits out a page on its way in or out - zero at its next touch, never old bytes put back](1219-k291-1.md) | written | `e3a7839e` (TheKernel `1779f71`) |
| 1220 | [k294-1 (K294): a page that cannot be had ends its toucher, said why - not a wait for ever, nor zeros](1220-k294-1.md) | written | `d6e76d08` (TheKernel `1779f71`) |
| 1221 | [j115-13 (J115): requests answered on a channel of the client's own - open files', and path requests through a private root - no answer channel made for each](1221-j115-13.md) | written | `1d763e25` (TheKernel `1779f71`) |
| 1222 | [k289-1 (K289): swap memory counted against its program - `Swap` is a session's piece; swapd refuses LiveMemory](1222-k289-1.md) | written | `41a4f659` (TheKernel `1779f71`) |
| 1223 | [k286-1 (K286): the registry waits on a port - 256 namespaces, not 30](1223-k286-1.md) | written | `5b41c81b` (TheKernel `1779f71`) |
| 1224 | [k292-1 (K292): `swap no` where swap must never be - keys, and swap's own path](1224-k292-1.md) | written | `e496e47d` (TheKernel `1779f71`) |
| 1225 | [paged-guard-1: a Fresh page in an object without ZERO is asked for, not spun on](1225-paged-guard-1.md) | written | `d1dae9d6` (TheKernel `1779f71`) |
| 1226 | [k287-1 (K287): init's watchdog gives a slow service more time while memory is short](1226-k287-1.md) | written | `9c8c335a` (TheKernel `1779f71`) |
| 1227 | [m5-review-2: an independent review of k293-1, k291-1, k294-1, k289-1, k286-1 and k292-1, and its fixes](1227-m5-review-2.md) | written | `73f00f1d` (TheKernel `1779f71`) |
| 1228 | [rows-true-m7m8-1: M7's and M8's item rows say what is built](1228-rows-true-m7m8-1.md) | written | `a05c6537` (TheKernel `1779f71`) |
| 1229 | [k246-init-1 (K246, K83): a power profile's disk choices reach the system disk's driver - init's half](1229-k246-init-1.md) | written | `274eb706` (TheKernel `1779f71`) |
| 1230 | [m5-boot-1: m5-all-1's first boots - fscheck's link on the RAM store, and a private root left on an fs that ended](1230-m5-boot-1.md) | written | `766c72f9` (TheKernel `1779f71`) |
| 1231 | [m5-swap-1: a first touch waits for a pager that is behind - swapcheck was ended with the machine out of memory](1231-m5-swap-1.md) | written | `b09fcd5b` (TheKernel `1779f71`) |
| 1232 | [virtio-zero-1: QEMU's "zero sized buffers are not allowed" - a disk left running by the self-test's blk - and a blk that never gives up on a broken disk](1232-virtio-zero-1.md) | written | `34ae22ae` (TheKernel `1779f71`) |
| 1233 | [k212-shared-images-1: a program another spawner started is not read again - the file service's image, made the spawner's own](1233-k212-shared-images-1.md) | written | `628e4879` (TheKernel `8fb4aad`) |
| 1234 | [A call's switch made straight to the thread it wakes: `wake_and_wait` (k251-switch-1, K251)](1234-k251-switch-1.md) | written | `eb5d71fe` (TheKernel `8fb4aad`) |
| 1235 | [m6-test-1: aarch64-imaged's package check finds its line anywhere in a line](1235-m6-test-1.md) | written | `fa673a70` (TheKernel `8fb4aad`) |
| 1236 | [k245-smp-1 (K245): hibernate with more than one CPU - the others parked for the snapshot, put in INIT's wait for the restore, and started again by the image's kernel](1236-k245-smp-1.md) | written | `1326b2e5` (TheKernel `37e4c7d`) |
| 1237 | [k246-kept-1 (K246): the power profile kept across boots](1237-k246-kept-1.md) | written | `95661a03` (TheKernel `37e4c7d`) |
| 1238 | [ntp-slew-1 (K156): network time that stays right - slewed, and asked again each hour](1238-ntp-slew-1.md) | written | `6e30d68c` (TheKernel `37e4c7d`) |
| 1239 | [brightness-1 (K220): a brightness control, kept across boots](1239-brightness-1.md) | written | `7d605eea` (TheKernel `37e4c7d`) |
| 1240 | [lock-blank-1 (K244, K125): the screen locks as it goes off, if asked](1240-lock-blank-1.md) | written | `9daad2f7` (TheKernel `37e4c7d`) |
| 1241 | [top-idle-1 (K157, K247): `top` says what the CPUs did while idle](1241-top-idle-1.md) | written | `c370a07d` (TheKernel `37e4c7d`) |
| 1242 | [Wi-Fi end to end without a radio: a simulated access point, the station, `wlan`, `wifi` and a boot test (k218-sim-1)](1242-k218-sim-1.md) | written | `bd5e0f25` (TheKernel `37e4c7d`) |
| 1243 | [k285-1 (M5, K285): a keyboard driver that starts again lets go of every key held - no key repeats for ever after kbd, hid or usbhid restarts](1243-k285-1.md) | written | `f634f6e3` (TheKernel `37e4c7d`) |
| 1244 | [evict-race-1: an eviction freed a frame a mapping made meanwhile still mapped](1244-evict-race-1.md) | written | `28002bec` (TheKernel `37e4c7d`) |
| 1245 | [k208-zero-1 (K208, the kernel's half): a swap object's pages never stored are the kernel's zeros](1245-k208-zero-1.md) | written | `f13c0aa6` (TheKernel `37e4c7d`) |
| 1246 | [rows-m5-2: six of the M5 stack's journal entries brought in (m5-all-1 has their code, not their entries); K208's and J115's rows brought up to m5-all-1](1246-rows-m5-2.md) | written | `f13c0aa6` (TheKernel `37e4c7d`) |
| 1247 | [supply-limit-1 (K208): a pager's answer refused at the maker's limit ends its toucher, not leaves it waiting](1247-supply-limit-1.md) | written | `f13c0aa6` (TheKernel `37e4c7d`) |
| 1248 | [swapd-hostile-1 (K208): swap 2 - swapd makes the channels it reads from, so no program can make it wait for ever](1248-swapd-hostile-1.md) | written | `f13c0aa6` (TheKernel `37e4c7d`) |
| 1249 | [swapd-keep-1 (E5, K208): swapd never forgets a page it could not write, nor gives zeros for one it could not read back](1249-swapd-keep-1.md) | written | `f13c0aa6` (TheKernel `37e4c7d`) |
| 1250 | [swapd-port-1 (K208): swapd waits on a port - 256 heap sessions, not 90](1250-swapd-port-1.md) | written | `f13c0aa6` (TheKernel `37e4c7d`) |
| 1251 | [virtio-reset-1 (M5, virtio-zero-1's Not done): a virtio device in memory is reset when its driver ends, whatever the way; nic resets its card as it ends and gives up on one that needs a reset](1251-virtio-reset-1.md) | written | `dc42c9f1` (TheKernel `37e4c7d`) |
| 1252 | [k228-tso64-1 (K228 step 2): 64 KiB segments to the virtio card, as one descriptor each](1252-k228-tso64-1.md) | written | `151aae68` (TheKernel `37e4c7d`) |
| 1253 | [k228-rx-1 (K228 steps 3 and 4): segments the host joined, taken whole - GUEST_TSO4 with merged receive buffers](1253-k228-rx-1.md) | written | `dffb3f38` (TheKernel `37e4c7d`) |
| 1254 | [k251-parts-1 (K251): the round trip to a server answering with channel_reply_receive, taken apart](1254-k251-parts-1.md) | written | `614f51f9` (TheKernel `37e4c7d`) |
| 1255 | [r2-test-1: night-r2-1's full test - a pager behind its file service, an NMI with a program's tables, ipcparts' own calls, and an AArch64 crash not yet explained](1255-r2-test-1.md) | written | `f13c0aa6` (TheKernel `37e4c7d`) |
| 1256 | [bt-smp-1 (M7, K219): LE Secure Connections pairing, the security manager](1256-bt-smp-1.md) | written | `a9aa3d29` (TheKernel `3b670d7`) |
| 1257 | [bt-le-1 (M7, K219): btd connects to the LE device the user names, pairs with it, and keeps the bond](1257-bt-le-1.md) | written | `4f3ce213` (TheKernel `3b670d7`) |
| 1258 | [bt-att-1 (M7, K219): the ATT client, GATT discovery and HID over GATT](1258-bt-att-1.md) | written | `473a9643` (TheKernel `3b670d7`) |
| 1259 | [bt-hogp-1 (M7, K219): a paired LE keyboard types, and comes back by itself](1259-bt-hogp-1.md) | written | `640a8398` (TheKernel `3b670d7`) |
| 1260 | [bt-classic-1 (M7, K219): btd pairs with a classic Bluetooth device, Secure Connections only](1260-bt-classic-1.md) | written | `ddfe31b6` (TheKernel `3b670d7`) |
| 1261 | [bt-sim-1 (M7, K219): a Bluetooth keyboard pairs and types in a boot, with no radio](1261-bt-sim-1.md) | written | `37046dd5` (TheKernel `3b670d7`) |
| 1262 | [bt-classic-hid-1 (M7, K219): a classic Bluetooth keyboard types](1262-bt-classic-hid-1.md) | written | `53525177` (TheKernel `3b670d7`) |
| 1263 | [bt-classic-again-1 (M7, K219): a bonded classic keyboard comes back by itself](1263-bt-classic-again-1.md) | written | `fe8fe3fb` (TheKernel `3b670d7`) |
| 1264 | [bt-bond-1-format (M7, K219): the bond table's form on disk](1264-bt-bond-1-format.md) | written | `7c9c2cd9` (TheKernel `3b670d7`) |
| 1265 | [bt-keyring-1 (M7, K219): btd keeps its Bluetooth bonds across boots, sealed by the keyring](1265-bt-keyring-1.md) | written | `a29a653b` (TheKernel `3b670d7`) |
| 1266 | [k235-window-1 (K235, step 2): NetSurf draws in a TheTaaJ window, and takes its keys, pointer, wheel, resizes and close box](1266-k235-window-1.md) | written | `85b1bdfc` (TheKernel `3b670d7`) |
| 1267 | [k235-web-1 (K235, step 3): NetSurf fetches http and https over TheTaaJ's own TCP and TLS, and shows PNG and JPEG by the image crate](1267-k235-web-1.md) | written | `c58891be` (TheKernel `3b670d7`) |
| 1268 | [k235-fonts-1 (K235, step 4): NetSurf draws its text with TheTaaJ's TrueType rasteriser](1268-k235-fonts-1.md) | written | `9da19493` (TheKernel `3b670d7`) |
| 1269 | [k235-fonts-2 (K235): NetSurf's sans-serif and serif in DejaVu Sans and DejaVu Serif, and TrueType text in every NetSurf boot test](1269-k235-fonts-2.md) | written | `126e0e81` (TheKernel `3b670d7`) |
| 1270 | [aa64-stack-slot-1: an exited thread's stack freed while its CPU was still on it - `reap` read the `leaving` flag before asking whether the thread was off its CPU](1270-aa64-stack-slot-1.md) | written | `2f33bcc3` (TheKernel `3b670d7`) |
| 1271 | [nmi-tables-1: an NMI on the kernel's own tables loads nothing - the machine resets that round 3's fault tests met](1271-nmi-tables-1.md) | written | `67473588` (TheKernel `3b670d7`) |
| 1272 | [login-dummy-1: a shell's start hashes nothing for the log-in - power64's second boot ran out of its minute](1272-login-dummy-1.md) | written | `c9f120d9` (TheKernel `3b670d7`) |
| 1273 | [tstates-apply-1 (M7, K157): the T-states applied - IA32_CLOCK_MODULATION written](1273-tstates-apply-1.md) | written | `432987a3` (TheKernel `e5ffca9`) |
| 1274 | [battery-trip-1 (M7, K17): a battery's `_BTP` trip, and a boot with a battery that notifies](1274-battery-trip-1.md) | written | `1d760255` (TheKernel `e5ffca9`) |
| 1275 | [sysinfo-temp-1 (M7, K243): the temperatures in `sysinfo`, and K243's stale row corrected](1275-sysinfo-temp-1.md) | written | `485bb072` (TheKernel `e5ffca9`) |
| 1276 | [device-idle-init-1 (M7, K246 and K83): init's half of device-idle-2 - the `power.profile` grant and the drivers' `options`](1276-device-idle-init-1.md) | written | `1b756cd1` (TheKernel `e5ffca9`) |
| 1277 | [screen-after-wake-1 (M7, K158): the screen on QEMU's standard VGA after an S3 wake](1277-screen-after-wake-1.md) | written | `ae0bdc65` (TheKernel `e5ffca9`) |
| 1278 | [i2c-hid-1 (M7, K220): a laptop's touchpad on I2C - found in the firmware, driven, made a pointer](1278-i2c-hid-1.md) | written | `2a644a5f` (TheKernel `e5ffca9`) |
| 1279 | [aml-fuzz-1 (M7, K17/K243 follow-up): the AML interpreter fuzzed as a whole, and two more panics it found](1279-aml-fuzz-1.md) | written | `47110861` (TheKernel `e5ffca9`) |
| 1280 | [k239-lead-1 (M7, K239): the sound's lead down to 10 ms, stepping back after a stall, and `soundlag` to measure it](1280-k239-lead-1.md) | written | `0e427ba2` (TheKernel `e5ffca9`) |
| 1281 | [k240-uac2-1 (M7, K240): USB Audio Class 2 speakers - the clock's rates asked and set; feedback endpoints found; the descriptor parser fuzzed](1281-k240-uac2-1.md) | written | `f2fa9508` (TheKernel `e5ffca9`) |
| 1282 | [k240-feedback-1 (M7, K240): an asynchronous USB speaker's feedback followed - batches paced at the rate it asks for](1282-k240-feedback-1.md) | written | `8b8c7c32` (TheKernel `e5ffca9`) |
| 1283 | [k241-codecs-1 (M7, K241): HD Audio quirks for real PCs - Realtek's and Conexant's codecs, EAPD and GPIO amplifier enables, entries per machine by subsystem id](1283-k241-codecs-1.md) | written | `e3bba2cd` (TheKernel `e5ffca9`) |
| 1284 | [k238-fmp4-1 (M7, K238): fragmented MP4 - `.m4a` files written as fragments are played](1284-k238-fmp4-1.md) | written | `7a67e2f5` (TheKernel `e5ffca9`) |
| 1285 | [k242-midi-3 (M7, K242): MIDI's other controls - RPN 0 (the bend's range), tuning, vibrato from the wheel and aftertouch, a reverb](1285-k242-midi-3.md) | written | `a241b1c7` (TheKernel `e5ffca9`) |
| 1286 | [virtio-reset-2 (M5, virtio-reset-1's Not done): hid, vsound, vconsole and gpu give up on a device that says it needs a reset; vsound's and gpu's waits on the device bounded](1286-virtio-reset-2.md) | written | `84849ab3` (TheKernel `e5ffca9`) |
| 1287 | [k288-1 (K288, M5): swap on a full disk gives its pages back - the kernel takes a page only if no later STORE of it is on its way; no new swap until the disk has room](1287-k288-1.md) | written | `028dcdd1` (TheKernel `e5ffca9`) |
| 1288 | [fs-mount-mem-1: fs's cache stops growing while memory is short, not only once fs has heard of it](1288-fs-mount-mem-1.md) | written | `4b84b27f` (TheKernel `e5ffca9`) |
| 1289 | [k212-images-2 (K212): room of its own for programs' images, files past one MAP shared, a refused MAP remembered, a linked program's priority tested](1289-k212-images-2.md) | written | `bce7ecc1` (TheKernel `e5ffca9`) |
| 1290 | [k251-port-1 (K251): reply-and-receive for a server that waits on a port](1290-k251-port-1.md) | written | `5f55f87a` (TheKernel `e5ffca9`) |
| 1291 | [k228-notes-1 (K228): a joined segment acknowledged at once; no message-sized buffers on the NIC paths' stacks](1291-k228-notes-1.md) | written | `95d1f00c` (TheKernel `e5ffca9`) |
| 1292 | [k92-objects-design-1 (K92): the shared zero page for memory objects' unwritten pages - a design, not built](1292-k92-objects-design-1.md) | written | `14b7389e` (TheKernel `e5ffca9`) |
| 1293 | [k92-objects-1 (K92): the shared zero page for memory objects' unwritten pages, built](1293-k92-objects-1.md) | written | `06aaa70b` (TheKernel `e5ffca9`) |
| 1294 | [k270-scrollback-1 (M8, K270): thousands of lines of scrollback in the same memory, and the terminal's parser fuzzed](1294-k270-scrollback-1.md) | written | `0ecb5b24` (TheKernel `e5ffca9`) |
| 1295 | [k274-fold-1 (M8, K274): the terminal's search matches every script's letters whatever their case, and its count keeps up with output](1295-k274-fold-1.md) | written | `944726d9` (TheKernel `e5ffca9`) |
| 1296 | [k273-wrap-word-1 (M8, K273): a double click takes a wrapped path or address whole](1296-k273-wrap-word-1.md) | written | `0da1ea47` (TheKernel `e5ffca9`) |
| 1297 | [k269-reports-1 (M8, K269): DECRQSS, the tab stops' report, DECST8C, 1049's origin mode, a blinking cursor](1297-k269-reports-1.md) | written | `67a74561` (TheKernel `e5ffca9`) |
| 1298 | [k271-notice-1 (M8, K271): a refused split says why in the pane](1298-k271-notice-1.md) | written | `89605708` (TheKernel `e5ffca9`) |
| 1299 | [k268-paths-1 (M8, K268): a path typed is coloured by what it names, as fish does](1299-k268-paths-1.md) | written | `a0a365ab` (TheKernel `e5ffca9`) |
| 1300 | [k269-margins-1 (M8, K269): left and right margins (DECLRMM, DECSLRM)](1300-k269-margins-1.md) | written | `0b8e07a2` (TheKernel `e5ffca9`) |
| 1301 | [Rows that say what is merged: K217, K229, K232, K233, K234, K279, K127 (rows-m8-1)](1301-rows-m8-1.md) | written | `1cad839a` (TheKernel `e5ffca9`) |
| 1302 | [k217-cta-1 (M8, K217): a monitor's CTA-861 extension read](1302-k217-cta-1.md) | written | `7b079273` (TheKernel `e5ffca9`) |
| 1303 | [k217-modes-1 (M8, K217): bochs and virtio-gpu offer a monitor's CTA-861 modes](1303-k217-modes-1.md) | written | `4bb8b416` (TheKernel `e5ffca9`) |
| 1304 | [k217-displayid-1 (M8, K217): a monitor's DisplayID extension read](1304-k217-displayid-1.md) | written | `34156fd3` (TheKernel `e5ffca9`) |
| 1305 | [k269-decrqm-1 (M8, K269): a program may ask a mode's state (DECRQM)](1305-k269-decrqm-1.md) | written | `a66c8c9d` (TheKernel `e5ffca9`) |
| 1306 | [k269-columns-1 (M8, K269): columns scrolled sideways (DECBI, DECFI, DECIC, DECDC)](1306-k269-columns-1.md) | written | `0728a4bd` (TheKernel `e5ffca9`) |
| 1307 | [k234-scripts-1 (M8, K234): Greek and Ukrainian keyboards, xkb's fourth level, Gujarati input](1307-k234-scripts-1.md) | written | `e10784ee` (TheKernel `e5ffca9`) |
| 1308 | [k279-restart-1 (M8, K279): a session's file chooser started again after a crash](1308-k279-restart-1.md) | written | `a0c5be81` (TheKernel `e5ffca9`) |
| 1309 | [k127-settings-1 (M8, K127): sticky, slow, bounce and mouse keys kept across boots, and in the settings window](1309-k127-settings-1.md) | written | `23747da6` (TheKernel `e5ffca9`) |
| 1310 | [k279-door-1 (M8, K279): a registration door for the log-in alone](1310-k279-door-1.md) | written | `46c688b2` (TheKernel `e5ffca9`) |
| 1311 | [fat-fuzz-1 (K189 follow-up): FAT12/16/32 and exFAT fuzzed, and the panic it found](1311-fat-fuzz-1.md) | written | `b33c1a88` (TheKernel `e5ffca9`) |
| 1312 | [fuzz-more-1: fonts, TLS and packages fuzzed - a curve that overflowed, a square root that never ended, and glyphs of gigabytes](1312-fuzz-more-1.md) | written | `ace01f3f` (TheKernel `e5ffca9`) |
| 1313 | [net-fuzz-1 (K189 follow-up): the network service's server answers fuzzed - DNS, DHCP, NTP, and the hosts file](1313-net-fuzz-1.md) | written | `85cc04f9` (TheKernel `e5ffca9`) |
| 1314 | [net-tcp-fuzz-1 (M5, K189): a TCP connection fuzzed against a hostile peer, its byte streams checked](1314-net-tcp-fuzz-1.md) | written | `bd6b2c32` (TheKernel `e5ffca9`) |
| 1315 | [files-heap-1 (K295): the file client's requests and replies off the stack - 16 KiB buffers on the heap, from kept spares](1315-files-heap-1.md) | written | `b1205e1f` (TheKernel `e5ffca9`) |
| 1316 | [ipcparts-line-1: each trace starts on its program's line - ipcparts64's second trace saw nothing](1316-ipcparts-line-1.md) | written | `93120842` (TheKernel `e5ffca9`) |
| 1317 | [btd-keys-up-1 (M5, K285): btd lets go of every key held as it starts, as the other keyboard drivers do](1317-btd-keys-up-1.md) | written | `defe8e75` (TheKernel `e5ffca9`) |
| 1318 | [k270-budget-1 (M8, K270): a bigger scrollback - 960 KiB, a byte a character, 20,000 rows](1318-k270-budget-1.md) | written | `eab9ab10` (TheKernel `e5ffca9`) |
| 1319 | [k271-crash-1 (M8, K271): the other panes' shells, and what runs in them, through a crash of the terminal](1319-k271-crash-1.md) | written | `93c187ae` (TheKernel `e5ffca9`) |
| 1320 | [k92-discard-1 (K92): heapswap zero's "129 of 128 discarded given back" - the reader's stack, not the discard](1320-k92-discard-1.md) | written | `0773d0cd` (TheKernel `e5ffca9`) |
| 1321 | [pci-its-line-1: aarch64-pci-test finds init's "started" line anywhere in its line](1321-pci-its-line-1.md) | written | `efb85727` (TheKernel `e5ffca9`) |
| 1322 | [swap-restart-1 (E5, K208): a program's swap memory goes with the program, not when swapd gets round to it](1322-swap-restart-1.md) | written | `f448e14c` (TheKernel `e5ffca9`) |
| 1323 | [k270-bmp-1 (M8, K270): the rest of the BMP in two bytes - more history for Cyrillic, Devanagari, CJK](1323-k270-bmp-1.md) | written | `3985e8dd` (TheKernel `e5ffca9`) |
| 1324 | [k270-more-1 (M8, K270): a second history in the terminal's own memory - past init's 2 MiB](1324-k270-more-1.md) | written | `855140b6` (TheKernel `e5ffca9`) |
| 1325 | [audio-r4-1: gaps in every sound since the 10 ms lead - the player's "fallen behind" test was a segment, not the controller's FIFO](1325-audio-r4-1.md) | written | `02db4507` (TheKernel `e5ffca9`) |
| 1326 | [suspend-screen-1 (K158): services restarted after a wake were left "given up", and bochs left the display blanked](1326-suspend-screen-1.md) | written | `33e60ff8` (TheKernel `e5ffca9`) |
| 1327 | [swap-stall-1 (E5, K89): one level for memory being short, and no unmap for a STORE the channel would refuse](1327-swap-stall-1.md) | written | `c83f4d06` (TheKernel `e5ffca9`) |
| 1328 | [symbols-256k-1: the kernel's symbol block 256 KiB - round 4's kernel outgrew 128 KiB](1328-symbols-256k-1.md) | written | `5f962852` (TheKernel `e5ffca9`) |
| 1329 | [k291-2 (K291): a discarded page's copy at swapd is forgotten, and a stale answer from before a discard no longer becomes the page](1329-k291-2.md) | written | `312ea8d1` (TheKernel `96ce722`) |
| 1330 | [makefile-race-1: `user-files-check` on a fresh tree - the build directory first, and its second run in the right directory](1330-makefile-race-1.md) | written | `a70c54e8` (TheKernel `96ce722`) |
| 1331 | [The boot for use's 0.2 s stall: init waited on two scans of all 256 PCI buses, and the whole system waited on init (boot-12, K259)](1331-boot-12.md) | written | `9bce7161` (TheKernel `96ce722`) |
| 1332 | [fault-cost-1: what a page's first touch costs, measured - and why Mesa's context is slow in the test VM (its first touch of fresh memory), not because of K91's fill or zeroing](1332-fault-cost-1.md) | written | `b3f63c66` (TheKernel `96ce722`) |
| 1333 | [J29, j29-seal-1: what J29 has left, read against the tree - the keyboard's shell seals already; first-touch paging needs the kernel's fault path](1333-j29-seal-1.md) | written | `636266b6` (TheKernel `96ce722`) |
| 1334 | [term-taaj-1 (M8, K269): TheTaaJ's own terminfo entry, TERM=taaj](1334-term-taaj-1.md) | written | `aa128833` (TheKernel `96ce722`) |
| 1335 | [J122, j122-rest-1: the umask kept and handed down, open's mode read, the children's processor time told](1335-j122-rest-1.md) | written | `25485b92` (TheKernel `96ce722`) |
| 1336 | [_POSIX_VDISABLE, ftime, and a PIT rate only from windows that agree (small-libc-clock-1)](1336-small-libc-clock-1.md) | written | `fd5a98f6` (TheKernel `96ce722`) |
| 1337 | [K109's last two leftovers: fsck repairs the user slot block, and an unlock with no memory for Argon2id says so (k109-repair-1)](1337-k109-repair-1.md) | written | `7b5c4604` (TheKernel `96ce722`) |
| 1338 | [K184's last two leftovers: `rm --wipe`, and an existing home sealed with its user's key (k184-wipe-1)](1338-k184-wipe-1.md) | written | `51c7b88a` (TheKernel `96ce722`) |
| 1339 | [j67-taajfs-1 (J67): a second TaajFS disk written, and the system disk's EFI partition at /efi](1339-j67-taajfs-1.md) | written | `2cf669ba` (TheKernel `96ce722`) |
| 1340 | [K106, k106-release-1: the release key, and per-developer name sets](1340-k106-release-1.md) | written | `9d42bfe2` (TheKernel `96ce722`) |
| 1341 | [J100, j100-run-disks-1: the run disks made of packages](1341-j100-run-disks-1.md) | written | `55fbe2e2` (TheKernel `96ce722`) |
| 1342 | [J100, j100-updater-1: the system's programs updated on TheTaaJ](1342-j100-updater-1.md) | written | `ca76ee5c` (TheKernel `96ce722`) |
| 1343 | [J100, j100-updater-2: programs the release adds, a snapshot first, the development disk's answer, AArch64](1343-j100-updater-2.md) | written | `b8f23f84` (TheKernel `96ce722`) |
| 1344 | [J102: the keyring's TPM copy sealed again for an update's kernel (j102-reseal-1)](1344-j102-reseal-1.md) | written | `93e4dacb` (TheKernel `96ce722`) |
| 1345 | [K133: a boot test of the boot menus' keys (k133-keys-test-1)](1345-k133-keys-test-1.md) | written | `62e68cc6` (TheKernel `96ce722`) |
| 1346 | [cargo fetches crates over HTTPS on TheTaaJ, curl speaking TheTaaJ's own TLS (k261-tls-1: K261)](1346-k261-tls-1.md) | written | `daef11d9` (TheKernel `96ce722`) |
| 1347 | [cargo fetches crates over HTTPS on AArch64 TheTaaJ too (k261-arm-1: K261)](1347-k261-arm-1.md) | written | `a8105beb` (TheKernel `96ce722`) |
| 1348 | [k262-4 (K262 step 4): lldb on TheTaaJ - expressions run in the program, a signal handler's frames, source lines](1348-k262-4.md) | written | `c37cccef` (TheKernel `96ce722`) |
| 1349 | [k168-3 (M9, K168): two more of the PC's tests made ready for AArch64 - aarch64-screenoff-test given its screen, aarch64-scrub-test written](1349-k168-3.md) | written | `53f7f82e` (TheKernel `96ce722`) |
| 1350 | [k161-2 (M9, K161): the shell's last two 4096s - `mem` counts frames in the page size, and `disk check`'s too-small memory object is one page](1350-k161-2.md) | written | `f4cfbe71` (TheKernel `96ce722`) |
| 1351 | [rows-m9-1: M9's audit - K170's row says what LoongArch has, K166's what the toolchain has and lacks for the ports to come](1351-rows-m9-1.md) | written | `c3f95401` (TheKernel `96ce722`) |
| 1352 | [k206-1 (M9, K206): RISC-V's half of non-coherent DMA - Zicbom's syncs, devices coherent unless the tree says not, and no cached memory mapped for a device that does not see the caches](1352-k206-1.md) | written | `15bc0fef` (TheKernel `96ce722`) |
| 1353 | [k165-1 (M9, K165): the PC's wired lines through `wired` - an I/O APIC input asked for by its GSI, and one way to wire a GSI](1353-k165-1.md) | written | `1549ddf2` (TheKernel `96ce722`) |
| 1354 | [k169-2 (M9, K169): Sv39 for RISC-V boards without Sv48 - the design, stopped before code because it moves programs' address space](1354-k169-2.md) | written | `640251a8` (TheKernel `96ce722`) |
| 1355 | [k168-4 (M9, K168): two more of the PC's tests ready for AArch64 - aarch64-schedbench-test and aarch64-sdhci-test](1355-k168-4.md) | written | `92038817` (TheKernel `96ce722`) |
| 1356 | [k170-1 (M9, K170): LoongArch user mode, the kernel's half wired - enter_user, and a program's FP registers kept](1356-k170-1.md) | written | `a2634741` (TheKernel `96ce722`) |
| 1357 | [k171-1 (M9, K171): PowerPC64 little-endian's programs built - a target of TheTaaJ's own, core and alloc from rust-src, 195 of 197 programs](1357-k171-1.md) | written | `c9838d55` (TheKernel `96ce722`) |
| 1358 | [k168-5 (M9, K168): every PC test without an AArch64 run rechecked - six more written for AArch64, the rest each with its reason](1358-k168-5.md) | written | `f0b2fd2b` (TheKernel `96ce722`) |
| 1359 | [Two designs: the file service on several threads (J78) and the network service per connection (K203); the file service measured with several clients (design-j78-k203-1)](1359-design-j78-k203-1.md) | written | `7be2afd1` (TheKernel `96ce722`) |
| 1360 | [k218-wifi-1 (M7, K218): WPA3's SAE joined, networks kept across boots by the keyring, a lost message 4 recovered, TCP through the simulated networks](1360-k218-wifi-1.md) | written | `988f07d5` (TheKernel `96ce722`) |
| 1361 | [k218-wifi-2 (M7, K218): management frame protection (802.11w), joining again after the link drops, open networks only when asked, secret protocol fields never formatted, init's watchdog on wlan](1361-k218-wifi-2.md) | written | `021d5f2c` (TheKernel `96ce722`) |
| 1362 | [k169-sv39-1 (M9, K169): Sv39 on RISC-V - one 256 GiB layout for every riscv64 machine, Sv48 kept where the hart has it](1362-k169-sv39-1.md) | written | `82dc9ee8` (TheKernel `96ce722`) |
| 1363 | [k169-sv39-2 (M9, K169): Sv39 booted - a tree past the direct map copied down, Sv39's boot limit made 256 GiB, two boots added](1363-k169-sv39-2.md) | written | `bf8e853b` (TheKernel `96ce722`) |
| 1364 | [k161-pagesize-1 (K161): one source for the page size, and the page 4096s that crept back](1364-k161-pagesize-1.md) | written | `c5e98551` (TheKernel `96ce722`) |
| 1365 | [k161-pagesize-2 (K161): the whole system booted at 16 and 64 KiB pages](1365-k161-pagesize-2.md) | written | `cb0d8fdd` (TheKernel `96ce722`) |
| 1366 | [Each thread's vector registers in a block of its own, saved by XSAVEOPT (k254-fpu-1, K254)](1366-k254-fpu-1.md) | written | `08508c3a` (TheKernel `96ce722`) |
| 1367 | [k254-fpu-1's boot tests, a stress of the vector registers, and the measure (k254-fpu-2, K254)](1367-k254-fpu-2.md) | written | `10649f91` (TheKernel `96ce722`) |
| 1368 | [K252: an idle CPU polls a while before it halts, and is woken by the write alone (k252-wake-1)](1368-k252-wake-1.md) | written | `8db82604` (TheKernel `96ce722`) |
| 1369 | [K252: a busy CPU's way from the interrupt to the woken thread, made cheaper (k252-wake-2)](1369-k252-wake-2.md) | written | `6d408ce7` (TheKernel `96ce722`) |
| 1370 | [mesa-1 (K230): Mesa 25.0.7's softpipe behind OSMesa, built for TheTaaJ; libc's gaps for it filled](1370-mesa-1.md) | written | `0e3e125f` (TheKernel `96ce722`) |
| 1371 | [mesa-2 (K230): Mesa runs on TheTaaJ - mesa64-test and aarch64-mesa-test boot osmesa-test, its picture the host's to the bit; Mesa for AArch64](1371-mesa-2.md) | written | `16a4b084` (TheKernel `96ce722`) |
| 1372 | [malloc-large-1: why Mesa's context costs five times Linux's - not malloc's list; calloc no longer writes memory that is zero already](1372-malloc-large-1.md) | written | `ea942bda` (TheKernel `96ce722`) |
| 1373 | [mesa-3 (K230): GL on the screen - glwindow puts an OSMesa context on a window's pixels; glspin, a turning cube, its first frame on the screen the host's to the pixel](1373-mesa-3.md) | written | `a1b33033` (TheKernel `96ce722`) |
| 1374 | [window-frames-1: frame callbacks - the display says when a window's frame is on the screen](1374-window-frames-1.md) | written | `1cb3091e` (TheKernel `96ce722`) |
| 1375 | [Programs' own 3D contexts on the host's GPU: virgl in the GPU driver, and Mesa's virgl driver over it (k229-virgl-1, K229's steps 0 and 3, K230's step 7)](1375-k229-virgl-1.md) | written | `68b4c367` (TheKernel `96ce722`) |
| 1376 | [The frame stays on the GPU: a window's pixels as a GPU resource, blitted into the screen by the host, the frame answered after the host's fence (k229-compose-1, K229's steps 3-6)](1376-k229-compose-1.md) | written | `ae1b05f7` (TheKernel `96ce722`) |
| 1377 | [k275-menu-1 (K275): the panel menu's entries from /system - an app installed later is in the menu with no rebuild](1377-k275-menu-1.md) | written | `acac9c17` (TheKernel `96ce722`) |
| 1378 | [k275-capi-1 (K275): libtaajui - the window toolkit for C programs, and notes, a C app on it](1378-k275-capi-1.md) | written | `e46bfa8f` (TheKernel `96ce722`) |
| 1379 | [clipboard-libc-1: copy and paste in taaj/window.h - the clipboard's events named for C](1379-clipboard-libc-1.md) | written | `9ff0572c` (TheKernel `96ce722`) |
| 1380 | [k275-capi-2 (K275): libtaajui's copy and paste - entries and the text view answer Ctrl+Shift+C/X/V, and a C program's window answers the rest](1380-k275-capi-2.md) | written | `41165be7` (TheKernel `96ce722`) |
| 1381 | [j99-system-1 (J99): the shell's view of /system - a package's programs started by name from /system/bin](1381-j99-system-1.md) | written | `596c8412` (TheKernel `96ce722`) |
| 1382 | [j99-system-2 (J99): C programs start a package's programs by name from /system/bin - found where the shell finds them, given what the shell gives them](1382-j99-system-2.md) | written | `fb84cafe` (TheKernel `96ce722`) |
| 1383 | [k270-more-2 (M8, K270): no lines lost to a narrow window, marks kept, a faster search, the budget taken at once](1383-k270-more-2.md) | written | `238d6901` (TheKernel `96ce722`) |
| 1384 | [One shell language: `2>`, `2>&1`, `>&2` and here-documents at the keyboard (j82-shell-1)](1384-j82-shell-1.md) | written | `3571431b` (TheKernel `96ce722`) |
| 1385 | [k13-pci-1: the firmware's PCI_Config regions served through power's configuration windows, and their _REG (K13's last part)](1385-k13-pci-1.md) | written | `532062de` (TheKernel `96ce722`) |
| 1386 | [k45-k253-1: SIGTTOU under `stty tostop` (K45), and a real SCHED_FIFO with POSIX's inheritance (K253)](1386-k45-k253-1.md) | written | `438523b5` (TheKernel `96ce722`) |
| 1387 | [k45-2: SIGTTOU's review fixes - the job's word on its group, orphaned jobs, the whole job stopped](1387-k45-2.md) | written | `f0100b11` (TheKernel `96ce722`) |
| 1388 | [k92-two-1 (K92): the shared zero page with two processes, in a boot](1388-k92-two-1.md) | written | `c83d7826` (TheKernel `96ce722`) |
| 1389 | [k240-switch-1 (M7, K240): the sound card chosen, and what plays moved between cards - `sound`, `audio.output`, a speaker unplugged mid-tone](1389-k240-switch-1.md) | written | `c547bdd7` (TheKernel `96ce722`) |
| 1390 | [k216-shared-7 (K216 step 7): libc++ and Rust's std as shared libraries](1390-k216-shared-7.md) | written | `35c183a9` (TheKernel `96ce722`) |
| 1391 | [office-1 (K236, the office part): sc, the spreadsheet calculator, over the first curses on TheTaaJ](1391-office-1.md) | written | `937887e6` (TheKernel `96ce722`) |
| 1392 | [k230-vulkan-1 (K230): Vulkan's first step - lavapipe needs run-time code, which TheTaaJ refuses by design (measured); vkspin written and run on Linux's lavapipe with no loader; the rest designed](1392-k230-vulkan-1.md) | written | `fa4b833c` (TheKernel `96ce722`) |
| 1393 | [k217-kms-1: a mode-setting layer, and Intel's display engine on it](1393-k217-kms-1.md) | written | `7d647290` (TheKernel `96ce722`) |
| 1394 | [desktop-k232-1: a scale per monitor, windows drawn sharp at it, placed and moved across monitors, hot-plug; files dropped as files](1394-desktop-k232-1.md) | written | `ca79ac11` (TheKernel `96ce722`) |
| 1395 | [desktop-k232-2: a monitor's default scale from its real dpi](1395-desktop-k232-2.md) | written | `29010577` (TheKernel `96ce722`) |
| 1396 | [k76-devmgr-1: the device manager's table is data - drivers.table, read when init is built](1396-k76-devmgr-1.md) | written | `1a8935e7` (TheKernel `96ce722`) |
| 1397 | [k223-arm-1 (K223): pseudo-NMIs on AArch64, its NMI watchdog and hang test, ARM's SBSA watchdog, and AMD's counters for x86's](1397-k223-arm-1.md) | written | `75aec6a1` (TheKernel `96ce722`) |
| 1398 | [The kernel's log over the network on AArch64 (netdebug-aarch64-1: K225)](1398-netdebug-aarch64-1.md) | written | `b70900e6` (TheKernel `96ce722`) |
| 1399 | [The boot's first lines, other cards and AArch64 over the network (k225-netdebug-1: K225)](1399-k225-netdebug-1.md) | written | `a9a6915b` (TheKernel `96ce722`) |
| 1400 | [J29 part 2 and J79: programs and mmap paged in from their files, the file kept for them when written (j29-paged-1)](1400-j29-paged-1.md) | written | `de30160e` (TheKernel `96ce722`) |
| 1401 | [j115-files-1 (J115): a file's data read again not summed again, a commit's stretch search where the last one stopped - and the benchmark beside Linux again](1401-j115-files-1.md) | written | `b9e466cd` (TheKernel `96ce722`) |
| 1402 | [k279-chooser-1 (M8, K279): an administrator's session's own chooser; links, unreadable folders and failed picks in the chooser's window](1402-k279-chooser-1.md) | written | `c9f01e67` (TheKernel `96ce722`) |
| 1403 | [The IOMMU everywhere: every DMA driver audited, the virtio devices translated, freed DMA memory taken back (k221-rest-1)](1403-k221-rest-1.md) | written | `023a192b` (TheKernel `96ce722`) |
| 1404 | [taajfs-attrs-2: attributes on directories (TaajFS version 23) and values past one block (24) - what J111 left; a live query's difference from the changes (J113)](1404-taajfs-attrs-2.md) | written | `d5cf37d7` (TheKernel `96ce722`) |
| 1405 | [live-links-1: a live query told of a change through a hard link's name outside its directory, and a rename told as a move (J113)](1405-live-links-1.md) | written | `c99e8d57` (TheKernel `96ce722`) |
| 1406 | [K100's libc part was already built: the row brought up to date (k100-spawn-1)](1406-k100-spawn-1.md) | written | `d0da6115` (TheKernel `96ce722`) |
| 1407 | [A process's scheduling group, readable: `Group:` in /proc/PID/status (k100-proc-group-1)](1407-k100-proc-group-1.md) | written | `0f7b63b1` (TheKernel `96ce722`) |
| 1408 | [A group's own weight: SCHED_GROUP_WEIGHT and a service file's `weight N` (k100-weight-1)](1408-k100-weight-1.md) | written | `8bf7c472` (TheKernel `96ce722`) |
| 1409 | [k234-ime-2 (K234): six more Indian scripts, kana phrases a word at a time, Korean against Unicode's own algorithm, Bulgarian and Serbian](1409-k234-ime-2.md) | written | `577f99d5` (TheKernel `96ce722`) |
| 1410 | [gui64-stall-1: gui-test's warnings - a wait after the wrong key, a last line that never ends, and a 2-second race](1410-gui64-stall-1.md) | written | `ebe6c808` (TheKernel `96ce722`) |
| 1411 | [What lies over a GPU window, drawn on the GPU: shadows and the grip as blended shades, the magnifier's view blitted, and the lock never under a GPU frame (k229-blend-1, K229's step 5 in part)](1411-k229-blend-1.md) | written | `e9506323` (TheKernel `96ce722`) |
| 1412 | [k125-lock-1 (K125): the screen lock opens with the user's password; limits on programs' windows; full screen](1412-k125-lock-1.md) | written | `3ac2606f` (TheKernel `96ce722`) |
| 1413 | [usb-mic-1 (M7, K240): the USB microphone - recording settings found, xHCI isochronous IN with each packet's length, RECORD/TAKE/RECORD_STOP in usbaudio](1413-usb-mic-1.md) | written | `d8c24fb5` (TheKernel `96ce722`) |
| 1414 | [audio-k239-k242-1 (K239, K242): less delay - 2.5 ms segments, a lead from the card's FIFO, paced streams and DELAY; surround carried to the card and folded by ITU's weights; SoundFonts for MIDI](1414-audio-k239-k242-1.md) | written | `a66898ff` (TheKernel `96ce722`) |
| 1415 | [j115-commit-2 (J115): a commit's disk waits - discards told while idle, and the commit's writes with Force Unit Access where the disk has it](1415-j115-commit-2.md) | written | `3ba57333` (TheKernel `96ce722`) |
| 1416 | [swap-limits-1 (K290, K288, M5): swap's budget per process (an account), and a full disk's pages given back - and not sent again](1416-swap-limits-1.md) | written | `fd6b3d0a` (TheKernel `96ce722`) |
| 1417 | [k223-arm-2 (K223): k223-arm-1's review - PMR before a CPU is set up, the dump and switched-off CPUs, the watchdog's report without the allocator](1417-k223-arm-2.md) | written | `3a91268f` (TheKernel `96ce722`) |
| 1418 | [Separate tables for programs on AArch64](1418-k94-a64-1.md) | written | `f64c485f` (TheKernel `96ce722`) |
| 1419 | [Separate tables on AArch64, after review: the ASID in TTBR1, CPUs checked one by one](1419-k94-a64-2.md) | written | `306011dc` (TheKernel `96ce722`) |
| 1420 | [K133's line editor in the BIOS menu and consoles not 80 wide; K106's script-made disks signed (k133-k106-1)](1420-k133-k106-1.md) | written | `3914af33` (TheKernel `96ce722`) |
| 1421 | [k133-k106-1's review fixed: the UEFI console's modes put back, menu.cfg's control bytes, `columns  40`, stage 2's screen size, sign-disk.sh's half-set environment (k133-k106-2)](1421-k133-k106-2.md) | written | `54ea34ec` (TheKernel `96ce722`) |
| 1422 | [K175, the design (k175-design-1): what in the kernel and the ABI assumes 64 bits, and the order of a 32-bit port (i686 first)](1422-k175-design-1.md) | written | `adcc69d7` (TheKernel `96ce722`) |
| 1423 | [K175, the first step (k175-1): the i686 targets, abi's layouts pinned for 32 bits, the 32-bit system call convention, `make check-i686`](1423-k175-1.md) | written | `81cf1c0e` (TheKernel `96ce722`) |
| 1424 | [K175, step k175-2: `Format::X86Pae` in paging.rs - i686 PAE's page tables, with the host tests every format has](1424-k175-2.md) | written | `01bd3974` (TheKernel `96ce722`) |
| 1425 | [K175, step k175-4: the memory layout per address width - programs' (abi) and the kernel's windows (memory::windows), low memory only on 32 bits, the clock without u128 there](1425-k175-4.md) | written | `a6df961b` (TheKernel `96ce722`) |
| 1426 | [k172-1 (M9, K172): s390x's programs built - the first big-endian CPU, a target of TheTaaJ's own, 198 of 200 programs](1426-k172-1.md) | written | `18d7f28b` (TheKernel `96ce722`) |
| 1427 | [k173-1 (M9, K173): MIPS64 little-endian's programs built - the n64 ABI, the GOT kept in gp's reach, 198 of 200 programs](1427-k173-1.md) | written | `44ab30f7` (TheKernel `96ce722`) |
| 1428 | [k173-2 (M9, K173): SPARC64's programs built - SPARC V9, big-endian, fixed-address (lld makes no SPARC PIE), 198 of 200 programs](1428-k173-2.md) | written | `045813fd` (TheKernel `96ce722`) |
| 1429 | [k172-loader-1 (M9, K172, K173): the kernel's ELF loader reads s390x's, MIPS64's and SPARC64's programs - big-endian files, MIPS's REL and local GOT, each machine described once](1429-k172-loader-1.md) | written | `6eb9e3b3` (TheKernel `96ce722`) |
| 1430 | [k175-3 (M9, K175): the kernel's ELF loader reads i686's programs - ELF32 files, i386's REL relocations, nothing past 4 GiB](1430-k175-3.md) | written | `3f61a35c` (TheKernel `96ce722`) |
| 1431 | [k175-5a (M9, K175): the i686 kernel's first slice - kernel64 built and linked for the 32-bit PC: the multiboot-1 entry, PAE boot tables, the GDT, TSS and IDT, COM1, the panic path](1431-k175-5a.md) | written | `94f0eb24` (TheKernel `96ce722`) |
| 1432 | [k175-5b-1 (M9, K175): the i686 kernel to its scheduler - its own PAE tables and memory manager, ACPI, the APICs and the timer, threads and the idle loop](1432-k175-5b-1.md) | written | `b6010176` (TheKernel `96ce722`) |
| 1433 | [K175, k175-6a: debug, gs and peek for i686, libc's headers for ILP32, libc's C half and the C programs compiled for i686](1433-k175-6a.md) | written | `43173af5` (TheKernel `96ce722`) |
| 1434 | [K175, k175-6b: libc's Rust half builds for i686 - the thread pointer through GS, the ILP32 layouts per width, libc.a for i686](1434-k175-6b.md) | written | `a39725c1` (TheKernel `96ce722`) |
| 1435 | [k175-5b-2 (M9, K175): the i686 kernel runs programs - int 0x80, user mode, the FP state, GS as k175-6b's contract says, the double fault's task gate; the programs built for i686; init and the shell on COM1](1435-k175-5b-2.md) | written | `4b16816a` (TheKernel `96ce722`) |
| 1436 | [K166, k166-1: the toolchain for every target - host LLVM with every Tier 1-3 CPU, the port configured the same, Rust targets for PowerPC64 BE and RV32, libc's setjmp, fenv and thread pointer on every CPU](1436-k166-1.md) | written | `50572a7d` (TheKernel `96ce722`) |
| 1437 | [k173-3 (M9, K173): the MIPS64 kernel's first step - Malta, the XTLB refill over its own tables, CP0's timer, threads, the user checks' seven programs](1437-k173-3.md) | written | `63483508` (TheKernel `96ce722`) |
| 1438 | [k172-2 (M9, K172): the s390x kernel - it boots, keeps its own tables, takes interrupts, runs threads and the first programs](1438-k172-2.md) | written | `2dc18285` (TheKernel `96ce722`) |
| 1439 | [k173-4 (M9, K173): MIPS64 to the shell; SPARC64's kernel to threads](1439-k173-4.md) | written | `367826b1` (TheKernel `96ce722`) |
| 1440 | [k172-3 (M9, K172): s390x's devices and init - the channel subsystem, a device handle per subchannel, blk over virtio-ccw; the SCLP console's input; init and the shell, typed at](1440-k172-3.md) | written | `76948cf2` (TheKernel `96ce722`) |
| 1441 | [k172-4 (M9, K172): s390x's C library, its network and its other CPUs](1441-k172-4.md) | written | `f57f30f6` (TheKernel `96ce722`) |
| 1442 | [k173-5 (M9, K173): SPARC64 to the shell; MIPS64's ASIDs and a disk](1442-k173-5.md) | written | `70d1c40c` (TheKernel `96ce722`) |
| 1443 | [k172-5 (M9, K172): clib whole on s390x, I/O interruptions on every CPU, CPUs stopped and started again](1443-k172-5.md) | written | `29526327` (TheKernel `96ce722`) |
| 1444 | [k172-6 (M9, K172): s390x's vector registers, and the console's input on any CPU](1444-k172-6.md) | written | `385772c0` (TheKernel `96ce722`) |
| 1445 | [k173-6 (M9, K173): SPARC64's disk, Malta's PCI pins, the TSB; what QEMU has for SMP](1445-k173-6.md) | written | `fe8dec97` (TheKernel `96ce722`) |
| 1446 | [k173-7 (M9, K173): C programs on MIPS64 and SPARC64 - clib passes all 728 checks on both](1446-k173-7.md) | written | `b79b2b84` (TheKernel `96ce722`) |
| 1447 | [k171-kernel-1 (M9, K171): the PowerPC64 little-endian kernel - it boots under pseries, keeps its own radix tree, takes interrupts, runs threads and the first programs](1447-k171-kernel-1.md) | written | `0825dec1` (TheKernel `96ce722`) |
| 1448 | [k171-2 (M9, K171): PowerPC64 to the shell - the console's input, PCI through the pseries host bridge, a disk, and C programs](1448-k171-2.md) | written | `0a97e39d` (TheKernel `96ce722`) |
| 1449 | [k171-3 (M9, K171): PowerPC64's other CPUs, PCI interrupts, and bridges behind the host bridge](1449-k171-3.md) | written | `347946c6` (TheKernel `96ce722`) |
| 1450 | [k175-7 (M9, K175): PCI on i686 - the disk, the network card and the power service; the i686 disk with every program; the other CPUs, with a per-CPU block through FS; the backtrace's 4-byte frames](1450-k175-7.md) | written | `7d14dd79` (TheKernel `96ce722`) |
| 1451 | [k175-8 (M9, K175): high memory on i686 - all the RAM a PAE machine has, programs' pages above the direct map, reached by the kernel through per-CPU temporary mappings (memory::windows)](1451-k175-8.md) | written | `b859b7de` (TheKernel `96ce722`) |
| 1452 | [k175-armv7-1 (M9, K175): the ARMv7-A port - LPAE with the 2/2 split, the vector table, the GICv2 and the generic timer, programs by `svc`, the virtio disk, init and the shell on the PL011](1452-k175-armv7-1.md) | written | `ca666d90` (TheKernel `96ce722`) |
| 1453 | [k175-armv7-2 (M9, K175): ARMv7-A step 2 - all of virt's low memory from the RAM's base, SMP by PSCI CPU_ON, ASIDs, libc's C half and ctls, compiler_builtins pinned](1453-k175-armv7-2.md) | written | `3bd9f7e4` (TheKernel `96ce722`) |
| 1454 | [k175-9 (M9, K175): k175-armv7-2 merged into k175-8's high memory; high memory on ARMv7-A; low memory's own pressure on 32-bit kernels](1454-k175-9.md) | written | `54b76d71` (TheKernel `96ce722`) |
| 1455 | [k175-rv32-1 (M9, K175): the RV32 port - Sv32 with the 2/2 split under OpenSBI, the PLIC and the SBI's timer, 64-bit atomics through locks, programs by `ecall`, the virtio disk, init and the shell](1455-k175-rv32-1.md) | written | `6e14caf3` (TheKernel `96ce722`) |
| 1456 | [k175-rv32-2 (M9, K175): RV32's other harts (the SBI's HSM, remote fences), its high memory through Sv32 temporary mappings, libc's C half for RV32, and compiler_builtins pinned](1456-k175-rv32-2.md) | written | `ad66528b` (TheKernel `96ce722`) |
| 1457 | [ports-32-1 (M9, K175): the three 32-bit port lines joined - k175-9 (i686 and ARMv7 high memory, low memory's own pressure) and k175-rv32-2 (RV32's harts, high memory, C library)](1457-ports-32-1.md) | written | `d668d3d9` (TheKernel `96ce722`) |
| 1458 | [ipcbench-ways-1 (M6, K251): `ipcbench all` ends with K251's two ways compared, so ipcbench-test checks them](1458-ipcbench-ways-1.md) | written | `23ce29d1` (TheKernel `96ce722`) |
| 1459 | [k251-regs-1 (K251): register messages - a small call and its answer with no memory copied](1459-k251-regs-1.md) | written | `85c52177` (TheKernel `96ce722`) |
| 1460 | [jit-1: code made at run time - one-way read-and-run pages behind a jit handle (the user's option A)](1460-jit-1.md) | written | `ba414cf7` (TheKernel `96ce722`) |
| 1461 | [ports-32-jit-1 (M9, K175, K251, jit-1): code made at run time and register messages on the 32-bit ports - i686, ARMv7 and RV32](1461-ports-32-jit-1.md) | written | `df738f73` (TheKernel `96ce722`) |
| 1462 | [k173-8 (M9, K173): MIPS64 on QEMU's loongson3-virt - four CPUs, the PCI Express bus and the disk](1462-k173-8.md) | written | `bd8439d6` (TheKernel `96ce722`) |
| 1463 | [ports-64-jit-1 (M9, K171-K173, K251, jit-1): code made at run time and register messages on the 64-bit ports - PowerPC64, s390x, MIPS64 and SPARC64](1463-ports-64-jit-1.md) | written | `cd581bc5` (TheKernel `96ce722`) |
| 1464 | [J29: linked programs and their big libraries paged in from their packages (j29-paged-2)](1464-j29-paged-2.md) | written | `ccb72cc3` (TheKernel `96ce722`) |
| 1465 | [K85's last part: a call that needs more than half the reserve at once (k85-half-1)](1465-k85-half-1.md) | written | `afbd3c2f` (TheKernel `96ce722`) |
| 1466 | [j78-cache-1 (J78, step 1): TaajFS reads through `&self` - the block cache in locked shards with a generation per entry, and `taajfs::View`](1466-j78-cache-1.md) | written | `554ecdcc` (TheKernel `96ce722`) |
| 1467 | [j78-cache-2 (J78): the review of `j78-cache-1` - reads through `&self` made sound, a miss that keeps nothing older, and MaK-WSL's j115-commit-2 merged in](1467-j78-cache-2.md) | written | `61690d23` (TheKernel `96ce722`) |
| 1468 | [K264, k264-4: CPython's whole test suite on TheTaaJ beside the host's; socketpair, unnamed AF_UNIX sockets, multiprocessing by posix_spawn](1468-k264-4.md) | written | `6f32f035` (TheKernel `96ce722`) |
| 1469 | [K264, k264-5: python3 gets `net`; what CPython's network tests then found in the socket calls; named AF_UNIX sockets designed](1469-k264-5.md) | written | `f55c7d3c` (TheKernel `96ce722`) |
| 1470 | [k242-voice-1 (M7, K242): the microphone's noise suppression and echo cancelling - `record -n` and `record -e`](1470-k242-voice-1.md) | written | `8b7ac5a4` (TheKernel `96ce722`) |
| 1471 | [k219-firmware-1 (K219): Bluetooth radios' vendor firmware - Intel, Realtek and Broadcom - loaded from the disk before btd starts a radio](1471-k219-firmware-1.md) | written | `429c0186` (TheKernel `96ce722`) |
| 1472 | [k219-a2dp-1 (M7, K219): a Bluetooth headset plays - A2DP's source, SBC, and the headset as a sound card](1472-k219-a2dp-1.md) | written | `7ffcf3b1` (TheKernel `96ce722`) |
| 1473 | [k219-reconnect-1 (M7, K219): a bonded headset back after btd starts again is a headset - its class of device kept with its bond](1473-k219-reconnect-1.md) | written | `7fe7dcd1` (TheKernel `96ce722`) |
| 1474 | [k234-k232-rest-1 (K234, K232): Japanese sentences, Oriya, xkb's whole AltGr for the first five; the full-screen terminal at its monitor's scale](1474-k234-k232-rest-1.md) | written | `5726dd7d` (TheKernel `96ce722`) |
| 1475 | [heap-coverage-1: the heap crate's host tests cover all its lines again - `make coverage` passed its floor of 99%](1475-heap-coverage-1.md) | written | `394648fe` (TheKernel `96ce722`) |
| 1476 | [k217-kms-2: the screen back after a sleep, virtio-gpu on the common layer, and Intel's generations 11 and 12](1476-k217-kms-2.md) | written | `ae169c08` (TheKernel `96ce722`) |
| 1477 | [K88 and J29: a pager's service restarted - no toucher left waiting, paged programs run on (k88-restart-1)](1477-k88-restart-1.md) | written | `b5979705` (TheKernel `96ce722`) |
| 1478 | [k91-bigpages-1: the kernel's own memory in big pages (K91) - the direct map in 1 GiB pages where the CPU has them, the heap in 2 MiB pages, the image's whole 2 MiB windows; and the firmware's random bytes in the AArch64 UEFI boots and on LoongArch (K135, K25)](1478-k91-bigpages-1.md) | written | `7e3b377f` (TheKernel `96ce722`) |
| 1479 | [k256-numa-1: four NUMA nodes booted, frames from each CPU's own node (K256) - the frame allocator keeps each node's free blocks apart and takes from a CPU's node, then the nearest by the SLIT; the PC's SRAT and SLIT and AArch64's device tree read for it; `numa64-test` and `aarch64-numa-test`](1479-k256-numa-1.md) | written | `ad88f7a0` (TheKernel `96ce722`) |
| 1480 | [k256-offline-1: an offline PC CPU switched off (INIT: waiting for a SIPI) and started again (INIT, STARTUP), its device interrupts moved first and none lost (K256) - by the IOMMU's remapping entries (VT-d, AMD-Vi) or the devices' MSI and MSI-X entries; what its local APIC still held sent on; S3 and hibernation pass over a CPU switched off; AArch64's GICv3 moves an SPI only while it is disabled; `cpuoff64-test`](1480-k256-offline-1.md) | written | `d21c79bd` (TheKernel `96ce722`) |
| 1481 | [m6-sched-1 (K255, K257, K258, K228): a third tier of cores and ACPI's GICC classes; short wakers packed without hyper-threads; 16-128 CPUs measured and one per-wake scan dropped; the tap A/B and multi-queue's numbers](1481-m6-sched-1.md) | written | `ec85d5a3` (TheKernel `96ce722`) |
| 1482 | [k228-mq-1 (K228 step 4): the virtio card's several queue pairs, driven - a DMA memory and MSI-X entries per pair, VQ_PAIRS_SET, each connection on its pair](1482-k228-mq-1.md) | written | `70f1a36c` (TheKernel `96ce722`) |
| 1483 | [eintr-1: EINTR by POSIX's rule, per handler - a call that waits ends after a handler without SA_RESTART](1483-eintr-1.md) | written | `27f7fed9` (TheKernel `96ce722`) |
| 1484 | [The network stack split into tables, neighbours and shards, one thread still; the machine's TCP limits raised (K203 steps 1-2, k203-split-1)](1484-k203-split-1.md) | written | `48eda466` (TheKernel `96ce722`) |
| 1485 | [K264, k264-6: eintr-1 and the network stack's split merged in; CPython's whole suite again; Pool's lost tasks, a TCP send a signal can end, what is left explained](1485-k264-6.md) | written | `43003de4` (TheKernel `96ce722`) |
| 1486 | [The network service on two threads: a control thread and a shard thread (K203 step 3, k203-threads-1)](1486-k203-threads-1.md) | written | `2b8c477b` (TheKernel `96ce722`) |
| 1487 | [k261-macros-1 (K261): killpg, late libraries using earlier thread-locals, and how far Rust proc-macros on TheTaaJ get today](1487-k261-macros-1.md) | written | `d43bd31c` (TheKernel `96ce722`) |
| 1488 | [sysinfo-thermal-1 (M7, K243): the ACPI thermal zones' temperatures in `sysinfo`](1488-sysinfo-thermal-1.md) | written | `c92c9d04` (TheKernel `96ce722`) |
| 1489 | [m7-power-1 (M7: K17, K157, K243, K246, K247, K83): power and thermal, lane A](1489-m7-power-1.md) | written | `e9de3d07` (TheKernel `96ce722`) |
| 1490 | [k219-present-1 (M7, K219 for K240): btd's headset card answers PRESENT](1490-k219-present-1.md) | written | `802c4be4` (TheKernel `96ce722`) |
| 1491 | [k236-video-1 (M8, K236): H.264 and VP9 films - FFmpeg 9.1's own decoders, LGPL only, and `vplay`, frame for frame as the host decodes them](1491-k236-video-1.md) | written | `7f2d0c3c` (TheKernel `96ce722`) |
| 1492 | [k236-video-2 (M8, K236): the film's sound in `vplay`, the sound's clock the master; one player for every film; seeking and resizing](1492-k236-video-2.md) | written | `17d275f1` (TheKernel `96ce722`) |
| 1493 | [k236-video-3 (M8, K236): vplay on the run disks; pausing keeps the sound; a progress bar and subtitles; FFmpeg's NEON on AArch64](1493-k236-video-3.md) | written | `bceb60fa` (TheKernel `96ce722`) |
| 1494 | [m8-small-1 (M8, K238, K231, K271, K127): HE-AAC, subpixel text, a pane's keyboard and links through a crash, sticky keys' latches and mouse keys' speed](1494-m8-small-1.md) | written | `79687fe0` (TheKernel `96ce722`) |
| 1495 | [The TPM's CRB interface: Intel's PTT and QEMU's tpm-crb, beside the FIFO (tpm-crb-1)](1495-tpm-crb-1.md) | written | `2664fd57` (TheKernel `96ce722`) |
| 1496 | [k218-wifi-3 (M7, K218): scanning while connected, roaming within a network, beacon protection and BIP's 256-bit and GMAC ciphers, counters per connection, a failed hand join back to the network it left](1496-k218-wifi-3.md) | written | `045417f8` (TheKernel `96ce722`) |
| 1497 | [K264, pipe-capacity-1: a pipe holds 64 KiB, as Linux's - stream channels, small writes joined in the kernel](1497-pipe-capacity-1.md) | written | `4ca2745d` (TheKernel `96ce722`) |
| 1498 | [checkboot-leftovers-1: check-boot's leak check takes each known difference away on its own](1498-checkboot-leftovers-1.md) | written | `1f843fe1` (TheKernel `96ce722`) |
| 1499 | [The thread self-test's churn stop: sub-microsecond turns counted, a host stop charged a slice at most (sched-fair-1)](1499-sched-fair-1.md) | written | `ed3c8d3c` (TheKernel `96ce722`) |
| 1500 | [J102: an update's kernel measured before the switch, the A/B fallback and the TPM's copies kept in step (j102-kernel-1)](1500-j102-kernel-1.md) | written | `e9b48774` (TheKernel `96ce722`) |
| 1501 | [trylock-fix-1: a failed Mutex::try_lock set its holder's lock free - the cause of pipe-pickle-1's corrupt pickle](1501-trylock-fix-1.md) | written | `281cc78d` (TheKernel `96ce722`) |
| 1502 | [The network service's shard threads made to pay, and K264's two network items (K203 steps 4-5, k203-threads-2)](1502-k203-threads-2.md) | written | `3718ae14` (TheKernel `96ce722`) |
| 1503 | [K264, unix-named-1: named AF_UNIX sockets - bind, listen, connect and accept on a path, the file service the meeting place and never the carrier](1503-unix-named-1.md) | written | `4fbd67fc` (TheKernel `96ce722`) |
| 1504 | [K264, pipe-pickle-1: test_manager's corrupt 1 MB pickle - a failed Mutex::try_lock freed its holder's lock (trylock-fix-1, merged in); eight review findings in k203-threads-2 fixed](1504-pipe-pickle-1.md) | written | `079f16bd` (TheKernel `96ce722`) |
| 1505 | [K264, unix-named-2: named AF_UNIX sockets after review - a client's share of the ports, a refused send that keeps the listener, a port tied to its node, one name per socket, nobody's credentials](1505-unix-named-2.md) | written | `3585c25b` (TheKernel `96ce722`) |
| 1506 | [k275-chooser-1 (K275): the file chooser for C - libc's taaj/window.h and libtaajui 1.2 - and libtaajui.so.1](1506-k275-chooser-1.md) | written | `d88402c3` (TheKernel `96ce722`) |
| 1507 | [J79 and K212: a file's shared mappings, the file itself; big files and mmap's room (j79-shared-1)](1507-j79-shared-1.md) | written | `79cd0e48` (TheKernel `96ce722`) |
| 1508 | [gdb on AArch64, virtio-mmio cards, the RTL8168 and the I219 over the network (k225-rest-1: K225)](1508-k225-rest-1.md) | written | `64bcb7a3` (TheKernel `96ce722`) |
| 1509 | [K225's review fixed: the gdb stubs' memory, steps and breakpoints, a failed card given back, RISC-V's dma-noncoherent, no stub under Secure Boot, gdb's authenticated session (k225-rest-2: K225)](1509-k225-rest-2.md) | written | `d609c3da` (TheKernel `96ce722`) |
| 1510 | [keyd-lock-1 (K125, K245's ring): the user's key ring locks with the screen, and opens with the lock's password](1510-keyd-lock-1.md) | written | `965de522` (TheKernel `96ce722`) |
| 1511 | [k45-tty-1: the terminal's special characters honoured, and posix_spawn into a sibling's process group](1511-k45-tty-1.md) | written | `74c40117` (TheKernel `96ce722`) |
| 1512 | [k261-macros-2 (K261): build-code - the manifest right that lets rustc load a proc-macro - and a dynamic rustc](1512-k261-macros-2.md) | written | `4a80c47c` (TheKernel `96ce722`) |
| 1513 | [k261-cargo-1 (K261): cargo carries build-code, and hands it to rustc alone](1513-k261-cargo-1.md) | written | `d0e2c8bf` (TheKernel `96ce722`) |
| 1514 | [k261-cargo-2 (K261): build-code passed to nothing a holder starts, and handed by init alone - two reviews' security fixes for k261-cargo-1](1514-k261-cargo-2.md) | written | `8ee901d2` (TheKernel `96ce722`) |
| 1515 | [k76-devmgr-2: a place per USB controller and card, made from the device table; four controllers; device-tree rows](1515-k76-devmgr-2.md) | written | `07b0b871` (TheKernel `96ce722`) |
| 1516 | [K220's GPIO interrupt and AMD's I2C controllers (the host side), and K245's administrator's session and resume on the log-in screen (k220-k245-1)](1516-k220-k245-1.md) | written | `bcf09044` (TheKernel `96ce722`) |
| 1517 | [platform-dev-1: platform devices from the kernel (abi::device::PLATFORM, 20): device-tree nodes, and the controllers only ACPI describes; the gpio driver; the review's bugs of k76-devmgr-2 and k220-k245-1](1517-platform-dev-1.md) | written | `1bf3faf2` (TheKernel `96ce722`) |
| 1518 | [The IOMMU's rest: the virtio console behind every unit, VT-d's DMA_MAP from 25 to 3 µs, and k221-rest-1's review (k221-rest-2)](1518-k221-rest-2.md) | written | `952d5583` (TheKernel `96ce722`) |
| 1519 | [k230-llvmpipe-1 (K230): llvmpipe on TheTaaJ - LLVM's JIT built for TheTaaJ behind the jit handle, Mesa's llvmpipe the GL driver of programs that ask for it (softpipe for the others), lavapipe static with vkspin; glslang a pinned host tool](1519-k230-llvmpipe-1.md) | written | `2cce792b` (TheKernel `96ce722`) |
| 1520 | [The timer self-tests judged by the counter, whatever the host stops (tick-window-1)](1520-tick-window-1.md) | written | `3f372c3c` (TheKernel `96ce722`) |
| 1521 | [reply-match-1: a port's key handed to one waiter only - two of a pool's threads were handed one client's key at once](1521-reply-match-1.md) | written | `7a16d532` (TheKernel `96ce722`) |
| 1522 | [The timer self-tests' fixes from review, and a port key given back (tick-window-2)](1522-tick-window-2.md) | written | `b27d9c43` (TheKernel `96ce722`) |
| 1523 | [k251-rings-1 (K251 steps 3-4): rings for files - many requests to the file service for one wake-up, and no system call while both sides are busy](1523-k251-rings-1.md) | written | `4e160134` (TheKernel `96ce722`) |
| 1524 | [k286-2 (K286): a service's heap finds its names - every service not marked `swap no` may have its heap swapped](1524-k286-2.md) | written | `85e872d9` (TheKernel `96ce722`) |
| 1525 | [`keyring tpm forget` says whether the TPM's counter moved (tpm-forget-2)](1525-tpm-forget-2.md) | written | `e8f6c0bb` (TheKernel `96ce722`) |
| 1526 | [ECDSA P-256 keys in keyd (ecdsa-keyd-1)](1526-ecdsa-keyd-1.md) | written | `ed7e703d` (TheKernel `96ce722`) |
| 1527 | [office-wg-1 (K236, the office part): WordGrinder, a word processor in the terminal](1527-office-wg-1.md) | written | `dd8f2eb9` (TheKernel `96ce722`) |
| 1528 | [qt-1 (K275): Qt 6.8 on TheTaaJ - static qtbase, a native platform plugin, Qt Widgets in a window](1528-qt-1.md) | written | `3a9cdcd3` (TheKernel `96ce722`) |
| 1529 | [audio-rest-1 (K236, K239, K240): vplay's clock from the card's own count (POSITION); a USB headset's echo taken out; HDMI and DisplayPort sound](1529-audio-rest-1.md) | written | `f349f5ea` (TheKernel `96ce722`) |
| 1530 | [coverage-floors-2: pkg's and devices' host tests cover the stack's new code, and three display bugs they found are fixed - pkg 98.8% to 100.0% (floor 99), devices 96.6% to 100.0% (floor 100)](1530-coverage-floors-2.md) | written | `d65e0a6e` (TheKernel `96ce722`) |
| 1531 | [Windows' memory as the GPU's textures, and translucent windows blended on the GPU (k229-blend-2, K229 parts 4-5)](1531-k229-blend-2.md) | written | `f033f6bb` (TheKernel `96ce722`) |
| 1532 | [fs-cache-2: the free map read once at mount, the restore's copies only where they must be, and fs's caches given back for hibernation](1532-fs-cache-2.md) | written | `f34643d9` (TheKernel `96ce722`) |
| 1533 | [intel-followup-1: the review's three follow-ups on coverage-floors-2's display code - a failed enable lets go the PLL it chose, Ice Lake's DDI A on the eDP transcoder, the WRPLL's limits strict as i915's](1533-intel-followup-1.md) | written | `19961645` (TheKernel `96ce722`) |
| 1534 | [blend-unbind-1: the display's Unbind done once the batch it came in is shown, so a window's last frame is not drawn with its piece missing](1534-blend-unbind-1.md) | written | `9e85326c` (TheKernel `96ce722`) |
| 1535 | [hibernate-sim-1: the restore's copy plan host-tested on random layouts, and its aside copies made only once nothing else runs](1535-hibernate-sim-1.md) | written | `81483c9c` (TheKernel `96ce722`) |
| 1536 | [office-docread-1 (K236, the office part): docread, our own .odt and .docx reader on expat and minizip](1536-office-docread-1.md) | written | `be19825b` (TheKernel `96ce722`) |
| 1537 | [followups-1: DropCache's MAP copies on one path for a channel and a ring, PCI BARs refused over any RAM, XSAVEC's block never short; hibernate-test agrees with 42d13e65c](1537-followups-1.md) | written | `cbec8bb6` (TheKernel `96ce722`) |
| 1538 | [usb-hotplug-fix-1: usb64-test on stack-night-2 - the registry's table full (a hot-plugged stick lost its `usb.disk.look`), and vconsole stopped before logd at power off (the last log lines lost)](1538-usb-hotplug-fix-1.md) | written | `43de47c5` (TheKernel `96ce722`) |
| 1539 | [logd-stop-2: a switch-off's last lines kept - logd writes all it holds when stopped, whole lines a request and bounded in time; the stop order checked on the real files](1539-logd-stop-2.md) | written | `c1e055a2` (TheKernel `96ce722`) |
| 1540 | [bugfix-3-1: the three follow-ups looked at again - XSAVE's block never smaller than any save writes, the RAM list never cut short, DropCache through a ring tested at boot](1540-bugfix-3-1.md) | written | `ed7cd33a` (TheKernel `96ce722`) |
| 1541 | [Small kernel leftovers: a stop inside a system call, XSAVES, the dump's thread list, AArch64's move test (small-kernel-1: K262, K254, K223, K79)](1541-small-kernel-1.md) | written | `faab0857` (TheKernel `96ce722`) |
| 1542 | [J22, J90 and K216's run disks: what was done already, proved, and the small rest (small-tools-1)](1542-small-tools-1.md) | written | `70ba712f` (TheKernel `96ce722`) |
| 1543 | [small-power-1 (K247, K281, K279): the leftovers - time at each speed and D-state, fs's copies, the chooser's extension rules](1543-small-power-1.md) | written | `493b041f` (TheKernel `96ce722`) |
| 1544 | [small-display-1 (K231, K232, K285, K127): what was left of four desktop items - the pinch, a touchscreen on its own monitor, each keyboard driver's keys kept apart, a key held across kbd's restart booted](1544-small-display-1.md) | written | `1ff64471` (TheKernel `96ce722`) |
| 1545 | [small-audio-1 (K239, K237, K238): usbaudio's and vsound's leads, the real-time priority measured on a loaded machine, a volume per user, HE-AAC in films](1545-small-audio-1.md) | written | `8227083a` (TheKernel `96ce722`) |
| 1546 | [small-term-1 (M8, K270, K271, K272, K274): the other panes' histories through a crash, full case folding and marks in the search, styled clusters](1546-small-term-1.md) | written | `f367cb73` (TheKernel `96ce722`) |
| 1547 | [big-disks-hib-1: the test scripts' own disks signed (K106), and hibernate's image sealed through crypto::Chosen (K180's hibernate.rs part)](1547-big-disks-hib-1.md) | written | `6ca91d7a` (TheKernel `96ce722`) |
| 1548 | [big-usb-fault-1: a disk cache that loses writes in faults64 (K214), and USB 2.0's EHCI controller under the device manager (K76)](1548-big-usb-fault-1.md) | written | `94aa943b` (TheKernel `96ce722`) |
| 1549 | [big-pm-1 (K83, K246): idle devices powered off while running, and the network card's own power saving](1549-big-pm-1.md) | written | `e58afdb7` (TheKernel `96ce722`) |
| 1550 | [K203's last step, big-net-pool-1: the shard hash was most of a segment's cost with more than one shard thread - SipHash in BLAKE2s's place; the gate run again, one shard thread stays the default](1550-big-net-pool-1.md) | written | `61b1d0e0` (TheKernel `96ce722`) |
| 1551 | [k218-eap-1 (M7, K218): Enterprise Wi-Fi with EAP-TLS - TLS client certificates and the exporter, the station's EAP peer, AKM 1 and 5, a simulated EAP-TLS server, client keys signing in keyd](1551-k218-eap-1.md) | written | `b1e5ae48` (TheKernel `96ce722`) |
| 1552 | [k218-eap-2 (M7, K218): k218-eap-1 on today's base - keyd signs a TLS 1.3 client CertificateVerify alone, P-256 client keys, the EAP fragments and failure reasons](1552-k218-eap-2.md) | written | `c059e702` (TheKernel `96ce722`) |
| 1553 | [k218-auth-1 (M7, K218): PEAP and EAP-TTLS with passwords, MSCHAPv2 as legacy crypto, 802.11r fast BSS transition (FT-PSK and FT-802.1X over the air), the simulated RADIUS-like server and a second access point of one mobility domain](1553-k218-auth-1.md) | written | `d48a491a` (TheKernel `96ce722`) |
| 1554 | [SSH with ECDSA P-256 keys, host and user, from keyd (ssh-ecdsa-1)](1554-ssh-ecdsa-1.md) | written | `a0294856` (TheKernel `96ce722`) |
| 1555 | [k261-rest-1 (K261): proc-macros on AArch64, and git over HTTPS - git's own helper checked and told http.sslCAInfo, cargo's git dependencies through curl](1555-k261-rest-1.md) | written | `74db687c` (TheKernel `96ce722`) |
| 1556 | [clean-pager-1: a clean paged object is a right - only the file services make one, and imaged never waits on an asker's pager](1556-clean-pager-1.md) | written | `60ca60e8` (TheKernel `96ce722`) |
| 1557 | [k157-cpu-power-1 (K157): the CPU's power policy in user space, the kernel's narrow right, idle states from CPUID leaf 5](1557-k157-cpu-power-1.md) | written | `43e60fa5` (TheKernel `96ce722`) |
| 1558 | [k243-sensors-1 (M7, K243): ACPI fans by `_FPS`'s trip points and `_FIF`'s notification, fans in `sysinfo`, and an SCMI sensor client for ARM](1558-k243-sensors-1.md) | written | `a547f8bb` (TheKernel `96ce722`) |
| 1559 | [taajfs-fallback-1: a mount, and fsck, take the older superblock slot when the newer one's root or free map does not read - said loudly, never silently](1559-taajfs-fallback-1.md) | written | `f0846d6e` (TheKernel `96ce722`) |
| 1560 | [J102: a system update's kernel and its packages, one pair - marked good together once the start is healthy, gone back from together (j102-pkg-1)](1560-j102-pkg-1.md) | written | `0799f7c2` (TheKernel `96ce722`) |
| 1561 | [k275-theme-1 (K275): the theme stable - named roles under the toolkit's lock, and the theme for C programs in libtaajui 1.3](1561-k275-theme-1.md) | written | `3effc12b` (TheKernel `96ce722`) |
| 1562 | [cmake-hang-1: the dump names every wait, and a signal handler's write() no longer allocates - cmake's hang after its last ninja](1562-cmake-hang-1.md) | written | `a00a204e` (TheKernel `96ce722`) |
| 1563 | [k233-popup-1 (K233, step 1): menus, tool tips and dialogs in the window protocol](1563-k233-popup-1.md) | written | `ea0ebee1` (TheKernel `96ce722`) |
| 1564 | [qt-popup-2 (K233, step 2): Qt's menus, combo box lists, tool tips and dialogs as the display's popups](1564-qt-popup-2.md) | written | `7b41e16d` (TheKernel `96ce722`) |
| 1565 | [round2-fixes-1: five causes of stack-night-2's full test64 fixed - debug64 (D), pages64 (K), rustc64 (N), the coverage floors (O), ab64 (Q)](1565-round2-fixes-1.md) | written | `aa2a4a37` (TheKernel `96ce722`) |
| 1566 | [hold-rekeep-1 (K146, k251-rings-1): a rename or remove keeps again only the open nodes it moved; a keep or forget init's queue has no room for waits and is sent again, never dropped](1566-hold-rekeep-1.md) | written | `633e603e` (TheKernel `96ce722`) |
| 1567 | [init-watchdog-1: init's watchdog under memory pressure - memory counts as short until it has been calm for a while, a stop by init is no death of the request in hand; services' NAMES_AT heaps not swapped until reclaim knows recency; reclaim's list behind an IrqLock (K287, K148, K286)](1567-init-watchdog-1.md) | written | `65a3b350` (TheKernel `96ce722`) |
| 1568 | [K228's rest, k228-rest-1: a shard thread per queue pair, RSS, steps 2 and 6, and K203's four shards made to pass tcp64](1568-k228-rest-1.md) | written | `d4cf85f3` (TheKernel `96ce722`) |
| 1569 | [K252's rest: FSGSBASE built, the choice's reads of other queues measured, PCIDs found built - `pcid=off` added, the rest left for real hardware - and a stress test for them](1569-k252-rest-1.md) | written | `6d8c2f79` (TheKernel `96ce722`) |
| 1570 | [j115-rest-1 (J115): what was left of J115 - a lookup asked again answered by the client, the disk's waits and fs's OPEN measured](1570-j115-rest-1.md) | written | `4960d745` (TheKernel `96ce722`) |
| 1571 | [signal-safe-1: no signal handler waits for a lock its own thread holds - the heap, malloc, waitpid's lists, the timers - and read and write fit a 4 KiB signal stack](1571-signal-safe-1.md) | written | `0fa27abb` (TheKernel `96ce722`) |
| 1572 | [loader-safe-1: imaged copies what it is handed by MEMORY_READ with a deadline - a disk that stopped answering, or a page its file service cannot read, is an error of one start, never imaged's wait or end](1572-loader-safe-1.md) | written | `de43dbe2` (TheKernel `96ce722`) |
| 1573 | [ui-polish-1: a desktop that looks like one - the whole screen, a wallpaper, icons, a start menu, cleaner frames](1573-ui-polish-1.md) | written | `367420c7` (TheKernel `96ce722`) |
| 1574 | [round3-fixes-1: four of stack-night-3's failures - AArch64's clib alarm (S), the coverage floors (V), netdebug64's cut log (E3) - and rustc's libunwind.a looked at (N)](1574-round3-fixes-1.md) | written | `275d5de7` (TheKernel `96ce722`) |
| 1575 | [bench-1: TheTaaJ against Linux on one QEMU machine - boots, files, program starts, the network, memory, switching, system calls](1575-bench-1.md) | written | `25025533` (TheKernel `96ce722`) |
| 1576 | [ui-font-setting-1: the windows' font chosen in Settings (K272 decided)](1576-ui-font-setting-1.md) | written | `c472c841` (TheKernel `96ce722`) |
| 1577 | [changes-cover-1: fileserver's host tests cover `changes.rs` - `make coverage` passes fileserver's floor of 88% again (90.4%)](1577-changes-cover-1.md) | written | `3b429a8a` (TheKernel `96ce722`) |
| 1578 | [lend-stall-1: K65's first lent call took 30 s on a busy host - the server had not got to its first wait](1578-lend-stall-1.md) | written | `7286c20f` (TheKernel `96ce722`) |
| 1579 | [keeper-leak-1 (L5 of stack-night-4): a KEEP or FORGET that finds a queue full waits, in order, and is never dropped - at init's forward to keeper, and at a service's forget](1579-keeper-leak-1.md) | written | `d85f20b0` (TheKernel `96ce722`) |
| 1580 | [power-watch-1: the display watches power - the panel's battery, and the lock before every sleep](1580-power-watch-1.md) | written | `825e87a1` (TheKernel `96ce722`) |
| 1581 | [desktop-basics-1: switching off from the menu, the desk's own menu, a picture as the wallpaper, samples to open](1581-desktop-basics-1.md) | written | `68d3fe47` (TheKernel `96ce722`) |
| 1582 | [reclaim-recency-1: reclaim keeps a page that was used since its clock's hand last came by - one hand round all paged objects, the accessed bits read and cleared in every mapping, one shootdown per process and turn of the hand; a few looks per page wanted; swapd answers page-ins before it writes; recency only where the hardware sets the bit; NAMES_AT_HEAPS still off](1582-reclaim-recency-1.md) | written | `b131446f` (TheKernel `96ce722`) |
| 1583 | [swap-margin-1 (E5, K208): swapd keeps its pages in memory it took at its start, so a file service restart no longer costs the program that swaps](1583-swap-margin-1.md) | written | `223f9b9d` (TheKernel `dfa23ac`) |
| 1584 | [write-batch-1: faster file writes - plain writes held for 50 ms and committed together](1584-write-batch-1.md) | written | `24268179` (TheKernel `dfa23ac`) |
| 1585 | [net-fast-1: TCP over virtio-net and the e1000 - batched doorbells and tails, the event index, a faster checksum, joined segments, one copy fewer each way](1585-net-fast-1.md) | written | `6fc60fce` (TheKernel `dfa23ac`) |
| 1586 | [net-fast-2: TCP on a tap - the card's checksum trusted, rings that grow for a busy connection, larger frame rings for the network service](1586-net-fast-2.md) | written | `ef3fe7d4` (TheKernel `dfa23ac`) |
| 1587 | [fs-pages-1: a profiler for a file request, and what it found](1587-fs-pages-1.md) | written | `6168fb91` (TheKernel `dfa23ac`) |
| 1588 | [fs-pages-2: reads with no message while a file is as it was opened](1588-fs-pages-2.md) | written | `2c9d8d84` (TheKernel `dfa23ac`) |
| 1589 | [spawn-fast-1: getpid, the clock and program starts made fast - a kept pid, a time page, one look on the way back, checked images kept by digest](1589-spawn-fast-1.md) | written | `5a5bf845` (TheKernel `dfa23ac`) |
| 1590 | [ipc-direct-1: pipes, ports and yields - a woken reader or server kept on its waker's CPU, a yield with nothing else to run returned at once](1590-ipc-direct-1.md) | written | `f9134797` (TheKernel `dfa23ac`) |
| 1591 | [batch1-watch-fix: a watch hears "events lost" once for an overflow, not once per burst; libc's truncate cuts in place and never loses a file's bytes on a full disk; watch64's quiet-watch check waits for the service's let-go](1591-batch1-watch-fix.md) | written | `84b78030` (TheKernel `dfa23ac`) |
| 1592 | [batch1-hib-fix (K245, K208): hibernate's heap out of swap, and the image resumed before removed before a new one, so hibernate64-uefi-test passes on stack-batch-1](1592-batch1-hib-fix.md) | written | `2b9defca` (TheKernel `dfa23ac`) |

## How to run what the entries describe

```
make run64        # boot in QEMU (BIOS), with a persistent disk: build/taaj-disk.img
make run64-uefi   # the same, booted by UEFI firmware
make test64       # every automated test: host unit tests, BIOS and UEFI boots, fault boots
```

`make run64` opens a QEMU window to type in; the kernel's log appears in the terminal it was started from.
