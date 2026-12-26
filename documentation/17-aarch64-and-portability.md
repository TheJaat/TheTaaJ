# 17. AArch64 and portability

TheTaaJ runs on two kinds of CPU: x86_64 (the PC) and AArch64 (64-bit Arm, on QEMU's `virt` machine). This chapter is about the second one, and about what it took to make one kernel, one set of services and one C library run on both. It covers how an AArch64 CPU is privileged (exception levels), how the machine describes itself (the device tree), page tables written in two formats by one implementation, Arm's interrupt controller (the GIC) and the timer built into every CPU, entering and leaving programs (`eret` and `svc`), starting other CPUs through firmware (PSCI), devices that sit at fixed addresses with no bus to ask (virtio-mmio), the serial port that is the machine's terminal (PL011), C on a CPU where `char` is unsigned, PCI Express on AArch64, the written port contract, byte order, the "tier 1" promise, and finally five-level paging and AArch64's bigger pages. Read [Booting](02-booting.md), [The x86_64 CPU](03-x86_64-cpu.md) and [Memory](04-memory.md) first: this chapter contrasts with them often and does not repeat them. [Threads and scheduling](05-threads-and-scheduling.md), [Processes and system calls](06-processes-and-system-calls.md) and [Drivers and devices](09-drivers-and-devices.md) are useful background for the middle sections.

A note on numbers: the journal entries this chapter is built on are 050 to 061 (the port itself, "Era 3"), and 192, 232, 294, 306, 325, 346 and 350 (later work on portability). Items in the project's plan are named like `K160`; those names appear here as they appear in the code.

---

## Exception levels and the first instructions

### The idea

Every modern CPU separates code that may do anything from code that may not. The privileged code (the kernel) can change page tables, mask interrupts and talk to devices; the unprivileged code (programs) can only compute and ask the kernel for things. x86 calls these levels **rings** (ring 0 for the kernel, ring 3 for programs; see [chapter 3](03-x86_64-cpu.md)). Arm calls them **exception levels**, numbered upwards with privilege:

```
EL3   firmware ("secure monitor")      most privileged
EL2   hypervisor (runs virtual machines)
EL1   operating-system kernel
EL0   programs                         least privileged
```

An **exception** on Arm means any event that makes the CPU stop what it was doing and jump to a handler: a fault, a system call, an interrupt. Taking an exception can only move *up* a level or stay at the same one. Coming back down happens through one instruction, `eret` ("exception return"), which loads the program counter from a register called `ELR_ELn` (exception link register) and the CPU state, including the level, from `SPSR_ELn` (saved program status register).

There is no instruction "go to EL1". To lower privilege, a kernel writes the two registers itself and executes `eret`: it "returns" from an exception that never happened. x86 does the same with `iretq` when it first enters a program.

Two more AArch64 facts shape the first instructions:

- CPU configuration lives in **system registers**, read with `mrs` and written with `msr`. A system register name ends with the level that owns it: `SCTLR_EL1` is the system control register of EL1. Each level has its own copy.
- Arm code is easy to make **position-independent**: instructions like `adr` ("the address of the label 40 bytes back") and `adrp` ("the 4 KiB page 5 pages after the one I am in") compute addresses relative to the program counter. Such code runs correctly at any address, even one it was not linked for.

### An analogy

A building with four floors: the owner's office at the top (EL3), the building manager (EL2), the tenant company's management (EL1) and the staff (EL0). You can always go up by ringing a bell at the right desk. You can only go down by being sent down, with a slip saying which floor and which room. A kernel that starts on the manager's floor writes itself such a slip and sends itself down. Where the analogy fails: the floors are not places but modes of the same CPU, and the "slip" is two registers.

### How TheTaaJ does it

The kernel is linked to run at `0xFFFFFFFF80080000` (high in the address space) but a loader puts it wherever there is memory (on QEMU `virt`, at `0x40080000`) and jumps to its first byte with the MMU off. So the first part of the kernel is one block of assembly in `arch/aarch64/entry.rs`, written only with position-independent instructions. It does five things: come down to EL1 if entered at EL2, zero `.bss`, build page tables, turn the MMU on and jump high, and call Rust.

Coming down from EL2 is a macro, because the other CPUs (see the PSCI section) need it too:

`kernel/kernel64/src/arch/aarch64/entry.rs:153-181`
```asm
    .macro leave_el2
    mov     x1, #(1 << 31)
    msr     hcr_el2, x1             // EL1 is 64-bit; nothing it does traps to EL2
    mov     x1, #3
    msr     cnthctl_el2, x1         // EL1 may use the timer and its counter
    msr     cntvoff_el2, xzr        // ...which reads the same as EL2's
    mov     x1, #0x33ff
    msr     cptr_el2, x1            // floating point does not trap to EL2
    msr     hstr_el2, xzr
    // If the interrupt controller is one the CPU talks to through its
    // own registers (GIC version 3), EL2 decides whether EL1 may use
    // them. It may.
    mrs     x1, id_aa64pfr0_el1
    ubfx    x1, x1, #24, #4
    cbz     x1, 8f
    mrs     x1, s3_4_c12_c9_5       // ICC_SRE_EL2
    orr     x1, x1, #0xf            // registers on, at EL2 and for EL1
    msr     s3_4_c12_c9_5, x1
    isb
8:
    ldr     x1, ={control_off}
    msr     sctlr_el1, x1           // EL1 starts with its MMU off
    mov     x1, #0x3c5              // "came from": EL1, its own stack pointer, interrupts off
    msr     spsr_el2, x1
    adr     x1, 9f
    msr     elr_el2, x1             // "return" to the next instruction
    eret
9:
    .endm
```

The last five instructions are the forged return: `SPSR_EL2` says "the exception came from EL1, interrupts off", `ELR_EL2` points at label `9`, and `eret` lands there, at EL1. The GIC lines were added in entry 054, when version 3 of the interrupt controller needed EL2's permission for EL1 to use its registers.

A kernel at EL3 hangs on purpose (`b.ne .Lhang` in the code that reads `CurrentEL`): leaving EL3 is firmware's work and differs per board.

Turning the MMU on is the moment where position independence matters most:

`kernel/kernel64/src/arch/aarch64/entry.rs:392-419`
```asm
    // ---- 4. the MMU -------------------------------------------------
    ldr     x1, ={memory_kinds}
    msr     mair_el1, x1
    mrs     x1, id_aa64mmfr0_el1    // how many bits of physical address this CPU has
    and     x1, x1, #0xf
    mov     x2, #5
    cmp     x1, x2
    csel    x1, x1, x2, ls          // ...but no more than the tables can express
    ldr     x2, ={translation}
    orr     x2, x2, x1, lsl #32
    msr     tcr_el1, x2
    adrp    x1, boot_root_low
    msr     ttbr0_el1, x1
    adrp    x1, boot_root_high
    msr     ttbr1_el1, x1
    isb                             // "the registers above are set: use them from here"
    tlbi    vmalle1                 // forget any translation remembered from before
    dsb     nsh
    isb
    ldr     x1, ={control_on}
    msr     sctlr_el1, x1
    isb
    // The MMU is on. This instruction was fetched through the low
    // mapping. The next loads an address as the linker wrote it - a
    // high one - and goes there.
    ldr     x1, =.Lhigh
    br      x1
.Lhigh:
```

The instruction right after `msr sctlr_el1` is fetched from the same physical address as before (`0x4008....`). That only works because the start code also maps the GiB the image is in *to itself* in the low half (`boot_root_low`). Entry 050 calls this the real reason for an identity mapping at boot: one instruction. Then `ldr x1, =.Lhigh` loads the address the linker wrote, a high one, and from that instruction on the kernel runs where it was built to run.

The `{memory_kinds}`, `{translation}` and `{control_on}` in braces are not assembly: they are Rust constants passed into `global_asm!` with `const`. They are defined in the kernel's library (`kernel64::aarch64`), which is compiled for the host and unit-tested. For example:

`kernel/kernel64/src/aarch64.rs:128-135`
```rust
pub const fn translation_control(physical_range: u64) -> u64 {
    let range = if physical_range > 5 { 5 } else { physical_range };
    let size = 16; // 64 - 48
    let (low_granule, high_granule) = granule_codes(crate::memory::addr::PAGE_SIZE);
    let low = size | 1 << 8 | 1 << 10 | 0b11 << 12 | low_granule << 14; // TTBR0: size, cached, shared, granule
    let high = size << 16 | 1 << 24 | 1 << 26 | 0b11 << 28 | high_granule << 30; // TTBR1 likewise
    low | high | range << 32
}
```

A `const fn` is a function the compiler can run while compiling, so its result can be baked into assembly as a number. Because it lives in the library, `cargo test` on the PC checks the bits against the values in Arm's manual before any CPU sees them.

Exceptions on AArch64 also differ from x86. x86 has a table of 256 *addresses* (the IDT) and pushes a frame on the stack. AArch64's vector table, pointed at by `VBAR_EL1`, is a table of *code*: 16 slots of 128 bytes each (four kinds of event from four places), and the CPU pushes nothing. It puts the return address in `ELR_EL1`, the old state in `SPSR_EL1`, the reason in `ESR_EL1` (the **syndrome**) and, for a bad address, the address in `FAR_EL1`. TheTaaJ's slot uses four instructions:

`kernel/kernel64/src/arch/aarch64/vectors.rs:79-85`
```asm
    .macro vector number
    .balign 0x80
    sub     sp, sp, #272
    stp     x0, x1, [sp]
    mov     x0, #\number
    b       exception_common
    .endm
```

`exception_common` saves the rest of the 31 registers and calls the Rust function `exception(vector, &mut frame)`. The syndrome is decoded by `kernel64::aarch64::Syndrome`, which says at which table level a page walk gave up:

`kernel/kernel64/src/aarch64.rs:270-279`
```rust
        let status = (self.0 & 0x3F) as u8;
        let level = status & 0b11;
        let cause = match status >> 2 {
            0b0000 => Cause::AddressTooLarge { level },
            0b0001 => Cause::NotMapped { level },
            0b0010 => Cause::NotYetAccessed { level },
            0b0011 => Cause::NotAllowed { level },
            _ => Cause::Other(status),
        };
        Some(Abort { from_user: class == 0x20 || class == 0x24, access, cause })
```

One trap from entry 050: after a `brk` (breakpoint) the saved address is the `brk` itself, not the next instruction as on x86. Returning there takes the exception again, for ever. Every AArch64 instruction is 4 bytes, so the handler does `frame.elr += 4` (`vectors.rs:488`).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The tables before Rust | Built in assembly | *In Rust, called before the MMU is on.* Rust code may hold absolute addresses (a jump table, a `static` pointing at another); it would run until the day the compiler chose to use one. |
| Load address | Found at run time; only "0x80000 into a 2 MiB step" is fixed | *Link for QEMU's 0x40080000.* One line shorter, and wrong on the first real board. |
| Where constants live | In the library, passed to the assembly with `const` | *Written in the assembly as numbers.* Then no test ever looks at them. |
| The low mapping | Only the GiB of the image and of the device tree | *All of the first 4 GiB, as on x86.* On `virt` the first GiB is devices; mapping devices as ordinary cached memory invites the CPU to read them ahead of need. |
| Exception at EL3 | Hang | Leaving EL3 is firmware's work, and differs per board. |
| One crate or two | The same crate, `cfg` on the modules not yet ported (entry 050) | *A separate `kernel-aarch64` crate.* It would start clean and grow a second copy of everything. |

### See it work

On the host machine, in the repository, `make run-aarch64` builds the AArch64 kernel and starts it in QEMU (`-M virt -cpu cortex-a72 -smp 4`). Leave QEMU with Ctrl+A, then X. The boot test (`kernel/kernel64/scripts/aarch64-test.sh`) requires these lines on every boot:

```
Hello from TheTaaJ!
64-bit kernel on AArch64, kernel_main at 0xffffffff80......
[cpu] exception vectors loaded
[cpu] breakpoint at 0xffffffff80...... - continuing
[cpu] resumed after the breakpoint - exceptions round-trip
[cpu] Arm Cortex-A72 (id 0x410fd083), at exception level 1; the loader entered at level 1, with the MMU off
```

To see the drop from EL2, start the machine with virtualization on: `make run-aarch64 RUN_A64="-M virt,virtualization=on"`. The `[cpu]` line then ends `the loader entered at level 2, with the MMU off`.

Host tests of the syndrome decoder and the register values: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu aarch64` (13 tests in `aarch64.rs`; a few seconds once built).

`make aarch64-test` runs all the automated AArch64 boots (34 of them by entry 350's count, plus six fault kernels such as `Image-fault-null`, which in entry 053 printed `*** CPU EXCEPTION 0x25: data abort` and `kernel read at 0x0: not mapped (the level 0 table has no entry)`). It ends `aarch64-test: all passed`.

### Read more

- [050 First words on AArch64](../docs/journal/050-first-words-on-aarch64.md)
- [the port contract](../docs/port-contract.md), section 1, "Starting"

---

## Being loaded: the Image header, a UEFI loader, and the boot menu

### The idea

A **boot loader** puts a kernel in memory and jumps to it. The kernel and the loader must agree on a **boot protocol**: the file format, where it goes, in what CPU state it is entered and what information is handed over. On the PC, TheTaaJ uses its own loader and its own protocol (a `TaajBootInfo` structure; see [Booting](02-booting.md)). On AArch64 there is a widespread protocol that the Linux kernel made standard: a flat image (just the bytes, no ELF), beginning with a 64-byte header, loaded at a 2 MiB boundary plus an offset the header asks for, entered at its first byte with the MMU off and the address of a device tree in register `x0`. QEMU's `-kernel`, U-Boot and the Raspberry Pi's firmware all speak it.

**UEFI** is the firmware interface most PCs and many Arm servers use. A UEFI application runs with the MMU on, caches on and every address mapped to itself, and the firmware still owns the machine until the application calls `ExitBootServices`.

### An analogy

A standard shipping container: any port crane can lift it because the corners are in standard places. TheTaaJ's AArch64 kernel is packed as such a container, so cranes it has never met (QEMU, U-Boot) can load it. Where it fails: a container does not care how the crane was standing; a kernel cares a lot (MMU off, caches clean, a device tree in `x0`).

### How TheTaaJ does it

The header's first field must also be the first instruction, so it is a jump over the rest:

`kernel/kernel64/src/arch/aarch64/entry.rs:183-194`
```asm
    .global _start
_start:
    b       .Lbegin                 // "code0": over the header
    .long   0                       // "code1"
    .quad   {text_offset}           // how far into a 2 MiB step to load this
    .quad   __image_size            // how much memory it needs, .bss included
    .quad   {header_flags}          // little-endian, the page size, anywhere in memory
    .quad   0
    .quad   0
    .quad   0
    .ascii  "ARM\x64"               // the magic number loaders look for
    .long   0
```

The build makes the ELF file and then `llvm-objcopy -O binary` writes the section bytes. A flat image carries no bytes for `.bss`, so the kernel zeroes it itself; entry 050 found that QEMU's memory starts as zeroes, which made a missing zeroing loop invisible, and added a boot called `dirty` that fills `.bss` with random bytes first.

Entry 061 added TheTaaJBoot's second UEFI loader, `BOOTAA64.EFI` (`bootloader/src/boot/uefi/aarch64.c`). It reads `\kernel\Image`, copies it to a 2 MiB boundary plus the header's offset, finds the device tree among UEFI's configuration tables, exits boot services, writes a copy of the tree that lists the memory the firmware keeps (its runtime services) in the tree's reserved-memory list, and then turns the MMU off and jumps:

`bootloader/src/boot/uefi/aarch64.c:434-458`
```c
__attribute__((naked, noreturn)) static void EnterKernel(uint64_t Entry, uint64_t Tree)
{
    __asm__(
        "msr    daifset, #0xf\n\t"      /* no interrupts of any kind */
        "mov    x10, #5\n\t"            /* the MMU (bit 0) and the data cache (bit 2) */
        "mrs    x9, CurrentEL\n\t"
        "cmp    x9, #8\n\t"             /* level 2? (the level is in bits 2-3) */
        "b.eq   1f\n\t"
        "mrs    x9, sctlr_el1\n\t"
        "bic    x9, x9, x10\n\t"
        "msr    sctlr_el1, x9\n\t"
        "b      2f\n\t"
        "1:\n\t"
        "mrs    x9, sctlr_el2\n\t"
        "bic    x9, x9, x10\n\t"
        "msr    sctlr_el2, x9\n\t"
        "2:\n\t"
        "isb\n\t"
        "mov    x4, x0\n\t"
        "mov    x0, x1\n\t"
        "mov    x1, xzr\n\t"
        "mov    x2, xzr\n\t"
        "mov    x3, xzr\n\t"
        "br     x4\n\t");
}
```

`naked` means the compiler adds no prologue (no stack use): once the data cache is off, a value just written to the stack may not be what a read finds. Before this, the loader writes the kernel image and the new tree out of the data cache, line by line (`dc cvac`).

When entry 061 broke the loader on purpose by leaving the MMU on, nothing failed: the kernel's first instructions are all relative and build their own tables. So the kernel now records whether its loader left the MMU on (bit 0 of `SCTLR_EL1` or `SCTLR_EL2`, kept in `x22` at `entry.rs:207-214`) and prints `with the MMU off` or not; the tests require "off" for every loader.

QEMU's UEFI firmware for `virt` describes the machine with ACPI by default and then offers no device tree. TheTaaJ reads no ACPI on AArch64, so the machine must be started with `-M virt,acpi=off`; otherwise the loader stops with `TheTaaJBoot: the firmware has no device tree to give (on QEMU: start the machine with -M virt,acpi=off)`.

Entry 294 brought the PC's boot menu to this loader. If the partition has `\kernel\menu.cfg`, the loader lists it (number keys, Enter, a timeout, "e" to edit). A kernel on AArch64 gets no boot-information block, so the chosen command line goes where every AArch64 kernel looks: the device tree's `/chosen` node, property `bootargs`. The loader rewrites the tree's structure block token by token to put `bootargs` first in `/chosen` (or makes a `/chosen` if there is none). The kernel reads it in `Machine::read`:

`kernel/kernel64/src/devicetree.rs:1110-1114`
```rust
        machine.serial = Machine::find_serial(tree);
        if let Some(line) = tree.find("/chosen").and_then(|chosen| chosen.text("bootargs")) {
            machine.command_line = CommandLine::new(line);
        }
        machine
```

`and_then` chains two steps that can each fail (`Option`): find the node, then its text property. `if let Some(line) = ...` runs the body only if both succeeded. The kernel passes the line to init as the message `cmdline`, as on the PC ("recovery" starts without the network).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to be loaded | A flat image with the Linux AArch64 header | *An ELF file through `-kernel`.* QEMU jumps to the ELF entry, a high address, with the MMU off, and passes no device tree in `x0`. *My own UEFI loader first.* Two unknowns at once (entry 050). |
| Loader protocol (entry 061) | The standard one: flat image, MMU off, tree in `x0` | *`TaajBootInfo`.* QEMU, U-Boot and the Raspberry Pi's firmware could then not start the kernel. |
| Firmware's memory (entry 061) | Written into the tree's reserved list | *The kernel reads the UEFI map.* A second source of truth about memory, for one loader. |
| No device tree (entry 061) | Say so and stop | *Read ACPI.* A large piece of work, for a machine that offers a tree when asked. |
| Command line (entry 294) | `/chosen` `bootargs` in the rewritten tree | The kernel is given no boot-information block on AArch64 (inferred from the entry's "why"). |

### See it work

- `make run-aarch64-uefi` (host): QEMU's UEFI firmware, then `TheTaaJBoot (UEFI, AArch64)`, `firmware at exception level 1 - exiting boot services`, `Hello from TheTaaJ!`, three `[tree] reserved` lines, and the shell. Needs `qemu-efi-aarch64`.
- `make aarch64-uefi-test` (host): three boots through the loader. It checks `the loader entered at level N, with the MMU off`, that the number of reserved ranges the loader wrote equals the number the kernel read, and that with ACPI on the loader refuses (`TheTaaJBoot: the firmware has no device tree to give`). Ends `aarch64-uefi-test passed`.
- `make aarch64-menu-test` (host): boots three times through the menu; the second boot chooses "2" and the kernel prints `  command line   recovery`. Logs in `build/aarch64/menu/boot-{1,2,3}.log`.

### Read more

- [050 First words on AArch64](../docs/journal/050-first-words-on-aarch64.md)
- [061 Every CPU, and a loader of my own](../docs/journal/061-every-cpu-and-a-loader-of-my-own.md)
- [294 The boot menu on AArch64](../docs/journal/294-boot-menu-a64.md)

---

## The device tree

### The idea

A kernel must know what hardware it runs on: how much memory and where, how many CPUs, where the interrupt controller and serial port are. There are three ways to learn it:

1. **Ask a bus.** PCI lets a kernel enumerate devices (see [Drivers and devices](09-drivers-and-devices.md)).
2. **Read firmware tables.** On a PC, ACPI tables describe the machine, and some of their answers are produced by running bytecode.
3. **Be told by a document.** The loader hands the kernel one block of bytes describing the whole machine: a **device tree**. Most Arm boards and all RISC-V ones do this.

A device tree is a tree of **nodes**; each node has a name and **properties**; a property is a name and some bytes. Four conventions carry nearly everything:

- **`compatible`**: what a device is, as a list of names from most exact to most general (`"arm,pl011", "arm,primecell"`). A driver looks for a name it knows.
- **`reg`**: where it is, as (address, size) pairs. How many 32-bit **cells** make an address or a size is said by the *parent* node's `#address-cells` and `#size-cells`.
- **`phandle`**: a number that identifies a node so another can point at it (a serial port's `clocks = <0x8000>` points at the node with `phandle = <0x8000>`).
- **`/chosen`**: the loader's own notes, such as `stdout-path` (the console) and `bootargs` (the command line).

The form the kernel receives is the **flattened device tree** (FDT, or DTB for "blob"): a header, a reserved-memory list of (address, size) pairs, a structure block (the tree as a stream of tokens: begin node, property, end node), and a strings block (each property name stored once). Every number is **big-endian** (most significant byte first), on every machine, because the format was born on PowerPC.

### An analogy

A building's floor plan handed to a new caretaker on the first day, rather than the caretaker walking the corridors knocking on doors (a bus scan) or phoning the architect (ACPI). It is quick to read and complete, but it cannot describe anything that changes after it was printed.

### How TheTaaJ does it

The reader is `kernel64::devicetree`, in the library so it is tested on the host. Two promises shaped it (entry 051).

**It allocates nothing.** The tree is read to find out where memory is, so it cannot use a heap. A `Node` is a position in the blob plus a few numbers:

`kernel/kernel64/src/devicetree.rs:304-324`
```rust
/// One node of the tree.
#[derive(Clone, Copy)]
pub struct Node<'a> {
    tree: Tree<'a>,
    /// As written: `memory@40000000`. The root's name is empty.
    pub name: &'a str,
    /// How many nodes are above this one; 0 for the root.
    pub depth: usize,
    /// Where in the structure this node's properties begin.
    offset: usize,
    /// How this node's own `reg` is to be read: its parent's
    /// `#address-cells` and `#size-cells`.
    address_cells: u32,
    size_cells: u32,
    /// Whether an address in `reg` is one the CPU can use as it
    /// stands. A bus can number its devices its own way and say, in
    /// `ranges`, how its numbers turn into its parent's; an empty
    /// `ranges` means "the same". This is true if every bus above the
    /// node says "the same". (Turning the numbers is not done yet.)
    pub direct: bool,
}
```

`'a` is a **lifetime**: the compiler's name for "as long as the blob is borrowed". `&'a str` inside `Node<'a>` says the name is a slice of the blob and cannot outlive it; the compiler refuses a program that keeps a node after its blob is gone. `#[derive(Clone, Copy)]` asks the compiler to generate copying, so a node can be passed around by value cheaply.

The walk must remember each ancestor's cell counts. Without a heap that is a fixed array, so there is a limit, `DEPTH_MAX = 16` (`devicetree.rs:149`); deeper nodes are skipped rather than recursed into. QEMU's tree is five deep.

**It trusts nothing.** No length from the blob indexes anything directly:

`kernel/kernel64/src/devicetree.rs:151-155`
```rust
/// The 32-bit big-endian number at `offset`, if it is inside `bytes`.
fn number(bytes: &[u8], offset: usize) -> Option<u32> {
    let four = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_be_bytes([four[0], four[1], four[2], four[3]]))
}
```

`bytes.get(range)` returns `None` where `bytes[range]` would panic. `checked_add` returns `None` where `+` would overflow. The `?` after each means "if this is `None`, return `None` from the whole function now". `u32::from_be_bytes` is the whole cost of big-endian.

`Machine::read(&tree)` makes one pass and fills a fixed-size summary: memory (nodes with `device_type = "memory"`), CPUs, the PL011 that `/chosen` names, its clock through a phandle, the GIC (`arm,gic-v3`, or `arm,cortex-a15-gic` and relatives for version 2), the timer's interrupts, PSCI's method, the virtio places, the PCI host bridge, reserved memory from both the header list and `/reserved-memory`. Nodes with `status = "disabled"` are not used. The firmware method, for example:

`kernel/kernel64/src/devicetree.rs:1018-1024`
```rust
            if node.is_compatible("arm,psci") || node.is_compatible("arm,psci-0.2") || node.is_compatible("arm,psci-1.0") {
                machine.firmware_call = match node.text("method") {
                    Some("hvc") => Some(FirmwareCall::Hvc),
                    Some("smc") => Some(FirmwareCall::Smc),
                    _ => None,
                };
            }
```

The tree is read before the first character is printed, because it says where the serial port is:

`kernel/kernel64/src/main.rs:384-394`
```rust
    // The device tree first, and silently: it says where the serial
    // port is, so nothing can be said until it has been read.
    let tree = arch::device_tree(device_tree).map(Tree::new);
    let machine = match &tree {
        Some(Ok(tree)) => Machine::read(tree),
        _ => Machine::default(),
    };
    let console_from_tree = arch::init_early_console(machine.serial);

    kprintln!();
    kprintln!("Hello from TheTaaJ!");
```

If there is no tree, or it names no serial port, the kernel falls back to QEMU `virt`'s address and says so: `no serial port with a clock described: using the one QEMU's virt machine has, as a guess`.

After the memory manager switches page tables (next section), the low addresses through which the tree was read are gone. The kernel reads the tree again through the direct map, under the same variable names (`main.rs:383-391`). A new `let` with an old name **shadows** the old variable, so the dead references can no longer be used by name.

Translating addresses through a bus's non-empty `ranges` is still not done; the code marks such nodes `direct = false` and ignores them rather than use a wrong address. QEMU's `virt` needs no translation; a Raspberry Pi would.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Parse into what | Nothing: nodes are positions in the blob | *A tree of structs with `Vec`s.* Needs the heap, which needs memory, which is what the tree is read to find. |
| Deep trees | A fixed limit of 16 levels; deeper nodes skipped | *Recursion.* The depth of the kernel's stack would be chosen by whoever wrote the blob. |
| A malformed blob | Every read is checked; the walk just ends | *Validate once, then trust.* Two passes that must stay in step for ever. |
| Bus address translation | Not done; such nodes marked and not used | *Assume addresses are the CPU's.* True on QEMU, silently wrong on the first real board. |
| No tree or no serial port | Fall back to QEMU `virt`'s address, and say so | *Stay silent.* The one case most needing a message would have none. |
| Where the summary lives | The library (`Machine`) | RISC-V uses the same trees, and it can be tested against real blobs on the host. |
| Test data | Two real QEMU trees in the repository, plus a builder for made-up ones | *Only made-up trees.* That would test my reading of the specification against my writing of it. |

### See it work

Every AArch64 boot prints the summary (checked by `aarch64-test.sh`). On `make run-aarch64`:

```
[tree] device tree at 0x4.......: ... bytes, version 17, .. nodes, the deepest 5 down
[tree] machine     "linux,dummy-virt"
[tree] memory      0x40000000 - 0x........ (... MiB)
[tree] cpus        4, with ids [0, 1, 2, 3]
[tree] serial      PL011 at 0x9000000, named as the console
[tree]             its clock runs at 24000000 Hz
[tree] interrupts  GIC version 2: shared part at 0x8000000, per-CPU part at 0x8010000
[tree] timer       interrupts 29 (secure), 30 (physical), 27 (virtual), 26 (hypervisor)
[tree] firmware    called with hvc
```

`make aarch64-test` also boots trees with something removed by `scripts/dtb-without.py` (no `stdout-path`: `the first one found`; no clock: the guess line above; no GIC `compatible`: `no controller that this kernel knows`), and trees with reserved memory added by `scripts/dtb-reserve.py`.

Host tests: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu devicetree` (31 tests in `devicetree.rs`, among them real QEMU trees cut short at every length and thousands of randomly damaged copies, none of which may panic; entry 051 says this takes a few seconds).

### Read more

- [051 The device tree](../docs/journal/051-the-device-tree.md)
- [053 One memory manager, two CPUs](../docs/journal/053-one-memory-manager-two-cpus.md) (reserved memory, reading the tree twice)
- [the port contract](../docs/port-contract.md), section 1, "AArch64 only: `device_tree(physical)`"

---

## Page tables in two dialects, one implementation

### The idea

A **page table** maps virtual addresses to physical ones (see [Memory](04-memory.md)). On both x86_64 and AArch64 (with 4 KiB pages) a 48-bit address is translated by a tree four levels deep: each table is one 4 KiB page of 512 eight-byte entries, nine bits of the address pick the entry at each level, and the last twelve bits are the offset in the page. An entry above the last level can map a big page (2 MiB or 1 GiB) instead of pointing to another table; Arm calls this a **block**.

The walk is the same on both CPUs. What differs is the meaning of the bits in one entry:

| Meaning | x86_64 | AArch64 |
|---|---|---|
| in use | bit 0 | bit 0 |
| a big page, not a table | bit 7 **set** | bit 1 **clear** |
| may be written | bit 1 **set** | bit 7 **clear** ("read-only" is the bit) |
| programs may use it | bit 2, needed at **every level** | bit 6, in the last entry only |
| shared by all address spaces | bit 8 set ("global") | bit 11 **clear** ("not global" is the bit) |
| may not be executed | bit 63 | **two** bits: 53 for the kernel, 54 for programs |
| a device, not memory | two cache bits | a number (bits 2-4) choosing a kind from the `MAIR_EL1` register |
| has been used | set by the CPU | **must be set by the kernel**, or the first use faults |

(table from entry 052)

AArch64 has two more differences that matter for an OS:

- **Two roots.** Addresses whose top bits are zero are translated through `TTBR0_EL1`, those whose top bits are one through `TTBR1_EL1`. The kernel's half and a program's half are separate trees.
- **Break before make.** An address must not go straight from one valid translation to a *different* valid one: there must be a moment with no translation, and the **TLB** (the CPU's cache of recent translations) must be told to forget in between. Otherwise the result is architecturally undefined.

Two related ideas: a **barrier** (`dsb`, data synchronisation barrier, waits until earlier memory writes have happened; `isb`, instruction synchronisation barrier, makes later instructions start afresh), needed because AArch64 does not promise that a just-written table entry is seen; and the `at` ("address translate") instruction, which asks the CPU to do a walk and report the result instead of faulting.

### An analogy

Two countries that use the same road map but write their road signs with opposite conventions ("no entry" on one side means "entry" on the other). One driver who knows both conventions is better than two drivers, as long as the person who checks the signs is a local. Where it fails: in this case the "local" is the CPU itself, and you can ask it directly with `at`.

### How TheTaaJ does it

`kernel64::paging` (shared by both CPUs and tested on the host) has one implementation of map, unmap, translate and address-space creation. Callers say what they want in the kernel's own vocabulary, `Flags`; a value of type `Format` says how a request becomes an entry:

`kernel/kernel64/src/paging.rs:220-234`
```rust
/// Which CPU's entries to write, and the shape of its tree (K162).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Four levels of 512.
    X86_64,
    /// x86_64 with five-level paging (LA57): one more level above,
    /// 57 bits of address; the same entries.
    X86_64La57,
    /// Four levels of 512, with TTBR1 for the kernel's half.
    AArch64,
    /// RISC-V with three, four and five levels of 512.
    Sv39,
    Sv48,
    Sv57,
}
```

An `enum` in Rust is a type whose value is one of a list of variants. In entry 052 it had two (`X86_64`, `AArch64`); entry 306 added the RISC-V shapes and LA57 (later sections). The AArch64 half of `leaf_entry` is where the bit table becomes code:

`kernel/kernel64/src/paging.rs:457-496`
```rust
            Format::AArch64 => {
                let user = flags.contains(Flags::USER);
                let mut entry = phys.as_u64() | a64::VALID | a64::ACCESSED;
                if size == PageSize::Size4K {
                    entry |= a64::TABLE_OR_PAGE;
                }
                if user {
                    entry |= a64::USER;
                }
                if !flags.contains(Flags::WRITABLE) {
                    entry |= a64::READ_ONLY;
                }
                if !flags.contains(Flags::GLOBAL) {
                    entry |= a64::NOT_GLOBAL;
                }
                // What x86 says with two cache bits: uncached is a
                // device; write-through alone is memory that must not
                // sit in the cache (a framebuffer).
                entry |= if flags.contains(Flags::NO_CACHE) {
                    a64::KIND_DEVICE
                } else if flags.contains(Flags::WRITE_THROUGH) {
                    a64::KIND_UNCACHED | a64::SHARED
                } else {
                    a64::SHARED
                };
                // Execution is allowed to at most one side: a page the
                // kernel may run is never runnable by programs, and the
                // kernel never runs a program's page.
                entry |= if flags.contains(Flags::NO_EXECUTE) {
                    a64::NO_KERNEL_EXECUTE | a64::NO_USER_EXECUTE
                } else if user {
                    a64::NO_KERNEL_EXECUTE
                } else {
                    a64::NO_USER_EXECUTE
                };
                if flags.contains(Flags::OWNED) {
                    entry |= a64::OWNED;
                }
                entry
            }
```

The three "opposite sense" bits (read-only, not-global, block) are each the kind of mistake that still boots, so the host tests compare against values worked out by hand from Arm's manual, written as numbers.

The difference of two roots is one function:

`kernel/kernel64/src/paging.rs:316-320`
```rust
    /// Whether every address space has the kernel's half in its own
    /// root. Not on AArch64: a second root register holds the kernel's.
    fn shares_kernel_root(self) -> bool {
        self != Format::AArch64
    }
```

On x86 every process's root must contain the kernel's upper half; on AArch64 nothing is copied.

`mm.rs` (frame allocator, kernel tables, direct map, heap) became shared in entry 053. It asks `arch::mmu` seven questions instead of assuming a PC: where the image is physically (`kernel_physical`), what the early tables reach (`early_reach`), whether NX exists, which early devices to carry over, how to install the kernel's tables, how to make new mappings visible (`commit_mappings`), and how to forget one page (`flush`). Memory beyond the early reach is handed to the allocator in a second go, after all page-table frames are taken from memory the early tables reach.

Installing the kernel's own tables is where break-before-make bites. The boot tables map the kernel with 2 MiB blocks; the new ones use 4 KiB pages with real permissions. The code doing the switch cannot have "no translation" for itself, so it runs from the low identity mapping while the kernel's half is switched off:

`kernel/kernel64/src/arch/aarch64/mmu.rs:179-190`
```asm
replace_kernel_tables:
    mrs     x9, tcr_el1
    orr     x10, x9, #(1 << 23)     // EPD1: look nothing up through TTBR1
    msr     tcr_el1, x10
    isb                             // the kernel's half no longer exists
    tlbi    vmalle1                 // forget every translation remembered
    dsb     nsh                     // ...and wait until that is done
    isb
    msr     ttbr1_el1, x0           // the new tables
    msr     tcr_el1, x9             // the kernel's half exists again
    isb
    ret                             // to a high address: the new tables' first use
```

`kernel/kernel64/src/arch/aarch64/mmu.rs:206-219`
```rust
pub unsafe fn install_kernel_tables(root: u64, _no_execute: bool) {
    // The routine's low address: where its bytes really are.
    let low = kernel_physical(replace_kernel_tables as *const () as u64);
    assert!(early_reach().contains(&low), "the kernel image runs over the end of the one GiB mapped low");
    // SAFETY: `low` is the routine's own code, seen through the low
    // mapping, which is executable; it takes one number and follows
    // the C convention as far as it uses anything (x0, x9, x10, x30).
    let replace: extern "C" fn(u64) = unsafe { core::mem::transmute(low as *const ()) };
    replace(root);

    // The low mapping has done its last job.
    // SAFETY: the caller promised nothing uses a low address.
    unsafe { low_half_off() };
}
```

`unsafe fn` means the caller must uphold promises the compiler cannot check (listed under "Safety" in the doc comment). `transmute` reinterprets the bits of one type as another: here a number becomes "a function taking one `u64`". Entry 053 calls this one of its few honest uses. After it, the low half is off and address 0 faults.

The kernel then checks its tables against the CPU, with `at`:

`kernel/kernel64/src/arch/aarch64/mmu.rs:384-401`
```rust
pub fn cpu_translate(virt: u64, write: bool) -> Option<u64> {
    let result: u64;
    // SAFETY: `at` touches no memory at `virt`; it only walks the
    // tables. The answer is in PAR_EL1 once `isb` has let it settle.
    unsafe {
        if write {
            asm!("at s1e1w, {}", "isb", "mrs {}, par_el1", in(reg) virt, out(reg) result, options(nostack, preserves_flags));
        } else {
            asm!("at s1e1r, {}", "isb", "mrs {}, par_el1", in(reg) virt, out(reg) result, options(nostack, preserves_flags));
        }
    }
    // Bit 0 set: the access would fault. Else bits 12-47 are the page.
    if result & 1 != 0 {
        None
    } else {
        Some((result & 0x0000_FFFF_FFFF_F000) | (virt & 0xFFF))
    }
}
```

`asm!` is inline assembly in Rust; `in(reg) virt` puts `virt` in some register the compiler picks, `out(reg) result` reads the answer out. Entry 052 learned a lesson here: `at` walks the tables, it does not consult the TLB, so it cannot catch a missing flush. The self-test therefore maps an address to one page, reads it, remaps it to a different page, and checks the read sees the new page.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| One module or two (052) | One, with a `Format` | *A second `paging_aarch64.rs`.* 400 lines copied, of which seven functions differ; every fix made twice. |
| How the format is chosen (052) | A value in each `PageTables` | *`cfg`.* The AArch64 half would not exist on the machine the tests run on. *A generic parameter.* Every type holding a `PageTables` would grow a parameter. |
| `Flags` (052) | Kept with x86's numbers | *New neutral numbers.* Would change every entry the x86 kernel writes, for no gain. |
| Checking against the CPU (052) | The `at` instruction, plus fault boots | *Only fault boots.* Each is a build and a boot for one fact. |
| One `mm.rs` or two (053) | One, asking `arch::mmu` seven questions | *An `mm_aarch64.rs`.* Fifty lines differ; five hundred would be copied. |
| The table change (053) | Through the low mapping, kernel half off in between | *Just write `TTBR1` and flush.* Works in QEMU, which does not model TLB conflicts; breaks the architecture's rule. |
| Turning the kernel half off (053) | `TCR.EPD1`, one bit | *Point `TTBR1` at an empty table.* Needs a zeroed page at a known physical address. |
| The accessed bit (052) | Always set | *Clear, and handle the fault.* That is for learning which pages are used, for swapping, which does not exist. |

Entry 053 is candid that break-before-make is *not tested*: removing the `tlbi` passed every boot, because QEMU never raises a TLB conflict. The sequence is written from Arm's manual.

### See it work

On every `make run-aarch64` boot (checked by `aarch64-test.sh`):

```
[memory] page tables of 4 levels (AArch64), pages of 4 KiB
[memory] own page tables at 0x........: direct map 0xffff800000000000, NX on
[memory] heap at 0xffffc00000000000, 1024 KiB to start
[selftest] protections: code RX, rodata R, data RW+NX, null and stack guard unmapped
[selftest] memory: all passed
[paging] the kernel's own tables, read by the kernel and by the CPU: 8 lookups, all the same
[paging] the CPU refuses a write to code and to constants, and allows one to variables and the heap
[paging] the low half is off: address 0 and 0x4......., where this code really is, translate to nothing
```

The fault kernels built by `make aarch64-test` show the CPU enforcing the bits: `Image-fault-rodata` ends with `protection violation (at level 3)` on a write; `Image-fault-nx` with `*** CPU EXCEPTION 0x21: instruction abort`.

Host tests: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu paging` (30 tests in `paging.rs`: x86 entries bit for bit as before, AArch64 entries against hand-computed values, each shape's walk).

### Read more

- [052 Page tables in two dialects](../docs/journal/052-page-tables-in-two-dialects.md)
- [053 One memory manager, two CPUs](../docs/journal/053-one-memory-manager-two-cpus.md)
- [the port contract](../docs/port-contract.md), section 1, "Memory"

---

## The GIC and the generic timer

### The idea

An **interrupt controller** collects the wires from devices and tells a CPU that something wants attention. On a PC it is the APIC family ([chapter 3](03-x86_64-cpu.md)). On Arm it is the **GIC** (Generic Interrupt Controller). It has:

- a **distributor**: one, shared, which knows every interrupt's enable bit, priority, trigger mode and target CPU;
- a per-CPU part: in **version 2**, a "CPU interface" in memory at one address that shows each CPU its own registers ("banked"); in **version 3**, CPU system registers (`ICC_*_EL1`) plus a **redistributor** in memory per CPU, which each CPU must find by matching its own name.

Interrupt numbers are split into kinds:

```
      0 - 15    SGI   software generated: one CPU poking another
     16 - 31    PPI   private to each CPU (its timer is one)
     32 - 1019  SPI   shared: devices
   1020 - 1023        not interrupts: "nothing, after all"
   8192 -       LPI   messages, through version 3's ITS
```

The biggest conceptual difference from x86: on x86 each interrupt has its own vector, and the CPU jumps straight to that handler. On AArch64 there is one "interrupt" slot in the vector table, and the handler has a conversation with the controller: read the **acknowledge** register ("which?"), handle it, write the number to the **end-of-interrupt** register ("done"), ask again until the answer is "nothing".

A device line can be **edge**-triggered (one interrupt each time the wire rises) or **level**-triggered (wanted for as long as the wire is up).

Every AArch64 CPU also has a **generic timer**: a counter that runs at a fixed rate (given in `CNTFRQ_EL0`) and never stops, and compare registers that raise a private interrupt when the counter reaches a value. There is a "physical" and a "virtual" timer; they differ only under a hypervisor.

### An analogy

A hotel reception desk (the distributor) with a phone line to each floor (the per-CPU part). On x86, each guest room has its own direct line to a specific staff member. On Arm, there is one bell per floor; when it rings, the staff member calls reception and asks "who?". Where it fails: reception also has to be told "done", and until it is, it will not ring about that guest again.

### How TheTaaJ does it

What the registers *are* lives in the library `kernel64::gic`, tested on the host; `arch/aarch64/gic.rs` only reads and writes them. Small pure functions encode the layout:

`kernel/kernel64/src/gic.rs:113-117`
```rust
/// Where interrupt `id`'s bit is among registers of one bit each
/// starting at `base`: the register's offset, and the bit as a mask.
pub fn bit(base: usize, id: u32) -> (usize, u32) {
    (base + (id as usize / 32) * 4, 1 << (id % 32))
}
```

`kernel/kernel64/src/gic.rs:157-162`
```rust
pub fn acknowledged(value: u32, version: u8) -> Option<u32> {
    let id = if version == 2 { value & 0x3FF } else { value & 0xFF_FFFF };
    // Only the four numbers 1020-1023 are special; version 3 has real
    // interrupts above them.
    (!(FIRST_SPECIAL..FIRST_SPECIAL + 4).contains(&id)).then_some(id)
}
```

Entry 054's one bug lived here: the first version said "an interrupt if below 1020", and a host test asking about 8192 (a real version 3 message interrupt) failed. The rule is "not one of 1020 to 1023". `bool::then_some(id)` gives `Some(id)` if the condition is true and `None` otherwise.

The handler is the conversation:

`kernel/kernel64/src/arch/aarch64/mod.rs:381-423`
```rust
fn interrupt() {
    while let Some((id, raw)) = gic::acknowledge() {
        crate::tracing::point(abi::trace::kind::INTERRUPT, u64::from(id));
        if id == timer::interrupt() {
            timer::on_interrupt();
        } else if id == kernel64::gic::SOFTWARE_RESCHEDULE {
            // Another CPU made a thread ready while this one sat
            // halted. Nothing to do but count it: the choosing is
            // done below, as after every interrupt.
            crate::interrupts::poked();
        } else if id == kernel64::gic::SOFTWARE_STOP {
            // The kernel is stopping, on another CPU, and says so there.
            gic::end(raw);
            halt_forever();
        } else if kernel64::gic::is_lpi(id) && crate::interrupts::source_fired(id) {
            // ...
            DEVICE_INTERRUPTS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        } else if gic::has_shared(id) && {
            // ...
            gic::disable(id);
            crate::interrupts::source_fired(id)
        } {
            DEVICE_INTERRUPTS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        } else {
            // Nothing else is enabled, so this should not happen. If
            // it does, say so once and silence the line: a device
            // that keeps asking would otherwise be all the kernel
            // ever did again.
            UNEXPECTED.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            gic::disable(id);
            kprintln!("[irq] unexpected interrupt {id}: disabled");
        }
        gic::end(raw);
    }
    crate::interrupts::interrupt_done();
}
```

`while let Some(...) = ...` loops as long as the expression produces a value. The odd-looking `gic::has_shared(id) && { ...; source_fired(id) }` is a block used as an expression: Rust blocks evaluate to their last line, so the line is switched off first and then the result of `source_fired` decides the branch. Why switch it off is explained in the virtio-mmio section.

The timer reads the virtual counter:

`kernel/kernel64/src/arch/aarch64/timer.rs:41-48`
```rust
/// The counter, now.
pub fn counter() -> u64 {
    let value: u64;
    // SAFETY: reading the counter changes nothing. `isb` first, or the
    // CPU may read it earlier than the instructions before it.
    unsafe { asm!("isb", "mrs {}, cntvct_el0", out(reg) value, options(nomem, nostack, preserves_flags)) };
    value
}
```

On QEMU it counts at 62,500,000 Hz (entry 054). There is nothing to calibrate, unlike the PC's APIC timer.

The one real decision in entry 054's timer was the next deadline after a late tick:

`kernel/kernel64/src/gic.rs:247-256`
```rust
/// The next time to interrupt after the one at `deadline`, when the
/// counter reads `now`: the next multiple of `interval` past
/// `deadline` that is still to come. Stepping from the deadline rather
/// than from `now` keeps ticks from drifting; skipping whole intervals
/// keeps a late kernel from being interrupted over and over to catch
/// up. Also returns how many ticks that was (at least 1).
pub fn next_deadline(deadline: u64, now: u64, interval: u64) -> (u64, u64) {
    let behind = now.saturating_sub(deadline) / interval;
    (deadline + (behind + 1) * interval, behind + 1)
}
```

`now + interval` drifts; `deadline + interval` piles up interrupts after a long masked period. This function avoids both. Since then the timer became one-shot per CPU, so idle CPUs can stop ticking (the comments in `timer.rs` cite K24 and K72), and `gic::after_interrupt` computes the same thing for that design.

Both GIC versions and the generic timer sit behind two traits in `arch/irq.rs` (item K165), so the rest of the kernel never names the GIC. A **trait** in Rust is a set of methods a type promises to provide; `&dyn InterruptController` is a reference to "some type that implements it", chosen at run time:

`kernel/kernel64/src/arch/irq.rs:39-67`
```rust
/// A CPU's interrupt controller.
pub trait InterruptController: Sync {
    /// Its name, for the boot log: "GICv3", "local APIC".
    fn name(&self) -> &'static str;

    /// A line for the wired interrupt the controller numbers `number`,
    /// signalled by an edge or by a level (`edge`), as the machine's
    /// description says. It is set up, and off until the driver first
    /// waits (`rearm`). None if the controller has no such input, or
    /// takes no wired interrupts, or no line is left.
    #[allow(dead_code)] // a CPU whose devices all interrupt by message (the PC) does not ask
    fn wired(&self, number: u32, edge: bool) -> Option<&'static InterruptLine>;

    /// A line for a device that interrupts by message: the line, and the
    /// address and the data the device must write to raise it, on CPU
    /// `cpu` where the controller can. `requester` is the PCI function's
    /// requester ID (bus << 8 | device << 3 | function): GICv3's ITS
    /// tells devices apart by it (K207); the PC does not need it. None if
    /// the controller takes no messages, or no line is left.
    fn message(&self, cpu: usize, requester: u16) -> Option<(&'static InterruptLine, u64, u32)>;

    /// Lets wired interrupt `source` (`wired`'s number) through again:
    /// its driver waits. Nothing for a controller whose interrupts all
    /// come by message.
    fn rearm(&self, source: u32);

    /// Interrupts the CPUs in `cpus` to ask `what`.
    fn send(&self, cpus: kernel64::smp::CpuSet, what: CrossCpu);
}
```

The PC's implementation is described in [chapter 3](03-x86_64-cpu.md); the AArch64 one is `arch/aarch64/controller.rs` (`impl InterruptController for Gic`, `impl Timer for GenericTimer`).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| GIC versions (054) | Both, at once | *Version 2 only.* The Raspberry Pi 4 would work and most other boards not; adding v3 later means changing interrupt code under a kernel with threads and drivers. |
| Where register knowledge lives (054) | The library, tested on the host | *All in the driver.* "Is bit 27 of the register at 0x100 the timer's enable?" could only be answered by booting. |
| Which timer (054) | Virtual | *Physical.* Not available to a guest under every hypervisor. |
| The next deadline (054) | From the old deadline, skipping what was missed | `now + interval` drifts; one step at a time piles up. |
| An interrupt nobody asked for (054) | Counted, said once, disabled | *Ignore it.* A device holding its line up would interrupt for ever. |
| No controller the kernel knows (054) | Say so; go on without interrupts | *Panic.* The kernel can still print and check memory. |
| Priorities (054) | One for everything | No use for nested interrupts; handlers are short and run masked. |

### See it work

On every `make run-aarch64` boot with a controller, the test script requires:

```
[irq] GIC version 2: 288 interrupt lines, all off but the timer's
[timer] the CPU's own: counts at 62500000 Hz, interrupt 27, 100 ticks a second
[selftest] timer: 10 interrupts in 99 ms (expected 100)
[selftest] interrupts: 5 taken with a known value in each of 28 registers, none changed
[selftest] interrupts masked for 35 ms: no tick arrived; unmasked: 4 counted at once, 36 ms after masking
```

(the script accepts 90 to 299 ms and 3 to 9 counted quietly; after a host stall, owed interrupts come together, so 70 to 89 ms, or more ticks - never more than the periods that passed, which the kernel measures and prints - pass with a note "host stall suspected": `timer_selftests` in `aarch64-test.sh`). `make run-aarch64 RUN_A64="-M virt,gic-version=3"` prints `GIC version 3` instead.

Host tests: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu gic` (15 tests in `gic.rs`, among them `the_next_deadline_does_not_drift_and_does_not_pile_up` and `an_acknowledgement_is_an_interrupt_or_nothing`, plus device-tree tests with "gic" in their names).

### Read more

- [054 Interrupts and a tick on AArch64](../docs/journal/054-interrupts-and-a-tick-on-aarch64.md)
- [061 Every CPU, and a loader of my own](../docs/journal/061-every-cpu-and-a-loader-of-my-own.md) (SGIs, per-CPU parts)
- [346 PCI on AArch64](../docs/journal/346-arch-k207.md) (the ITS)
- [the port contract](../docs/port-contract.md), section 1, "Interrupts and time"

---

## Threads on AArch64: the context switch and a stack that runs out

### The idea

A **context switch** stops one thread and resumes another. If the switch is an ordinary function call, the **calling convention** (the rules every compiled function follows) has already made the caller save every register it may lose; the switch only needs to keep the **callee-saved** registers, the ones a function must hand back unchanged, plus the stack pointer and the return address.

On AArch64 the callee-saved registers are x19 to x28 and x29 (the frame pointer). The return address lives in a register, **x30** (the "link register"), not on the stack as on x86. `ret` jumps to whatever x30 holds.

A **guard page** is an unmapped page below a stack so that running off the end faults instead of overwriting memory. The fault must then be handled on a stack that still has room. x86 gives its double-fault handler its own stack through a hardware table (the TSS's IST; see [chapter 3](03-x86_64-cpu.md)). AArch64 has no such table.

### An analogy

Swapping who sits at a desk: the leaving person writes their notes (callee-saved registers) on a card, and the card also says which page of the book they were on (x30). The arriving person reads their own card and opens their book at their page. Where it fails: on x86 the "page" is tucked into the book itself (the stack), so swapping books swaps it automatically; on Arm it is on the card, and forgetting it sends the new person to the old person's page.

### How TheTaaJ does it

The scheduler, wait queues, processes and IPC needed no change to run on AArch64 (entry 055): their whole dependence on the CPU is a handful of `arch::` functions. The switch is assembly:

`kernel/kernel64/src/arch/aarch64/context.rs:66-124`
```asm
switch_context:                     // (save: *mut u64 = x0, load: u64 = x1)
    sub     sp, sp, #{frame}
    stp     x19, x20, [sp]
    stp     x21, x22, [sp, #16]
    stp     x23, x24, [sp, #32]
    stp     x25, x26, [sp, #48]
    stp     x27, x28, [sp, #64]
    stp     x29, x30, [sp, #80]
    stp     q0, q1, [sp, #96]
    // ...
    stp     q30, q31, [sp, #576]
    mrs     x9, fpcr
    mrs     x10, fpsr
    str     x9, [sp, #608]          // beyond the reach of stp for x registers
    str     x10, [sp, #616]
    mov     x9, sp
    str     x9, [x0]
    mov     sp, x1
    ldp     x19, x20, [sp]
    ldp     x21, x22, [sp, #16]
    ldp     x23, x24, [sp, #32]
    ldp     x25, x26, [sp, #48]
    ldp     x27, x28, [sp, #64]
    ldp     x29, x30, [sp, #80]
    ldp     q0, q1, [sp, #96]
    // ...
    ldp     q30, q31, [sp, #576]
    ldr     x9, [sp, #608]
    ldr     x10, [sp, #616]
    msr     fpcr, x9
    msr     fpsr, x10
    add     sp, sp, #{frame}
    ret
```

`stp`/`ldp` store and load a pair of registers. Loading the new thread's x30 is what makes `ret` return somewhere other than where the switch was called from. When entry 055 wrote this, it saved only the 11 callee-saved registers and x30 (the kernel was built without floating point). The current file also saves the 32 vector registers `q0`-`q31` and the floating-point control and status registers, for threads that use them (the port contract's `context::enable_fpu`: "floating-point and vector registers usable, and saved with each thread").

Entry 055 found a blind spot: when the switch was broken on purpose (two registers loaded from the wrong place), every thread test still passed, because the Rust functions around the switch save and restore the callee-saved registers they use themselves. So there is a dedicated check in assembly with nothing in between: a known value in each of the 11 registers, a switch to a second context and back, then a comparison.

For stack overflow, every kernel stack is a 64 KiB slot starting at a multiple of 64 KiB with its lowest page unmapped. The low bits of the stack pointer therefore say how far up the slot it is. The four vector slots used when the kernel itself is interrupted check this first, with no free register:

`kernel/kernel64/src/arch/aarch64/vectors.rs:104-116`
```asm
    .macro kernel_vector number
    .balign 0x80
    sub     sp, sp, #272
    add     sp, sp, x0
    sub     x0, sp, x0              // x0 = the stack pointer
    tst     x0, #{overflow_mask}
    b.eq    stack_overflow
    sub     x0, sp, x0              // x0 = what it was
    sub     sp, sp, x0              // and so is the stack pointer
    stp     x0, x1, [sp]
    mov     x0, #\number
    b       exception_common
    .endm
```

The second and third lines swap `x0` and `sp` without a spare register, by adding and subtracting; the two after the test undo it. Entry 055 notes Linux does the same in the same place. If bits 13 to 15 are all zero (the guard page or the one above it), the frame goes on a 12 KiB stack kept for this. The mask is computed from the page size:

`kernel/kernel64/src/arch/aarch64/vectors.rs:324-331`
```rust
pub const OVERFLOW_MARGIN: u64 = {
    let two_pages = 2 * PAGE_SIZE;
    if two_pages <= STACK_SLOT / 2 { two_pages } else { STACK_SLOT / 2 }
};
/// The bits of the stack pointer that are all zero below the margin.
const OVERFLOW_MASK: u64 = (STACK_SLOT - 1) & !(OVERFLOW_MARGIN - 1);
const _: () = assert!(OVERFLOW_MARGIN.is_power_of_two() && STACK_SLOT.is_power_of_two());
const _: () = assert!(PAGE_SIZE != 4096 || OVERFLOW_MASK == 0xe000);
```

`const _: () = assert!(...)` is a check run at compile time: if it fails, the kernel does not build. With 4 KiB pages it pins the mask to `0xe000`, the value entry 055 chose by hand.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The kernel's stack model (055) | Always `SP_EL1`; overflow detected in the vector | *Threads on `SP_EL0`, exceptions on `SP_EL1`.* The CPU would switch stacks by itself, but a thread preempted from an interrupt would be switched away while its registers sit on the shared exception stack, and programs need `SP_EL0`. |
| How overflow is detected (055) | From the stack pointer's low bits | *Look at the fault address.* Needs a register to read it into, and says nothing for an interrupt. |
| The margin (055) | The missing page and the one above it | *Only the missing page.* An exception arriving with 200 bytes left would get a frame that does not fit. |
| How much to un-mark (055) | Everything that compiles: threads, interrupts, process, IPC | *Threads only.* `Thread` holds a process; cutting it out puts `cfg` inside the scheduler's central function. |

### See it work

Every boot with interrupts must print (from `aarch64-test.sh`):

```
[selftest] context switch: there and back with a known value in each of 11 registers, none changed
[selftest] threads: two yielding threads ran as "ababab"
[selftest] threads: a thread that never yields was preempted
[selftest] threads: sleep(5) took 5 ticks; 200 threads spawned and reaped, nothing leaked
```

`make aarch64-test` also boots `Image-fault-stack` and `Image-fault-thread-stack`, each of which must print exactly one `*** KERNEL STACK OVERFLOW: ...` report with a fault address in the lowest page of a slot.

### Read more

- [055 Threads on AArch64](../docs/journal/055-threads-on-aarch64.md)
- [the port contract](../docs/port-contract.md), section 1, "Threads and programs"

---

## Programs on AArch64: `eret` in, `svc` out

### The idea

To run a program, an OS needs four things from the CPU: a less privileged mode, a separate address space per program, an instruction for the program to ask the kernel for something (a **system call**), and a kernel stack to land on when it does. On x86 this takes a GDT with user segments, a TSS, three MSRs for `syscall`, and `swapgs` on every way in and out ([chapter 3](03-x86_64-cpu.md)).

On AArch64:

- user mode is EL0, two bits in the saved state;
- a process's tree goes in `TTBR0_EL1`, the kernel's stays in `TTBR1_EL1`;
- `svc` ("supervisor call") is an ordinary synchronous exception through the vector table;
- the CPU has a stack pointer per level: at EL1, `sp` simply means `SP_EL1`, a different register from the program's `SP_EL0`. A register that exists in several copies, one per level, is called **banked**.

A related concern is **cache coherence for code**: AArch64 has separate data and instruction caches and does not keep them in step. Code written as data (a program loaded into fresh pages) must be pushed out of the data cache and the instruction cache told to forget, before it runs.

### An analogy

A visitor's desk at a government office. On x86 the clerk must fetch a special logbook (the TSS), find a pen in a known drawer (`swapgs`), and stamp the visitor's pass in three places. On Arm the clerk has their own pen in their own pocket (a banked stack pointer) and simply turns round. Where it fails: the visitor never really "enters" the first time either; the clerk writes the visitor a note saying "you were here before" and sends them back (the forged `eret`).

### How TheTaaJ does it

The first entry into a program reuses the exception-return path. `enter_user_frame` makes up a 272-byte frame at the top of the thread's kernel stack, all zeros except the two arguments, the entry point and the stack, and jumps to the tail of `exception_common`:

`kernel/kernel64/src/arch/aarch64/vectors.rs:224-238`
```asm
    .global enter_user_frame
enter_user_frame:
    msr     daifset, #0xf           // nothing may arrive half-way through
    sub     x0, x0, #272
    mov     sp, x0
    mov     x9, #0
1:
    str     xzr, [x0, x9]
    add     x9, x9, #8
    cmp     x9, #272
    b.lo    1b
    stp     x3, x4, [sp]            // x0 and x1
    str     x1, [sp, #248]          // elr
    str     x2, [sp, #264]          // sp
    b       exception_return
```

State zero (the saved `SPSR`) means "EL0, 64-bit, interrupts on". Every register but the two arguments comes out zero, so nothing of the kernel's leaks into the program. It is assembly because the code doing it runs on that same stack, close to its top; assembly moves `sp` first and touches only registers until it has (entry 056).

Coming back, one register is added to the frame: the interrupted code's stack pointer, which for a program is the other banked register:

`kernel/kernel64/src/arch/aarch64/vectors.rs:175-180`
```asm
    add     x3, sp, #272            // the kernel's stack pointer, before
    tst     x2, #0xf                // the level it came from: 0 is a program,
    b.ne    1f
    mrs     x3, sp_el0              // whose stack pointer is this one
1:
    stp     x2, x3, [sp, #256]
```

So a thread's program stack pointer is saved in the exception frame on its own kernel stack, and the context switch does not need to save `SP_EL0`.

The system call itself, in the Rust handler:

`kernel/kernel64/src/arch/aarch64/vectors.rs:492-510`
```rust
    if vector == FROM_PROGRAM {
        // `svc`: the program asks for something. The number is in x8
        // and the arguments in x0 to x5; the answer goes back in x0.
        // Every other register returns as it came. (The saved address
        // is already that of the instruction after the `svc`.)
        if syndrome.class() == Syndrome::SYSTEM_CALL {
            if frame.x[8] == abi::call::SIGNAL_RETURN {
                // Every register from the context, x0 too: nothing is
                // answered. `eret` loads them all, as it always does.
                let context = frame.x[0];
                crate::signals::return_from(frame, context);
                crate::signals::on_return(frame);
                return;
            }
            let args = [frame.x[0], frame.x[1], frame.x[2], frame.x[3], frame.x[4], frame.x[5]];
            frame.x[0] = crate::syscall::dispatch(frame.x[8], args);
            crate::signals::deliver_pending(frame);
            return;
        }
```

`syscall::dispatch` is the same function the PC calls. The signal lines were added after entry 056 (signals are in [chapter 6](06-processes-and-system-calls.md)). On the program side, `taaj::syscall6` is the one function with a body per CPU:

`user/src/lib.rs:98-115`
```rust
/// The raw system call with six arguments. `svc` ("supervisor call")
/// changes no register by itself, and the kernel returns every one
/// but x0 as it found it.
#[cfg(target_arch = "aarch64")]
#[inline(always)]
pub fn syscall6(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> u64 {
    let result: u64;
    // SAFETY: the kernel validates every argument; the worst a bad one
    // does is return an error.
    unsafe {
        asm!("svc #0",
             in("x8") number,
             inlateout("x0") a => result,
             in("x1") b, in("x2") c, in("x3") d, in("x4") e, in("x5") f,
             options(nostack));
    }
    result
}
```

`#[cfg(target_arch = "aarch64")]` compiles this item only for AArch64; the x86 version sits beside it under the opposite condition. `inlateout("x0") a => result` says x0 carries `a` in and `result` out.

```
             instruction   number   arguments                  result
  x86_64     syscall       RAX      RDI RSI RDX R10 R8 R9      RAX
  AArch64    svc #0        x8       x0  x1  x2  x3  x4 x5      x0
```

Switching address space writes `TTBR0_EL1`. Entry 056 forgot every remembered translation on each switch; the current code tags translations with an **ASID** (address-space identifier, item K71) in the top 16 bits of `TTBR0`, so a switch need not flush:

`kernel/kernel64/src/arch/aarch64/mmu.rs:293-316`
```rust
pub unsafe fn activate_space(root: u64, tag: u16, forget: bool, _user_root: u64) {
    let asid = u64::from(tag) << 48;
    // SAFETY: as `activate`.
    unsafe {
        asm!(
            "msr ttbr0_el1, {value}",
            "isb",
            "cbz {forget}, 2f",
            "tlbi aside1, {asid}",
            "dsb nsh",
            "isb",
            "2:",
            "mrs {t}, tcr_el1",
            "bic {t}, {t}, #(1 << 7)",  // the low half on
            "msr tcr_el1, {t}",
            "isb",
            t = out(reg) _,
            value = in(reg) (root & 0x0000_FFFF_FFFF_FFFF) | asid,
            asid = in(reg) asid,
            forget = in(reg) u64::from(forget),
            options(nostack),
        );
    }
}
```

After the loader copies a program's code, `mmu::code_written` cleans the data cache line by line and invalidates the whole instruction cache:

`kernel/kernel64/src/arch/aarch64/mmu.rs:346-362`
```rust
pub fn code_written(start: *const u8, length: usize) {
    let kind: u64;
    // SAFETY: reading the register that describes the caches.
    unsafe { asm!("mrs {}, ctr_el0", out(reg) kind, options(nomem, nostack, preserves_flags)) };
    // Bits 16-19: the data cache's line, as log2 of its size in words.
    let line = 4usize << ((kind >> 16) & 0xF);
    let end = start as usize + length;
    let mut address = start as usize & !(line - 1);
    while address < end {
        // SAFETY: only moves cached bytes to memory; the address is
        // inside what the caller wrote, so it is mapped.
        unsafe { asm!("dc cvau, {}", in(reg) address, options(nostack, preserves_flags)) };
        address += line;
    }
    // SAFETY: only discards cached instructions.
    unsafe { asm!("dsb ish", "ic ialluis", "dsb ish", "isb", options(nostack, preserves_flags)) };
}
```

On x86 the same function is empty. Entry 056 states plainly that this cannot be tested in QEMU, which has no caches.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| First entry to a program (056) | Make up a frame, reuse the exception return | A separate `eret` sequence: a second copy of "restore everything", which would drift. |
| Where `SP_EL0` is saved (056) | In the exception frame | In the context switch: works, but saves it on every switch for threads with no program. |
| System call registers (056) | x8 number, x0-x5 arguments, x0 result | The x86 layout mapped onto x-registers: no reason to differ from what every tool on this CPU expects. |
| Address-space switch (056) | Flush everything (since replaced by ASIDs, K71) | ASIDs: "right, but a second mechanism to get wrong before the first is proven". |
| Kernel threads' low half (056) | Switched off (EPD0) | Left pointing at the last process: a stray kernel pointer would read some program's memory. |
| After writing code (056) | `dc cvau` per line, then `ic ialluis` | `ic ivau` per line: not enough when the code runs at another address than it was written through. |
| Program stack alignment check (056) | On (`SCTLR_EL1.SA0`) | Off: a misaligned stack would only show as a strange fault much later. |

### See it work

Every boot with interrupts must print (from `aarch64-test.sh`):

```
[hello] hello from user mode! I am process 1, running at exception level 0
[process]   user read at 0xffffffff80100000: protection violation (at level 3)
[process] .. "cli" killed: trapped system register access
[regs] at the start: 29 registers zero, the stack pointer a multiple of 16
[regs] 26 registers and the stack pointer, through system calls and timer interrupts for 5 ticks: none changed
[selftest] user: hello exited 42, spin, heapcheck and regs exited 0, peek, cli and memro were killed; 14 processes, nothing leaked
```

`regs` is an AArch64-only program written for this: its own `_start` in assembly counts nonzero registers, then it fills registers with known values and makes system calls through timer interrupts.

On the host, after `make user-aarch64`: `readelf -h user/target/aarch64-unknown-none-softfloat/release/hello | grep Machine` says `AArch64`; the kernel's ELF loader refuses the other CPU's programs (`WrongMachine`).

### Read more

- [056 Programs on AArch64](../docs/journal/056-programs-on-aarch64.md)
- [the port contract](../docs/port-contract.md), section 1, "Threads and programs", and section 4

---

## The other CPUs: PSCI

### The idea

On a PC, the kernel wakes the other CPUs itself with INIT and startup IPIs, and they start in 16-bit mode ([chapter 3](03-x86_64-cpu.md)). On AArch64 a kernel cannot do that: a CPU that is off is held by software *more privileged than the kernel* (firmware at EL3, or a hypervisor at EL2), and only that software can release it. Arm standardised the request: **PSCI**, the Power State Coordination Interface.

A PSCI call is a function call that crosses exception levels: the function number in x0, arguments in x1-x3, then `smc` (secure monitor call, to EL3) or `hvc` (hypervisor call, to EL2). The answer comes back in x0. The device tree's `/psci` node says which instruction to use. `CPU_ON` (function `0xC4000003`) takes the CPU's name, the *physical* address where it should start, and a number it will find in its own x0.

Each CPU is named by its `MPIDR_EL1` register (affinity fields: four 8-bit numbers). Each CPU also needs to know "which CPU am I?" cheaply; Arm provides a register for exactly that, `TPIDR_EL1`, which each CPU has its own copy of and the hardware never touches.

### An analogy

Calling the building's security desk to unlock a door, instead of picking the lock yourself. You give the door number, the room the person should go to, and a note to hand them. Where it fails: security might answer "that door does not exist" or "already open", and on some buildings the security desk is a different phone number (`hvc` versus `smc`).

### How TheTaaJ does it

The part with no instruction (numbers, what answers mean, which CPUs to ask for) is in `kernel64::psci`, host-tested:

`kernel/kernel64/src/psci.rs:66-77`
```rust
pub fn cpu_on_result(answer: u64) -> Result<(), Refusal> {
    match i64::from(answer as u32 as i32) {
        0 => Ok(()),
        -1 => Err(Refusal::NotSupported),
        -2 => Err(Refusal::InvalidParameters),
        -3 => Err(Refusal::Denied),
        -4 => Err(Refusal::AlreadyOn),
        -5 => Err(Refusal::OnPending),
        -6 => Err(Refusal::InternalFailure),
        other => Err(Refusal::Other(other)),
    }
}
```

`answer as u32 as i32` takes the low 32 bits and reads them as signed: the comment above it says firmware may or may not sign-extend the 32-bit answer. `Result<(), Refusal>` is either `Ok(())` (success, nothing to return) or `Err` with a reason.

The call:

`kernel/kernel64/src/arch/aarch64/smp.rs:162-182`
```rust
pub(super) unsafe fn firmware(call: FirmwareCall, function: u64, first: u64, second: u64, third: u64) -> u64 {
    let answer: u64;
    // SAFETY: the caller's promise. The calling convention lets the
    // firmware change x0 to x17 and no more, which is no more than a
    // C function may ("clobber_abi").
    unsafe {
        match call {
            FirmwareCall::Hvc => asm!(
                "hvc #0",
                inout("x0") function => answer, inout("x1") first => _, inout("x2") second => _, inout("x3") third => _,
                clobber_abi("C"), options(nostack),
            ),
            FirmwareCall::Smc => asm!(
                "smc #0",
                inout("x0") function => answer, inout("x1") first => _, inout("x2") second => _, inout("x3") third => _,
                clobber_abi("C"), options(nostack),
            ),
        }
    }
    answer
}
```

`clobber_abi("C")` tells the compiler the instruction may change every register a C function may change; without it, the compiler would assume x4-x17 survive. QEMU showed the instruction really depends on the machine: entered at EL1 the tree says `hvc`; with `virtualization=on` the kernel is entered at EL2, there is no hypervisor above, and the tree says `smc` (entry 061).

What the new CPU must be told is one block of memory, filled by the boot CPU from its own registers:

`kernel/kernel64/src/arch/aarch64/smp.rs:85-102`
```rust
#[repr(C)]
struct Start {
    /// The kernel's page tables (`TTBR1_EL1`).
    tables: AtomicU64,
    /// `TCR_EL1` as the boot CPU has it, but with the low half on.
    translation: AtomicU64,
    /// `SCTLR_EL1`: MMU on, and every protection the boot CPU runs with.
    control: AtomicU64,
    /// `MAIR_EL1`: what the kinds of memory in the tables mean.
    memory_kinds: AtomicU64,
    /// `CPACR_EL1` and `CNTKCTL_EL1`: what programs may use.
    features: AtomicU64,
    counter_access: AtomicU64,
    /// The top of the CPU's own stack.
    stack_top: AtomicU64,
    /// The kernel's number for the CPU.
    index: AtomicU64,
}
```

`#[repr(C)]` fixes the field order and layout as C would; without it Rust may reorder fields, and the assembly reads them by offset. `AtomicU64` is laid out exactly like a `u64` and allows a `static` to be written without `unsafe`.

The new CPU starts at `secondary_start` with the MMU off. It borrows the boot CPU's old identity tables for the instant the MMU comes on, then jumps high and puts its number in `TPIDR_EL1`:

`kernel/kernel64/src/arch/aarch64/entry.rs:470-489`
```asm
    adrp    x1, boot_root_low
    msr     ttbr0_el1, x1
    ldr     x1, [x19, #0]
    msr     ttbr1_el1, x1           // the kernel's tables, not the boot ones
    // Everything else it was given, into registers: once the MMU is
    // on and the low half is given up, x19 is an address of nothing.
    ldr     x2, [x19, #16]
    ldr     x21, [x19, #48]         // its stack
    ldr     x22, [x19, #56]         // its number
    isb
    tlbi    vmalle1
    dsb     nsh
    isb
    msr     sctlr_el1, x2
    isb
    ldr     x1, =.Lsecondary_high
    br      x1
.Lsecondary_high:
    mov     sp, x21
    msr     tpidr_el1, x22
```

From then on, "which CPU am I?" is one instruction:

`kernel/kernel64/src/arch/aarch64/mod.rs:187-192`
```rust
pub fn cpu() -> usize {
    let number: u64;
    // SAFETY: reading a register that holds only what was put in it.
    unsafe { asm!("mrs {}, tpidr_el1", out(reg) number, options(nomem, nostack, preserves_flags)) };
    number as usize
}
```

CPUs are started one at a time; the kernel numbers them 0, 1, 2 in the order they wake, so there are no holes even if one does not answer. A CPU that is started but does not answer within 5 seconds stops the starting of all later ones, because it might still wake late and read the shared `Start` block (`smp.rs:258-267`).

One CPU interrupts another with a software-generated interrupt: number 0 means "look at the run queue", 1 means "stop, the kernel has panicked". On GIC v2 that is one write to the distributor:

`kernel/kernel64/src/gic.rs:211-216`
```rust
/// Version 2: what to write to the distributor's SOFTWARE register to
/// send software interrupt `id` to the CPUs in `targets` - a bit for
/// each, the same bits as in a TARGETS byte.
pub fn software_v2(targets: u8, id: u32) -> u32 {
    u32::from(targets) << 16 | (id & 0xF)
}
```

On v3 it is a write to the CPU's own `ICC_SGI1R_EL1` naming the target by `MPIDR` (`software_v3`, which returns `None` for a CPU it cannot address rather than send to the wrong one). TLB shootdowns need no interrupt on AArch64: the "inner shareable" `tlbi ...is` instructions reach every CPU already (the port contract, "TLB shootdown").

**A barrier before the interrupt (sched-13).** Before the CPU writes either register, `gic::send` runs `dsb ishst`. The sender has just written memory the other CPU will read when the interrupt arrives: a thread put in a queue, and the other CPU's `reschedule` flag set, which claims it (chapter 05, section 6). Atomics order memory accesses among themselves, but not a system register write (v3's `ICC_SGI1R_EL1`). By itself, a release store does not order a later Device-memory write either (v2's distributor). Without the barrier the other CPU could take the interrupt, still read `reschedule` as false, and go back to sleep. Linux has the same barrier in both GIC drivers. QEMU's TCG on a PC keeps stores in order, so only real CPUs (and KVM on them) could show it.

The idle loop's halt is a `wfi` with interrupts masked (`arch::halt_masked`): a pending interrupt ends a `wfi` whatever PSTATE.I says. The loop then unmasks, which takes it. This is how the idle loop's last look and its halt have nothing between them (chapter 05, section 6, sched-13). The other way round - `msr daifclr` then `wfi`, as the old `wait_for_interrupt` did (removed in tick-window-2) - takes an interrupt between the two instructions and then sleeps until the next one.

Running on four CPUs also tore the terminal's lines apart (several writers on one serial line); that is in the PL011 section.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to start CPUs (061) | PSCI only | The older "spin table": some old boards use it, QEMU does not, and it could not be tested. |
| What a starting CPU maps low (061) | Borrow the boot CPU's old identity tables | Build new ones per CPU: more code; the boot ones were there and correct. |
| Start order (061) | One at a time, each confirmed | All at once: a `Start` block and a stack hand-over per CPU, to save a second at boot. |
| CPU number (061) | `TPIDR_EL1` | A table searched by `MPIDR`: a search on every "which CPU am I", asked constantly. |
| Devices' interrupts (061) | All to the boot CPU | Spread: nothing needs it yet, and a driver is a program that may run anywhere anyway. |

### See it work

`make run-aarch64` starts four CPUs. Required lines (from `aarch64-test.sh`):

```
[smp] CPU 1 awake: named 0x1, stack below 0xffff...
[smp] 4 CPUs awake: CPU 1, 2, 3 started by the firmware (PSCI 1.1, asked by hvc)
[smp] counting together: 4 CPUs reached 400000 of 400000 with a lock
[smp] 4 CPUs run threads: each has its own timer and idle thread, and all take from one queue
[selftest] smp: threads ran on all 4 CPUs at once; 40000 hand-offs between two threads, none lost; nothing leaked
```

Other machines (entry 061): `RUN_A64="-smp 1"` prints `[smp] 1 CPU: no others to start`; `RUN_A64="-M virt,virtualization=on"` ends the awake line `asked by smc`; `RUN_A64="-smp 20"` prints `[smp] 4 more CPU(s) than the 16 this kernel uses: left asleep`.

At TheTaaJ's shell on four CPUs, typing `cprimes 24000000 &` four times and then `time wait` shows four results and `took ... s; the 4 CPUs worked for ... s in all`, the second number three to four times the first (entry 061 saw `took 9.91 s; the 4 CPUs worked for 36.93 s in all`).

Host tests: `cargo test --lib --target x86_64-unknown-linux-gnu psci` in `kernel/kernel64` (5 tests).

### Read more

- [061 Every CPU, and a loader of my own](../docs/journal/061-every-cpu-and-a-loader-of-my-own.md)
- [the port contract](../docs/port-contract.md), section 1, "Several CPUs"

---

## Devices without a bus: virtio-mmio

### The idea

**virtio** is a standard interface for virtual devices (disks, network cards, random-number sources). Its core is a **queue** (rings of descriptors in shared memory) and a few registers. Those registers can be reached two ways: through PCI (as on the PC, where the kernel scans the bus to find them) or as a fixed block of memory, **virtio-mmio** ("memory-mapped I/O").

QEMU's `virt` machine has 32 virtio-mmio **places** (0x200 bytes each, from `0xa000000` to `0xa004000`), and its device tree always lists all 32, whether or not anything is plugged in. The tree describes *sockets*, not *plugs*. A kernel learns what is in a place by reading the first registers: a magic number (`0x74726976`, the letters "virt"), a version (1 legacy, 2 modern), a device ID (0 means empty; 2 is a block device) and a vendor ID.

Two kinds of interrupt matter here:

- a **message** (PCI's MSI/MSI-X): the device writes a word once; it is an event, nothing needs clearing;
- a **wire** (a level interrupt): the device holds a line up until the driver acknowledges in a device register. It is a state.

In a microkernel the driver is a program, so the interrupt handler in the kernel cannot acknowledge the device: the kernel does not know virtio.

### An analogy

A wall of numbered sockets. The building plan says where every socket is, but to know which ones have something plugged in, you look. And a wire interrupt is like a doorbell button that stays pressed: the bell keeps ringing until someone goes to the door. If the person who must go to the door is asleep (the driver has not run), the receptionist (the kernel) can at least unplug the bell until they wake. Where it fails: a real person would notice the button themselves; the driver only knows when it next asks.

### How TheTaaJ does it

The identification is in the `virtio` crate and takes *a way to read a register* instead of an address, so it can be tested with an array on the host:

`virtio/src/lib.rs:159-176`
```rust
    /// Reads what is at one place, through `read` (a register offset in,
    /// its value out). The order matters: nothing but the magic number
    /// may be believed until the magic number is right.
    pub fn identify(read: impl Fn(u32) -> u32) -> Result<Identity, Nothing> {
        let magic = read(MAGIC);
        if magic != MAGIC_VALUE {
            return Err(Nothing::NotVirtio { magic });
        }
        let version = read(VERSION);
        if version != 1 && version != 2 {
            return Err(Nothing::UnknownVersion { version });
        }
        let device = read(DEVICE_ID);
        if device == 0 {
            return Err(Nothing::Empty);
        }
        Ok(Identity { version, device, vendor: read(VENDOR_ID) })
    }
```

`impl Fn(u32) -> u32` means "any function or closure from `u32` to `u32`". The kernel passes a closure that does a volatile read of device memory:

`kernel/kernel64/src/mmio_devices.rs:150-155`
```rust
        // SAFETY: inside the range mapped above, as device memory;
        // registers are four bytes each at multiples of four, read
        // volatile because each read is a question put to the device -
        // little-endian, as virtio-mmio's are (TheTaaJ K163).
        let read = |offset: u32| u32::from_le(unsafe { registers.byte_add(offset as usize).read_volatile() });
        match mmio::identify(read) {
```

(The `from_le` came later, with the byte-order work of entry 232.) All 32 places are mapped once with `mm::map_mmio`, as device memory.

The device tree gives each place's interrupt as three cells (kind, number within the kind, flags), converted to the GIC's own numbering:

`kernel/kernel64/src/devicetree.rs:612-615`
```rust
pub fn gic_interrupt(kind: u32, number: u32, flags: u32) -> Option<(u32, bool)> {
    let (base, count) = if kind == 1 { (16, 16) } else { (32, 1020 - 32) };
    (number < count).then(|| (number + base, flags & 0b11 != 0))
}
```

`<0 0x2f 1>` becomes interrupt 32 + 47 = 79, edge-triggered. The range check was added later (the comment cites K196: an unchecked `number + 32` wrapped round to a small, wrong interrupt, found by fuzzing).

Entry 059 then handed a disk to a driver program, `blk`, the same driver as on the PC. Registers in memory are a memory object over the page; DMA memory is a contiguous memory object; the interrupt is an `InterruptLine`. For the wire problem the kernel **switches the line off at the GIC when it fires, and on again when the driver next waits**:

```
            kernel                              driver (a program)
 interrupt 79 ──► gic::disable(79)
                  line.fire()  ─── wakes ────►  returns from interrupt_wait
                  end of interrupt              reads INTERRUPT_STATUS, writes INTERRUPT_ACK
                                                takes the finished request from the queue
                  gic::enable(79) ◄── calls ──  interrupt_wait again
```

(diagram from entry 059). The "on again" is inside the wait itself, so a driver cannot forget it:

`kernel/kernel64/src/interrupts.rs:152-161`
```rust
    /// Fired and not yet waited for? Asked by whoever is about to
    /// wait for the line, among other things (`object_wait`) - so if
    /// it has not fired, it is made sure the line can.
    pub fn is_pending(&self) -> bool {
        let pending = self.pending.load(Ordering::Relaxed) > 0;
        if !pending {
            self.rearm();
        }
        pending
    }
```

`kernel/kernel64/src/interrupts.rs:171-176`
```rust
    fn rearm(&self) {
        let source = self.source.load(Ordering::Relaxed);
        if source != 0 {
            crate::arch::interrupt_controller().rearm(source);
        }
    }
```

On the PC every device interrupts by MSI-X, so `source` is 0 and nothing happens. On AArch64 `rearm` calls `gic::enable` (`controller.rs:57-60`).

QEMU's tree says the virtio lines are edge-triggered, though the device behaves as level. The kernel follows the tree. With edge, the switching off is not needed, so a test could not tell whether it works; entry 059 added a boot (`disk-level`) with an edited tree that says *level*, where switching off is the only thing between the kernel and an endless interrupt.

The driver side is one `blk` with a `Transport` enum (`user/src/bin/blk.rs:77-88`: `Ports`, `Memory`, and later `Notify` for modern PCI). The order in the driver matters: acknowledge first, then look at the queue, so a request finishing in between is not lost.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where `identify` lives (058) | The `virtio` crate, taking a reader closure | The kernel, reading pointers: untestable off the machine. |
| Mapping (058) | One stretch for all 32 places | One mapping per place: 32 pieces of address space for four pages. |
| A place that is not virtio (058) | Reported and skipped | A panic: a wrong tree should cost one device, not the boot. |
| Who quiets a raised line (059) | The kernel switches it off at the controller until the driver waits | The kernel acknowledges the device: it would have to know virtio. A "re-enable" system call: a driver could forget it. |
| Edge or level (059) | What the tree says | Always level: contradicts the machine's description; always edge: wrong on a machine that says level. |
| One driver or two (059) | One `blk` with a `Transport` | A second `blk-mmio`: the queue and service code twice. |
| How the driver is tested (059) | A dedicated client, plus the image read from outside | Read-back only: cannot tell a disk from a cache. |

Entry 059 lists a known gap: the 32 places share four pages, eight to a page, so the disk's driver is handed a page that also holds seven other places' registers.

### See it work

`make run-aarch64` attaches a virtio-mmio disk and a virtio-mmio network card (the Makefile's `RUN_A64_DEVICES`), so the boot prints `[virtio] 32 places at 0xa000000 - 0xa004000: 2 with a device, 30 empty`, a line for each device found, and a line `[virtio] ... of ... devices handed to init, each with a handle to ask for its registers, interrupt and DMA memory` (its text is in `main.rs:619`; since item K75 the kernel sets a device's interrupt up when its driver asks). With no devices (`make run-aarch64 RUN_A64_DEVICES=`), it reports `0 with a device, 32 empty`, as every plain boot of `aarch64-test` must.

`make aarch64-test`'s `disk` boot runs `blk` and `blkcheck` twice and checks, among others:

```
[blkcheck] 390 checks, all passed: 6143 sectors, 257 written at 1400 and the last one
[selftest] disk: blk and blkcheck, twice on one device - every check passed; .. interrupts passed to the driver; nothing leaked
```

and afterwards reads the disk image from outside with `scripts/disk-pattern.py`.

Host tests: `cd virtio && cargo test` (the `identify` answers, including that nothing past the magic number is read when it is wrong).

### Read more

- [058 Devices without a bus](../docs/journal/058-devices-without-a-bus.md)
- [059 One driver, two machines](../docs/journal/059-one-driver-two-machines.md)
- [the port contract](../docs/port-contract.md), section 1, `interrupt_controller()` and `rearm`

---

## The serial port: PL011, and a terminal on a serial line

### The idea

A **UART** (serial port) sends and receives bytes one at a time over a line. On a PC, COM1 is reached through **I/O ports**, a second small address space with its own instructions (`in`, `out`). AArch64 has no I/O ports: every device register is at a memory address. Arm's own UART, the **PL011**, is on nearly every AArch64 board; on QEMU `virt` it is at physical `0x0900_0000`.

Memory-mapped device registers need two promises:

- from the **page tables**: map them as device memory (no caching, no merging, no reading ahead);
- from the **compiler**: **volatile** access, meaning "do exactly this read or write, here, every time". To the compiler an ordinary read is a question about a value; for a device it is an action.

QEMU's `virt` has no keyboard and no screen, so the serial line is both. A **terminal** on the other end sends Enter as carriage return (`0x0D`), Backspace as DEL (`0x7F`), and arrow keys as multi-byte **escape sequences** (`ESC [ A`).

### An analogy

A letterbox in a door: everything goes in and out through one slot. Writing to the data register is pushing a letter through; it really goes. Where it fails: a letterbox does not tell you "full, wait"; the PL011's flag register does.

### How TheTaaJ does it

The kernel's driver is short:

`kernel/kernel64/src/arch/aarch64/pl011.rs:53-64`
```rust
fn read(register: usize) -> u32 {
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: `init` was given the mapped address of a PL011, whose
    // registers are 32 bits wide at these offsets.
    unsafe { ((base + register) as *const u32).read_volatile() }
}

fn write(register: usize, value: u32) {
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: as for `read`.
    unsafe { ((base + register) as *mut u32).write_volatile(value) }
}
```

`kernel/kernel64/src/arch/aarch64/pl011.rs:98-103`
```rust
fn write_byte(byte: u8) {
    while read(FLAGS) & TRANSMIT_FULL != 0 {
        core::hint::spin_loop();
    }
    write(DATA, u32::from(byte));
}
```

Without `read_volatile` the compiler could decide that the loop reading `FLAGS` until a bit changes can read it once. The address comes from the device tree (entry 051), not from a constant. The PL011 is first mapped into the boot tables' "early device window" (the top GiB) with the device memory kind, and carried over into the kernel's own tables when they replace the boot ones (entry 053), so printing never stops across the switch.

Entry 060 made the serial port the system's terminal. A user-space driver, `serial`, speaks both protocols that the PC's `kbd` (keys in) and `display` (text out) speak, so the shell did not change. Input decoding (CR to `\n`, DEL to Backspace, escape sequences held until complete, a lone `ESC` decided by a 3-tick wait) is in the `input` crate with host tests. When the shell's queue is full, `serial` stops reading the port rather than drop a key: **backpressure**.

Output is handed to the kernel's log (`debug_write`), so the kernel stays the only writer of the data register: two writers that each check "is there room?" and then write would lose bytes. On this machine the log *is* the screen, so the user library avoids printing everything twice:

`user/src/lib.rs:151`
```rust
pub const LOG_IS_SCREEN: bool = cfg!(not(target_arch = "x86_64"));
```

`cfg!(...)` is a compile-time boolean. Unlike `#[cfg(...)]` it does not remove code, so both branches are type-checked on both CPUs.

Entry 060's long bug: the terminal froze while a program computed. Programs' output was written to the line by the idle thread, and a busy single CPU is never idle. The fix writes up to 32 bytes of queued output on every timer tick. Entry 061 then found that four CPUs tear lines apart (`argc [process] 132 "chello" exited with code 3`), so the kernel's log is merged **by line** (`logmerge.rs`): while one writer has a line open, others' text is held, for at most three ticks:

`kernel/kernel64/src/logmerge.rs:32-36`
```rust
/// How long held text waits for an open line to end, in timer ticks.
/// Long enough for a piece that is on its way through a driver to
/// arrive (it takes a fraction of one tick); short enough that nobody
/// reading the log notices the wait.
pub const HOLD_TICKS: u64 = 3;
```

A shell prompt is a line that stays open until Enter, so holding must end; a torn line is better than a silent log.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Serial port address (050, 051) | From the device tree; QEMU's address only as an announced fallback | A constant: right on one machine. |
| Who writes to the port (060) | The kernel only; `serial` hands text to the log | The driver writing too: two writers lose bytes. Taking the port from the kernel: a panic could not be printed. |
| One program or two (060) | One, speaking the `kbd` and `display` protocols | Two programs sharing one device's registers and interrupt. |
| Shell too slow (060) | Hold the key, stop reading (backpressure) | Dropping keys like `kbd`: the first session lost characters. |
| Output on a busy CPU (060) | The timer writes up to 32 bytes each tick | Write at once in `debug_write`: a program could keep interrupts off while printing; only when idle: the freeze. |
| Torn lines (061) | Merge by line in the kernel, with a time limit | Loosen the test; a lock held across pieces (a program dying mid-line would hold it for ever); whole lines only (a prompt is not one). |
| Hold time (061) | 3 ticks | Until the line ends: a prompt never ends. 1 tick: a tick can be nearly over when the piece arrives. |

### See it work

`make run-aarch64` (host): your terminal is the machine's keyboard and screen. Typed at TheTaaJ's shell (from entry 060 and the keys tests):

| Type | You should see |
|---|---|
| `cat welcome` | `Hello from the host` |
| `chello` | `Hello from C` and `argc 1` |
| `forever &` then `echo still here` | `still here` at once, while `forever` computes |
| `cprimes 100 > out &` and then nothing | a moment later, on the prompt's line, `[process] ... "cprimes" exited with code 0` |

`make aarch64-keys-test` (host, about four minutes per entry 060) types the PC's whole session at the serial port through `scripts/serial-type.py`, checks it with `check-boot.sh` in `ARCH=aarch64` mode, then boots again and types `forever &`, `echo still here` and `cprimes 100 > out &`; it fails if `still here` or `"cprimes" exited with code 0` never appears. It ends `aarch64-keys-test passed`.

Host tests: `cd input && cargo test serial`; `cargo test --lib --target x86_64-unknown-linux-gnu logmerge` in `kernel/kernel64` (8 tests).

### Read more

- [050 First words on AArch64](../docs/journal/050-first-words-on-aarch64.md) (part 3)
- [060 The same system on the other CPU](../docs/journal/060-the-same-system-on-the-other-cpu.md)
- [061 Every CPU, and a loader of my own](../docs/journal/061-every-cpu-and-a-loader-of-my-own.md) (part 2)

---

## C on AArch64

### The idea

A C program depends on more people's assumptions than a Rust program in the same repository: the compiler's, the linker's, the C library's. Porting C to a new CPU usually means rewriting the start-up code (`_start`, often assembly), the system-call stubs, and fixing places where the code assumed something the C standard leaves to each platform.

One such thing is whether plain **`char`** is signed. The C standard lets each platform choose. x86-64 chose signed; AArch64 chose **unsigned**. Code that compares bytes as `char` can give different answers on the two (a byte `0xE9` is -23 or 233).

Two build details also differ: the x86-64 **red zone** (a function may use 128 bytes below its stack pointer; kernels must disable it with `-mno-red-zone`) does not exist on AArch64, and AArch64 linkers default to aligning segments on 64 KiB **in the file**, because some AArch64 systems use 64 KiB pages.

### An analogy

Two countries that both write dates as numbers, one day-first and one month-first. Most dates read fine either way; 03/04 does not. Code that reads text should say which convention it means. Where it fails: dates are visible to people, while `char` signedness only shows in a comparison of a byte above 127.

### How TheTaaJ does it

Entry 057 expected a list of things to port and found it empty. The C library's `_start` is an ordinary `extern "C"` Rust function that takes the two numbers the kernel passes where the calling convention puts a function's first two arguments (x0 and x1), and the library never makes a system call itself: every call goes through the `taaj` crate's one CPU-specific function (`syscall6`, in the previous sections). So the work was the build (`make cprogs-aarch64`): `clang --target=aarch64-unknown-none-elf ... -mgeneral-regs-only`, no `-mno-red-zone`, and `ld.lld ... -z max-page-size=4096` (without it the first AArch64 `chello` was 111 KB against 50 KB with it).

The one line that changed was found by Clippy run for AArch64, which said a cast in `strncmp` was "casting to the same type": on AArch64 `c_char` is `u8`, on x86-64 `i8`. The line now reads the byte as a byte whatever `char` is:

`libc/src/string.rs:99-114`
```rust
pub unsafe extern "C" fn strncmp(a: *const c_char, b: *const c_char, n: usize) -> c_int {
    for at in 0..n {
        // As bytes whatever `char` is: it is signed on x86_64 and
        // unsigned on AArch64, and C compares strings as unsigned.
        // SAFETY: neither string has ended before `at` (the loop would
        // have returned), and `at` is less than `n`.
        let (x, y) = unsafe { (*a.add(at).cast::<u8>(), *b.add(at).cast::<u8>()) };
        if x != y {
            return if x < y { -1 } else { 1 };
        }
        if x == 0 {
            break;
        }
    }
    0
}
```

`.cast::<u8>()` turns a `*const c_char` into a `*const u8`: the same address, read as a different type. `extern "C"` makes the function callable from C with C's calling convention. The test that this matters was already there: `cmem` checks `strcmp("\xe9", "z") > 0`.

Floating point in C programs worked from the start without floating-point registers: with `-mgeneral-regs-only`, `7.0 / 2 * 4` becomes calls to integer routines (`__divdf3`, `__muldf3`) in `libc.a`. The port contract (section 4) lists what libc still has per CPU today: the TLS layout (variant II on x86_64 at `FS:0`, variant I on AArch64 at `TPIDR_EL0`), `setjmp`'s registers, the signal entry, and `fp128.c` for AArch64's 128-bit `long double`, which has no instructions.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The `char` cast (057) | Read through a `u8` pointer | `#[allow]` on the lint: hides the next real one too. |
| Segment alignment (057) | 4 KiB (`-z max-page-size=4096`) | The linker's 64 KiB default: right for other systems, padding for this one. (Entry 059 found the same padding in the Rust programs and fixed it there too; entry 350 later chose a different layout for bigger pages: see the last section.) |
| C programs before there was a disk (057) | Embedded in the kernel behind a feature | Wait for devices: the library would stay unproven on this CPU. (Removed in entry 060, once programs came from the disk.) |
| A separate `build/c-aarch64` (057) | Yes | Sharing `build/c`: one `make` would overwrite the other's `libc.a`. |

### See it work

At TheTaaJ's shell under `make run-aarch64` (from entry 057's testing note and the keys test):

| Type | You should see |
|---|---|
| `chello one "two words"` | `Hello from C`, `argc 3`, `argv[1] one`, `argv[2] two words` |
| `chello float` | `7.0 / 2 * 4 = 14` |
| `cmem` | `strings: 28 checks, all passed` and `memory: 15 checks, all passed` |
| `cprimes 100` | `cprimes: 25 primes below 100` |

On the host, after `make cprogs-aarch64`: `readelf -h build/c-aarch64/chello | grep Machine` says `AArch64`.

### Read more

- [057 C on AArch64](../docs/journal/057-c-on-aarch64.md)
- [the port contract](../docs/port-contract.md), section 4
- [The C library](12-the-c-library.md)

---

## PCI Express on AArch64

### The idea

**PCI Express** is the bus most real disk controllers, network cards and USB controllers sit on. Each device has a **configuration space** that says what it is and how big its register windows (**BARs**, base address registers) are. On a PC, configuration space was reached through I/O ports or memory; on AArch64 it is always memory, through **ECAM** (Enhanced Configuration Access Mechanism): 1 MiB per bus, 32 KiB per device, 4 KiB per function.

On a PC, firmware assigns every BAR an address and numbers every bridge's buses before the kernel starts. A machine started without firmware (QEMU `virt` with `-kernel`) leaves every BAR at 0 and every bridge shut; the kernel must do this **enumeration** itself. A **bridge** (a root port, a switch) connects a parent bus to a child bus; it has primary, secondary and subordinate bus numbers, and memory and I/O windows that say which addresses it passes down.

Two other topics come with PCI on Arm:

- **MSI** on Arm: on GIC v2, a **v2m frame** turns a device's message write into a shared interrupt. On GIC v3, an **ITS** (Interrupt Translation Service) looks up (device ID, event number) in tables in memory and raises an **LPI**, an interrupt numbered from 8192 whose state is a byte in memory.
- **DMA coherence**: on a PC every device sees what the CPUs' caches hold. On many Arm and RISC-V boards it does not, and a driver must either clean and invalidate caches around DMA or use uncached memory. The device tree says `dma-coherent` on a device or bus that is coherent.

### An analogy

Moving into an unfurnished office building where nobody has numbered the floors or assigned the rooms. You walk each staircase (bridge), number each floor you find, and give each department a block of rooms large enough for them. Where it fails: in a building you could leave gaps; here every window must be a power of two, aligned to its size.

### How TheTaaJ does it

The bus comes from the device tree's `pci-host-ecam-generic` node (entry 306, item K167). The ECAM offset is one function:

`kernel/kernel64/src/pci.rs:233-235`
```rust
pub fn ecam_offset(address: Address, first_bus: u8, offset: u16) -> u64 {
    u64::from(address.bus - first_bus) << 20 | u64::from(address.device & 0x1F) << 15 | u64::from(address.function & 7) << 12 | u64::from(offset & 0xFFF)
}
```

`arch/aarch64/pci.rs` implements the same `ConfigSpace` trait the PC's port-based access does, so `devices.rs` serves both CPUs. The kernel places every memory BAR in the bridge's windows (below 4 GiB first; a BAR firmware already placed, as under UEFI, stays). Entry 346 (K207) added bridges: `pci::assign_bridges`, shared code, numbers buses depth first, sizes each bridge's window from the bottom up and places windows from the top down, largest first. The boot log says so:

`kernel/kernel64/src/arch/aarch64/pci.rs:94-114`
```rust
    kprintln!(
        "[pci] PCI Express: configuration space at {:#x}, bus {}{}; {}",
        host.ecam.start,
        host.first_bus,
        match done {
            Some(done) if done.bridges > 0 => alloc::format!(
                "; {} bridge{} numbered, buses {} to {}, {} BAR{} behind them placed{}",
                done.bridges,
                if done.bridges == 1 { "" } else { "s" },
                host.first_bus,
                done.last_bus,
                done.placed,
                if done.placed == 1 { "" } else { "s" },
                if done.dropped > 0 { alloc::format!(", {} with no room", done.dropped) } else { alloc::string::String::new() }
            ),
            _ => alloc::string::String::new(),
        },
        // Not coherent: each driver's DMA memory is mapped uncached
        // (K206, `device.rs`'s `uncached_for_device`).
        if host.coherent { "device memory coherent with the caches" } else { "devices do NOT see the caches: their DMA memory uncached" }
    );
```

`match` with a guard (`Some(done) if done.bridges > 0`) takes the arm only when the pattern fits and the condition holds.

I/O BARs: AArch64 has no port instructions, but a host bridge passes a window of memory on as port addresses (QEMU: ports 0 to 0xFFFF at `0x3EFF_0000`). Since entry 346, allowing a driver its ports maps their pages into its address space, and the user library's `port::in8`/`out8` read and write there, so drivers like `blk`'s legacy path are written once for both CPUs.

Messages: on GIC v2 through the v2m frame (interrupts 80 to 143 on QEMU, entry 306). On GIC v3 through the ITS (entry 346). The ITS is driven by commands written to a queue in memory, each four 64-bit words, encoded in the library for host tests:

`kernel/kernel64/src/gic.rs:413-417`
```rust
    /// MAPTI: device `device`'s event `event` raises LPI `lpi`, sent to
    /// collection `collection`.
    pub fn map_event(device: u32, event: u32, lpi: u32, collection: u16) -> Command {
        [0x0A | u64::from(device) << 32, u64::from(event) | u64::from(lpi) << 32, u64::from(collection), 0]
    }
```

The ITS tells devices apart by the PCI **requester ID**:

`kernel/kernel64/src/pci.rs:36-41`
```rust
    /// Its requester ID: how a message or DMA from it names it on the
    /// bus (bus << 8 | device << 3 | function) - what GICv3's ITS tells
    /// devices apart by (K207).
    pub fn requester(&self) -> u16 {
        u16::from(self.bus) << 8 | u16::from(self.device & 0x1F) << 3 | u16::from(self.function & 7)
    }
```

That is why the `InterruptController::message` method takes a `requester` argument (the x86 local APIC ignores it). An LPI is not switched off when it fires, unlike a shared line: a message is one event and cannot keep interrupting.

DMA coherence came in two steps. Entry 306 (K164) added `dma_sync`, a system call through one `arch::dma_sync` per CPU, and made the virtio queue sync itself:

`kernel/kernel64/src/arch/aarch64/mod.rs:366-387`
```rust
pub fn dma_sync(virt: u64, length: u64, to_device: bool) {
    let ctr: u64;
    // SAFETY: reads the cache type register; EL1 may.
    unsafe { core::arch::asm!("mrs {}, ctr_el0", out(reg) ctr, options(nomem, nostack)) };
    // DminLine: log2 of the smallest data cache line, in words.
    let line = 4u64 << ((ctr >> 16) & 0xF);
    let mut at = virt & !(line - 1);
    while at < virt + length {
        // SAFETY: cache maintenance by address on memory the kernel
        // maps (the direct map); it changes no data.
        unsafe {
            if to_device {
                core::arch::asm!("dc cvac, {}", in(reg) at, options(nostack));
            } else {
                core::arch::asm!("dc civac, {}", in(reg) at, options(nostack));
            }
        }
        at += line;
    }
    // SAFETY: a barrier only.
    unsafe { core::arch::asm!("dsb sy", options(nostack)) };
}
```

`dc cvac` writes a line back to memory (before the device reads); `dc civac` writes back and invalidates (around the device's writing). Entry 346 (K206) then made the kernel map *every* driver's DMA memory uncached when the tree does not call the device coherent, because other drivers' structures share cache lines between CPU and device (e1000's 16-byte descriptors, four to a 64-byte line), and writing a line back can overwrite what the device just wrote in the same line.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| BARs without firmware (306) | Placed by the kernel, from the bridge's windows | Requiring UEFI on every AArch64 boot: slower tests, and boards without it. |
| Messages on GICv2 (306) | The v2m frame | GICv3's ITS: "a project of its own" (done later, in 346). |
| Who syncs (306) | The driver, through the virtio queue for virtio's | The kernel at every interrupt: it does not know which memory a device touched. |
| How non-coherence is shown (306, 346) | A tree without `dma-coherent` | A board that needs it: none here; QEMU's devices see the caches whatever the tree says. |
| Non-coherent DMA for other drivers (346) | Map their DMA memory uncached | Syncs in each driver: structures share cache lines between CPU and device; "one mistake is a fault that comes once in a million transfers on one board". This is also what Linux does (`dma_alloc_coherent` on arm64). |
| A requester outside the `msi-map` (346) | No messages | Messages the ITS would drop. |

### See it work

- `make aarch64-pci-test` (host): four machines, each with its system disk on a different controller: AHCI behind a root port, NVMe behind a switch behind a root port (three bridges), a USB stick on xHCI, and a legacy-only virtio disk behind a root port driven through I/O ports. It checks lines like `[pci] PCI Express: configuration space at 0x4010000000, bus 0; 3 bridges numbered, buses 0 to 3, ... BAR... behind them placed; device memory coherent with the caches` and `[irq] v2m frame at 0x8020000: device messages raise interrupts ... to ...`, then types `disk`, `disk check`, `cat welcome`, `wc long`, `write saved kept`, `cat saved` at the shell.
- `make aarch64-its-test`: the same on `gic-version=3`; requires `[irq] ITS at 0x8080000: device messages raise LPIs 8192 to 16383` and no `[irq] ITS: no message` line.
- `make aarch64-noncoherent-test`: the same with `dma-coherent` removed from the bridge; requires `devices do NOT see the caches: their DMA memory uncached` and a `[dma] ... mapped uncached (K206)` line.
- Host tests in `kernel/kernel64`: `cargo test --lib --target x86_64-unknown-linux-gnu pci` (13 tests in `pci.rs`, among them `bridges_are_numbered_and_given_windows_with_their_devices_inside`), and the ITS encodings in `gic`.

### Read more

- [306 Page tables of any shape, the page size asked, PCI Express on AArch64, and DMA that does not see the caches](../docs/journal/306-arch-2.md)
- [346 PCI on AArch64: bridges, the ITS, I/O ports, uncached DMA](../docs/journal/346-arch-k207.md)
- [Drivers and devices](09-drivers-and-devices.md)

---

## The port contract: what a CPU's `arch/` must provide

### The idea

**Portability** is the ability to move software to a new platform with little change. The usual technique is a **hardware abstraction layer**: one module per CPU that implements a fixed list of operations, and the rest of the system calls only those. The list is a **contract**: whoever adds a CPU must provide it, and whoever uses it may rely on nothing else.

### An analogy

The standard socket in a wall: an appliance maker needs to know only the socket's shape and voltage, not how the building is wired. A new building (CPU) is acceptable if it provides that socket. Where it fails: real buildings also have quirks that leak through (a device tree on one, ACPI on the other), and the contract has to name those as exceptions.

### How TheTaaJ does it

The rule is at the top of `arch/mod.rs`, written on the kernel's first day:

`kernel/kernel64/src/arch/mod.rs:1-9`
```rust
//! The architecture layer.
//!
//! The rest of the kernel calls only what is re-exported here, never an
//! arch module directly. Adding AArch64 means adding `arch/aarch64/`
//! with the same functions - and nothing outside `arch/` changes.
//!
//! What each function must do, what `arch/` may call back, what is still
//! per CPU outside it, and a checklist for a new CPU: TheTaaJ's
//! `docs/port-contract.md` (K160).
```

Each CPU's `arch/` re-exports a list with `pub use self::aarch64::{...}` under `#[cfg(target_arch = "aarch64")]`. Entry 050 counted what changed outside `arch/` for the first AArch64 boot; entry 055 found six whole modules (threads, interrupts, process, IPC, memory objects, system calls) needed "two functions and five one-liners" to move.

Entry 192 (K160) wrote the contract down in `docs/port-contract.md`, from the code, in five parts:

1. **What `arch/` provides**, grouped: starting (`entry`, `init_cpu`, `init_early_console`, `console_write`), interrupts and time (`disable_interrupts`, `interrupt_controller()`, `timer()`, `clock`, `timer_wake_by`), memory (`mmu::*`, `spec::*`, `code_written`, `flush`), threads and programs (`context::*`, `syscall::*`), several CPUs (`cpu`, `smp::*`, `stop_other_cpus`), and debugging. Items that are one CPU's only are marked (the PC's `platform`, `pci`, `cmos`, `gdb`; AArch64's `device_tree`, the PL031 clock).
2. **What `arch/` may call back**, about thirty functions, all from interrupt or exception context (`interrupts::timer_tick`, `syscall::dispatch`, `process::fault_in`, ...).
3. **What is per CPU outside `arch/`**: files that still say `cfg(target_arch)`, with counts (on 2026-11-28, `main.rs` 25 times), and where each belongs.
4. **What programs and libc need per CPU** (the system-call instruction, TLS layout, `setjmp`, `fp128.c`, linker scripts, toolchain).
5. **A checklist for a new architecture**: ten steps, each with a test the two ports already pass, from "the toolchain" to "the rest of `test64`".

Two discoveries from writing it (entry 192): a **leak**, inline AArch64 cache assembly in `process.rs` that should call `arch::mmu::code_written`; and the page-table format is *not* in `arch/` but in `kernel64::paging::Format`, which is better than the item assumed because it is host-tested. The draft also had five CPU details wrong that checking against the code fixed (for example, the PC's `rearm_interrupt` does nothing because its devices use MSI-X, not because its lines are edge-triggered).

The interrupt controller and timer traits shown in the GIC section are part of this contract (item K165): a new controller (RISC-V's PLIC, POWER's XIVE) is one file implementing `InterruptController`.

Note that the contract file describes the system "as they are on 2026-11-28", and a line can fall behind the code. Its "page-table format" row now names the shapes K162 and K205 added: five levels on a PC with LA57, and AArch64's 16 and 64 KiB pages (later sections).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the contract is written (192) | One document, `docs/port-contract.md`, pointed to by `arch/mod.rs` and `docs/start-here.md` | The journal entry does not list alternatives; inferred: a contract spread across code comments would not give a checklist. |
| How it was written (192) | From the code: exported names, every `crate::` call inside `arch/`, every `target_arch` outside it counted | From memory: the first draft got five details wrong. |
| Page-table format (052, 192) | In the library, not in `arch/` | In `arch/`: then it could not be host-tested. |
| `cfg` versus a value (052) | `cfg` for what cannot compile elsewhere (an instruction); a value for what merely differs | `cfg` everywhere: the other CPU's code would not be compiled or tested on the host. |

### See it work

On the host: `grep -rc target_arch kernel/kernel64/src --include=*.rs` shows the per-file counts that section 3 of the contract tracks (entry 192's testing note). The contract's checklist steps each name a test: for example step 3, "Memory", is passed when the boot prints `[selftest] memory: all passed`, on both CPUs.

### Read more

- [the port contract](../docs/port-contract.md)
- [192 The port contract written down](../docs/journal/192-port-contract.md)
- [The x86_64 CPU](03-x86_64-cpu.md), for the PC's side of each item

---

## Byte order, and a big-endian CPU to prove it

### The idea

**Byte order** (endianness) is the order in which a multi-byte number is stored in memory. **Little-endian** stores the least significant byte first (x86, and AArch64 as TheTaaJ runs it); **big-endian** stores the most significant first (s390x, PowerPC's big-endian mode, and the device-tree format).

A file format or a device specification fixes a byte order. Code that reads such a number in the CPU's *own* ("native") order gives the right answer on a CPU of the same order and a wrong one on the other. On two little-endian CPUs, no test can show the bug.

### An analogy

Writing the date 2026-12-07 as "07122026" in one country and "20261207" in another. If a form says which order to use, everyone must follow the form, not their habit. Where it fails: the bytes in memory have no labels at all, so the mistake is invisible until a machine with the other habit reads them.

### How TheTaaJ does it

Entry 232 (K163) looked for every native-order read in the kernel, `abi`, the crates, the drivers and libc. The device tree was already read big-endian on purpose (`from_be_bytes` in the device tree section). What was wrong was all in drivers' shared memory: virtio's modern rings, the block request header, NVMe's and xHCI's structures. The virtio queue now knows which order its device uses (a legacy virtio device uses the guest's own order; a modern one is little-endian). Its accessors:

`virtio/src/lib.rs:673-683`
```rust
    fn write16(&mut self, offset: usize, value: u16) {
        let value = if self.little_endian { value.to_le() } else { value };
        // SAFETY: `new`'s contract; every offset is inside the layout.
        unsafe { (self.base.add(offset) as *mut u16).write_volatile(value) }
    }

    fn read16(&self, offset: usize) -> u16 {
        // SAFETY: as for write16.
        let value = unsafe { (self.base.add(offset) as *const u16).read_volatile() };
        if self.little_endian { u16::from_le(value) } else { value }
    }
```

`to_le()` converts a number from the CPU's order to little-endian (on a little-endian CPU it does nothing and compiles to nothing); `from_le` converts back. `Queue::new` serves a legacy device, `Queue::modern` a modern one (`virtio/src/lib.rs:482-496`). Device registers (virtio-mmio's, NVMe's, xHCI's, AHCI's, the e1000's) are read through `from_le` and written through `to_le` too, as in the `mmio_devices.rs` closure shown earlier.

To keep it so without a big-endian machine, `make bigendian-test` runs every crate's host tests again **as s390x under Miri**. **Miri** is Rust's interpreter for its intermediate code; with `--target s390x-unknown-linux-gnu` it runs the tests as that big-endian machine would, with no cross compiler or emulator. Before the fixes, 12 of nvme's 14 tests and 21 of usb's 25 failed this way. virtio's tests had passed before any fix: its simulated device read the rings in the CPU's order, as wrongly as the driver wrote them. A new test checks a modern queue byte by byte (`a_modern_queue_is_little_endian_whatever_the_cpu`).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to test big-endian (232) | Every crate's tests under Miri as s390x | The journal names no rejected alternative; it notes Miri needs "no cross compiler and no emulator, only the nightly toolchain". |
| Legacy virtio rings (232) | The CPU's own order (`Queue::new`) | Little-endian everywhere: wrong, because legacy virtio uses the guest's order. |
| Miri's own checks (232) | Off (stacked borrows, validity) | On: "they ask about something else and make it ten times slower". |
| Crates too slow under Miri (232) | Only the parts where the bytes are (taajfs's format, partition and cache) | Whole: an interpreter takes too long. |

### See it work

On the host: `make -j12 bigendian-test` prints `bigendian-test passed: every crate's tests as s390x` (or `bigendian-test: skipped - no nightly Rust with Miri here`). Entry 232 measured 314 s in all, the longest being nvme's. One crate alone: `cd nvme && MIRIFLAGS="-Zmiri-disable-stacked-borrows -Zmiri-disable-validation" cargo +nightly miri test --target s390x-unknown-linux-gnu` should report 14 passed.

### Read more

- [232 Byte order](../docs/journal/232-byte-order.md)
- [051 The device tree](../docs/journal/051-the-device-tree.md) (big-endian on purpose)

---

## Tier 1 on both CPUs

### The idea

Many projects sort their supported platforms into **tiers**: tier 1 platforms are fully tested on every change, lower tiers less so. A tier is a promise about testing, not about code. TheTaaJ's Era 28 promises that all of `make test64` (the full test suite) runs on both x86_64 and AArch64.

### An analogy

A restaurant that says both its kitchens serve the full menu. The promise is only as good as the list that checks each dish in each kitchen, and the list of dishes not yet served in the second kitchen with the reason why.

### How TheTaaJ does it

Entry 325 (K168, begun) wrote `docs/tier1-tests.md`: every part of `make test64` and where it stands, in four groups: run on both CPUs inside one part; a part per CPU (the `*64-test` and `aarch64-*-test` pairs); not a CPU's test at all (host tests, coverage, Miri's big-endian runs); and not yet on AArch64, each with what it needs and which lane owns it.

It added six AArch64 tests that reuse the PC's scripts with the CPU as a parameter: `aarch64-top-test`, `aarch64-trace-test`, `aarch64-profile-test`, `aarch64-lossy-test`, `aarch64-mnt-test` and `aarch64-log-test`. All the bugs it met were in the checks, which had the PC built in:

- `top`: a frame begins with a clear screen, which is a form feed on the PC's console but `ESC [2J ESC [H` on a serial port;
- `profile`: the busy loop is one instruction on the PC and two on AArch64, so its samples were split over two places;
- the new Makefile targets first "passed" by skipping, because `ifeq ($(HAVE_A64),yes)` stood above the line that sets `HAVE_A64`.

And one real bug: a crash report longer than 1024 bytes (`abi::log::TEXT_MAX`) is written as several log records; AArch64's report, with 31 registers, is longer, so every crash-report file on AArch64 held only its second half. The log daemon now reassembles the pieces (`syslog::ReportPieces`).

### Why this way

The entry has no design-decision table. Its lesson, quoted: "A test that skips looks like a test that passes. Each new target was first seen to boot, not only to end with 'passed'." Inferred from the entry: reusing the PC's scripts with an `ARCH` parameter, rather than writing AArch64 copies, keeps one list of checks (the same reason entry 060 gave for translating the PC's typed session with `sed` rather than writing a second list).

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Expectations for AArch64 (060) | The PC's list, translated | A second list: two things to keep in step. |
| A boot's host CPU slots (325) | As many as the CPUs it emulates | One slot whatever `-smp` says: load nobody counted, which made timing checks fail elsewhere. |

### See it work

On the host: `make aarch64-top-test aarch64-trace-test aarch64-profile-test` (entry 325's testing note). Each boots AArch64 with two CPUs and a disk on virtio-mmio. Read `docs/tier1-tests.md` for the current list of what does not yet run on AArch64.

### Read more

- [325 Tier 1 on both CPUs](../docs/journal/325-arch-3.md)
- [Testing and workflow](19-testing-and-workflow.md)

---

## Five-level paging and AArch64's bigger pages

### The idea

Two ways page tables grow beyond "four levels of 4 KiB":

- **More levels.** x86_64's **LA57** adds a fifth level, so virtual addresses have 57 bits (128 PiB of address space instead of 256 TiB); RISC-V's Sv57 does the same. It can only be switched on while paging is off.
- **Bigger pages.** AArch64 supports three **granules** (page sizes): 4 KiB, 16 KiB and 64 KiB. A table is always one page of 8-byte entries, so each level resolves 9, 11 or 13 bits. For 48-bit addresses: 4 KiB pages need four levels; 16 KiB need four (the top table has only two entries); 64 KiB need three. The biggest block shrinks in count but grows in size: 2 MiB, 32 MiB or 512 MiB at level 2. Not every CPU has every granule (a Cortex-A72 has no 16 KiB).

Programs are affected too: a program that assumes 4096-byte pages is wrong on a 16 KiB kernel. So the page size must be asked at run time.

### An analogy

A library catalogue: more levels is adding a "wing" above "floor, shelf, box"; bigger pages is using bigger boxes, so you need fewer shelves per floor and sometimes one fewer level. Where it fails: in a library a bigger box just holds more; here every piece of the system that assumed the old box size (stack slots, guard pages, device register windows) has to be found.

### How TheTaaJ does it

Entry 306 (K162) taught `Format` every shape; entry 350 (K205) booted them. The shape is computed, not written out:

`kernel/kernel64/src/paging.rs:318-326`
```rust
    /// How many levels the tree has: the root is level `levels()`, the
    /// last (pages) level 1. As many as the address's bits above the page
    /// need, `index_bits` each: on AArch64 with 48-bit addresses 4 with
    /// 4 KiB pages (12 + 4 x 9), 4 with 16 KiB (14 + 3 x 11, and a root of
    /// 2 entries) and 3 with 64 KiB (16 + 2 x 13, and a root of 64) - K205.
    pub const fn levels(self) -> u32 {
        let above = self.va_bits() - PAGE_SIZE.trailing_zeros();
        above.div_ceil(self.index_bits())
    }
```

`kernel/kernel64/src/paging.rs:339-347`
```rust
    /// How many bits of the address each level takes: a table is one
    /// page of 8-byte entries, so 9 with 4 KiB pages (512 entries) - every
    /// CPU here - and on AArch64 11 with 16 KiB, 13 with 64 KiB (K205).
    pub const fn index_bits(self) -> u32 {
        match self {
            Format::AArch64 => PAGE_SIZE.trailing_zeros() - 3,
            _ => 9,
        }
    }
```

The page size is a build setting, chosen by Cargo **features** (named switches on a crate):

`kernel/kernel64/src/memory/addr.rs:18-27`
```rust
#[cfg(all(target_arch = "aarch64", feature = "pages-64k"))]
pub const PAGE_SIZE: u64 = 64 * 1024;
#[cfg(all(target_arch = "aarch64", feature = "pages-16k", not(feature = "pages-64k")))]
pub const PAGE_SIZE: u64 = 16 * 1024;
#[cfg(not(all(target_arch = "aarch64", any(feature = "pages-16k", feature = "pages-64k"))))]
pub const PAGE_SIZE: u64 = 4096;
#[cfg(all(feature = "pages-16k", feature = "pages-64k"))]
compile_error!("one page size: pages-16k or pages-64k, not both");
#[cfg(all(target_os = "none", not(target_arch = "aarch64"), any(feature = "pages-16k", feature = "pages-64k")))]
compile_error!("bigger pages are AArch64's: an x86_64 page is 4 KiB");
```

`compile_error!` stops the build with a message, so impossible combinations cannot be built. The translation control register's granule fields follow; the two fields number the same sizes differently:

`kernel/kernel64/src/aarch64.rs:137-145`
```rust
/// The granule's codes in `TCR_EL1`, for TTBR0 (TG0) and TTBR1 (TG1):
/// the two fields number the same three sizes differently.
pub const fn granule_codes(page_size: u64) -> (u64, u64) {
    match page_size {
        0x4000 => (0b10, 0b01),  // 16 KiB
        0x10000 => (0b01, 0b11), // 64 KiB
        _ => (0b00, 0b10),       // 4 KiB
    }
}
```

The start code first checks that the CPU has the granule (`ID_AA64MMFR0_EL1`, `entry.rs:228-244`) and stops cleanly if not; with bigger pages it maps the image page by page, because a loader puts it 2 MiB-aligned, which is not a 32 or 512 MiB boundary (`entry.rs:50-64`). Entry 350 found some 150 places that wrote 4096 meaning "a page" (stack slots, guard pages, the MSI-X table cut from a BAR, the I/O port slot, a program's stack size) and changed them, while hardware's own 4 KiB units (ECAM, the GIC's frames, `PAR_EL1`) stay 4 KiB.

Programs ask the page size at run time since entry 306 (K161): system call 63 `page_size()`, libc's `getpagesize`, `sysconf(_SC_PAGESIZE)`; `abi::PAGE_SIZE` was removed so no program can build the number in. For segments, `user.ld` moves the address to the next 64 KiB boundary between segments while keeping its place inside a 4 KiB page, so files need no padding (entry 350); entry 057's 4 KiB alignment is thus replaced by a spacing that works for any of the three page sizes.

Five levels on the PC are switched on by the loaders (CR4.LA57 can change only with paging off; the UEFI loader briefly leaves long mode to do it). The kernel follows what it finds:

`kernel/kernel64/src/mm.rs:523-530`
```rust
    // The shape the loader started the CPU on (K205): with five levels
    // (LA57) CR3 is the root of a five-level tree, and so must be every
    // tree made from here on - this one first.
    if mmu::five_levels() {
        kernel64::paging::Format::use_five_levels();
    }
    let format = kernel64::paging::Format::native();
    kprintln!("[memory] page tables of {} levels ({:?}), pages of {} KiB", format.levels(), format, PAGE_SIZE / 1024);
```

On AArch64 `mmu::five_levels()` is `false`. The x86 details of LA57 (CR4, the AP trampoline) belong to [chapter 3](03-x86_64-cpu.md).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the shape lives (306) | In `Format`, with the entries | A trait per CPU: the walk is the same code for all; only numbers differ. |
| K161: how far (306) | The parameter now: programs ask, the kernel's page size is a constant per CPU | Running AArch64 at 16 and 64 KiB at once: most of the kernel changes; the user moved it to K205 (done in 350). |
| K161: how programs ask (306) | A system call of its own | `system_info`: needs a handle most programs do not have. |
| When to use LA57 (350) | Whenever the CPU has it, decided by the loader | The journal gives the reason: only the loader can, since CR4.LA57 changes only with paging off; "as Linux does". |
| User space with five levels (350) | Stays 47 bits (128 TiB) | Above 128 TiB: Linux gives it only to a program that asks; nothing asks yet. |
| The direct map with big blocks (350) | Rounded to 2 MiB; big pages only where one fits whole | Rounding out to 512 MiB: would map memory that is not there (device registers among it) as cached memory the CPU may read ahead. |
| Port I/O with bigger pages (350) | An I/O slot is a page | A 4 KiB slot: with bigger pages a driver would be handed another device's ports with its own. |

### See it work

`make aarch64-test` (host) builds `Image-pages-16k` and `Image-pages-64k` and boots each twice (EL1 with GIC v2, EL2 with GIC v3) on four CPUs. Each must print the whole ordinary boot plus:

```
[memory] page tables of 4 levels (AArch64), pages of 16 KiB
[memory] page tables of 3 levels (AArch64), pages of 64 KiB
```

The 16 KiB boots use QEMU's `max` CPU (a Cortex-A72 has no 16 KiB granule); the 64 KiB boots get 2 GiB, because a big page is then 512 MiB and the frames self-test takes one. Entry 350 recorded `32320 frames free of 98304 (505 MiB)` and `32646 frames free of 49152 (2040 MiB)`. Every other boot prints `, pages of 4 KiB`. Logs are in `build/aarch64/pages-16k.log` and the like.

`make la57-64-test` (host, emulated, about 2 minutes per boot according to entry 350) boots the PC on QEMU's `max` CPU by BIOS and by UEFI and requires `page tables of 5 levels` and `[selftest] paging: five levels - a page at 0xff00000000000000 mapped, written, read through the direct map, unmapped`.

At TheTaaJ's shell on the PC, `top` shows memory in MiB computed from the page size the kernel answers (entry 306's testing note).

### Read more

- [306 Page tables of any shape, the page size asked, ...](../docs/journal/306-arch-2.md)
- [350 Five-level paging, and AArch64's bigger pages](../docs/journal/350-arch-k205.md)
- [Memory](04-memory.md)

---

## Summary

- AArch64 privilege is four **exception levels**; a kernel lowers itself by writing `ELR`/`SPSR` and executing `eret`. TheTaaJ's first instructions are position-independent assembly that drops from EL2, zeroes `.bss`, builds tables and turns the MMU on through a one-GiB identity map.
- The kernel is a flat **Image** with Linux's 64-byte header, so QEMU, U-Boot and TheTaaJBoot's own UEFI loader (`BOOTAA64.EFI`) can start it; the command line travels in `/chosen` `bootargs`.
- The **device tree** is read with no heap and no trust: nodes are positions in the blob, every read is bounds-checked, every number is big-endian.
- One page-table implementation writes both CPUs' entries through a `Format` value, so the AArch64 bits are tested on the PC; the CPU itself is asked with `at`. Switching tables obeys **break before make**.
- The **GIC** (v2 and v3) is behind the `InterruptController` trait; the handler asks "which?", handles, says "done". The **generic timer** needs no calibration; deadlines step from the old deadline.
- A banked stack pointer and `svc` make program entry and system calls short; `enter_user_frame` reuses the exception return. A kernel stack overflow is detected from the stack pointer's low bits.
- Other CPUs are started by asking firmware through **PSCI** (`hvc` or `smc`, as the tree says); `TPIDR_EL1` holds the CPU's number.
- **virtio-mmio** devices are found by probing fixed places; a level-triggered line is switched off at the GIC when it fires and on again when the driver waits.
- The **PL011** is the terminal; the kernel is its only writer, output flows on every tick, and the log is merged by line.
- C ported with one changed line, because `char` is unsigned on AArch64.
- **PCI Express** on AArch64: ECAM, BARs and bridges placed by the kernel, messages through the v2m frame or the **ITS**, I/O ports as memory, and uncached DMA for non-coherent devices.
- The **port contract** lists what `arch/` provides and may call; **byte order** is kept honest by running every crate's tests as big-endian s390x under Miri; `docs/tier1-tests.md` tracks which tests run on both CPUs; the kernel boots with 16 and 64 KiB pages on AArch64 and five levels on the PC.

## Glossary

- **ASID**: address-space identifier; a tag in `TTBR0_EL1` that lets the TLB keep several processes' translations apart.
- **Backpressure**: refusing input when the next stage is full, so the refusal travels back to the source instead of data being lost.
- **BAR**: base address register; where a PCI device's registers are placed.
- **Banked register**: a register with one copy per exception level (for example the stack pointer).
- **Block**: an AArch64 page-table entry above the last level that maps a whole big page.
- **Break before make**: the rule that a translation must be removed and forgotten before a different one is installed for the same address.
- **Bridge**: a PCI device that connects a parent bus to a child bus.
- **Callee-saved register**: a register a function must return unchanged (x19-x29 on AArch64).
- **Cell**: a 32-bit number in a device-tree property.
- **Device tree (FDT, DTB)**: a block of bytes describing a machine, handed to the kernel by the loader.
- **DMA coherence**: whether a device sees what the CPUs' caches hold.
- **`dsb` / `isb`**: data and instruction synchronisation barriers.
- **ECAM**: PCI Express configuration space as memory, 1 MiB per bus.
- **Edge / level trigger**: an interrupt wanted once per rising edge, or for as long as the line is up.
- **`eret`**: exception return; the only way to lower the exception level.
- **ESR / ELR / SPSR / FAR**: the syndrome, return address, saved state and fault address registers of an exception.
- **Exception level (EL0-EL3)**: AArch64's privilege levels: programs, kernel, hypervisor, firmware.
- **Generic timer**: the counter and compare timers built into every AArch64 CPU.
- **GIC**: Arm's Generic Interrupt Controller: a distributor, plus a CPU interface (v2) or redistributors and system registers (v3).
- **Granule**: an AArch64 page size: 4, 16 or 64 KiB.
- **`hvc` / `smc`**: calls to the hypervisor (EL2) or secure monitor (EL3).
- **ITS**: GICv3's Interrupt Translation Service, which turns device messages into LPIs.
- **LA57**: x86_64's five-level paging.
- **LPI**: a GICv3 message interrupt, numbered from 8192.
- **Miri**: Rust's interpreter, used here to run tests as a big-endian CPU.
- **MPIDR**: the register that names an AArch64 CPU.
- **Little- / big-endian**: least or most significant byte stored first.
- **PL011**: Arm's UART, the serial port on QEMU `virt`.
- **Port contract**: `docs/port-contract.md`, the list of what each CPU's `arch/` must provide.
- **Position-independent code**: code that computes addresses relative to itself and runs at any address.
- **PPI / SGI / SPI**: private, software-generated and shared interrupts of the GIC.
- **PSCI**: the firmware interface for powering CPUs on and off.
- **Requester ID**: a PCI function's bus, device and function packed in 16 bits.
- **Syndrome**: the reason for an exception, as encoded in `ESR_EL1`.
- **`svc`**: supervisor call, the AArch64 system-call instruction.
- **System register**: CPU configuration register, accessed with `mrs` and `msr`.
- **`TPIDR_EL1`**: a per-CPU register the hardware never touches; TheTaaJ keeps the CPU's number there.
- **`TTBR0` / `TTBR1`**: the two page-table roots: low (programs) and high (kernel) addresses.
- **v2m frame**: GICv2's block that turns a device's message write into a shared interrupt.
- **virtio-mmio**: virtio's registers as a fixed block of memory rather than on PCI.
- **Volatile access**: a read or write the compiler must perform exactly as written.
