# The port contract

What a CPU architecture must give TheTaaJ, written down (K160, Era 28): what `kernel/kernel64/src/arch/<cpu>/` provides to the rest of the kernel and what it may call back, what lives outside `arch/` per CPU today, what libc and the programs need per CPU, and a checklist for a new architecture. It describes the two ports there are - x86_64 (the PC) and AArch64 (QEMU's `virt`, the Raspberry Pi) - as they are on 2026-11-28. The rest of Era 28 (K161-K173) is measured against it: an item that changes the contract changes this file.

The rule, from `arch/mod.rs`: **the rest of the kernel calls only what `arch/mod.rs` re-exports**, never an arch module directly. Where that is not yet so, the section "Per CPU outside `arch/`" lists it.

## 1. What `arch/` provides

Each item below is re-exported by `arch/mod.rs` for both CPUs unless it says otherwise. Signatures are as they are now.

### Starting

| Item | What it must do |
|---|---|
| The entry (`entry.rs`, assembly) | Take the CPU from the loader, set a stack, zero `.bss` if the loader did not, and call `kernel_main` in `main.rs` with what the loader gave. x86_64: TheBootloader jumps in long mode with the TaajBootInfo in `rdi`, paging on. AArch64: any loader that boots a Linux-style `Image` (QEMU `-kernel`, U-Boot, the Pi's firmware), the MMU off and the device tree in `x0`; the entry drops to EL1, builds tables for where the image was loaded, turns the MMU on and jumps high. |
| `init_cpu()` | This CPU's own tables and modes: x86_64 the GDT and TSS, the per-CPU block, the IDT, the `syscall` registers, the FPU; AArch64 the vector table, PAN. Called on every CPU. |
| `init_early_console(..)` | A console before memory is set up: x86_64 COM1; AArch64 the PL011 the device tree names (`Option<devicetree::Serial>`), returning whether there was one. |
| `console_write(&str)`, `console_write_bytes(&[u8])` | Bytes to that console, polled, callable from anywhere - a panic included. |

### Interrupts and time

| Item | What it must do |
|---|---|
| `disable_interrupts() -> bool`, `restore_interrupts(bool)`, `enable_interrupts()` | Mask this CPU's interrupts and say whether they were on; put them back. The kernel's locks (`IrqLock`) are built on these. |
| `halt_masked()`, `halt_forever() -> !` | Sleep until an interrupt with interrupts masked, for the idle loop (`sti; hlt`, `wfi`): one already pending ends it; stop for good. (`wait_for_interrupt()`, unmasking first, was removed in tick-window-2: its one caller, the timer self-test, now spins with a bound.) |
| `interrupt_controller() -> &dyn InterruptController`, `timer() -> &dyn Timer` | The CPU's interrupt controller and timer, behind the two traits of `arch/irq.rs` (K165). A new controller (a PLIC, AIA, XIVE) or a new timer is one file that implements one: x86_64's are in `x86_64/controller.rs` (the local APIC; the TSC and the APIC's timer), AArch64's in `aarch64/controller.rs` (the GIC; the generic timer). The controller gives a device's line by its wired number (`wired`, the GIC's shared interrupts) or by message (`message`, MSI and MSI-X), lets a wired line through again when its driver waits (`rearm`: the GIC switches it off when it fires), and interrupts other CPUs (`send`: to reschedule, to flush the TLB). |
| `clock() -> u64`, `clock_hz() -> u64` | The timer's counter, which only grows and is the same on every CPU, and its rate (x86_64 the TSC; AArch64 the generic timer's `CNTVCT_EL0`). Everything timed in the kernel is in its ticks. Free functions beside `timer()`, as they are called often. |
| `timer_wake_by(at)` | A one-shot interrupt on this CPU no later than clock `at` (the timer's `wake_by`: x86_64 the local APIC's timer; AArch64 `CNTV_CVAL_EL0`). The scheduler's tick and sleeps are built on it. |
| The interrupt entry (`idt.rs`; `vectors.rs`) | Save the registers, and call back into the kernel (section 2): `interrupts::timer_tick` for the timer, `interrupts::source_fired` for a device, `tlb::answer` and `interrupts::poked` for another CPU's request, the fault handlers for an exception. |
| AArch64 only: `init_interrupts(&Machine)`, `device_interrupts()`, `selftest_interrupts()` | The GIC found from the device tree and set up; how many device interrupts were passed on; its self-test. x86_64 sets its controller up inside `platform`. |

### Memory

| Item | What it must do |
|---|---|
| `mmu::kernel_physical(virt)`, `mmu::early_reach()` | Where the kernel's image is in physical memory; what the loader's tables already map. |
| `mmu::supports_no_execute()` | Whether pages can be marked not executable. |
| `mmu::install_kernel_tables(root, no_execute)`, `mmu::activate(root)` | Switch to the kernel's own tables (`activate` with the kernel's root, tag 0). |
| `mmu::activate_space(root, tag, forget, user_root)`, `mmu::tags_on()`, `mmu::forget_tag(tag)` | Load a process's tables with its TLB tag (K71: x86_64 a PCID, AArch64 an ASID), forgetting the tag's entries first if `forget`; whether the CPU has tags; a tag given back (AArch64 `tlbi aside1is`; x86_64 nothing - `spaces.rs` records which space each CPU last ran under each tag). `user_root`: the process's table for user mode (K94), x86_64 only. |
| `mmu::add_user_root(tables)` | A new process's table for user mode, when the kernel keeps its tables from programs (K94, x86_64 `split.rs`): its address, or 0 (AArch64 always). |
| `spec::entering(cpu, root)`, `spec::dropping()`, `spec::DROPPED` | Speculation (K110): a CPU is about to run a process - drop another program's branch guesses (x86_64 IBPB, AArch64 the firmware's ARCH_WORKAROUND_1), where the CPU needs and has it. x86_64 `spec::init_cpu(boot)`, AArch64 `spec::init(firmware_call)` set them up and report. |
| `mmu::map_early_devices(..)`, `mmu::commit_mappings()` | Map again, in the kernel's own tables, the devices mapped before they existed (AArch64's `map_early_device`; x86_64 has none); make new mappings visible (AArch64 `dsb ishst`, `isb`; x86_64 nothing). |
| `mmu::flush(address)` | Forget one page's translation on this CPU (`invlpg`, which with separate tables also marks the user-mode tag stale, K94; `tlbi vaae1is`). |
| `mmu::code_written(start, length)` | Code was written as data: make the instruction cache see it (AArch64 cache maintenance; x86_64 nothing - its caches are coherent). The only cache maintenance the contract has today; device DMA without coherence is K164. |
| Protections | x86_64 `mmu::enable_user_protection()` (SMEP, SMAP), `mmu::smap_on()`, `mmu::enable_protection(nx)`; AArch64 `mmu::enable_pan()`, `mmu::pan_on()` (entry 174, K84). |
| The page-table format | Not in `arch/`: `kernel64::paging::Format` (`X86_64`, `AArch64`) has every format's bits, so it is tested on the host; `Format::NATIVE` picks one. Every tree's shape is a parameter (K162): four levels of 512 on both, five on a PC with LA57 (`X86_64La57`, switched on at boot by `Format::use_five_levels`), and RISC-V's Sv39, Sv48 and Sv57 for the host tests. The page size is asked at run time (K161); AArch64 also builds with 16 and 64 KiB pages (K205). |
| TLB shootdown | `kernel64::tlb` (outside `arch/`): `shootdown(process, pages)`. x86_64 moves the process's generation (K71), sends an interrupt to the other CPUs running it (`smp::send_tlb_flush`) and they forget the pages, one by one up to 32, else all of the process's (`tlb::answer`); on AArch64 the `is` ("inner shareable") TLB instructions reach every CPU already, so it is nothing. |

### Threads and programs

| Item | What it must do |
|---|---|
| `context::switch(save, load)` | Save this thread's callee-saved registers and stack pointer at `save`, load another's from `load`. |
| `context::initial_stack(top) -> u64` | A new thread's stack, laid out so that the first `switch` into it starts `threads::thread_entry`. |
| `context::enable_fpu()` | Floating-point and vector registers usable, and saved with each thread. |
| `context::save_thread_pointer()`, `context::load_thread_pointer(v)` | A program thread's TLS pointer (`FS` base; `TPIDR_EL0`) across switches. |
| `syscall::ENTRY_STACK_GAP`, `syscall::set_kernel_stack(top)`, `syscall::enter_user(entry, stack, first, second) -> !` | Where a system call or an exception from a program lands; drop to user mode at `entry` with two arguments. The system-call entry calls `syscall::dispatch`, and on the way back `signals::on_return`. |
| x86_64 only: `set_io_bitmap(..)` | A driver's I/O ports (AArch64: a function that does nothing - it has no ports). |

### Several CPUs

| Item | What it must do |
|---|---|
| `cpu() -> usize` | Which CPU this is, 0 the boot one, numbered densely. |
| `smp::start(..)`, `smp::release()` | Find and start the other CPUs (x86_64 from ACPI's MADT, INIT-SIPI-SIPI; AArch64 from the device tree, PSCI `CPU_ON`), and let them into the scheduler (`threads::add_cpus`). |
| `smp::poke(cpus)` | Interrupt the CPUs in the mask: "look at your run queue". |
| `stop_other_cpus()` | On a panic: stop every other CPU, whatever it holds (x86_64 an NMI; AArch64 a software interrupt, `SOFTWARE_STOP`, through the GIC). |

### Debugging and the rest

| Item | What it must do |
|---|---|
| `breakpoint()`, `frame_pointer() -> u64` | A breakpoint instruction; the current frame pointer, for `backtrace`. Both kernels keep frame pointers. |
| `hardware_random() -> Option<u64>`, `hardware_random_name()` | The CPU's random instruction if it has one (`RDSEED`/`RDRAND`; `RNDR`), for the kernel's generator. |
| x86_64 only: `platform`, `pci`, `cmos`, `gdb` | ACPI tables, PCI configuration, the real-time clock, the gdb stub (K198, COM2). |
| AArch64 only: `device_tree(physical)`, `pl031_seconds(..)`, `report()` | The device tree; the PL031 real-time clock; what the CPU is (exception level, physical address bits). |
| `fault_tests` (feature) | The fault tests' cases. |

## 2. What `arch/` may call

The calls go one way down and one way back: `arch/` calls only these, all from interrupt or exception context.

| Called | When |
|---|---|
| `interrupts::timer_tick`, `timer_early`, `source_fired`, `interrupt_done`, `poked`, `ticks`, `allocate_device_line_for` | Timer, device and cross-CPU interrupts |
| `syscall::dispatch`; `signals::on_return`, `deliver`, `deliver_pending`, `return_from` | A system call, and every return to a program |
| `process::fault_in`, `fault_signal`, `kill_current`, `report_current`, `out_of_memory`; `mm::is_stack_guard` | A page fault or another exception in a program |
| `mm::kernel_root`, `kernel_layout`, `with_memory`, `map_mmio`, `allocate_stack` | Setting up tables and stacks |
| `threads::thread_entry`, `run_idle`, `add_cpus` | New threads, idle, the other CPUs |
| `tlb::answer` | Another CPU's TLB shootdown |
| `debug::breakpoint`, `backtrace::report`, `console::break_lock`, `tracing::point` | Debugging and panics |

## 3. Per CPU outside `arch/`

Where the kernel still says `cfg(target_arch)` outside `arch/`, by file (counts of `target_arch` on 2026-11-28). Each is something a new architecture must also write, until it moves behind the contract.

| File | What is per CPU | Belongs |
|---|---|---|
| `main.rs` (25) | Two `kernel_main`s - from a TaajBootInfo, from a device tree - and the PC-only modules (`devices`, `lastwords`, ACPI) | The boot paths will stay two while the firmware differs; the PC's modules move as AArch64 gets their kind |
| `programs.rs` (12) | Which programs are built into each kernel image | A list per CPU is right; it could be one table with a column |
| `device.rs` (10) | Which bus a device is on: PCI configuration and BARs, or a place in memory | K167 (PCIe on AArch64). Its interrupts go through the controller's interface since K165: `devices.rs` asks `message()`, `mmio_devices.rs` `wired()` |
| `power.rs` (6) | Off and reset: ACPI and port 0xCF9; PSCI | An `arch` function, `power(reset)` |
| `tlb.rs` (3) | The shootdown (section 1) | Stays: it is generic code with one case |
| `console.rs` (2) | The PC's last words to the screen | The console with the framebuffer on both. (`interrupts.rs`'s two, the GIC's line numbers, went with K165: a wired line is any controller's) |
| `elf.rs` (2), `paging.rs` (1) | Which ELF machine and which page-table format is native | Stays: one constant each |
| `process.rs` (1) | The instruction cache after a debugger wrote a program's code: inline assembly | Should be `arch::mmu::code_written` - a leak found writing this |
| `selftest.rs`, `selftest/user.rs`, `ipc.rs` | A disk self-test on AArch64; an unused variant | Small |

`kernel/abi` has nothing per CPU: the system-call numbers, structures and errors are the same everywhere.

## 4. What programs and libc need per CPU

| Where | What |
|---|---|
| `user/src/lib.rs` | `syscall6`: the system-call instruction and its registers (`syscall` with `rax`, `rdi`, `rsi`, `rdx`, `r10`, `r8`, `r9`; `svc #0` with `x8`, `x0`-`x5`); `taaj::port` (x86_64 only); `LOG_IS_SCREEN` |
| `user/src/bin/` | Drivers that are one CPU's: `nic`, `blk`, `power`, `regs`, `debug`, parts of `init` and `cli` |
| `user/user.ld`, `user/cxx.ld` | One linker script for both: programs are linked at the same addresses |
| `libc/src/threads.rs` | The TLS layout - variant II on x86_64 (`FS:0` points at itself), variant I on AArch64 (`TPIDR_EL0` at the TCB) - and how the running thread finds its record |
| `libc/c/setjmp.c`, `include/setjmp.h` | The callee-saved registers and `jmp_buf`'s size |
| `libc/c/signal.c` | `__taaj_signal_entry`: saving the floating-point registers around a handler |
| `libc/c/fp128.c` | AArch64's 128-bit `long double`, which has no instructions (x86_64's is the 80-bit x87 one) |
| `libc/c/float.c`, `libc/src/system.rs` | `ldexpl`'s formats; `uname`'s machine name |
| `Makefile` | Per CPU: the Rust targets - the kernel's (`x86_64-unknown-none`, `aarch64-unknown-none-softfloat`: soft float) and the programs' (`USER_TARGET`, `USER_A64_TARGET`: hard float, hardfloat-1; a new CPU's programs want its hard-float target), `TAAJ_CFLAGS` and `TAAJ_A64_CFLAGS`, the image (an ISO with TheBootloader; a flat `Image`), QEMU's machine and the test parts (`*64-test`; `aarch64-*-test`) |
| `kernel/kernel64/linker.ld`, `linker-aarch64.ld` | The kernel's layout: where it is linked (`KERNEL_WINDOW`), its sections, the boot stack's guard page |
| The toolchain (`toolchain/`, `tools/build-llvm.py`) | LLVM, Rust's `std` and the C++ library built for the CPU (K166) |

## 5. A new architecture: the checklist

In order; each step has a test, and each test is one the two ports already pass under their own names (AArch64's are in brackets).

1. **The toolchain**: Rust's `no_std` target, `clang --target=...-unknown-none-elf`, `ld.lld`, QEMU for the machine (K166). *Test*: the kernel crate and `user/` build.
2. **The entry and a console**: `entry`, `init_early_console`, `console_write`, `halt_forever`. *Test*: the kernel prints its first line and stops.
3. **Memory**: `mmu::*` (section 1), the page-table format in `kernel64::paging::Format` with host tests, the linker script. *Test*: the frame allocator and the heap self-tests (`[selftest] memory: all passed`).
4. **Interrupts and time**: the exception entry, `clock`, `clock_hz`, `timer_wake_by`, and the two traits of `arch/irq.rs` - an `InterruptController` and a `Timer`, a file each. *Test*: the timer self-tests, a fault caught and reported (`fault64-page-test`), and the boot's `[irq] the interrupt controller: ...; the timer: ...`.
5. **Threads**: `context::*`, `enable_fpu`. *Test*: threads that switch and sleep (the `threadcheck` program).
6. **Programs**: `syscall::*`, the program-side `syscall6`, `user.ld`. *Test*: the built-in programs run (`aarch64-test`).
7. **Devices**: the platform's discovery (ACPI, a device tree, ...), a disk and a keyboard or serial port. *Test*: the typed boot session (`boot64-test` [`aarch64-keys-test`]).
8. **Several CPUs**: `cpu`, `smp::*`, `stop_other_cpus`, the TLB shootdown. *Test*: `smp64-test` [the keys test on 4 CPUs].
9. **libc**: section 4's files. *Test*: the C programs (`clib`, `ccrypto`) in the typed session; `aarch64-handles-test`.
10. **The rest of `test64`**: every part with an AArch64 twin, on the new CPU (K168 makes the list one).

A port is done when `arch/mod.rs` exports the same list for it as for the other two, and section 3 has nothing of its own.

## 6. What the first new port needed: RISC-V 64 (K169)

RISC-V was the first CPU written against this contract rather than before it (`kernel/kernel64/src/arch/riscv64/`, 2026-12-08). Steps 1-5 of the checklist are done there; 6 (programs) is next. What it took, beyond section 1's list:

- **Outside `arch/`**, as section 3 predicted: `main.rs` a third start (`boot_riscv64.rs`, from a device tree, like AArch64's); `programs.rs` an empty list (no `user/` build yet); `paging.rs` `Format::NATIVE` = Sv48; `tlb.rs`, `power.rs` and `ipc.rs` one more case each. `device.rs` and `console.rs` needed nothing.
- **The device tree reader** learned the RISC-V nodes: the PLIC and which of its contexts is each hart's supervisor mode (through each CPU's `riscv,cpu-intc`), `timebase-frequency`, the ISA extensions (Sstc, Svpbmt), a 16550 serial port, one-cell interrupts, SiFive's test device, the Goldfish clock.
- **Two shared things were AArch64's and are now anybody's**: the PCI host bridge code (`arch/aarch64/pci.rs` had nothing of AArch64 in it; RISC-V includes it by path), and the frame walk (`symbols::walk`), which learned that a RISC-V frame pointer points 16 bytes above its record.
- **Not in the contract, found on the way**: the page-table format must know whether the CPU lets an entry say what kind of memory a page is (Svpbmt: without it those bits fault - `paging::set_riscv_memory_kinds`); `fill-symbols.py` must skip RISC-V's local `.L` labels, which its assembler keeps in the symbol table (55,000 of them).
- **What is RISC-V's own**: one root register for both halves (like x86, unlike AArch64), so no break-before-make; no "translate this address" instruction, so `mmu::cpu_translate` walks the tables itself; `tp` holds the CPU's number in the kernel; the firmware (the SBI) for the timer on CPUs without Sstc, and for switching off.
- **Step 8, several CPUs (`arch-riscv64-2`)**: what the contract asks (`cpu`, `smp::*`, `stop_other_cpus`, the shootdown) needed one thing the two earlier CPUs did not: RISC-V's `sfence.vma` and `fence.i` reach only their own hart, so `tlb.rs`'s shootdown, `commit_mappings` and `code_written` must reach the others themselves - through the firmware (the SBI's RFENCE), where x86 sends its own interrupt and AArch64's instructions are broadcast. A new port should check which of the three its CPU is. And the boot CPU need not be the first in the tree: RISC-V's firmware picks it by lottery and says which.

## 7. The second new port: LoongArch64 (K170), its first step

LoongArch (`kernel/kernel64/src/arch/loongarch64/`, 2026-12-11, branch `arch-loongarch64`) followed RISC-V's files one by one. Steps 1-5 are written for one CPU, not yet booted; programs, device interrupts and the other CPUs are next. What it took:

- **Outside `arch/`, nothing new**: every place RISC-V had a case of its own was widened to take LoongArch (`tlb.rs`, `power.rs`, `ipc.rs`, `symbols.rs`, `elf.rs`'s machine number), and `programs.rs`'s "AArch64 or RISC-V" became "not x86". The one new cfg is `selftest.rs` leaving out the FP check while no thread has FP registers. A third port should find this section 3's list complete.
- **The page-table format is the TLB's**: LoongArch's TLB is filled by software, so its entries are whatever the kernel's refill makes of the tables. `paging::Format::LoongArch` stores TLBELO's own bits, with the kernel's (a 2 MiB page, owned) in the bits the TLB ignores; the refill (`entry.rs`) walks paging.rs's tables with loads and masks those bits off. The CPU's walker instructions were not usable: they read an empty entry as a table at address 0.
- **Two roots, as AArch64's** (PGDL and PGDH by bit 47), so `shares_kernel_root` is false.
- **No firmware at all**: QEMU starts the kernel itself, and the kernel switches the machine off through the board's registers (its GED), not a firmware call.
- **Shared by path**: RISC-V's 16550 driver and AArch64's PCI host code.
