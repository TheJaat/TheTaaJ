# K175, the design (k175-design-1): what in the kernel and the ABI assumes 64 bits, and the order of a 32-bit port (i686 first)

*Journal entry · TheJat-WSL, 2026-12-24. On night-r5-1 (e73f90a76, which holds 013c56872); TheKernel at its 12bad40 (holds f0503891), unchanged by this entry. Docs only: this file and the K175 and E7 rows. The first step is k175-1, stacked on this branch.*

## Why

The user decided that TheTaaJ gets 32-bit builds: K175 (docs/items/era-28.md, "a 32-bit build (i686, ARMv7-A, RV32) of the same kernel") and E7 (docs/items/either.md, "the 32-bit kernel booted again, or retired officially"). M9 (docs/milestones.md) lists both. The tester asked for a design first: what in the kernel and the ABI assumes 64 bits, with evidence, then the first step.

Searched first: no branch on origin has 32-bit work for the Rust kernel (`git log --all --grep K175`: nothing). The only 32-bit code is the old C++ kernel at the top of TheKernel (`kmain.cpp`, `kernel_entry.asm`, `kernel.ld`, `grub.cfg`): a multiboot-1 kernel linked at 1 MiB (`kernel_entry.asm`'s header, magic 0x1BADB002), which is what E7 is about.

## What was measured

Line numbers are on this branch's base. Two kinds of evidence: reading, and building the crates for 32-bit targets (no boot: `cargo check`/`build` with `-Zbuild-std` from the pinned 1.100.0's rust-src, offline).

### The builds

| What | i686 | ARMv7-A (`armv7a-none-eabi`) | RV32 (`riscv32imac-unknown-none-elf`) |
|---|---|---|---|
| `kernel/abi` | builds | builds | **fails**: `AtomicU64` does not exist (abi/src/log.rs:37, abi/src/trace.rs:39) |
| `user`'s library (`taaj`) and its ~60 crates | 3 errors, all "no `syscall6`" (user/src/lib.rs:86, 92, 899), after two fixes in other crates (below) | not tried | not tried (abi fails) |
| `kernel64`'s library (the host-tested half) | 2 errors: `elf::NATIVE_MACHINE` has no x86 case (elf.rs:380-389) | not tried | not tried |

i686 was built with a target of TheTaaJ's own (`targets/i686-unknown-none.json`, k175-1): Rust has no ready i686 bare-metal target. The two errors in other crates, both a 64-bit constant in a `usize`:
- heap/src/pieces.rs:54, `FREED: usize = 0xf8ee_d0d0_f8ee_d0d1`: "literal out of range for `usize`".
- taajfs/src/format.rs:827, `MAX_FILE_SIZE8`: 334 x 341 x 341 x 4096 computed in `usize`, which overflows 32 bits.

So the code mostly speaks fixed widths already. What a compile cannot show is the silent truncation of `as usize` (23 in abi, 111 in user's library, 676 in its programs) - see Risks.

**64-bit atomics**, measured with a two-function crate (`AtomicU64::fetch_add` and `load`):
- i686: inline, `cmpxchg8b` (the target says `max-atomic-width` 64).
- ARMv7-A: inline, `ldrexd`/`strexd`.
- RV32: none. Even with a target of `+zacas` and `max-atomic-width` 64, LLVM calls `__atomic_load_8`, which bare metal does not have.

The kernel uses `AtomicU64` 458 times in 78 files (process.rs 37, arch/aarch64/smp.rs 24, sched.rs 21 ...); user's library and programs 21 files, libc 6, taajfs 1.

### The ABI (kernel/abi)

- **System calls are seven u64s in, one u64 out.** `syscall6(number, a..f: u64) -> u64` (user/src/lib.rs:97-160, one per CPU), and the kernel's `syscall::dispatch(number: u64, args: [u64; 6]) -> u64` (kernel64/src/syscall.rs:21). Errors are the negative half of the answer (`abi::decode`, abi/src/lib.rs:3244). The 64-bit CPUs pass them in registers. A 32-bit CPU has 7 (i686: eax, ebx, ecx, edx, esi, edi, ebp) or 8 (ARM r0-r7, RV32 a0-a7) registers for 14 words. **This is the one ABI change a 32-bit CPU forces.**
- **Pointers are already u64 on the wire.** Every call passes `pointer as u64` (e.g. user/src/lib.rs:899), and the kernel takes `pointer: u64` (`copy_from_user`, process.rs:4098). A 32-bit pointer is the same u64, zero-extended. Pointers the kernel gives back are cast to pointers (`a as *mut u8`, user/src/lib.rs:1734, 1742, 1965). That is right as long as the kernel never answers above the user half.
- **The request blocks are u64 words in memory** (CALL_REQUEST_WORDS 9 and the others, abi/src/lib.rs:2953-2981; SPAWN_REQUEST_WORDS): the same on both.
- **Messages are bytes**, little-endian fields (MESSAGE_MAX 16 KiB, lib.rs:2948; every `encode`/`decode` uses `to_le_bytes`). The IDL has no `usize`: its 985 fields are u8 181, u16 68, u32 100, u64 145, i32 2, i64 4, bytes 212 and handle 270 (`idl/*.idl`). Handles are u64 (`taaj::Handle`).
- **Time is u64 nanoseconds** everywhere (clock.rs:131, `monotonic`). Futex words are u32 (futex.rs:128).
- **Two `#[repr(C)]` structures cross the boundary**, both in the signal frame:
  - `signal::Context` (lib.rs:1772): 31 + 5 u64s, 288 bytes.
  - `signal::Info` (lib.rs:1856): u32, i32, u32, u32, i64, u64; 32 bytes.

  Both come out the same on 32 bits, but by luck rather than by a rule: i686's System V ABI aligns u64 to 4, not 8 (the data layout has no `i64:64`). A u64 after an odd number of u32s would move. k175-1 pins every offset.
- **Addresses fixed for a 48-bit half:**
  - `USER_END` = 0x0000_8000_0000_0000 (lib.rs:3257).
  - `stack::TOP` = 0x0000_7FFF_FFFF_0000 (lib.rs:1628).
  - `stack::MAX` = 1 GiB (lib.rs:1635).
  - In the kernel: `MAPPING_AREA` 16-112 TiB (process.rs:59), `PROGRAM_AREA` from 4 GiB (process.rs:2646).

  None fits in 32 bits.
- **Shared memory holding u64 atomics:** the log ring (log.rs:125-128) and the trace ring (trace.rs:212-215, with a `fetch_max` at trace.rs:266), mapped by the kernel and read by programs. On i686 and ARMv7 these work as they are. On RV32 they need another layout.
- **The signal frame's red zone** (`STACK_SKIP` 128, lib.rs:1822) is x86_64's; harmless elsewhere.

### The kernel

- **Page tables** (kernel64/src/paging.rs): one `PageTables` over `Format` (paging.rs:272-301). The entries are u64, and the tree's shape is computed: `levels()` from `va_bits()` and `index_bits()` (paging.rs:325-355), and a root narrower than a full table already handled (`index`, paging.rs:366-371, written for AArch64's 16 and 64 KiB pages). The 32-bit formats:
  - **i686 PAE**: 8-byte entries, 3 levels, the root (PDPT) 4 entries. With `va_bits` 32 and `index_bits` 9, the existing arithmetic gives 3 levels and a 2-bit root. The leaf and table bits are x86_64's own, NX at bit 63 included. Different:
    - The four PDPT entries take only P, PWT and PCD; RW, US and NX there are reserved and fault at `mov cr3`. The permissive table entry (paging.rs, `table_entry`) would be refused.
    - CR3 holds 32 bits: the root must be in a frame below 4 GiB, 32-byte aligned.
  - **i686 without PAE**: 4-byte entries, 2 levels of 1024. Does not fit u64 entries.
  - **ARMv7 LPAE** (long descriptors): 8-byte entries, 3 levels, a first level of 4 (or 2 with a TTBR0/TTBR1 split), two roots as AArch64's (`shares_kernel_root` false, paging.rs:381). It fits the same way PAE does.
  - **ARMv7 short descriptors**: a first table of 4096 (16 KiB), second of 256 four-byte entries. Does not fit.
  - **Sv32**: 2 levels of 1024 four-byte entries. Does not fit: `PageTables` reads and writes u64 entries, so Sv32 needs the entry width as a parameter of the format.
- **The direct map** (mm.rs:64-75):
  - DIRECT_MAP at 0xFFFF_8000_0000_0000, every frame reached through `phys_to_virt` (memory/addr.rs:110-123): 107 uses in 26 files - process.rs 16, ipc.rs 16, memory_object.rs 11, mm.rs 7 ...
  - The heap's window is 256 MiB (HEAP_MAX), MMIO's 1 GiB (MMIO_SIZE), kernel stacks' 1 GiB (mm.rs:939-941, 64 KiB slots), and 256 CPUs (smp.rs:25).

  On 32 bits the kernel has 1 or 2 GiB of address space in all. All of memory cannot be mapped, and those windows do not fit.
- **The frame allocator** (memory/frame.rs:51-63) keeps a bitmap of u64 words and counts in `usize`. 64 GiB of PAE memory is 16 M frames, which fits a 32-bit `usize`. `PhysAddr` is u64 (memory/addr.rs). No change needed for the width; what changes is that a frame above the direct map is not reachable without a temporary mapping.
- **u64 arithmetic in hot paths:**
  - `clock::monotonic` divides in u128 on every call (clock.rs:142). On 32 bits that is a call to `__udivti3`, tens of times slower: it wants a multiply-and-shift computed once per rebase.
  - The scheduler's `vruntime.fetch_add` (sched.rs:1395) becomes a `cmpxchg8b` loop on i686: fine.
- **The ELF loader** takes ELF64 only (elf.rs:441: `file[4] != 2` refused) and knows x86_64, AArch64, RISC-V and LoongArch (elf.rs:364-389). 32-bit programs are ELF32, and their relocations are R_386_RELATIVE (8) and R_ARM_RELATIVE (23).
- **The thread pointer** is `Option<u64>`/`u64` through the contract (arch/x86_64/context.rs:366, 375). On i686 it is a segment base: a GDT entry per CPU, rewritten on each switch, loaded into GS. On ARMv7 it is TPIDRURO; on RV32 `tp`. The u64 is truncated by the arch code only.
- **System call entry** per CPU: `int 0x80` on i686 (`sysenter` later: it loses the return address and stack, which the program must save); `svc #0` on ARMv7; `ecall` on RV32.

### User space and libc

- **Rust programs**: user's library and its crates build for i686 but for `syscall6` (above).
- **libc's headers are LP64:**
  - `int64_t`/`uint64_t` are `long` (libc/include/stdint.h:18, 22).
  - `time_t` is `long` (time.h:18, sys/types.h:44).
  - `off_t` is `long` (sys/types.h:18).
  - `LONG_MAX` is written out as 2^63-1 (limits.h:35).
  - `jmp_buf` is per CPU, of `long` (setjmp.h:24-28).

  `ssize_t` and `intptr_t` as `long` (stdio.h:156, sys/types.h:14, stdint.h:43) are right on ILP32 too. libc's C files use `long` 421 times, to be read for "long is 64 bits".
- libc calls the kernel only through `taaj` (libc/Cargo.toml:16), so the system-call change is one place for C too.

## The design

**One ABI for 32 and 64 bits: u64 on the wire everywhere, as it nearly is.** A separate 32-bit ABI would double every protocol and every test for no gain. The messages, the request blocks, the IDL and the time are already fixed-width. What changes:

1. **The trap convention on 32-bit CPUs: the number in a register, the six arguments as a block of six u64s in memory, its address in a register, the 64-bit answer in a register pair.**

   | CPU | instruction | number | the block's address | answer |
   |---|---|---|---|---|
   | i686 | `int 0x80` | eax | ebx | edx:eax |
   | ARMv7 | `svc #0` | r7 | r0 | r1:r0 |
   | RV32 | `ecall` | a7 | a0 | a1:a0 |

   The entry copies the 48 bytes in (one `copy_from_user`) and calls the same `dispatch(number, args)`. The calls with most traffic (CALL, REPLY_RECEIVE) already read a request block from memory, so the extra copy is small beside what they do. Splitting each argument into register halves was rejected: the registers are too few (14 words), and which arguments are 64-bit would become per-call knowledge.
2. **Every `#[repr(C)]` structure of the ABI is all u64, or has its offsets pinned** (k175-1 adds the assertions). A new one that does not compile on i686 is caught by k175-1's check.
3. **Per-width constants in abi:** `USER_END`, `stack::TOP`, `stack::MAX`, and the kernel's `MAPPING_AREA`/`PROGRAM_AREA`, chosen by `target_pointer_width`. Programs read them from abi, so a program built for 32 bits gets its own. Proposed: USER_END 0x8000_0000, stack TOP 0x7FFF_0000, stack MAX 256 MiB, programs from 4 MiB, mappings 0x4000_0000-0x7000_0000.
4. **Pointers the kernel returns stay below USER_END**, which on 32 bits is below 4 GiB: the casts in programs are right by construction. The kernel's checks of user pointers already compare against the user end; on 32 bits `as usize` of a checked pointer cannot truncate.

**The kernel's memory: a 2 GiB / 2 GiB split, a direct map of the low memory, temporary mappings for the rest.**
- **The split.** The kernel's half is the root's upper half (`kernel_slots`, paging.rs:374), which with PAE's 4-entry root is entries 2 and 3: the 2/2 split falls out of the code as it is. With LPAE it is TTBCR.T1SZ = 1. 3/1 (Linux's default) leaves the kernel 1 GiB and would need a kernel-slots rule of its own. Programs get 2 GiB, more than the 1 GiB ELF limit (elf.rs:52).
- **The kernel's 2 GiB** (i686 and ARMv7):

  | From | To | Size | What |
  |---|---|---|---|
  | 0x8000_0000 | 0xD000_0000 | 1.25 GiB | the direct map of the first 1.25 GiB of memory ("low memory"); the kernel's image in it, linked at 0x8010_0000 (physical 1 MiB), so KERNEL_WINDOW = DIRECT_MAP as Linux's PAGE_OFFSET |
  | 0xD000_0000 | 0xE000_0000 | 256 MiB | the heap (HEAP_MAX as now) |
  | 0xE000_0000 | 0xE800_0000 | 128 MiB | kernel stacks: 2048 slots of 64 KiB |
  | 0xE800_0000 | 0xF800_0000 | 256 MiB | MMIO |
  | 0xF800_0000 | 0xFFC0_0000 | ~124 MiB | temporary mappings: per CPU, a few slots each |
  | 0xFFC0_0000 | | 4 MiB | guard |

  MAX_CPUS becomes 32 on 32 bits.
- **Memory above low memory ("high memory")** is reachable only through a temporary mapping: `kmap(frame) -> guard`, a per-CPU slot, the guard unmapping it with a local flush. Of `phys_to_virt`'s 107 uses, the page tables', the heap's and the kernel's own frames must come from low memory (an allocator zone), and the rest - program pages, memory objects, IPC copies - go through `kmap`. The first boot does not need it: **step 1 of the memory model is to use low memory only**, the rest of the RAM left out with one line in the log. QEMU's `-m 1G` fits whole. High memory is a later step, and it is in mm.rs, memory_object.rs and process.rs: the tester's area today, so it waits for that work to land.
- **The page tables:** `Format::X86Pae` and `Format::ArmLpae`, 8-byte entries over the existing tree code, with:
  - PAE's PDPT entries written with P only;
  - its root from a frame below 4 GiB;
  - the PDPT's four entries loaded by `mov cr3` (no per-entry flush: they are cached at load).

  Sv32 needs the entry width as a parameter of `PageTables`; it is RV32's step, not before.
- **Atomics:** on i686 and ARMv7, `AtomicU64` as it is. On RV32 none exist. The kernel's 458 uses would need a type of the kernel's own (a lock-backed 64-bit cell where the CPU has none), and the log and trace rings a layout a 32-bit reader can trust (a sequence word, or 32-bit counters). That is RV32's step, and a decision (below).
- **Dropped on 32-bit:**
  - i686 without PAE: every CPU since the Pentium Pro has PAE, NX needs it, and the old C++ kernel ran without paging tricks.
  - ARMv7 without LPAE: Cortex-A8/A9; the Cortex-A7, A15 and A17 have it - the Raspberry Pi 2 and QEMU's `virt` with `cortex-a15`.
  - Five-level paging, LA57, and every window sized for terabytes: x86_64-only already.
  - Hibernation's and the crash record's assumptions about a direct map of all memory: checked in the port, not before.

**E7:** the old C++ kernel is not booted again. This port supersedes it, and E7 becomes "retired officially". The old kernel's multiboot-1 header and its link at 1 MiB are the model for i686's entry, which is booted by QEMU's own `-kernel` (multiboot 1 takes an ELF32) or GRUB, with no UEFI firmware needed. The old code can then leave TheKernel's top directory. That is the user's word to give (below).

## The order

**i686 first, then ARMv7-A, then RV32.** Why i686 first:
- **Its page tables fit the tree code with the fewest changes.** PAE has x86_64's entry bits, NX included, 8-byte entries, and a narrow root that `index` already handles.
- **Its drivers are the PC's, shared by path:** COM1 serial, PIC, PIT, local APIC and I/O APIC, PCI configuration through 0xCF8/0xCFC, e1000 and virtio-pci.
- **It is booted without firmware:** QEMU's `-kernel` takes a multiboot-1 ELF32, as the old kernel was booted.
- **It has 64-bit atomics** (`cmpxchg8b`). The kernel's library already builds for it but for one cfg.
- qemu-system-i386 is installed on the tester's machine.

ARMv7 second: LPAE fits as PAE does, and the GIC, PL011, virtio-mmio and the device tree are AArch64's. RV32 last: Sv32's 4-byte entries need the tree's entry width as a parameter, and it has no 64-bit atomics at all.

| Step | What | Size | Verified by |
|---|---|---|---|
| k175-1 | The i686 targets (kernel soft-float, programs SSE2); abi's layouts pinned; the 32-bit trap convention in abi's documentation and `taaj::syscall6` for i686; the two 64-bit constants (heap, taajfs); `make check-i686` | S | builds, host tests |
| k175-2 | `Format::X86Pae` in paging.rs, with the host tests every format has | M | host tests |
| k175-3 | The ELF32 loader (class 1, EM_386, R_386_RELATIVE), host-tested | M | host tests |
| k175-4 | The 32-bit memory layout: mm.rs's windows per width, abi's per-width constants, low memory only, `clock::monotonic` without u128 | M | builds, host tests; needs the tester's memory work merged first |
| k175-5 | `arch/x86/` (i686): the multiboot-1 entry, the 32-bit GDT, TSS and IDT, `int 0x80` with the argument block, the context switch, the thread pointer through GS, the shared PC drivers; `boot_i686`; `make kernel-i686` | L | the tester's boot: to the shell's prompt |
| k175-6 | Programs for i686: user's programs, libc's headers for ILP32 (int64_t `long long`, time_t and off_t 64-bit, LONG_MAX, jmp_buf), ports later | L | builds; the tester's boot |
| k175-7 | ARMv7-A LPAE: `Format::ArmLpae`, `arch/arm/`, the AArch64 drivers by path | L | the tester's boot |
| k175-8 | High memory: temporary mappings, an allocator zone for low memory | L | the tester's boot with more than 1.25 GiB |
| k175-9 | RV32: Sv32 (entry width a parameter), the 64-bit atomics replacement, the rings' layout | XL | the tester's boot |

## Risks

- **Silent truncation.** `as usize` of a u64 compiles on 32 bits and drops the high half. The builds above find constants, not these. Where it matters: lengths and offsets from programs (checked against limits before the cast, mostly), file offsets over 4 GiB (taajfs files reach 145 GiB, format.rs:827), physical addresses above 4 GiB with PAE, and `pointer as u64` from the kernel back to a program. Each step greps its own files for `as usize` and checks every one.
- **i686's u64 alignment of 4.** A structure shared with another CPU or with the disk, written with `#[repr(C)]` and a u32 before a u64, moves on i686. On-disk formats here are encoded by hand (`to_le_bytes`), so the risk is in repr(C) types and `transmute`. k175-1's check catches it in abi only.
- **The 48-byte copy on every system call** and `cmpxchg8b` loops cost something; not measured until a boot.
- **PAE's oddities** (the PDPT's reserved bits, the root below 4 GiB, the PDPT cached at CR3 load) are exactly what host tests cannot show; the first boot does.
- **Hard float on i686 programs** (SSE2, as x86_64's programs): drops CPUs without SSE2 (before the Pentium 4). The kernel stays soft-float.
- **libc's ILP32 headers change the size of `long`** for every C port; ports that assume LP64 (sizeof(long) == 8) show up only when built.
- **RV32 may never be worth it** without 64-bit atomics: the lock-backed replacement is slower and touches 78 kernel files.

## Decisions for the user

None blocks k175-1, which only builds. Before the steps named:
1. **E7: retire the old C++ kernel officially** (recommended), and remove it from TheKernel's top directory once i686 boots. Before k175-5.
2. **PAE-only on i686 and LPAE-only on ARMv7** (recommended): drops pre-1995 PCs and the Cortex-A8/A9. Before k175-2.
3. **The 2/2 split** (recommended) rather than 3/1: programs get 2 GiB. Before k175-4.
4. **RV32**: build it with a lock-backed 64-bit cell and a new layout for the log and trace rings, or leave RV32 out of K175. Before k175-9.

## Bugs

None in this entry. The measure found two 64-bit constants that do not compile for 32 bits (heap's `FREED`, taajfs's `MAX_FILE_SIZE8`); k175-1 fixes them.

## What is still missing

- Everything from k175-2 on.
- user's programs (the binaries, 676 `as usize`) and libc are not yet built for i686.
- ARMv7 was measured on abi only.
- The kernel's binary half (main.rs and `arch/`) was not built for any 32-bit target: it needs `arch/x86/`.
- The silent truncations are counted, not read.

## Testing note

- **Nothing to boot**: this entry is documentation. Nothing was booted for it (another process runs the boot tests).
- The measures above can be repeated with k175-1's `make check-i686`, and by hand with `RUSTC_BOOTSTRAP=1 cargo build -Zbuild-std=core --target armv7a-none-eabi` (and `riscv32imac-unknown-none-elf`) in `kernel/abi`.
