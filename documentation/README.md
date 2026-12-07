# TheTaaJ, explained

This folder is a book about TheTaaJ: everything built so far, explained from first principles. Each chapter takes one part of the system and, for every topic in it, says:

- **The idea**: the concept itself, as it is in any operating system, with its vocabulary defined.
- **An analogy**: an everyday picture of it, and where the picture stops being true.
- **How TheTaaJ does it**: the design, with code quoted from the source, each quote headed by its file and lines (`kernel/kernel64/src/sched.rs:1774-1783`), so you can open the real thing beside it.
- **Why this way**: the decisions, what was chosen and what was rejected and why, taken from the journal.
- **See it work**: commands that really exist (`make` targets, what to type at TheTaaJ's shell, host tests) and what they print.
- **Read more**: the journal entries the topic came from.

Every chapter ends with a summary and a glossary; [GLOSSARY.md](GLOSSARY.md) gathers all of them in one list.

The journal (`docs/journal/`) is the history: what was done, in order, with its bugs. This book is the map: how the system works today, by subject. Where the two differ, the book describes the code as it is and says what changed.

## The chapters

| # | Chapter | What it covers |
|---|---|---|
| 01 | [Overview](01-overview.md) | What TheTaaJ is and why: a microkernel with capabilities, services behind channels, POSIX on a native API, the ten goals, the repositories, the eras, and one request followed from the key to the screen |
| 02 | [Booting](02-booting.md) | BIOS and UEFI, our own loaders and ISO writer, the handoff to the kernel, kernels of any size placed anywhere, the boot menu, the installer, A/B kernels, Secure Boot and measured boot |
| 03 | [The x86_64 CPU](03-x86_64-cpu.md) | Rings, GDT, TSS, IDT, exceptions, interrupts (APIC, I/O APIC, MSI), ACPI, timers and clocks, starting the other CPUs, per-CPU data, x2APIC, SMEP/SMAP, speculation, XSAVE |
| 04 | [Memory](04-memory.md) | Frames, the buddy allocator, page tables, the kernel heap, memory objects, sharing, copy-on-write, the zero page, TLBs, ASLR, running out of memory, the pager, swap, the page cache |
| 05 | [Threads and scheduling](05-threads-and-scheduling.md) | The context switch, preemption, wait queues, run queues per CPU, priorities, affinity, timers, futexes, fair shares, scheduling contexts, priority lending, the benchmark |
| 06 | [Processes and system calls](06-processes-and-system-calls.md) | Ring 3, `syscall` and `svc`, the ABI crate, ELF loading, what a program is given, kill, `posix_spawn` and `waitpid`, keeper and init |
| 07 | [IPC and capabilities](07-ipc-and-capabilities.md) | Handles and rights, channels, calls, ports, 16 KiB messages, shared memory, the registry, namespaces, the IPC benchmark, the interface description language |
| 08 | [Services and supervision](08-services-and-supervision.md) | init as a supervisor, the watchdog, service files, shutdown in order, manifests, keeper, state that outlives a service, settings and the audit log |
| 09 | [Drivers and devices](09-drivers-and-devices.md) | Drivers in user space, PCI, MSI-X, DMA, bus mastering, the IOMMU, virtio, SATA, NVMe, e1000, USB, HD Audio, the GPU, power |
| 10 | [Storage and file systems](10-storage-and-file-systems.md) | Blocks and caches, the file service, TaajFS (copy-on-write, its versions), directories, namespaces, `/tmp`, `/dev`, `/proc`, GPT, FAT, watches, `fscheck` |
| 11 | [The shell, the terminal and the tools](11-shell-terminal-and-tools.md) | The console, quoting, redirection, pipes, jobs, `sh`, the terminal and its line discipline, termios, the pager, grep to awk |
| 12 | [The C library](12-the-c-library.md) | From `_start` to `main`, malloc, printf, descriptors and streams, spawn, poll, math to the last bit, locales, regex, time zones, libc-test |
| 13 | [Toolchains and self-hosting](13-toolchains-and-self-hosting.md) | tcc building itself, make, libc++, LLVM, clang and lld, zlib, NASM, Rust's std, unwinding, rustc on TheTaaJ byte for byte |
| 14 | [Networking](14-networking.md) | Ethernet to TCP in a crate with no machine in it, httpd, sockets from C, DHCP, DNS, routing, TCP's options, shared rings, IPv6, TLS 1.3 |
| 15 | [Graphics, desktop and input](15-graphics-desktop-and-input.md) | Framebuffers, the window server and manager, the panel, keyboards and pointers, the clipboard, contrast and the magnifier, the toolkit, the editor, text in every language |
| 16 | [Security](16-security.md) | The threat model, capabilities, CPU protections, ASLR, the stack protector, unsafe-check, fuzzing, our crypto and the audited libraries beside it, the keyring, signed packages, the audit log |
| 17 | [AArch64 and portability](17-aarch64-and-portability.md) | Exception levels, the device tree, one page-table code for two formats, the GIC and timer, PSCI, the port contract, byte order, tier 1 on both CPUs |
| 18 | [Observability and debugging](18-observability-and-debugging.md) | Panics that say where, crash records, the system log, top, tracing, the profiler, the debugger, the gdb stub, ps and `/proc` |
| 19 | [Testing and workflow](19-testing-and-workflow.md) | Host tests, boot tests that type into QEMU, `make test64`, the race hunt, Miri, coverage, fuzzing, night tests, the merge script, the journal, lanes and machines |

## How to read it

- **From the start**, if the whole system is new: 01, then 02 to 06 (the machine, memory, threads, programs), then 07 and 08 (how the pieces talk), then whatever interests you.
- **By question**, if you want one thing: each chapter's first paragraph says what to read before it.
- **With the code open**: the quotes are exact copies of the source at the time of writing, and each names its file and lines. If the code has moved on since, the file and the name of the function will still find it.

## Trying it

All of this runs on the development machine (Linux or WSL2, with QEMU and the toolchains `tools/setup-wsl.sh` installs):

| Command | What it does |
|---|---|
| `make run64` | Builds everything and boots TheTaaJ (x86_64) in QEMU, with a disk; the kernel's log is in the terminal |
| `make run64-uefi` | The same, booted by UEFI firmware |
| `make run-aarch64` | TheTaaJ on a 64-bit ARM machine (emulated, slower) |
| `make test64` | The whole test suite: every boot test on both CPUs (one to two hours on TheJat-WSL's laptop, more the first time, when it builds LLVM and rustc; see chapter 19) |
| `cd taajfs && cargo test` | One crate's host tests (each crate in the repository has its own) |

[`docs/using-taaj.md`](../docs/using-taaj.md) is the guide for using TheTaaJ once it is running: the keys, the shell, the programs.

## Conventions

- File references are relative to the repository's root. Kernel files are in the `kernel/` submodule (TheKernel), loader files in `bootloader/` (TheBootloader).
- `// ...` (or `# ...`, `; ...`) inside a quote marks lines left out. Nothing else in a quote is changed.
- "Entry 270" means `docs/journal/270-*.md`. Work items (K90, J21) are listed in `docs/items/`.
- Numbers (times, sizes, test counts) come from the journal entry that measured them, and say so; they change as the system does.
