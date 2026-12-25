# k175-5a (M9, K175): the i686 kernel's first slice - kernel64 built and linked for the 32-bit PC: the multiboot-1 entry, PAE boot tables, the GDT, TSS and IDT, COM1, the panic path

*Journal entry · TheJat-WSL, 2026-12-25. On k175-4 (entry NNN-k175-4), with k175-3 (entry NNN-k175-3, on k172-loader-1) merged in. The design's row k175-5 (entry NNN-k175-design-1), its first part. TheKernel `k175-5`: k175-4's 1ce59f3 with k175-3 merged (86f6519), then fb726ac. Built, linked and host-checked; nothing booted.*

## Why

The design's k175-5 is the i686 kernel: `arch/x86/`, the multiboot-1 entry, the 32-bit GDT, TSS and IDT, `int 0x80`, the context switch, the thread pointer through GS, the PC's drivers, `boot_i686`, `make kernel-i686`. That is an L. This entry is its first slice: the smallest i686 kernel that builds and links, with what can be checked without booting checked. The rest is k175-5b.

The user decided on 2026-12-25:
- PAE only;
- the 2 GiB / 2 GiB split (k175-4's `memory::windows::W32`);
- the old C++ 32-bit kernel (E7, TheKernel's top directory) is **kept**.

So the new kernel lives beside the old one, in kernel64's tree, with its own names: `arch/x86/`, `boot_i686.rs`, `linker-i686.ld`, `make kernel-i686`. None of the C++ kernel's files or make targets was touched.

Step 0 merged k175-3 in: the ELF32 loader the i686 kernel needs. It sits on k172-loader-1 (s390x, MIPS and SPARC programs), which came with it.

## What was done

**The merge (TheTaaJ 1ae2c9222, TheKernel 86f6519).**
- TheKernel merged cleanly.
- TheTaaJ had conflicts in the Makefile, user/src/lib.rs and user/src/stop.rs: k172-loader-1 added s390x, MIPS and SPARC where k175-1 had added i686. Both sides were kept:
  - the Makefile: `check-i686`, then `user-ppc64le`, `user-s390x`, `user-mips64el` and `user-sparc64`;
  - lib.rs: i686's `syscall6` (`int 0x80`, the argument block), then PowerPC64's, s390x's, MIPS64's and SPARC64's;
  - stop.rs: one comment naming both CPUs without a SIGTERM entry (i686 and PowerPC64).

**The target and the link.**
- `targets/i686-unknown-none.json` (k175-1's kernel target: soft float, no MMX or SSE, 64-bit atomics through `cmpxchg8b`). core and alloc come from rust-src, with `compiler-builtins-mem` for the memory functions.
- kernel64/.cargo/config.toml, `[target.i686-unknown-none]`: static relocation (nothing moves the image), frame pointers, `-Tlinker-i686.ld`.
- linker-i686.ld:
  - linked at 0x8010_0000, the window plus 1 MiB (k175-4: `kernel_window` = `direct_map` = 0x8000_0000);
  - each section `AT` its physical address, from 1 MiB, where the old kernel's kernel.ld put it too;
  - entry `_start_physical`, since a multiboot loader jumps with paging off;
  - the multiboot header first in .text (`.text.multiboot`), so it is the file's first loaded bytes, at offset 0x1000;
  - .bss page-aligned at both ends: the boot tables first, then `__boot_stack_guard` (a page), then the boot stack.
- memory/addr.rs gives KERNEL_PAGE to the i686 script too.

**kernel64::i686 (the library, host-tested).** The numbers the entry is built on:
- `KERNEL_WINDOW` (W32's), `LOAD_ADDRESS` (1 MiB), `KERNEL_LINK` (0x8010_0000).
- `multiboot`:
  - the header: magic 0x1BADB002, flags 0b11 (modules page-aligned, the memory information; not the a.out addresses, so the loader reads the ELF headers), checksum 0xE4524FFB;
  - the loader's magic 0x2BADB002;
  - `Info::parse`: the information structure's flags, memory sizes, command line, map and loader name, each only if its flag says so;
  - `regions`: the memory map walked by each entry's own size; an entry shorter than 20 bytes or cut off ends the walk.
- `early`, the boot tables:
  - one PAE page directory of 512 2 MiB pages over the first GiB, in the root's entries 0 (the identity) and 2 (0x8000_0000);
  - root entries P only (k175-2: RW, US and NX are reserved there);
  - directory entries P, RW and PS (0x83), no NX: EFER.NXE may be off, and then bit 63 is reserved;
  - `tables(directory)`: the same entries as values, which the host tests check;
  - the control-register and MSR bits `_start` uses.

**arch/x86 (i686), in the pattern of arch/loongarch64:**
- **entry.rs:**
  - the multiboot header;
  - `_start`: keep eax and ebx, zero .bss, write the directory and the root's two entries, CR4.PAE, then EFER.NXE if CPUID 0x8000_0001 says NX. Then CR3, CR0.PG and CR0.WP, an absolute jump to the link address, the 64 KiB boot stack (16-byte aligned at the call), and `kernel_main(magic, info)`;
  - every constant in the assembly is a `const` operand from `kernel64::i686`, so the host-tested values are the ones assembled;
  - the root is page-aligned in .bss at about 1.3 MiB physical: below 4 GiB, as CR3 needs in PAE mode.
- **gdt.rs:**
  - flat kernel and user code and data (x86_64's selector order);
  - a 32-bit TSS (SS0:ESP0 for interrupts from ring 3, set by `syscall::set_kernel_stack`; no I/O bitmap: every port refused to ring 3);
  - a slot reserved for the thread pointer's segment (k175-5b);
  - loaded with a far return to reload CS, then the data segments and `ltr`;
  - the descriptors are compile-time asserted against their known encodings (0x00CF9A000000FFFF and the others; the TSS's base and limit split).
- **idt.rs:**
  - 256 interrupt gates (asserted encoding);
  - 32 exception stubs as x86_64's (a 0 pushed where the CPU pushes no error code), and 224 16-byte stubs for vectors 32-255;
  - the common path `pushad`, aligns the stack for Rust, calls `exception`, then `popad` and `iretd`;
  - `exception` reports the vector's name, the error code, eip, cs, eflags and ring, CR2 and the fault's kind for #PF, and the registers, then panics. The breakpoint counts itself, says where it was and returns: `arch::breakpoint` checks that round trip.
- **COM1:** x86_64's serial.rs and port.rs by `#[path]`: they are nothing but I/O ports. **PCI** configuration through 0xCF8/0xCFC: x86_64's pci.rs by path, the first of the PC's drivers shared.
- **mmu.rs:**
  - the image does not move (`image_slide` 0);
  - `kernel_physical` is the direct map's rule;
  - `early_reach` is the boot tables' GiB;
  - `supports_no_execute` is what `_start` found;
  - `activate` is CR3 (the root asserted below 4 GiB);
  - flushes are `invlpg` or a CR3 reload, which also reloads the four PDPT entries a PAE CPU caches.
- **The rest:** stubs in LoongArch's shape (context, timer, controller, smp, spec, energy, thermal; the watchdog is AArch64's by path). `arch::k175_5b!` panics with "i686: ... - not written yet (k175-5b)".
- **timer.rs:** `rdtsc` as the counter, its rate 0 (not measured yet).

**boot_i686.rs, `kernel_main`:**
1. The console.
2. Hello.
3. The CPU's tables, and the breakpoint's round trip.
4. Paging read back from CR0, CR3 and CR4: PAE, PG and WP asserted on; NX said.
5. The loader's magic checked, both as passed and as `_start` stored it.
6. The loader's information, read through the window: name, command line, sizes, every map entry, and how much of the usable memory is in k175-4's low memory (below 1.25 GiB) and how much is left out.
7. Then off: QEMU's PM1a control at 0x604 (the value its FADT gives, as kernel64::acpi's test has), or a halt elsewhere.

**main.rs and the shared modules.**
- main.rs takes `boot_i686` and the LoongArch-like `allow(dead_code, unused_imports, unused_variables)` for x86. The shared modules compile for i686; most are unused (`--gc-sections` leaves 26 KB of code).
- Where a shared file has per-CPU arms, x86 joins LoongArch's (or the PC's) stub arm. Nothing changes for any 64-bit CPU:
  - tlb.rs: `kernel_unmapped`, `shootdown`;
  - efi.rs: no runtime services;
  - machine.rs: no CPU line yet;
  - ipc.rs: no real-time clock to set;
  - power.rs: a PC has no power handles;
  - programs.rs: empty programs, no USER_CHECK;
  - selftest.rs: no FP check;
  - hwcap.rs: a new i686 arm answering 0 0.
- ipc.rs, SCHED_AFFINITY: the assertion `SET_BYTES == AFFINITY_BYTES` is kept as it was on 64 bits. On 32 bits it is `SET_BYTES < AFFINITY_BYTES`: 32 CPUs (4 bytes) in a program's 256-CPU (32-byte) buffer. `CpuSet::from_bytes` reads only SET_BYTES of it, and `to_bytes` writes zeros past them.

**Checks without booting:**
- **scripts/i686-elf-check.py** (Python alone, run by `make kernel-i686`) checks the file as a multiboot loader reads it:
  - ELF32, i386, an executable;
  - the header 4-byte aligned in the first 8 KiB, at the first segment's start, inside an executable segment, its flags and checksum right;
  - every PT_LOAD at its physical address plus 0x8000_0000, from 1 MiB, page-aligned, never W+X, inside the boot tables' GiB;
  - the entry `_start`'s physical address, in an executable segment;
  - the boot root and directory page-aligned in .bss, the root below 4 GiB;
  - the boot stack 16-byte aligned, with the guard page right below it;
  - `BOOT_MAGIC`, `BOOT_INFO` and `BOOT_NX` present.
- **fill-symbols.py** reads ELF32 program headers too (the block's addresses stay u64), so i686 panics get names in their backtraces once the walk reads 4-byte frames (below).

**make** (TheTaaJ): `kernel-i686` (build, fill the symbols, check the file) and `run-i686` (`qemu-system-i386 -m 1G -display none -serial stdio -no-reboot -kernel` the ELF). Both by name only, as `kernel-loongarch64`. `run-i686` was not run.

The kernel as linked: entry 0x10000c (`_start`), the header at 0x100000. Text 0x80100000-0x801068c1, read-only data from 0x80107000 (the 256 KiB symbol block in it), data and .bss 0x8014a000-0x80170000. The boot directory is at physical 0x15c000, the root at 0x15d000, the guard at 0x15e000, the stack 0x15f000-0x16f000.

## Bugs

None in existing code: every 64-bit build is unchanged in what it compiles to (its cfg arms are the same), checked by builds and host tests. Found while building, and fixed before the commit:
- **`mov eax, offset 4f`** (a numeric local label as an immediate) does not assemble in LLVM's Intel syntax ("unexpected token"). It became a named label, `_start_high`.
- **`__boot_stack_guard` undefined** at link: mm.rs's `kernel_layout` names it on every CPU, and each linker script or entry defines it. linker-i686.ld now places it, a page below the boot stack, as x86_64's linker.ld does.
- **"the machine could not be switched off" on a machine that was** (found at the first boot): QEMU acts on the write to PM1a a little after it, and carried on long enough to print half the failure line ("...the CPU stops he"). `power_off` now spins some tens of milliseconds before calling it a failure. Booted again on both CPU models: no line, QEMU exits 0.
- **fill-symbols.py refused ELF32** ("not a 64-bit little-endian ELF file"). It now reads ELF32 program headers too. Its ELF64 path was checked again on an ELF64 file (a MIPS64 program): the same file offsets.

## Tests

**kernel64's library** (824 pass, 3 ignored; 7 new, in `i686::tests`):
- `the_image_is_linked_in_the_direct_map_at_1_mib`: 0x8000_0000 and 0x8010_0000; W32's direct map is the window.
- `the_multiboot_header_adds_up`: the sum is 0, the flags are 0b11, not the a.out kludge, checksum 0xE4524FFB.
- `the_information_is_read_by_its_flags`: every field with all flags; nothing with none; the map alone with its flag alone.
- `the_memory_map_is_walked_by_each_entrys_size`:
  - QEMU-like entries, one with a size of 24;
  - a cut-off last entry, and an entry claiming 16 bytes, each ending the walk;
  - an empty map, and maps too short for a size word.
- `the_boot_tables_map_the_first_gib_twice`: the tables `tables()` makes, adopted by paging.rs as an X86Pae tree.
  - Five addresses translate at the identity and at the window to the same physical address, in 2 MiB pages, writable, executable, not user.
  - The link address translates to 1 MiB.
  - Nothing past the GiB, nor in the root's other quarters.
- `the_boot_tables_are_what_the_page_tables_code_writes`: paging.rs maps the same 1024 2 MiB pages itself. Its root entries have the same flags at the same slots, and its directories are entry for entry what the boot code writes.
- `the_boot_tables_refuse_a_directory_they_cannot_point_at`: an unaligned directory, or one above 4 GiB.

**Hand mutants** of src/i686.rs (each alone, `cargo test i686::`, the file restored; a script in the scratch directory): 12 tried, 12 caught by tests:
- a root entry with RW;
- directory entries without PS;
- directory entries with NX;
- the pages one off;
- the window's slot left empty;
- the checksum without the flags;
- the a.out flag added;
- an entry of 16 bytes accepted;
- the map believed by the memory flag;
- no alignment check;
- the reach doubled;
- stepping past an entry by its size alone.

**The ELF check, mutated:** each change made to a copy of the linked kernel is caught:
- a checksum bit;
- the flags;
- a virtual entry;
- the first segment's physical address;
- W+X on the text;
- the machine;
- the header gone.

**The first boots** (`qemu-system-i386 -m 1G -display none -serial stdio -no-reboot -kernel .../i686-unknown-none/release/kernel64`):
- `-cpu qemu32` (the default): every line above as expected - the GDT, TSS and IDT; the breakpoint's round trip; "PAE on, root at 0x15d000 ... NX off: the CPU has none"; the jump to 0x80100000; the multiboot memory map (1023 MiB usable, all of it low memory, k175-4); then the power-off.
- `-cpu max`: the same, with "NX on (EFER.NXE)".

## What is still missing

**k175-5b** (each place panics naming it, or answers "none yet"):
- `int 0x80` with the argument block (abi's convention, `taaj::syscall6` for i686), `syscall::enter_user`, the IDT's vector 0x80 as a ring-3 trap gate;
- the context switch (`context::switch`, `initial_stack`, `round_trip`), the x87/SSE state (FXSAVE);
- the thread pointer through GS (the GDT's slot 0x30 is reserved), and the per-CPU block;
- the kernel's own page tables: `install_kernel_tables`, `low_half_off`, the self-test walk. With them come `mm::init` from the multiboot map (low memory only, k175-4), the image's parts with their own permissions, NX where `no_execute()` says, and page 0 unmapped;
- the PC's drivers: the PICs, the PIT, the TSC's rate, the local APIC and I/O APIC (`wire_pci`), the CMOS clock, ACPI's tables (then power off by the FADT, not QEMU's 0x604), RDRAND;
- the other CPUs (a 32-bit trampoline);
- a double fault's own stack (a task gate): today one from an overflowed stack resets the machine;
- the backtrace's walk with 4-byte frame records: `frame_pointer` answers 0 until then, so a panic prints no frames;
- programs. Two conventions are already fixed by k175-6a (another branch): a signal handler is entered with eax = the signal and edx = the context, and debug reads i686's registers from the Context's first 7 slots.

**Also missing:**
- `make check-i686` does not build the kernel: `make kernel-i686` does, separately.
- `run-i686` is written, never run.
- The build prints rustc's future-incompatibility note for core from rust-src (build-std). It is about the toolchain's own core, as `make check-i686`'s builds see it too (`-q` hides it there), not this code. There is no warning in kernel64.

## Testing note

- **Nothing was booted** for this entry: another session's boots run on this machine. For the 64-bit kernels the change is behaviour-neutral:
  - every edit to a shared file only adds `target_arch = "x86"` to a cfg list, or is an i686-only arm;
  - ipc.rs's 64-bit assertion is the same line under `target_pointer_width = "64"`;
  - fill-symbols' ELF64 path is unchanged.
- **The first boot** (the tester's): `make run-i686`, or after `make kernel-i686`: `qemu-system-i386 -m 1G -display none -serial stdio -no-reboot -kernel kernel/kernel64/target/i686-unknown-none/release/kernel64`. Expected on serial:
  1. "Hello from TheTaaJ!" and "32-bit kernel on i686";
  2. "[cpu] GDT, TSS and IDT loaded", a "[cpu] breakpoint at 0x8010...", "resumed after the breakpoint";
  3. "[paging] PAE on, root at 0x15d000" (in this build), with NX on or off as the CPU QEMU models has it (`-cpu max` has it);
  4. the multiboot loader's name and memory map, about 1023 MiB usable, all of it in low memory;
  5. "[kernel] i686: k175-5a's checks done", then QEMU exits by the ACPI power-off.

  A triple fault shows as QEMU exiting at once (-no-reboot) with nothing after the last line.
- **Builds:**
  - `make kernel-i686`: builds, links, fills 116 symbols, and `i686-elf-check.py` passes;
  - no warning from kernel64 for i686;
  - `make check-i686` passes;
  - `make user-s390x user-mips64el user-sparc64` (k172-loader-1's) build after the merge;
  - kernel64 whole, `cargo check --release` for x86_64-unknown-none, aarch64-unknown-none-softfloat, riscv64imac-unknown-none-elf and loongarch64-unknown-none-softfloat: no errors, no warnings. The programs they embed were empty placeholder files made for the check and removed after it.
- **Host tests** (under the 3 GiB memory cap): `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu` passes: 824, 3 ignored (817 after the merge, before this step).
