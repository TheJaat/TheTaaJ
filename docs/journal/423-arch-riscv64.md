# RISC-V 64: the third architecture, as far as threads (arch-riscv64)

*Journal entry #423 · MaK-WSL/sched, 2026-12-08. The user's order for the night of 2026-12-08: "start the rest of the architectures" - Era 28, RISC-V first (K169).*

## What was missing

TheTaaJ ran on two CPUs, x86_64 and AArch64. Era 28 wants more (K169-K173), and the port contract (`docs/port-contract.md`, K160) was written to make that a checklist rather than an expedition - but no CPU had been ported *against* it yet. RISC-V 64 is the first Tier 2 port, and the test of the contract.

## What was done

The kernel now builds for `riscv64imac-unknown-none-elf` and boots on QEMU's `virt` machine under OpenSBI, through the port contract's steps 1 to 5:

1. **The toolchain**: the Rust target (in `rust-toolchain.toml`, so rustup installs it); `linker-riscv64.ld` (linked in the top 2 GiB, 2 MiB in, where OpenSBI puts a kernel); `build.rs` picks it; `.cargo/config.toml` gives the target static relocation and frame pointers. "imac", not "gc": the kernel uses no floating-point registers, as on the other two.
2. **The entry and a console** (`arch/riscv64/entry.rs`, `uart.rs`, `sbi.rs`): `_start` zeroes `.bss`, builds Sv48 boot tables (the image's GiB and the tree's mapped to themselves; the image in 2 MiB pages at its link address; an empty device window), writes `satp`, jumps high. The console is the 16550 the tree names, mapped in the device window; without one, the firmware's console (SBI).
3. **Memory** (`mmu.rs`): the shared `mm::init`, unchanged, makes the kernel's own Sv48 tables; installing them is one write of `satp` - RISC-V has one root register for both halves and no break-before-make. RISC-V has no "translate this address" instruction (AArch64's `at`), so `cpu_translate` walks the tables `satp` points at by the manual's rules - its own few lines, so the self-test still compares two readings.
4. **Interrupts and time** (`traps.rs`, `plic.rs`, `timer.rs`, `controller.rs`): one trap entry (`stvec`) saving all 31 registers, with AArch64's check for a stack that has run out (then a stack of its own); `ebreak` round-trips with 27 registers checked; the PLIC as the `InterruptController`, with the boot hart's supervisor context found in the tree; the hart's timer as the `Timer` - written directly with Sstc (`stimecmp`), through the firmware without.
5. **Threads** (`context.rs`): the switch saves ra and s0-s11; the shared threads, sleeps, preemption and memory-pressure self-tests pass.

Then the kernel says where the port stops - programs, step 6 - and switches the machine off through SiFive's test device (or the SBI's reset call).

Outside `arch/`, what section 3 of the contract predicted, and a little more:

- `kernel64::riscv64` (new, host-tested): the layout, `satp` and page-table-entry encodings, the supervisor registers' bits, trap causes and their names, the SBI's numbers, the PLIC's register offsets.
- `devicetree.rs`: the RISC-V nodes - the PLIC and which of its contexts belongs to each hart (by each CPU's `riscv,cpu-intc` phandle), `timebase-frequency`, the extensions (Sstc, Svpbmt), a 16550 (`Serial::ns16550`), one-cell interrupts, the test device, the Goldfish clock. A new host test, `a_risc_v_machine`.
- `paging.rs`: `Format::NATIVE` is Sv48 on riscv64; `set_riscv_memory_kinds` says whether entries may carry Svpbmt's memory kinds (bug 2).
- `symbols.rs`: the frame walk knows that a RISC-V frame pointer points 16 bytes above its record.
- `boot_riscv64.rs`: the third start, from the device tree, as AArch64's.
- `programs.rs`: no programs on RISC-V yet (`user/` is not built for it); `tlb.rs`, `power.rs`, `ipc.rs`: one case each.
- PCI: AArch64's `pci.rs` had nothing of AArch64 in it; RISC-V includes the same file, and the boot finds the ECAM host bridge. Its devices' interrupts are not wired yet.
- `fill-symbols.py` skips RISC-V's local labels (bug 1).

**Not done** (each says "not yet" where the shared kernel asks for it, rather than pretend): user mode and system calls (`syscall::enter_user` panics with that message), the other harts (`smp::start` counts them and says it runs on one), PCI interrupts and device messages (an IMSIC), ASIDs (`tags_on` is false: every switch forgets everything), the Goldfish clock is read but not set, the hart's random numbers (Zkr).

## How it was checked

- Host tests: `cargo test --lib` in kernel64 (338, among them the new `riscv64` tests and `a_risc_v_machine`).
- `cargo check` for all three targets, no warnings.
- `make unsafe-check` now lints the RISC-V kernel too (`tools/unsafe-check.sh`): every `unsafe` with its `SAFETY` comment.
- `make riscv64-test` (new, in test64): three boots - `plain` (Sstc), `sbi-timer` (`-cpu rv64,sstc=false`: the timer through the firmware), `smp2` (two harts in the tree) - each must say, in order, the lines from "Hello from TheTaaJ!" to "switching the machine off", and end QEMU itself; then five fault kernels - a page fault, a null read, a stack overflow, a write to read-only data, running data - each caught and reported. On a machine without `qemu-system-riscv64` (The-Jat's) the kernel is still built, and the boots are skipped with a line saying so.

The first boot, as it came:

```
Hello from TheTaaJ!
64-bit kernel on RISC-V, kernel_main at 0xffffffff8020ae20
[memory] SUM off: the kernel touches user memory only through its copies
[cpu] trap entry loaded
[cpu] resumed after the breakpoint - traps round-trip
[cpu] hart 0, in supervisor mode under OpenSBI (SBI 3.0); vendor 0x0, architecture 0x0, implementation 0x0
[cpu] Sv48 on, the kernel loaded at 0x80200000 and running at 0xffffffff80200000
[tree] device tree at 0x9fe00000: 9271 bytes, version 17, 34 nodes, the deepest 4 down
[tree] serial      16550 at 0x10000000, named as the console
[tree] interrupts  PLIC at 0xc000000, 95 lines; this hart's supervisor context Some(1)
[tree] timer       10000000 Hz, Sstc
[memory] page tables of 4 levels (Sv48), pages of 4 KiB
[selftest] memory: all passed
[paging] the kernel's own tables, read by paging.rs and by the hart's rules: 7 lookups, all the same
[paging] the low half is empty: address 0 and 0x80214306, where this code really is, translate to nothing
[pci] PCI Express: configuration space at 0x30000000, bus 0; device memory coherent with the caches
[irq] PLIC: 95 device lines, all off
[timer] the hart's own: counts at 10000000 Hz, 100 ticks a second, compared by the hart itself (Sstc)
[clock] the Goldfish clock says 2026-12-08 18:47:22 UTC; time is counted from here at 10000000 Hz
[selftest] context switch: there and back with a known value in each of 12 registers, none changed
[selftest] interrupts: 5 taken with a known value in each of 26 registers, none changed
[selftest] interrupts masked for 35 ms: no tick arrived; unmasked: 4 counted at once
[selftest] threads: a thread that never yields was preempted
[selftest] threads: sleep(5) took 5 ticks; 200 threads spawned and reaped, nothing leaked
[kernel] RISC-V: this is as far as the port has come - programs (user mode, system calls) are its next step
[kernel] switching the machine off
```

A fault, as reported (fault-null):

```
[cpu] load page fault in the kernel at 0xffffffff8020ab7c, address 0x0 (scause 0xd, sstatus 0x8000000200006120)
    ...the 32 registers...
    in thread "boot" (1)
    backtrace:
    #0  0xffffffff8020ab7c  kernel64::arch::riscv64::fault_tests::null_read+0xe
    lr  0xffffffff8020bbbc  kernel_main+0xf5c
    #1  0xffffffff8020bbbc  kernel_main+0xf5c
```

## Bugs

### 1. The kernel's symbol table did not fit: 21,129 "functions" (fill-symbols.py)

- **Evidence**: the first `fill-symbols.py` on the RISC-V kernel: "21129 functions need 430206 bytes; the block has 131072". The AArch64 kernel, with more code, fits.
- **Cause**: RISC-V's assembler keeps its local labels (`.L...`: 55,693 of them, `.Lpcrel_hi` for every PC-relative address) in the symbol table, because the linker's relaxation needs them; `nm` lists them as `t`, so they were taken for functions.
- **Fix**: `fill-symbols.py` skips names beginning with `.L`, as it already skipped AArch64's `$x`/`$d` mapping symbols.
- **Proof**: "SYMBOLS 468 functions"; the fault reports name `null_read` and `kernel_main`.

### 2. Page-table entries with bits this CPU calls reserved (paging.rs, found before it faulted)

- **Evidence**: paging.rs (K162) writes Svpbmt's memory kinds (bits 61-62: "not cached", "a device") into every Sv39/48/57 leaf with `NO_CACHE` or `WRITE_THROUGH`. QEMU's default RISC-V CPU's extension list (its device tree, `riscv,isa-extensions`) has no `svpbmt`.
- **Cause**: without Svpbmt those bits are reserved, and the manual says a hart faults on an entry with them set - so the first device the kernel mapped through `mm::map_mmio` (the PLIC) would have faulted at its first access.
- **Fix**: `paging::set_riscv_memory_kinds`, set from the tree before the kernel's tables are made; without Svpbmt the kind bits stay 0, and the machine decides by address (its PMAs) what is a device.
- **Proof**: the PLIC and the test device, mapped by `map_mmio`, work in every boot (the "[irq] PLIC" line, the machine switched off); the host tests of the encoding keep the bits (the default stays on).

### 3. The trap frame's x0 slot held whatever was on the stack

- **Evidence**: the first fault-null report showed `zero 0x0000000018ef5c38`.
- **Cause**: the entry saves x1-x31; x0's slot was never written.
- **Fix**: `sd zero, 0(sp)` first.
- **Proof**: riscv64-test's fault boots.

## What is left

- Step 6, programs: user mode (`sret` to U-mode, `sscratch` swapped for the kernel stack, `ecall` as the system call), `user/` and libc built for riscv64 (`syscall6`, setjmp, the TLS layout), the FP state (sstatus.FS).
- Step 8, the other harts: the SBI's HSM, an entry per hart, remote fences for the TLB and `fence.i`.
- PCI's interrupts; ASIDs; setting the Goldfish clock; a disk and a keyboard (virtio-mmio is AArch64's `mmio_devices.rs`, which could be shared as `pci.rs` is).
- The other architectures of Era 28 (K170-K173), not started.

## Testing note

- `make kernel-riscv64`: builds `build/riscv64/Image` (on every machine).
- `make riscv64-test`: "riscv64-test: plain passed", "sbi-timer passed", "smp2 passed", the five "fault-... passed", then "riscv64-test: all passed". Without `qemu-system-riscv64`: "the RISC-V kernel was built, its boots are not run".
- By hand: `qemu-system-riscv64 -M virt -m 512M -nographic -kernel build/riscv64/Image` - the lines above, and QEMU ends by itself.
