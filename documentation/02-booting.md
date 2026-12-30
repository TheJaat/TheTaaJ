# 02. Booting

This chapter follows a PC from the moment it is switched on to the moment TheTaaJ's kernel prints its first line, `Hello from TheTaaJ!`. It covers the two kinds of PC firmware (the old BIOS and the newer UEFI), the loaders TheTaaJ wrote for each, the one structure both hand to the kernel, the CD image that is also a USB stick, the project's own ISO writer, how a kernel of any size is loaded, the boot menu, the installer and its two kernels A and B, Secure Boot and measured boot, and the first boot outside QEMU, in VMware. [01-overview](01-overview.md) explains what TheTaaJ is; read it first if you have not. What the CPU does after the first line (the GDT, interrupts, the privilege rings) is in [03-x86_64-cpu](03-x86_64-cpu.md), and the kernel's own page tables are in [04-memory](04-memory.md). The AArch64 side of booting is touched on here and covered fully in [17-aarch64-and-portability](17-aarch64-and-portability.md). Programs loaded at random places (the user-space half of entry 316) belong to [16-security](16-security.md).

The bootloader lives in its own repository, TheBootloader, which TheTaaJ includes as the `bootloader/` submodule. The code quoted here is from the commit TheTaaJ's `main` records for it (`1cbc06d`).

---

## 1. From power-on to a loader: BIOS and UEFI

### The idea

When a PC is switched on, memory is empty and the CPU knows nothing about disks or files. It starts running code from a fixed address near the top of the first 4 GiB, where the motherboard maps a flash chip. That code is the **firmware**. Its jobs are to test and set up the hardware, find something to boot, load it into memory and jump to it.

There are two kinds of PC firmware:

- **BIOS** (Basic Input/Output System), the original from 1981. It leaves the CPU in **real mode**: the 16-bit mode of the 8086, where an address is `segment * 16 + offset` and only the first 1 MiB of memory can be reached. The BIOS reads the first 512-byte sector of the boot disk to address `0x7C00` and jumps to it. That sector must end with the two bytes `0x55 0xAA`. Everything after that is the loader's own work. The BIOS offers services through software interrupts: `int 0x13` reads disks, `int 0x15` with `EAX = 0xE820` lists memory, `int 0x10` sets video modes. They work only in real mode.
- **UEFI** (Unified Extensible Firmware Interface), the modern replacement. It puts the CPU in 64-bit mode with paging on and memory mapped one-to-one. It can read FAT file systems itself. It starts a program file, an **EFI application** in the Windows PE format, from a FAT partition called the **EFI system partition** (ESP). When nothing else is configured it starts `\EFI\BOOT\BOOTX64.EFI`. The firmware offers services as function calls ("boot services"): read a file, list memory, find the screen. A loader calls `ExitBootServices` when it is done, and from then on the firmware is gone.

A **bootloader** is the program between the firmware and the kernel. Whatever the firmware, it has to:

1. find and read the kernel file;
2. put the kernel's pieces where the kernel expects them;
3. collect what the kernel needs to know: which memory is free, where the screen is, where the ACPI tables are;
4. put the CPU into the state the kernel expects (on x86_64: 64-bit **long mode**, with paging on);
5. jump to the kernel's entry point.

On a BIOS PC, step 4 is long. The CPU starts in 16-bit real mode. It must go to 32-bit **protected mode** and then to 64-bit long mode, and each switch needs tables set up first. On UEFI the firmware has done it already.

### An analogy

Booting is like a multi-stage rocket. The first stage (the firmware) is big and general. It only has to lift the next stage. Each stage is smaller and more specific than the one before, and each is thrown away once the next one runs. The last stage carries the payload, the kernel.

Where the analogy stops being accurate: a rocket's stages are built to fit each other. A PC's stages were not. The BIOS was designed for 16-bit machines with floppy disks, and every later stage has to work around that, by switching CPU modes back and forth and by reading the disk in small pieces through a buffer below 1 MiB.

### How TheTaaJ does it

TheTaaJ has two loaders for the PC and one for AArch64, all in TheBootloader. The UEFI loader's header comment states the difference between them in one paragraph:

`bootloader/src/boot/uefi/main.c:1-24`
```c
/* main.c - TheTaaJBoot for UEFI.
 *
 * The UEFI counterpart of stage1 + stage2: it loads the same kernel ELF
 * and hands it the same TaajBootInfo, so the kernel cannot tell which
 * firmware booted it.
 *
 * UEFI does much of what the BIOS loader does by hand. The CPU is
 * already in 64-bit mode with paging on; the firmware reads FAT itself;
 * graphics, ACPI and the memory map are a function call away. What is
 * left is:
 *
 *   1. read \kernel\kernel.elf from the partition this loader came from
 *   2. copy its segments to the physical addresses it was linked for
 *   3. collect the framebuffer and the ACPI RSDP
 *   4. build page tables with the mappings the protocol promises
 *   5. take the final memory map and exit boot services - after which
 *      the firmware is gone and the machine belongs to us
 *   6. translate the memory map, switch page tables, jump
 *
 * Step 5 is the delicate one: the memory map has a "key" that changes
 * whenever memory is allocated or freed, and ExitBootServices only
 * succeeds with the current key. So nothing may allocate - not even
 * printing, which can allocate inside the firmware - between reading the
 * map and exiting. */
```

The BIOS loader has three small stages, each in a file of its own:

| Stage | File | What it does |
|---|---|---|
| MBR | `src/boot/stage1/mbr.asm` | 512 bytes, only on a USB stick or a hard disk: loads stage 1 |
| stage 1 | `src/boot/stage1/stage1.asm` | 16-bit: finds `STAGE2.BIN` in the ISO 9660 file system and loads it |
| stage 2 | `src/boot/stage2/stage2.asm` and C files | collects the memory map, sets the screen mode, reads the kernel, enters long mode, jumps |

The UEFI loader for the PC is one program, `BOOTX64.EFI`, built from `src/boot/uefi/main.c` and a few headers. The AArch64 loader is `BOOTAA64.EFI`, from `src/boot/uefi/aarch64.c`.

Entry 005 put the two PC paths side by side:

| | BIOS | UEFI |
|---|---|---|
| Starts in | 16-bit real mode | 64-bit mode already |
| Loader is | raw boot sectors and a second stage | a PE executable, `BOOTX64.EFI` |
| Reads files via | its own disk and file system code | firmware services |
| Memory map from | BIOS call `E820` | `GetMemoryMap` |
| Screen from | VBE | Graphics Output Protocol |

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Firmware supported | Both BIOS and UEFI | Only one: entry 005 says "the vision (entry #1) says TheTaaJ must boot from both legacy BIOS and UEFI". Old PCs and VMs boot by BIOS; new ones by UEFI. |
| Loader language | C, with assembly where the CPU requires it | Rust in the loader is not discussed in the journal; the BIOS loader came "from the 32-bit days" (entry 002) and the UEFI one shares its ELF loading and boot-info code (entry 005). This reason is inferred. |
| Images | One image for both firmwares (section 8) | Two ISOs: entry 005, "I did not want two ISOs". |

### See it work

`make run64` boots TheTaaJ in QEMU from BIOS (SeaBIOS); `make run64-uefi` boots the same image from UEFI (OVMF). Both are in `docs/using-taaj.md`. The terminal shows the serial log. One line in it says which loader ran:

| Line | Meaning |
|---|---|
| `  loader         TheTaaJBoot (BIOS)` | the BIOS path ran |
| `  loader         TheTaaJBoot (UEFI)` | the UEFI path ran |

`make boot64-test` and `make boot64-uefi-test` boot the image headless and check the log. `kernel/kernel64/scripts/check-boot.sh` line 120 fails the test unless that line names the expected method:

`kernel/kernel64/scripts/check-boot.sh:167`
```sh
    grep -qE "loader +TheTaaJBoot.*\($METHOD\)" "$LOG" || fail "not booted via $METHOD"
```

Each ends with `boot64-test passed` or `boot64-uefi-test passed`. They run on any of the three development machines with QEMU (TheJat-WSL, MaK-WSL, TheJat-VM), and both are part of `make test64`.

### Read more

- [005 One ISO, Two Firmwares: Booting by UEFI Too](../docs/journal/005-uefi-boot-and-boot-tests.md)
- [002 A New Kernel: 64-bit, in Rust, Booted by the Same Loader](../docs/journal/002-the-64-bit-rust-kernel.md)

---

## 2. The handoff contract: TaajBootInfo

### The idea

A kernel and its loader have to agree on two things: the state of the machine at the jump (CPU mode, page tables, registers), and where the facts the loader collected are. Such an agreement is a **boot protocol**. Linux has its own, and many hobby kernels use Multiboot or Limine's. A protocol is a promise made by every loader and relied on by one kernel. If it is kept, the kernel does not need to know which loader ran.

Two programs written in different languages can share a structure in memory only if both lay it out the same way: the same field order, the same sizes and the same padding. C fixes that layout by rules. Rust, by default, may reorder fields, so the Rust side has to ask for C's layout.

### An analogy

A boot protocol is like the handover sheet a night nurse gives the day nurse. It has fixed boxes: patient, medication, what happened overnight. The day nurse does not need to know who worked the night. They read the boxes.

Where the analogy stops being accurate: a nurse can ask about a box that makes no sense. The kernel cannot ask. It can only check what it was given (a magic number, a version, a size) and stop if the check fails.

### How TheTaaJ does it

Entry 001 chose one rule for booting: **every bootloader fills in the same `TaajBootInfo` structure**, and the kernel never knows how it was booted. The bootloader's header defines it, starting with the machine state the kernel may rely on:

`bootloader/headers/boot/taajboot.h:22-44`
```c
 * Machine state on entry to the kernel (x86_64):
 *
 *   - 64-bit long mode, interrupts disabled, no IDT the kernel may rely
 *     on
 *   - RDI = physical address of the TaajBootInfo
 *   - paging on, with two mappings, both using 2 MiB pages:
 *       identity      virtual 0 .. N -> physical 0 .. N, where N is at
 *                     least 4 GiB (the UEFI loader maps all of RAM)
 *       kernel window virtual 0xFFFFFFFF80000000 + x -> physical x,
 *                     for x in 0 .. 1 GiB
 *     The identity map exists so the kernel can read this structure and
 *     the framebuffer before it has page tables of its own. It should
 *     build its own and stop relying on these early.
 *   - this structure, the memory map and the page tables in use at entry
 *     are below 4 GiB, and are memory the kernel must not hand out until
 *     it has switched to its own page tables:
 *       BIOS  all of it lives below 1 MiB
 *       UEFI  all of it is in TAAJ_MEMORY_LOADER regions
 *     The kernel image itself is in a LOADER (UEFI) or USABLE (BIOS)
 *     region; KernelPhysical/KernelSize say where.
 *   - the stack pointer is valid but tiny; set up a stack before
 *     anything else.
 */
```

Then the structure itself. Each field's byte offset is written beside it:

`bootloader/headers/boot/taajboot.h:88-117`
```c
typedef struct _TaajBootInfo {
    uint64_t Magic;             /*   0  TAAJ_BOOT_MAGIC                 */
    uint32_t Version;           /*   8  TAAJ_BOOT_VERSION                */
    uint32_t Size;              /*  12  sizeof(TaajBootInfo_t)           */

    uint64_t KernelPhysical;    /*  16  lowest physical byte loaded      */
    uint64_t KernelVirtual;     /*  24  where that byte is mapped        */
    uint64_t KernelSize;        /*  32  span of the image, .bss included */

    uint64_t RamdiskAddress;    /*  40  physical; 0 = none               */
    uint64_t RamdiskSize;       /*  48                                   */

    uint64_t MemoryMap;         /*  56  physical TaajMemoryRegion_t[]    */
    uint32_t MemoryMapCount;    /*  64                                   */
    uint32_t BootMethod;        /*  68  TAAJ_BOOT_BIOS / TAAJ_BOOT_UEFI   */

    uint64_t AcpiRsdp;          /*  72  physical; 0 = not found          */
    uint64_t DeviceTree;        /*  80  physical; 0 = none (x86)         */
    uint64_t CommandLine;       /*  88  physical C string; 0 = none      */

    TaajFramebuffer_t Framebuffer; /* 96                                 */

    uint64_t LoaderName;        /* 128  physical C string                */
} TaajBootInfo_t;                               /* 136 bytes */

/* The same promise the Rust side makes, checked here too: if a field
 * is ever added in the middle, both sides fail to compile. */
typedef char TaajBootInfoSizeCheck[(sizeof(TaajBootInfo_t) == 136) ? 1 : -1];
typedef char TaajFramebufferSizeCheck[(sizeof(TaajFramebuffer_t) == 32) ? 1 : -1];
typedef char TaajMemoryRegionSizeCheck[(sizeof(TaajMemoryRegion_t) == 24) ? 1 : -1];
```

The last three lines are a C trick for a compile-time check. An array cannot have size `-1`, so if the size is wrong the type declaration does not compile.

The kernel has its own copy in Rust, in `kernel/kernel64/src/bootinfo.rs`. `#[repr(C)]` on the struct tells Rust to use C's layout rules. Then a block of checks runs inside the compiler:

`kernel/kernel64/src/bootinfo.rs:507-528`
```rust
const _: () = {
    use core::mem::offset_of;

    assert!(size_of::<MemoryRegion>() == 24);
    assert!(size_of::<Framebuffer>() == 32);
    assert!(size_of::<BootInfo>() == 136);

    assert!(offset_of!(BootInfo, version) == 8);
    assert!(offset_of!(BootInfo, kernel_physical) == 16);
    assert!(offset_of!(BootInfo, ramdisk_address) == 40);
    assert!(offset_of!(BootInfo, memory_map) == 56);
    assert!(offset_of!(BootInfo, memory_map_count) == 64);
    assert!(offset_of!(BootInfo, boot_method) == 68);
    assert!(offset_of!(BootInfo, acpi_rsdp) == 72);
    assert!(offset_of!(BootInfo, command_line) == 88);
    assert!(offset_of!(BootInfo, framebuffer) == 96);
    assert!(offset_of!(BootInfo, loader_name) == 128);

    assert!(offset_of!(Framebuffer, pitch) == 16);
    assert!(offset_of!(Framebuffer, bpp) == 20);
    assert!(offset_of!(Framebuffer, blue_shift) == 26);
};
```

Rust features here:

- `const _: () = { ... };` is a constant with no name (`_`) whose value is the empty type `()`. Its only purpose is to make the compiler evaluate the block. Code in a `const` runs at compile time.
- `assert!` inside a `const` is checked during compilation. A false assertion is a build error, not a crash at run time.
- `size_of::<T>()` gives a type's size in bytes. `offset_of!(Type, field)` gives a field's byte offset. Both are known at compile time.

If someone adds a field in the middle of the C structure and not the Rust one, both sides fail to build. Entry 002 says: "A wrong layout becomes a build error instead of a mystery at boot."

#### Fields after the first 136 bytes

Later fields are only ever appended, and `Size` says how many the loader wrote. The Rust structure stays at 136 bytes; the kernel reads each later field by its offset, and only when `Size` covers it (`BootInfo::after` in `bootinfo.rs`). A kernel started by an older loader gets `None` and goes on without the field. Today the C structure is 176 bytes:

| Offset | Field | What |
|---|---|---|
| 136 | `Smbios` | SMBIOS's entry point (K227); 0 = the kernel looks for one |
| 144 | `CrashRecord` | the last boot's crash record (K224), in the loader's memory; 0 = none |
| 152 | `CrashRecordSize` | its size in bytes |
| 156 | `RuntimeRegionCount` | how many `RuntimeRegions` |
| 160 | `RuntimeServices` | UEFI's runtime services table; 0 = none (a BIOS boot) |
| 168 | `RuntimeRegions` | the memory those services use: `TaajMemoryRegion_t[]`, `Type` one of `TAAJ_RUNTIME_CODE`, `_DATA`, `_MMIO` |

The crash record is a UEFI variable, `TaajCrash`, which the kernel writes when it stops and which survives a power-off. The UEFI loader reads it, checks it (`bootloader/src/boot/uefi/crashrec.h`: magic `TJCR`, version, length, CRC32), deletes it, and hands the bytes on; on AArch64 they go in the device tree, as `/chosen`'s `taaj,crash-record`. The kernel checks them again (`crashvar.rs`) and keeps them (`lastboot.rs`). To write the next record, the kernel calls the firmware's `SetVariable` (`efi.rs`). The loader does not call `SetVirtualAddressMap`, so the firmware still runs at its physical addresses. The kernel therefore makes page tables of their own for these calls: its own upper half, plus each runtime region mapped where it is. A call switches to them with interrupts off. `make crashrec64-test` and `make aarch64-crashrec-test` follow a record from one boot to the next.

**On AArch64 (`crash-rec-2`).** The AArch64 kernel reads a device tree, not the TaajBoot info, so the loader passes the same facts in `/chosen` as `taaj,efi-runtime`. It is big-endian, like every number in a tree: the runtime services table's address, then a base, length and kind (`TAAJ_RUNTIME_*`) for each runtime region, 8 bytes each (`aarch64.c`, from the final memory map after `ExitBootServices`; `efiruntime.rs` reads it). The tables for the call are made by the same code as on the PC (`efi::init`). The kernel's half is in the other root register, TTBR1, so the services' tree has only the runtime regions, and the call puts it in TTBR0, a process's place. That is in assembly (`efi_set_variable_through` in `efi.rs`):
- it saves the vector registers and x18, which the firmware may change;
- it switches TTBR0 to the services' tables with ASID 0, turns the low half on, and drops ASID 0's TLB entries before and after the call;
- it reads `SetVariable` from the table through those tables, calls it, and puts TTBR0 and TCR back as they were.

Every way the kernel stops then writes the record in one place, as on the PC: `arch::halt_forever`, on the CPU that stopped the others (`STOPPER`, here its `MPIDR_EL1`), calls `logtap::to_firmware`. That is the same function, with the same once-only flag, on both architectures.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| One handoff structure for every loader | `TaajBootInfo` | A kernel that knows about each loader: then "a new way to boot is then a new loader, never a change to the kernel" (`taajboot.h`) would not hold. Entry 005 proved the point: adding UEFI changed the kernel only by naming one new memory type. |
| Layout checks | At compile time, on both sides | Only at run time: a wrong offset would read the wrong field silently (entry 002). |
| Addresses | Physical, in 64-bit fields, even from 32-bit code | Pointer-sized fields: the 32-bit BIOS loader and the 64-bit kernel would disagree on sizes (`taajboot.h`'s rules). |
| Growth | Fields only appended; `Size` says how much a loader filled | Changing fields in place: an older loader and a newer kernel would misread each other (`taajboot.h`). |
| Own protocol | TaajBoot | Multiboot or another existing protocol: the journal does not compare them. The BIOS loader still fills a MultiBoot structure for the old 32-bit kernel (section 3). This row is inferred. |

### See it work

`make run64` prints the boot info soon after the first line. Entry 002's testing note lists what to look for:

| Line | Meaning |
|---|---|
| `Hello from TheTaaJ!` | the kernel reached Rust code and the serial console works |
| `loader         TheTaaJBoot (BIOS)` | the boot info was valid, and says how the machine was booted |
| `memory map     7 regions:` and ranges marked `usable` or `reserved` | the loader's memory map arrived intact |
| `framebuffer    1024x768, 32 bpp, ...` | the screen description arrived |

The number of memory regions depends on the machine and the firmware; 7 is what entry 002 saw under SeaBIOS.

### Read more

- [002 A New Kernel: 64-bit, in Rust, Booted by the Same Loader](../docs/journal/002-the-64-bit-rust-kernel.md)
- [005 One ISO, Two Firmwares: Booting by UEFI Too](../docs/journal/005-uefi-boot-and-boot-tests.md)

---

## 3. The BIOS path: MBR, stage 1 and stage 2

### The idea

A BIOS loads 512 bytes and jumps. That is too small for a loader that reads a file system, so loaders come in stages. Each stage is loaded by the one before and loads a bigger one.

Three CPU modes matter on the way:

- **Real mode** (16-bit). Addresses are `segment:offset`, meaning `segment * 16 + offset`. With segment registers at 0 only the first 64 KiB can be reached. BIOS services work only here.
- **Protected mode** (32-bit). Entered by setting bit 0 (PE) of control register `CR0`. Segments now come from a table, the **GDT** (Global Descriptor Table), and 32-bit addresses reach 4 GiB. The BIOS's interrupt services no longer work: their code is 16-bit and expects real-mode addresses.
- **Long mode** (64-bit). Needs paging on. Section 6 covers it.

Two pieces of PC history get in the way:

- **The A20 line.** The 8086 had 20 address lines, so an address past 1 MiB wrapped around to 0. Some old programs relied on that, so PCs kept address line 20 switched off at power-on. A loader must switch it on, or every odd megabyte is a copy of the even one below it.
- **Where things may go.** Below 1 MiB the BIOS keeps its own data (the interrupt table at 0, the BIOS data area at `0x400`), the video memory is at `0xA0000`, and ROMs are above that. A loader has the gaps between.

### An analogy

The stages are like getting into a building whose front door only opens onto a small porch. The porch (512 bytes) holds just enough to unlock the hall (stage 1). The hall holds the key to the rest (stage 2). Each room is bigger than the last.

Where the analogy stops being accurate: in a building you can walk back to the porch. In a PC, going back to real mode to ask the BIOS for something means switching the CPU's mode down and up again, which stage 2 does for every disk read (section 4).

### How TheTaaJ does it

**From a USB stick or a hard disk: the MBR.** A CD has its own boot standard (El Torito, section 8), but a disk's first sector is a **Master Boot Record**: 446 bytes of code, a table of four partitions, and `0x55 0xAA`. TheTaaJ's MBR is `mbr.asm`. A BIOS loads it to `0x7C00`, which is also where stage 1 must go. So it first copies itself out of the way, to `0x0600`:

`bootloader/src/boot/stage1/mbr.asm:20-35`
```nasm
BITS 16
ORG 0x0600

start:
    cli
    xor ax, ax
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov sp, 0x7C00
    cld
    mov si, 0x7C00
    mov di, 0x0600
    mov cx, 256
    rep movsw
    jmp 0:moved
```

`rep movsw` copies `CX` words (256 words, 512 bytes) from `DS:SI` to `ES:DI`. The far jump `jmp 0:moved` continues in the copy. It then reads stage 1 with the BIOS's **extended read**, `int 13h` function `42h`, which takes a sector number (LBA, logical block address) instead of the old cylinder-head-sector numbers:

`bootloader/src/boot/stage1/mbr.asm:40-58`
```nasm
    ; LBA reads (int 13h extensions): every BIOS since the late 1990s,
    ; and the only way to reach past the first 8 GB.
    mov ah, 0x41
    mov bx, 0x55AA
    int 0x13
    jc no_extensions
    cmp bx, 0xAA55
    jne no_extensions
    mov eax, [stage1_lba]
    mov [dap.lba], eax
    mov eax, [stage1_lba + 4]
    mov [dap.lba + 4], eax
    mov si, dap
    mov ah, 0x42
    mov dl, [drive]
    int 0x13
    jc read_failed
    mov dl, [drive]
    jmp 0:0x7C00
```

Function `41h` asks whether the extensions exist; function `42h` reads, described by a **disk address packet** (DAP) in memory. The DAP and the place where the image's writer stores stage 1's sector number are at the end of the sector:

`bootloader/src/boot/stage1/mbr.asm:79-96`
```nasm
; The disk address packet for int 13h, ah=42h: 4 sectors (2 KiB, as El
; Torito loads) to 0000:7C00.
align 4
dap:
    db 16, 0
    dw 4
    dw 0x7C00, 0x0000
.lba: dq 0

s_no_extensions: db "TheTaaJ: this BIOS cannot read disks by LBA", 13, 10, 0
s_read_failed: db "TheTaaJ: cannot read the loader from the disk", 13, 10, 0

times 0x1B0 - ($ - $$) db 0
stage1_lba: dq 0
; The disk signature, the partition table and the boot signature are
; xorriso's to write.
times 510 - ($ - $$) db 0
dw 0xAA55
```

`times N db 0` pads with zeros up to a fixed offset. `0x1B0` is where ISOLINUX, a well-known Linux CD loader, keeps the same number, so the image tools already knew the convention. (The comment's "xorriso" is the external tool that wrote these fields until TheTaaJ's own `mkiso` replaced it; section 8.)

**Stage 1** is `stage1.asm`. It runs at `0x7C00` in real mode. It asks the BIOS how big the disk's sectors are, reads the ISO 9660 volume descriptors, finds `STAGE2.BIN` in the root directory and loads it to segment `0x0CC0`, offset 0 (physical `0xCC00`):

`bootloader/src/boot/stage1/stage1.asm:27-28, 141-142, 248-250`
```nasm
%define STAGE2_AREA_SEGMENT	0x0CC0
%define STAGE2_AREA_OFFSET	0x0000;0x0500
// ...
	call DiskSectorSize
	call Read_volume_descriptors
// ...
	;; Jump to the loaded binary stage2
	; jump to the stage 2 land
	jmp STAGE2_AREA_SEGMENT:STAGE2_AREA_OFFSET	; 0x0000:0x0500
```

**Stage 2** starts in real mode too, collects what only the BIOS can give, and then leaves real mode:

`bootloader/src/boot/stage2/stage2.asm:83-120`
```nasm
    ;; Detect the Size of Both the Lower and Higher Memory
    ;; with the Use of int 0x15.
    call SetupMemory
    ;; -------------------------------------------------------------------

    ;; -------------------------------------------------------------------
    ;; Enable A20 Gate (Line)
    call EnableA20Gate
    ;; -------------------------------------------------------------------


    ;; -------------------------------------------------------------------
    call InstallGdt32
    ;; -------------------------------------------------------------------

    ;; -------------------------------------------------------------------
    ;; Get Best Video Mode and its information
    mov si, sMarkVesa
    call SerialMark16
    call VesaSetup
    mov si, sMarkVesaDone
    call SerialMark16
    ;; -------------------------------------------------------------------

    ;; -------------------------------------------------------------------
    ;; We now have to get into the 32-bit land to copy the
    ;; kernel to 0x1000000, then get back to real mode,
    ;; to do other things.
    ; Go, Go, Go - with interrupts off: from the moment PE is set until
    ; Temp32Bit, the IDT is still the real-mode one, and an interrupt
    ; there is a triple fault (seen under KVM: TCG rarely hits the window)
    cli
    mov eax, cr0
    or eax, 1
    mov cr0, eax
	
    ; Jump to temporary 32-bit
    jmp CODE_DESC:Temp32Bit
```

Step by step:

- `SetupMemory` calls `int 15h` with `E820` to get the **memory map**: a list of regions, each with a base, a length and a type (1 is usable RAM). `taajboot.h` keeps types 1-5 equal to E820's so this map passes through unchanged.
- `EnableA20Gate` switches the A20 line on.
- `InstallGdt32` loads a GDT with 32-bit, 16-bit and 64-bit code segments (the 64-bit one is used in section 6).
- `VesaSetup` asks the video BIOS (VBE, the VESA BIOS Extensions) for a graphics mode with a **linear framebuffer**: the screen's pixels as one block of memory the kernel can write.
- `cli` turns interrupts off, `or eax, 1` sets PE in `CR0`, and the far jump loads `CS` with a 32-bit segment.

The comment above `cli` records a bug: between setting PE and loading a protected-mode interrupt table, an interrupt would use the real-mode table and fault three times in a row, a **triple fault**, which resets the PC. It was seen under KVM.

In 32-bit mode (`Temp32Bit`) stage 2 opens the file system, reads the kernel, places it (section 5), drops back to 16-bit mode to set the screen mode, and then enters protected mode for the last time. There it decides which kernel it has:

`bootloader/src/boot/stage2/stage2.asm:527-538`
```nasm
	;; A 64-bit kernel takes a different road from here: page tables,
	;; long mode, and a TaajBootInfo instead of the MultiBoot structures.
	cmp dword [g_kernelIs64], 0
	je .Kernel32

	push VesaModeInfo
	push BootHeader
	call prepare_long_mode          ; returns the PML4 address in EAX
	add esp, 8
	mov esi, sMarkJump
	call SerialMark32               ; changes no register: EAX is kept
	jmp EnterLongMode               ; does not return
```

`g_kernelIs64` was set by the ELF loader. A 64-bit kernel goes through `prepare_long_mode` (section 6). The other branch, `.Kernel32`, is for the original 32-bit kernel, which takes a Multiboot structure; TheTaaJ's current kernel is the 64-bit one.

**Built with clang.** Until entry 259 stage 2's C was compiled with `i686-elf-gcc`, a cross compiler every machine had to build for itself. It is now built by clang by default (`BOOT_CC` in `bootloader/config.mk`), with `--target=i686-elf -march=i686 -mno-mmx -mno-sse -mno-sse2 -mno-80387`. The last four flags matter: clang's i686 would otherwise use SSE registers, and nothing in the loader has set them up. Two changes were needed: a `memset` for stage 2 (clang calls one to zero a local array, gcc wrote a loop) and a missing `;` in a header. Stage 2 is 21,989 bytes from clang, against 20,261 from gcc. `BOOT_CC=gcc` still builds the old way.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The MBR | About 100 lines of assembly of TheTaaJ's own | ISOLINUX's `isohdpfx.bin`: "it is someone else's binary. About 100 lines of assembly, each explained, fit the project better" (entry 090). |
| The MBR moves itself | To `0x0600`, then loads stage 1 to `0x7C00` | Loading stage 1 elsewhere: stage 1 is written for `ORG 0x7C00`, where El Torito puts it on a CD (entry 090). |
| Long mode entered from the old protected-mode loader | Stage 2 extended (entry 002) | A new loader: entry 002 kept "my own, from the 32-bit days, extended to switch the CPU into 64-bit long mode". Inferred: one loader for the 32-bit and 64-bit kernels. |
| Compiler for stage 2 | clang by default, gcc on request | Keeping the cross compiler: it was the longest step of a machine's setup, and everything else in C is built with clang (entry 259). |
| SSE in the loader | Turned off by flags | clang's default i686 CPU, which has SSE: nothing in the loader sets the SSE registers up (entry 259). |

### See it work

`make boot64-test` boots the BIOS path headless. Entry 144 put stage 2's steps on the serial port, so the boot log shows how far a boot got. The markers are strings in `stage2.asm`:

`bootloader/src/boot/stage2/stage2.asm:579-589`
```nasm
;; The loader's steps on the serial port (K23, serial.inc).
sMarkStarted      db '[stage2] started', 0
sMarkVesa         db '[stage2] memory map, A20 and GDT done; choosing a screen mode', 0
sMarkVesaDone     db '[stage2] screen mode chosen; reading the kernel', 0
sMarkKernelRead   db '[stage2] kernel read', 0
sMarkCannotLoad   db '[stage2] cannot load the kernel', 0
sMarkKernelLoaded db '[stage2] kernel loaded (ELF)', 0
sMarkRamdisk      db '[stage2] ramdisk done', 0
sMarkMode         db '[stage2] setting the screen mode', 0
sMarkModeSet      db '[stage2] screen mode set', 0
sMarkJump         db '[stage2] page tables built; to the kernel', 0
```

A full BIOS boot shows them in this order before `Hello from TheTaaJ!`. A boot that stops after `screen mode chosen; reading the kernel` failed reading or placing the kernel.

Entry 259's testing note checks a clang-built stage 2: `rm -rf bootloader/build/stage2 && make boot64-test`. Deleting the build directory is needed once, because make does not rebuild objects when only the compiler changed.

### Read more

- [090 Booting from a USB stick](../docs/journal/090-booting-from-a-usb-stick.md)
- [259 The BIOS loader built with clang](../docs/journal/259-boot-secure.md)
- [144 Boot time, measured and cut: the loader was copying a byte at a time and talking to the screen](../docs/journal/144-boot-time.md)

---

## 4. Reading the disk through the BIOS, and making it fast

### The idea

A loader must read the disk before any driver exists. A BIOS has drivers for every disk it can boot from (IDE, SATA, USB, NVMe) and offers them all through one call, `int 13h`. The catch is that `int 13h` works only in real mode and can only write into the first 1 MiB, while the kernel goes above 1 MiB.

The usual answers are:

- stay in real mode and use **unreal mode** (a trick that keeps 32-bit segment limits in real mode);
- write your own disk drivers in the loader;
- or switch to real mode for each read, read into a **bounce buffer** below 1 MiB, switch back and copy the data up.

Disks also differ in **sector size**. A CD's sector is 2048 bytes. A hard disk's or a USB stick's is 512. ISO 9660, the CD file system, counts in 2048-byte sectors.

### An analogy

Reading through the BIOS is like a library where books may only be read in the lobby. Each time, you walk to the lobby, read a few pages, copy them by hand, and walk back to your desk. The walk is the cost. Carrying more pages per trip saves walks.

Where the analogy stops being accurate: on a real PC the "walk" (two mode switches) is cheap. It becomes expensive under emulation, where every mode switch is many host instructions. Entry 143's speed-up was mostly for emulated boots.

### How TheTaaJ does it

`bios_read` in `stage2.asm` is the walk to the lobby:

`bootloader/src/boot/stage2/stage2.asm:284-296`
```nasm
;; -------------------------------------------------------------------
;; bios_read(lba, count) - for bios_disk.c, from 32-bit C
;;
;; Reads `count` sectors of the boot disk, from sector `lba`, into
;; BIOS_BUFFER (0x60000) with int 13h function 42h. Returns 0, or the
;; BIOS's error code (never 0 on an error: 0xFF if it gave none).
;;
;; int 13h works only in real mode, so: down to 16-bit protected mode
;; (CODE16_DESC), protection off, real mode with the BIOS's interrupt
;; table; the call; and back up the same way. The stack stays where it
;; is: it is below 64 KiB, so SS = 0 and SP = ESP's low half reach it.
;; This code must be below 64 KiB too - real mode's CS = 0 reaches no
;; further - and stage2.asm is linked first, at 0xCC00.
```

The route down is: 32-bit to 16-bit protected mode, clear PE, a far jump to set `CS` to 0, the real-mode interrupt table loaded with `lidt`, then `int 0x13`. The way back is the reverse. The DAP points at `0x6000:0000`, physical `0x60000`, the bounce buffer.

`bios_disk.c` is the C side. It reads up to 16 ISO sectors per call and copies them from the buffer to where they go:

`bootloader/src/boot/stage2/bios_disk.c:36-70`
```c
/* The most ISO sectors one int 13h call reads (K131). Every call costs
 * the trip to real mode and back - cheap on a PC, expensive emulated:
 * one sector at a time, the kernel's 830 sectors took most of an
 * emulated boot (K51, entry 105). Sixteen is 32 KiB: within the BIOS
 * buffer (0x60000 up to the ISO reader's buffers at 0x80000), inside one
 * 64 KiB block, as some BIOSes need for their DMA, and 64 of a stick's
 * 512-byte sectors - below the 127 many BIOSes take at most per call. */
#define READ_MAX 16

/* `count` ISO sectors (2048 bytes each) of the boot disk from `lba`, into
 * `buffer`: as few BIOS calls as READ_MAX allows. 0, or -1 if the BIOS
 * could not read one of them. */
int read_sectors(unsigned int lba, unsigned int count, unsigned char *buffer) {
    unsigned int per = ISO_SECTOR / (wDiskSectorSize == 512 ? 512 : ISO_SECTOR);
    while (count > 0) {
        unsigned int n = count < READ_MAX ? count : READ_MAX;
        int read = 0;
        /* Twice before giving up: the first read of a USB device sometimes
         * fails while the BIOS's driver is still waking it. */
        for (int attempt = 0; attempt < 2 && !read; attempt++) {
            read = bios_read(lba * per, n * per) == 0;
        }
        if (!read) {
            boot_print("[DISK] the BIOS could not read sectors from ");
            boot_print_hex(lba);
            boot_print("\n");
            return -1;
        }
        memcpy(buffer, BIOS_BUFFER, (int)(n * ISO_SECTOR));
        buffer += n * ISO_SECTOR;
        lba += n;
        count -= n;
    }
    return 0;
}
```

`per` turns ISO sectors into the disk's own sectors: 4 when the disk has 512-byte sectors, 1 on a CD. The size comes from `DiskSectorSize` in `headers/boot/disk.inc`, which asks `int 13h` function `48h` and reads bytes `0x18-0x19` of its answer. Stage 1 uses the same answer when it reads stage 2:

`bootloader/headers/boot/disk.inc:53-61`
```nasm
ReadFromDiskUsingExtendedBIOSFunction:
	pushad
	cmp	word [wDiskSectorSize], 512
	jne	.AsGiven
	shld	esi, eax, 2
	shl	eax, 2
	shl	ecx, 2
	mov	edx, 512
.AsGiven:
```

`shld esi, eax, 2` and `shl eax, 2` multiply a 64-bit sector number (high half in `ESI`, low half in `EAX`) by 4; `shl ecx, 2` multiplies the count by 4.

**History.** Before entry 090, stage 2 had its own ATAPI driver (`ata.c` and `ISO9660.c`, 1100 lines) for IDE CD drives. It could not boot from a SATA CD or a USB stick. Entry 090 deleted it and read every boot disk through `int 13h`. Stage 2 shrank from 30,561 to 20,293 bytes. The first `bios_read` read one 2 KiB sector per trip. Entry 143 (K131) made it read 16:

- the kernel took 830 trips before, 52 after;
- an emulated boot to the kernel's first line went from a median of 38.3 s to 21.3 s on a busy laptop, and from 13.73 s to 8.33 s on an idle one;
- under KVM the change was small (1.29 s to 1.21 s idle).

**Then the rest of the time.** Entry 144 (K23) timed each of stage 2's steps from outside, with `tools/boot-timeline.py`, and found two more costs:

```
  1.381  [stage2] started
  1.415  [stage2] screen mode chosen; reading the kernel
  6.902  [stage2] kernel read                 5.5 s
 11.915  [stage2] kernel loaded (ELF)         5.0 s  - and no disk at all
 12.154  Hello from TheTaaJ!
```

Placing the kernel took 5 s with no disk involved: stage 2 is compiled without optimisation, and its `memcpy` copied one byte per loop. Now `mem.c` uses the x86's block instructions:

`bootloader/src/boot/stage2/mem.c:39-50`
```c
static void copy_forward(void *dest, const void *src, unsigned int n) {
	unsigned int words = n / 4, bytes = n % 4;
	__asm__ volatile ("cld\n\trep movsl" : "+D"(dest), "+S"(src), "+c"(words) : : "memory");
	__asm__ volatile ("rep movsb" : "+D"(dest), "+S"(src), "+c"(bytes) : : "memory");
}

static void fill(void *dest, unsigned char value, unsigned int n) {
	unsigned int words = n / 4, bytes = n % 4;
	unsigned int pattern = value * 0x01010101u;
	__asm__ volatile ("cld\n\trep stosl" : "+D"(dest), "+c"(words) : "a"(pattern) : "memory");
	__asm__ volatile ("rep stosb" : "+D"(dest), "+c"(bytes) : "a"(pattern) : "memory");
}
```

`rep movsl` copies `ECX` 4-byte words from `ESI` to `EDI` in one instruction; `rep stosl` fills them with `EAX`. The `"+D"`, `"+S"`, `"+c"` and `"a"` parts are GCC-style inline-assembly constraints: they tell the compiler which register holds which variable. The ELF step went from 5 s to 0.01 s, emulated.

Under KVM, the remaining cost was the screen. The VGA text screen is emulated memory under KVM, so every byte written leaves the virtual machine. Stage 2 printed a line per directory entry, per search and per read. Entry 144 removed that chatter and kept the mount, the kernel's loading, the ramdisk, and every error.

Entry 144's numbers, on MaK-WSL with the laptop idle:

| | before K131 | after K131 | after K23 |
|---|---|---|---|
| to the kernel, emulated | 13.73 s | 8.33 s | 0.34 s |
| to the kernel, KVM | 1.29 s | 1.21 s | 0.50 s |
| to the shell, emulated | 17.5, 18.0, 17.9 s | | 3.8, 3.9, 3.9 s |
| to the shell, KVM | 4.1, 4.2, 3.9 s | | 3.2, 3.3, 3.3 s |

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to read every boot disk | `int 13h` for all of them | The ATAPI driver as a fallback: "the only code in stage2 that probed hardware directly, and on a real PC without IDE that probing is the riskiest thing the loader did" (entry 090). |
| Sectors per call | 16 (32 KiB) | 64, as many as the buffer holds: 16 stays inside every BIOS limit the author knew of, including the 64 KiB DMA block; 52 calls instead of 830 is most of the gain (entry 143). |
| Mode switches | One down and up per call | Staying in real mode for the whole read: "the ISO reader in 16-bit code, or unreal mode - much more change for the last few percent" (entry 143). |
| Faster copying | `rep movs` / `rep stos` in `mem.c` | Compiling stage 2 with `-O2`: it changes every line of a loader whose timing-sensitive real-mode parts were written for `-O0` (entry 144). |
| The screen | Quieter | A RAM copy of the screen written out at the end: "The chatter helped nobody" (entry 144). |
| 16 kept after measuring | 16 | 32: tried under KVM, 0.53 s against 0.55-0.77 s; calls are not what costs there (entry 144). |
| Timing | Stamped from outside by the host | Time stamps in the kernel's log: stage 2 and the firmware have no usable clock (entry 144). |

### See it work

Two scripts from the journal's testing notes, run on the host after `make iso64`:

```
tools/boot-time.sh build/image64.iso tcg
python3 -I tools/boot-timeline.py build/image64.iso --accel tcg
```

`boot-time.sh` prints `boot-time (tcg): median ...`, the time from starting QEMU to `Hello from TheTaaJ!`. `boot-timeline.py` prints each serial line with its time, then the biggest gaps; after entry 144, `[stage2] started` to `Hello from TheTaaJ!` is well under a second, emulated. Both boot QEMU, so they are not light work. Times depend on the machine and its load: entry 143's busy and idle medians differ by almost three times.

### Read more

- [090 Booting from a USB stick](../docs/journal/090-booting-from-a-usb-stick.md)
- [143 A fast BIOS read: sixteen sectors per trip to real mode](../docs/journal/143-fast-bios-read.md)
- [144 Boot time, measured and cut: the loader was copying a byte at a time and talking to the screen](../docs/journal/144-boot-time.md)

---

## 5. Loading a kernel of any size

### The idea

A kernel file is an **ELF** file (Executable and Linkable Format). Besides headers, it holds **segments**. Each segment has:

- where it is in the file (`p_offset`, `p_filesz`);
- where it goes in memory: a physical address (`p_paddr`) and a virtual one (`p_vaddr`);
- how much memory it takes (`p_memsz`). When that is more than the file holds, the rest is zeroed. That rest is the `.bss`, the variables that start at zero.

A loader reads each loadable (`PT_LOAD`) segment to its address. It must check every number first. A damaged or hostile file can give an offset past the end of the file, a size that wraps around past 4 GiB, or an address on top of the loader itself.

It must also put segments only in **usable** memory. The memory map says which ranges are RAM. Others hold devices, ACPI tables, or nothing at all.

### An analogy

Loading a kernel is like moving furniture into a new flat from a moving van. Each piece has a label saying which room it goes to. A careful mover checks that the room exists and is empty before carrying the piece in.

Where the analogy stops being accurate: the old loader unloaded the whole van into one corridor first (a "staging buffer") and then carried each piece from there. That corridor was the limit on how much furniture there could be, which is the story of this section.

### How TheTaaJ does it

**The walls, in order.**

- **2 MiB (entry 022).** The BIOS loader read the kernel file whole to 3 MiB, copied its segments to 1 MiB and up, and put the ramdisk at 2 MiB. So it refused a kernel that reached 2 MiB, with a message on the screen only. The headless tests read the serial port, so five of six fault tests failed with an empty log. The kernel was `0xff0f0` bytes long, 3,856 bytes below the wall. Entry 022 made the limit a link-time error and built user programs for size, which took the kernel from `0xff0f0` to `0xd00f0` bytes.
- **3 MiB (entry 048).** The ramdisk moved into the staging buffer once that buffer was no longer needed, so the kernel could reach 3 MiB. The entry added `big64-test`: a kernel made too big on purpose, carrying ballast bytes computed from a formula, which the kernel checks byte by byte. When broken on purpose, it reported `8153 of 786432 bytes wrong`: a ramdisk of 8192 random bytes written over it.
- **1 GiB (entry 146, K130).** No staging at all. Each segment is read from the file straight to its place.

**Reading only the header first.** `load_kernel` in `vfs.c` opens the file and reads 64 bytes:

`bootloader/src/boot/stage2/vfs.c:92-105`
```c
    /* Its header first: a 64-bit kernel is not staged - load_elf reads
     * each of its segments from the file to where it goes (K130: the
     * whole file at 3 MiB, its segments below that, was a wall at 3 MiB
     * that every lane was nearing). Only a 32-bit kernel is read whole,
     * as before. */
    if (file->size < sizeof(g_kernelHead)
        || vfs_ops.read(file, g_kernelHead, sizeof(g_kernelHead), 0) != (int)sizeof(g_kernelHead)) {
        boot_print("Kernel read failed!\n");
        return 0;
    }
    if (g_kernelHead[4] == 2) {     /* EI_CLASS: ELFCLASS64 */
        boot_print("Kernel found: 64-bit, its segments are read in place\n");
        return 1;
    }
```

`g_kernelHead[4]` is the ELF header's class byte: 2 means a 64-bit file. Only the old 32-bit kernel is still read whole.

**The limits.** `elf.c` sets them:

`bootloader/src/boot/stage2/elf.c:185-195`
```c
/* Where the long-mode page tables map the kernel window: virtual
 * KERNEL_WINDOW + x is physical x, for x below KERNEL_WINDOW_SIZE. Must
 * match longmode.c, and the TaajBoot contract in taajboot.h. */
#define KERNEL_WINDOW      0xFFFFFFFF80000000ULL
#define KERNEL_WINDOW_SIZE 0x40000000ULL        /* 1 GiB */

/* A 64-bit kernel's segments may go anywhere from 1 MiB up to 1 GiB:
 * the kernel window maps 1 GiB, and an identity-mapped one stays below it
 * too, so that every address here fits the 32-bit pointers this code runs
 * with. Within that, only memory the firmware calls usable (K130). */
#define LOAD_MAX_ADDRESS   KERNEL_WINDOW_SIZE
```

The suffix `ULL` makes a C constant an `unsigned long long`, 64 bits, even in 32-bit code.

**Each segment.** `load_elf64` reads one program header at a time and checks the segment before reading its bytes:

`bootloader/src/boot/stage2/elf.c:310-347`
```c
		/* Above the loader, below 1 GiB (K130: it was below the 3 MiB
		 * where the whole file used to be staged). */
		if (End < Dest || Dest < LOAD_MIN_ADDRESS || End > LOAD_MAX_ADDRESS) {
			boot_print("[load_elf64], Segment outside 1 MiB .. 1 GiB, refusing.\n");
			return 0;
		}

		/* The segment has to be reachable through one of the two
		 * mappings longmode.c builds. Checking here turns a mislinked
		 * kernel into a message instead of a silent triple fault. */
		if (phdr->p_vaddr != Dest
			&& !(phdr->p_vaddr == Dest + KERNEL_WINDOW && End <= KERNEL_WINDOW_SIZE)) {
			boot_print("[load_elf64], Segment is neither identity- nor window-mapped.\n");
			return 0;
		}

		if (phdr->p_filesz > phdr->p_memsz
			|| (FileSize != 0 && (phdr->p_offset > FileSize
				|| phdr->p_filesz > FileSize - phdr->p_offset))) {
			boot_print("[load_elf64], Segment runs past end of file.\n");
			return 0;
		}

		if (!usable_memory(Dest, End)) {
			boot_print("[load_elf64], Segment is not all in usable memory, refusing.\n");
			return 0;
		}

		/* Its bytes straight from the file to their place, then the rest
		 * of the segment (its .bss) zeroed. */
		if (phdr->p_filesz != 0
			&& kernel_read((void *)(unsigned int)Dest, (unsigned int)phdr->p_filesz,
			               (unsigned int)phdr->p_offset) != (int)phdr->p_filesz) {
			boot_print("[load_elf64], A segment could not be read.\n");
			return 0;
		}
		memsetb((void *)(unsigned int)(Dest + phdr->p_filesz), 0,
			(int)(phdr->p_memsz - phdr->p_filesz));
```

Each check has a reason:

- `End < Dest` catches an address plus size that wrapped past 2^64.
- The identity-or-window check matches the two mappings section 6 builds. A kernel linked anywhere else would crash the moment paging is on; here it is a message instead.
- `phdr->p_filesz > FileSize - phdr->p_offset` is written as a subtraction on purpose. The natural form, `p_offset + p_filesz > FileSize`, can wrap and pass. Entry 142's tests found that mistake four times in the old code.
- `usable_memory` walks the E820 map. It joins usable regions that touch and refuses anything that overlaps a region of another type:

`bootloader/src/boot/stage2/elf.c:220-228, 233-258`
```c
int usable_memory(unsigned long long base, unsigned long long end)
{
    typedef struct {
        unsigned long long Base, Length;
        unsigned int Type, Acpi, Pad[2];
    } E820;
    const E820 *map = (const E820 *)*(unsigned int *)(BootHeader + MB_MEMMAP_ADDR);
    unsigned int count = *(unsigned int *)(BootHeader + MB_MEMMAP_LENGTH);
    unsigned long long at = base;
// ...
    /* Walk forward from `base`: each step, a usable region holding `at`
     * moves it to that region's end. At most `count` steps. */
    for (unsigned int step = 0; step <= count && at < end; step++) {
        int moved = 0;
        for (unsigned int i = 0; i < count; i++) {
            unsigned long long rbase = map[i].Base, rend = map[i].Base + map[i].Length;
            if (map[i].Type == 1 && rbase <= at && at < rend) {
                at = rend;
                moved = 1;
            }
        }
        if (!moved) {
            return 0;
        }
    }
    if (at < end) {
        return 0;
    }
    for (unsigned int i = 0; i < count; i++) {
        unsigned long long rbase = map[i].Base, rend = map[i].Base + map[i].Length;
        if (map[i].Type != 1 && rbase < end && base < rend) {
            return 0; /* a region also called something else */
        }
    }
    return 1;
}
```

The ramdisk now goes on the page after the kernel's end, also checked with `usable_memory`.

**The build-time guard.** A refusal from the loader appears only on the screen. So the kernel's linker script refuses first, as a build error with a reason:

`kernel/kernel64/linker.ld:94-104`
```text
    /* What the BIOS bootloader can load: since K130 it reads each segment
     * from the file straight to its place, anywhere in usable memory from
     * 1 MiB up to 1 GiB - the kernel window's size, which longmode.c maps.
     * Past that the loader refuses the kernel, with a message on the
     * screen and nothing on the serial port, which in a headless test is a
     * boot that just never starts; so the limit is checked here, where it
     * is a build error with a reason. (It was 3 MiB until K130, where the
     * loader staged the whole file; 2 MiB before that.) */
    KERNEL_LOAD_LIMIT = 0x40000000;
    ASSERT(__kernel_end - KERNEL_WINDOW <= KERNEL_LOAD_LIMIT,
        "the kernel image ends above 1 GiB, the kernel window's end, where the bootloader refuses to load it - see linker.ld")
```

**A refusal that is seen.** Entry 316 found that the two error handlers that print the loader's refusal were assembled as 16-bit code but run in 32-bit mode, so a kernel that could not be loaded hung or crashed instead of printing:

`bootloader/src/boot/stage2/stage2.asm:397-410`
```nasm
;; The two failures below are jumped to from 32-bit code (after
;; load_kernel and load_elf): 32-bit instructions. They sat under the
;; BITS 16 above, so a kernel that could not be loaded ran 16-bit
;; encodings in protected mode - a hang or a crash, never the message
;; (found by the A/B test's broken kernel, TheTaaJ boot-3, bug 5).
BITS 32
ELFParseLoadingError:
    ;; On the serial line too, as the UEFI loader says it: the A/B test
    ;; (K132) waits for it when a kernel tried cannot be loaded.
    mov esi, sMarkCannotLoad
    call SerialMark32
    mov esi, sKernelELFReadingLoadingFailedSentence
    call PrintString32
jmp $
```

`BITS 32` tells the assembler to encode the following instructions for 32-bit mode. The same bytes mean different instructions in 16-bit and 32-bit mode, which is why the mistake was a hang, not an error.

**Stage 2's host tests (entry 142).** A whole boot shows *that* something broke, not what. Entry 142 tests stage 2's C as it is, on the host, as 32-bit Linux programs. A 32-bit Linux process may map almost any address, so the tests map `0x80000` to 16 MiB, exactly where stage 2 works, with `MAP_FIXED_NOREPLACE` so a clash is an error. They have no C library: `bootloader/tests/harness.c` provides `_start`, five system calls and a `CHECK(condition, "why it matters")` macro. What touches hardware is replaced; `read_sector` reads from a disk image in memory. The tests are `iso_test.c`, `elf_test.c` and `longmode_test.c`. Written before the fixes, they found 10 failures in 142 checks, from 8 bugs:

1. a directory size that was not a whole number of sectors made an `unsigned int` go below zero, and the read went on and on;
2. a damaged directory record's length was trusted;
3. a long name in a path was copied into `char token[64]` with no limit, over the stack;
4. a read whose offset plus size passed 4 GiB wrapped and was not cut;
5. to 8. four ELF bounds checks of the form `offset + size > FileSize` that could wrap, in ELF32 and ELF64.

### Why this way

From entries 048 and 146:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to get room (048) | The ramdisk into the dead staging buffer; the kernel may reach 3 MiB | Staging at 16 MiB: it changed where the 32-bit kernel's file is read, on a path with no test. Shrinking the kernel: "It buys weeks." Reading segments in place: "The right design", but a bigger change than the problem then (it came in 146). |
| Where the limit is checked (048) | In the linker script | Only in the loader: "The loader's refusal is a line on a screen nobody is looking at in a test." |
| Testing it (048) | A real kernel with ballast, booted both ways | A unit test of the loader's arithmetic: at the time the loader had no test harness, "and what I care about is that the bytes arrive". |
| Ballast contents (048) | A formula, checked byte by byte | A checksum: "8153 wrong is a ramdisk; 786432 wrong is something else." |
| Each segment read to its place (146) | Read in place | Staging higher: "Any fixed place is the next wall." |
| How the ELF loader reads (146) | Through `kernel_read` | Calling the ISO reader: the ELF loader stays about ELF, and the tests give it a file without making a disc. |
| Program headers (146) | One at a time | All into a buffer: the table can be anywhere in the file, and a buffer has a size limit. |
| Usable memory (146) | Checked against E820 | Trusting the link addresses: below 3 MiB a PC always had RAM; up to 1 GiB it may not. |
| The limit (146) | 1 GiB | 4 GiB, the identity map: the kernel is linked in the 1 GiB window, and stage 2 uses 32-bit pointers. |
| Testing stage 2 (142) | Run it as it is, as 32-bit host programs at its own addresses | Rewriting every fixed address through a macro: "the code tested is no longer quite the code that boots". |

### See it work

```
make stage2-test
```

It builds the ISO first, then runs stage 2's host tests against the real ISO and kernel. Entries 146 and 259 report `stage2 host tests: 181 checks, 0 failed`; the count grows as tests are added. It needs a host that runs 32-bit Linux programs (WSL does).

```
make big64-test
```

It builds a kernel with 1 MiB of ballast (`main.rs` says the ballast "puts its end past 6 MiB"; entry 146 used 4 MiB of it) and boots it by BIOS and by UEFI. The Makefile's check is this line, in both logs:

```
[test] big image: the kernel ends at 0x..., above 3 MiB; 1024 KiB of it at 0x...-0x... is byte for byte what was built
```

### Read more

- [022 Read-Only Files, a Service Stalled on Purpose, and a Kernel Too Big to Boot](../docs/journal/022-read-only-files-a-stalled-service-and-a-kernel-too-big-to-boot.md)
- [048 The Kernel Outgrows Its Megabyte](../docs/journal/048-the-kernel-outgrows-its-megabyte.md)
- [142 Stage 2 on the host: tests for the ISO reader, the ELF loader and the page tables](../docs/journal/142-stage2-tests.md)
- [146 A kernel of any size: the 3 MiB wall is gone](../docs/journal/146-any-size-kernel.md)
- [316 A kernel that runs where it is put, programs at random places, and installed disks that boot by BIOS](../docs/journal/316-boot-3.md) (bug 5: the error handlers)

---

## 6. Into long mode, and the higher half

### The idea

**Paging** is how the CPU turns a virtual address into a physical one. On x86_64 it walks a tree of tables. With four levels, a 48-bit address splits into four 9-bit indexes (PML4, PDPT, PD, PT) and a 12-bit offset into a 4 KiB page. A PD entry can instead point straight at a **2 MiB page**, which skips the last level. `CR3` holds the physical address of the top table.

**Long mode** requires paging on. The switch from protected mode is a fixed recipe:

1. build page tables, put their address in `CR3`;
2. set PAE (bit 5) in `CR4`, which selects the 64-bit table format;
3. set LME (bit 8) in the EFER register (a model-specific register, MSR `0xC0000080`);
4. set PG (bit 31) in `CR0`: paging and long mode turn on together;
5. far-jump to a code segment with the L (long) bit set, which starts 64-bit decoding.

At step 4 every address goes through the tables, including the address of the next instruction. So the tables must map the loader's own code at its physical address: an **identity map**.

A **higher-half kernel** is linked to run at the top of the address space, here `0xFFFFFFFF80000000` and up, the top 2 GiB. The lower half is left for user programs.

**Five-level paging** (LA57) adds a fifth table (PML5) above PML4, for 57-bit addresses. It must be chosen while paging is off.

### An analogy

Page tables are like a building directory: floor, then corridor, then room. A 2 MiB page is a directory entry that says "this whole floor is one big room".

Where the analogy stops being accurate: a building has one directory. A CPU can have one per process and switch between them in one instruction, and the same room can be listed under two names. The loader uses that: the kernel's bytes at physical 1 MiB are reachable both at virtual 1 MiB (identity) and at `0xFFFFFFFF80100000` (the window).

### How TheTaaJ does it

`longmode.c` builds the tables, all with 2 MiB pages: identity for the first 4 GiB, and the **kernel window**, virtual `0xFFFFFFFF80000000 + x` to physical `x` for the first 1 GiB:

`bootloader/src/boot/stage2/longmode.c:108-136`
```c
static void BuildPageTables(void)
{
    int i, j;

    memsetb(Pml4, 0, sizeof(Pml4));
    memsetb(IdentityPdpt, 0, sizeof(IdentityPdpt));
    memsetb(IdentityPd, 0, sizeof(IdentityPd));
    memsetb(WindowPdpt, 0, sizeof(WindowPdpt));
    memsetb(WindowPd, 0, sizeof(WindowPd));

    /* Identity: covers stage 2 itself (whose next instruction must still
     * be there once paging turns on), this structure, and a framebuffer
     * anywhere below 4 GiB. */
    Pml4[0] = (uint32_t)IdentityPdpt | PAGE_PRESENT | PAGE_WRITABLE;
    for (i = 0; i < 4; i++) {
        IdentityPdpt[i] = (uint32_t)IdentityPd[i] | PAGE_PRESENT | PAGE_WRITABLE;
        for (j = 0; j < 512; j++) {
            IdentityPd[i][j] = ((uint64_t)(i * 512 + j) * TWO_MIB)
                             | PAGE_PRESENT | PAGE_WRITABLE | PAGE_HUGE;
        }
    }

    /* The kernel window: where a higher-half kernel is linked. */
    Pml4[KERNEL_WINDOW_PML4] = (uint32_t)WindowPdpt | PAGE_PRESENT | PAGE_WRITABLE;
    WindowPdpt[KERNEL_WINDOW_PDPT] = (uint32_t)WindowPd | PAGE_PRESENT | PAGE_WRITABLE;
    for (j = 0; j < 512; j++) {
        WindowPd[j] = ((uint64_t)j * TWO_MIB) | PAGE_PRESENT | PAGE_WRITABLE | PAGE_HUGE;
    }
}
```

Four PDs of 512 entries times 2 MiB is 4 GiB; one PD of 512 is the window's 1 GiB. The comment explains the `memsetb` calls: stage 2 is a flat binary without its `.bss`, so these tables start as whatever was in memory.

`prepare_long_mode` checks the CPU, fills the `TaajBootInfo` and decides on four or five levels:

`bootloader/src/boot/stage2/longmode.c:298-311, 330-340`
```c
uint32_t prepare_long_mode(const uint8_t *BootHeader, const uint8_t *VbeModeInfo)
{
    if (!LongModeSupported()) {
        boot_print("[longmode] This CPU does not support 64-bit long mode.\n");
        for (;;) {
            __asm__ volatile ("cli; hlt");
        }
    }

    memsetb(&g_bootInfo, 0, sizeof(g_bootInfo));
    g_bootInfo.Magic      = TAAJ_BOOT_MAGIC;
    g_bootInfo.Version    = TAAJ_BOOT_VERSION;
    g_bootInfo.Size       = sizeof(TaajBootInfo_t);
    g_bootInfo.BootMethod = TAAJ_BOOT_BIOS;
// ...
    BuildPageTables();
    g_la57 = FiveLevelsSupported();
    if (g_la57) {
        memsetb(Pml5, 0, sizeof(Pml5));
        Pml5[0]   = (uint32_t)Pml4 | PAGE_PRESENT | PAGE_WRITABLE;
        Pml5[511] = (uint32_t)Pml4 | PAGE_PRESENT | PAGE_WRITABLE;
        boot_print("[longmode] five-level paging (LA57)\n");
        return (uint32_t)Pml5;
    }
    return (uint32_t)Pml4;
}
```

`LongModeSupported` asks CPUID leaf `0x80000001` for bit 29 of `EDX`; `FiveLevelsSupported` asks leaf 7 for bit 16 of `ECX`. With LA57 the PML5's first and last entries both point to the same PML4, so the identity map and the window stay where they were (entry 350, K205). The UEFI loader runs in long mode, where paging is always on and `CR4.LA57` cannot change, so for five levels it leaves long mode for a moment, as Linux's EFI stub does (`uefi/la57.h`; `EnterKernelFiveLevels` in section 7's snippet).

The switch itself is `longmode.asm`, step by step:

`bootloader/src/boot/stage2/longmode.asm:30-68`
```nasm
EnterLongMode:
    cli

    ;; 1. Point CR3 at the page tables. Paging is still off, so nothing
    ;;    changes yet - the CPU only reads CR3 once PG is set.
    mov cr3, eax

    ;; 2. Physical Address Extension: the 64-bit page-table format. Long
    ;;    mode has no other.
    mov eax, cr4
    or  eax, CR4_PAE
    ;;    And five levels (LA57), when longmode.c found the CPU has them
    ;;    and built a PML5: CR4.LA57 can only change while paging is off.
    cmp dword [g_la57], 0
    je  .four_levels
    or  eax, CR4_LA57
.four_levels:
    mov cr4, eax

    ;; 3. Ask for long mode in the EFER model-specific register. This only
    ;;    arms it ...
    mov ecx, MSR_EFER
    rdmsr
    or  eax, EFER_LME
    wrmsr

    ;; 4. ... and turning paging on activates it. From this instruction on
    ;;    every address goes through the page tables, which is why they
    ;;    identity-map the code we are executing right now.
    ;;
    ;;    The CPU is now in "compatibility mode": long mode, but still
    ;;    running 32-bit code, because CS is a 32-bit segment.
    mov eax, cr0
    or  eax, CR0_PAGING
    mov cr0, eax

    ;; 5. A far jump through a descriptor with the L bit set is what
    ;;    finally switches instruction decoding to 64-bit.
    jmp CODE64_DESC:LongModeEntry
```

And the first 64-bit instructions:

`bootloader/src/boot/stage2/longmode.asm:81-96`
```nasm
    ;; A temporary stack in low, identity-mapped memory, 16-byte aligned.
    ;; The kernel switches to its own before doing anything else.
    mov rsp, 0x7BF0
    xor rbp, rbp

    ;; The 64-bit entry point is a 64-bit value - read it through a
    ;; register, since this object file can only hold 32-bit relocations.
    mov esi, g_kernelEntry64
    mov rax, [rsi]

    ;; RDI = the TaajBootInfo, the kernel's first argument. Writing EDI
    ;; zero-extends into RDI, and its address is below 1 MiB.
    mov edi, g_bootInfo
    xor esi, esi

    jmp rax
```

`RDI` is the first argument register in the System V calling convention, which Rust's `extern "C"` uses on x86_64. So the kernel's entry gets the boot info's address as its first argument.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Higher-half kernel | Linked at `0xFFFFFFFF80100000`, loaded at 1 MiB | Linked low: "A kernel linked low would have to be moved the day the first process arrives" (entry 002). The top 2 GiB also lets the compiler use the `kernel` code model's short addressing (entry 002). |
| Page size in the loader's tables | 2 MiB | 4 KiB pages: they would need 512 times more page-table entries. Inferred; the journal does not discuss it. The kernel builds its own tables later ([04-memory](04-memory.md)). |
| Identity map | 4 GiB | Only the loader: the kernel reads the boot info and the framebuffer through it before it has tables of its own (`taajboot.h`). |
| `longmode.asm` in its own file | Linked after `stage2.asm` | Appended to `stage2.asm`: real-mode code there must stay below `0xFFFF`, and more code would push its labels up (the file's header). |
| Five levels | Used whenever the CPU has them, "as Linux does" (`longmode.c`) | Left to the kernel: "The loader decides, because only it can: CR4.LA57 can change only while paging is off" (entry 350). |

### See it work

`make boot64-test` and `make run64` take this path on every BIOS boot. The last stage 2 marker before the kernel is `[stage2] page tables built; to the kernel`. The kernel's next line is `Hello from TheTaaJ!`, followed by `64-bit kernel, kernel_main at 0xffffffff801...`: an address in the window shows the higher-half mapping works. With five-level paging the loader prints `[longmode] five-level paging (LA57)`. `make la57-64-test` (part of `make test64`) checks that path: entry 350 says the CPU of the machine it was written on (an i7-13620H) has no LA57, so KVM cannot run it; the test emulates QEMU's `max` CPU (TCG) with 2 CPUs and boots by BIOS and by UEFI. The kernel then says `[memory] page tables of 5 levels (X86_64La57)`, and an ordinary boot says `page tables of 4 levels (X86_64)`.

### Read more

- [002 A New Kernel: 64-bit, in Rust, Booted by the Same Loader](../docs/journal/002-the-64-bit-rust-kernel.md)
- [142 Stage 2 on the host: tests for the ISO reader, the ELF loader and the page tables](../docs/journal/142-stage2-tests.md) (the page tables walked as the CPU walks them)
- [350 Five-level paging, and AArch64's bigger pages](../docs/journal/350-arch-k205.md)

---

## 7. The UEFI path

### The idea

Under UEFI the firmware has done most of the work. The loader is an EFI application. It gets two arguments: a handle for itself and the **system table**, which points to the **boot services** (memory, files, protocols) and the **runtime services** (variables, the clock), which stay after boot.

UEFI has one tricky rule. `ExitBootServices` takes a **map key**, a number that changes every time memory is allocated or freed. The call succeeds only with the current key. So the loader must read the memory map last and call `ExitBootServices` right after, with nothing in between that might allocate. Even printing can allocate inside the firmware.

### An analogy

`ExitBootServices` is like checking out of a hotel. The receptionist hands you the final bill (the memory map). If you order room service after taking the bill, the bill is out of date and they will not let you leave until you take the new one.

Where the analogy stops being accurate: after check-out the hotel is not just behind you, it is gone. No boot service exists any more, not even printing.

### How TheTaaJ does it

`efi_main` is the entry point. It first stops the firmware's watchdog, which would reset the machine after five minutes:

`bootloader/src/boot/uefi/main.c:477-489`
```c
EFI_STATUS EFIAPI efi_main(EFI_HANDLE ImageHandle, EFI_SYSTEM_TABLE *SystemTable)
{
    EFI_STATUS Status;

    ST = SystemTable;
    BS = SystemTable->BootServices;
    Image = ImageHandle;

    /* The firmware reboots the machine if a boot application runs for
     * five minutes. This one will run forever - as the OS. */
    BS->SetWatchdogTimer(0, 0, 0, NULL);

    Print(L"\r\nTheTaaJBoot (UEFI)\r\n");
```

`EFIAPI` marks the Microsoft x64 calling convention that UEFI uses. `L"..."` is a string of 16-bit characters, which UEFI's `Print` takes.

Then it reads the kernel file through the firmware's file protocol:

`bootloader/src/boot/uefi/main.c:580-588`
```c
    /* 1-2: the kernel. */
    void *File;
    UINTN FileSize;
    Status = ReadFile(KernelPath, &File, &FileSize);
    if (EFI_ERROR(Status)) {
        Print(L"cannot read ");
        Print(KernelPath);
        FAIL(L"", Status);
    }
```

`LoadKernel` makes the same checks as the BIOS loader's `load_elf64`, then asks the firmware for the pages (section 12) and copies the segments. Then the loader fills the boot info: `FindAcpi` looks up the ACPI RSDP in the system table's configuration tables, and `FindFramebuffer` asks the **Graphics Output Protocol** (GOP) for the screen. It builds page tables that identity-map all of RAM (up to 512 GiB) plus the kernel window, and exits:

`bootloader/src/boot/uefi/main.c:722-745`
```c
    /* 5: the final map, then exit. If the key is stale (something
     * allocated in between - firmware timers can), the spec allows only
     * GetMemoryMap and ExitBootServices to be called again. */
    for (int Attempt = 0; ; Attempt++) {
        MapSize = MapCapacity;
        Status = BS->GetMemoryMap(&MapSize, (EFI_MEMORY_DESCRIPTOR *)EfiMap, &MapKey,
                                  &DescriptorSize, &DescriptorVersion);
        if (!EFI_ERROR(Status)) {
            Status = BS->ExitBootServices(Image, MapKey);
            if (!EFI_ERROR(Status)) break;
        }
        if (Attempt == 3) {
            /* Not even printing is allowed now; all that is left is to
             * stop. */
            for (;;) __asm__ volatile("cli; hlt");
        }
    }

    /* 6: no firmware from here on. Nothing may call BS or ST. */
    Info->MemoryMap = (uint64_t)(uintptr_t)Regions;
    Info->MemoryMapCount = TranslateMemoryMap(EfiMap, MapSize, DescriptorSize, Regions);

    if (g_La57Page) EnterKernelFiveLevels(Entry, (uint64_t)(uintptr_t)Info);
    EnterKernel(Root, Entry, (uint64_t)(uintptr_t)Info);
```

After `ExitBootServices`, `TranslateMemoryMap` converts each of UEFI's memory types into one of TaajBoot's:

`bootloader/src/boot/uefi/main.c:389-415`
```c
static uint32_t TranslateType(uint32_t EfiType)
{
    switch (EfiType) {
    case EfiConventionalMemory:
    /* Boot services memory is free once they have exited - which, when
     * the kernel reads this map, they have. */
    case EfiBootServicesCode:
    case EfiBootServicesData:
    /* This loader's own code: dead once the kernel runs. */
    case EfiLoaderCode:
        return TAAJ_MEMORY_USABLE;
    /* What this loader allocated for the kernel: the kernel image, the
     * boot info, the memory map, the page tables in use at entry. */
    case EfiLoaderData:
        return TAAJ_MEMORY_LOADER;
    case EfiACPIReclaimMemory:
        return TAAJ_MEMORY_ACPI_RECLAIMABLE;
    case EfiACPIMemoryNVS:
        return TAAJ_MEMORY_ACPI_NVS;
    case EfiUnusableMemory:
        return TAAJ_MEMORY_BAD;
    default:
        /* Reserved, runtime services (the firmware still uses those),
         * MMIO, persistent memory, and anything newer than this code. */
        return TAAJ_MEMORY_RESERVED;
    }
}
```

The memory the loader allocated for the kernel becomes `TAAJ_MEMORY_LOADER`, which the kernel can reclaim once it runs on its own page tables. `switch` with several `case` labels in a row and no `break` between them is C's way of giving several values one answer. Then the jump:

`bootloader/src/boot/uefi/main.c:462-473`
```c
static void __attribute__((noreturn)) EnterKernel(uint64_t Root, uint64_t Entry, uint64_t Info)
{
    __asm__ volatile(
        "cli\n\t"
        "mov %0, %%cr3\n\t"
        "mov %2, %%rdi\n\t"
        "jmp *%1\n\t"
        :
        : "r"(Root), "r"(Entry), "r"(Info)
        : "rdi", "memory");
    __builtin_unreachable();
}
```

`__attribute__((noreturn))` tells the compiler the function never returns. The `__asm__ volatile` block is inline assembly: `%0`, `%1`, `%2` are the three inputs, each in some register (`"r"`). `"rdi"` and `"memory"` in the last list tell the compiler that `RDI` and memory are changed. `__builtin_unreachable()` says control never reaches past it.

The UEFI loader needs clang and `lld-link` to build, because an EFI application is a Windows-style PE file (entry 005). Without clang the build makes a BIOS-only image and says so.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Same handoff as BIOS | `TaajBootInfo` | A UEFI-aware kernel: entry 005's point was that the kernel did not have to change. |
| UEFI memory types | Translated into TaajBoot's, with a LOADER type | Passing UEFI's map through: the kernel would need to know UEFI (inferred from `taajboot.h`: "UEFI types are translated into these"). |
| A stale map key | Retry `GetMemoryMap` and `ExitBootServices` up to four times, then halt | Failing at once: firmware timers can allocate between the two calls, and "the spec allows only GetMemoryMap and ExitBootServices to be called again" (`main.c`). |
| Identity map | All of RAM, up to 512 GiB | 4 GiB as on BIOS: the UEFI loader's allocations can be anywhere in RAM. Inferred from `main.c`'s step 4. |
| Proving the path in tests | The test requires `(UEFI)` in the loader line | Only checking that the kernel booted: a broken UEFI entry could fall back to BIOS and pass (entry 005). |

### See it work

`make run64-uefi` boots by OVMF. The loader prints, before the kernel's first line:

```
TheTaaJBoot (UEFI)
```

followed by the kernel's size and place, the framebuffer and `identity map N GiB - exiting boot services`. `make boot64-uefi-test` boots it headless and fails unless the kernel's log has `loader ... (UEFI)`. It ends with `boot64-uefi-test passed`. Both need clang and lld, and OVMF installed.

### Read more

- [005 One ISO, Two Firmwares: Booting by UEFI Too](../docs/journal/005-uefi-boot-and-boot-tests.md)

---

## 8. One image for a CD and a USB stick, and our own ISO writer

### The idea

A CD uses the **ISO 9660** file system. Its first 32 KiB (16 sectors of 2048 bytes) are the **system area**, which ISO 9660 leaves unused. Its **volume descriptors** start at sector 16. **El Torito** is the standard for booting a CD. It adds a **boot record** descriptor that points to a **boot catalog**, which lists **boot entries**: one for BIOS, and others for other platforms, such as UEFI. A "no emulation" BIOS entry says "load N sectors of this file to `0x7C00` and jump".

A USB stick looks to the firmware like a hard disk. It boots from its MBR (BIOS) or from an EFI system partition (UEFI). A **hybrid image** is one file that is a valid ISO 9660 CD image and also a valid disk: its system area starts with an MBR, whose partition table points into the ISO and at an appended FAT partition. Linux distributions ship their install images this way.

### An analogy

A hybrid image is like a book that opens from both covers. From the front it is in one language, from the back in another, and the pages in the middle are shared.

Where the analogy stops being accurate: the "two covers" are actually three readers. A BIOS reading a CD follows El Torito; a BIOS reading a stick runs the MBR; UEFI reading either looks for the FAT partition. All three must find what they need in the same bytes.

### How TheTaaJ does it

Entry 090 gives the stick's layout:

```
 build/stick64.img (written to the stick as it is)

 sector 0        MBR: mbr.asm's code; at 0x1B0 where stage1 is; the partition table
 32 KiB ...      partition 1, type 0x17, active: the ISO 9660 file system (stage1, stage2,
                 kernel.elf, efiboot.img) - the same bytes the CD has
 ...             partition 2, type 0xEF: the EFI system partition (BOOTX64.EFI, kernel.elf)
 ...             partition 3, type 0x7F: a TaajFS volume (the programs, your files)
```

- Partition 1 starts at 32 KiB, not at sector 0, so it does not overlap the MBR or the other partitions; UEFI firmware rejects overlapping partitions. It has its own second set of ISO 9660 descriptors, so it is a file system another system can mount.
- Partition 2 is the same FAT image El Torito's UEFI entry uses (`efiboot.img`).
- Partition 3, type `0x7F` ("for experimental operating systems"), is only on a stick: a TaajFS volume that `fs` finds and mounts ([10-storage-and-file-systems](10-storage-and-file-systems.md)). `image64.iso` itself has partitions 1 and 2.

**The ISO writer.** Until entry 330 the image was made by xorriso, an external tool. Entry 330 (J24) replaced it with TheTaaJ's own, `tools/mkiso`, written in Rust, so that TheTaaJ can one day make its own image (J25) and so that the output is the same bytes every time. Its header describes what it writes:

`tools/mkiso/src/lib.rs:1-24`
```rust
//! TheTaaJ's own ISO 9660 writer (J24): a directory made a bootable CD
//! image, in place of xorriso - so that TheTaaJ can make its own image
//! (J25) - and reproducible to the byte.
//!
//! What it writes, in 2 KiB blocks:
//!
//! - **0-15, the system area**: zeros; or, for a hybrid image, a master
//!   boot record (the bootloader's `mbr.bin`, its first 432 bytes) with
//!   the BIOS boot image's place at 0x1B0 and a partition table.
//! - **16 on, the volume descriptors**: the primary one; El Torito's boot
//!   record, if the image boots; the terminator.
//! - **For a hybrid image, a second set** at the partition's own block 16
//!   (absolute 32), with its own copy of the path tables and directories
//!   addressed from the partition's start - as xorriso's
//!   `-partition_offset 16` writes them - so that partition 1 is itself
//!   an ISO 9660 file system another system can mount.
//! - **The boot catalog** (El Torito), shown as `/BOOT.CAT`: the BIOS
//!   entry (no emulation, 4 sectors loaded, as stage1 wants) and, if
//!   given, a UEFI one.
//! - The path tables, the directories, then every file's bytes, each on
//!   a block of its own, in path order.
//! - **After the ISO, appended partitions** (the EFI system partition,
//!   a stick's TaajFS), each from a 1 MiB boundary, as partitions 2 on.
//!
```

The El Torito catalog, as bytes:

`tools/mkiso/src/lib.rs:458-496`
```rust
/// El Torito's catalog: the validation entry, the BIOS entry (default),
/// and a UEFI section if there is an EFI image. (at, 512-byte sectors).
fn catalog(bios: Option<(u64, u16)>, efi: Option<(u64, u16)>) -> Vec<u8> {
    let mut out = Vec::with_capacity(BLOCK);
    let mut validation = [0u8; 32];
    validation[0] = 1; // header
    validation[1] = 0; // x86
    validation[30] = 0x55;
    validation[31] = 0xAA;
    // The words sum to zero.
    let sum = validation.chunks(2).fold(0u16, |sum, w| sum.wrapping_add(u16::from_le_bytes([w[0], w[1]])));
    let check = 0u16.wrapping_sub(sum);
    validation[28..30].copy_from_slice(&check.to_le_bytes());
    out.extend_from_slice(&validation);
    let entry = |out: &mut Vec<u8>, bootable: bool, at: u64, sectors: u16| {
        let mut e = [0u8; 32];
        e[0] = if bootable { 0x88 } else { 0 };
        e[1] = 0; // no emulation
        e[2..4].copy_from_slice(&0u16.to_le_bytes()); // load segment: 0x7C0
        e[4] = 0;
        e[6..8].copy_from_slice(&sectors.to_le_bytes());
        e[8..12].copy_from_slice(&(at as u32).to_le_bytes());
        out.extend_from_slice(&e);
    };
    match bios {
        Some((at, sectors)) => entry(&mut out, true, at, sectors),
        None => entry(&mut out, false, 0, 0),
    }
    if let Some((at, sectors)) = efi {
        let mut header = [0u8; 32];
        header[0] = 0x91; // the last section
        header[1] = 0xEF; // UEFI
        header[2..4].copy_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&header);
        entry(&mut out, true, at, sectors);
    }
    out.resize(BLOCK, 0);
    out
}
```

Rust features here:

- `Option<(u64, u16)>` is either `Some((at, sectors))` or `None`. `match` handles both cases; `if let Some(..) = efi` handles only the `Some` case.
- `let entry = |out: &mut Vec<u8>, ...| { ... };` defines a **closure**, a function written inline and stored in a variable. It takes `out` as a mutable borrow (`&mut`), so it can append to the vector the caller owns.
- `chunks(2).fold(0u16, |sum, w| ...)` walks the 32 bytes two at a time and adds them up. `wrapping_add` and `wrapping_sub` wrap around on overflow instead of panicking, which is what a checksum wants: the validation entry's 16-bit words must sum to zero.
- `to_le_bytes()` gives a number's bytes in little-endian order, as the standard requires.

The BIOS entry loads 4 sectors of 512 bytes (2 KiB), as stage 1 expects; the load segment 0 means the default, `0x7C0`.

The Makefile uses it through one definition for both the CD image and the stick:

`Makefile:1063-1066`
```make
define hybrid64
	$(MKISO) --mbr $(MBR_BIN) -b stage1.bin -e efiboot.img \
		--append 2 0xef $(ESP64_IMG) $(2) -o $(1) $(ISO64_DIR)
endef
```

`--mbr` gives the MBR's code, `-b` the BIOS boot file, `-e` the EFI image, and `--append 2 0xef` appends the ESP as partition 2 of type `0xEF`. The ESP is made with mtools:

`Makefile:1081-1086`
```make
	$(MKFS_FAT) -C -n TAAJESP $(ESP64_IMG) 8192 >/dev/null
	mmd -i $(ESP64_IMG) ::/EFI ::/EFI/BOOT ::/kernel
	mcopy -i $(ESP64_IMG) $(UEFI_EFI) ::/EFI/BOOT/BOOTX64.EFI
	mcopy -i $(ESP64_IMG) $(ISO64_DIR)/kernel/kernel.elf ::/kernel/kernel.elf
	mcopy -i $(ESP64_IMG) $(KERNEL64_SIG) ::/kernel/kernel.elf.sig
	$(call hybrid64,$(ISO64_IMG),)
```

It is 8 MiB: entry 316 grew it from 4 MiB when position-independent programs made the kernel 4.24 MB and the old image reported "Disk full". The kernel's signature (`kernel.elf.sig`, section 13) goes beside the kernel.

The `stick64` target adds a third partition: `$(call hybrid64,$(STICK64_IMG),--append 3 0x7f $(STICK_DISK))`.

### Why this way

From entries 090 and 330:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The stick image (090) | The CD image itself, with an MBR | A second loader or disk layout: "There is one thing to build and one thing to test." |
| `iso64` hybrid too (090) | Yes | CD-only: `dd` of `image64.iso` to a stick then boots it (with files in memory, as there is no TaajFS partition). |
| What mkiso reads (330) | The primary names (ISO 9660 level 3, upper case) | Rock Ridge and Joliet: nothing of TheTaaJ reads them; the BIOS loader reads primary names, UEFI reads the FAT image. |
| Partition 1's own descriptors (330) | Written, as xorriso does | Left out: another system mounting the stick's first partition would find nothing. |
| A name ISO 9660 cannot hold (330) | Refused, naming the path | Mapped (`a-b` to `A_B`) as mkisofs does: two files could silently become one, "the kind of failure this project fails loudly on". |
| Dates (330) | None, or `SOURCE_DATE_EPOCH`'s | The clock: two builds of the same tree would differ. |

### See it work

```
cd tools/mkiso && cargo test
```

A light host test. Run at `nice -n 19` on TheJat-WSL for this chapter, it reported 12 tests passed, among them `el_torito_has_the_bios_and_the_uefi_entries`, `the_hybrid_mbr_and_its_partitions`, `xorriso_reads_it` and `the_same_files_make_the_same_bytes`. (Entry 330 reported 11; one has been added since. `xorriso_reads_it` checks the image with xorriso when it is installed.)

```
make iso64
make stick64
make run64-stick
make run64-stick-uefi
```

`make iso64` makes `build/image64.iso`. `make stick64` makes `build/stick64.img`; the Makefile's comment shows how to write it to a real stick: `sudo dd if=build/stick64.img of=/dev/sdX bs=4M conv=fsync`, where `sdX` is the stick and everything on it is lost. `make run64-stick` boots it in QEMU as a USB stick with no CD (BIOS), and `make run64-stick-uefi` by UEFI. Entry 090's testing note lists what to look for:

| Look for | Meaning |
|---|---|
| `  loader         TheTaaJBoot (BIOS)` | SeaBIOS ran the stick's MBR, which loaded stage1, and stage2 read the kernel through int 13h |
| `[fs] TaajFS partition: sectors 20480 to 53247` | fs found partition 3 in the stick's MBR |
| `[fs] ready: TaajFS on the disk, ... blocks free` | and mounted it |

`make stick64-test` (part of `make test64`) boots three machines: SeaBIOS from a stick on a USB 3 controller, OVMF from the same stick, and SeaBIOS on a q35 machine with the ISO in a SATA CD drive.

### Read more

- [005 One ISO, Two Firmwares: Booting by UEFI Too](../docs/journal/005-uefi-boot-and-boot-tests.md)
- [090 Booting from a USB stick](../docs/journal/090-booting-from-a-usb-stick.md)
- [330 Our own ISO writer](../docs/journal/330-iso-1.md)

---

## 9. The kernel's first lines

### The idea

The first instruction of a kernel cannot be written in a high-level language. Compiled Rust or C code assumes a valid stack from its first instruction: it pushes, calls and keeps local variables there. The loader's stack is a scrap of its own memory that the kernel may later reuse. So every kernel starts with a few lines of assembly that set up a stack the kernel owns, and then call the first real function.

A kernel also needs to be **linked** for the address it will run at. A **linker script** tells the linker where each section goes, and gives each segment two addresses: where it runs (virtual) and where it is loaded (physical).

### An analogy

The entry code is like a stagehand who sets the stage before the actor comes on. The stagehand's work is short and invisible to the audience, but without it the first line of the play cannot be spoken.

Where the analogy stops being accurate: the stagehand can fix things during the play. The entry code runs once, does two things (stack, call), and if `kernel_main` ever returned, it would only stop the CPU.

### How TheTaaJ does it

The linker script puts the kernel in the higher half and loads it at 1 MiB:

`kernel/kernel64/linker.ld:1-18`
```text
/* linker.ld - where the 64-bit kernel lives.
 *
 * Linked high, loaded low. Every address the code uses is in the top
 * 2 GiB of the address space (the "higher half"), which leaves the whole
 * lower half free for user programs. The bytes themselves are loaded at
 * physical 1 MiB. The bootloader's kernel window maps one onto the other:
 *
 *     virtual 0xFFFFFFFF80000000 + x  ->  physical x
 *
 * AT(...) sets each section's physical (load) address, which becomes
 * p_paddr in the ELF program headers; the bootloader copies each segment
 * to p_paddr and checks p_vaddr == p_paddr + KERNEL_WINDOW.
 */

ENTRY(_start)

KERNEL_WINDOW   = 0xFFFFFFFF80000000;
KERNEL_PHYSICAL = 0x100000;             /* 1 MiB: above the bootloader */
```

The entry point, `_start`, is in `kernel/kernel64/src/arch/x86_64/entry.rs`:

`kernel/kernel64/src/arch/x86_64/entry.rs:9-46`
```rust
use core::arch::global_asm;

const STACK_SIZE: usize = 64 * 1024;

/// The boot stack: 64 KiB in .bss, which costs nothing in the kernel
/// file. 16-byte aligned, as the x86_64 calling convention requires.
#[repr(C, align(16))]
struct Stack([u8; STACK_SIZE]);

/// `static mut` because the CPU writes to it behind Rust's back. Rust
/// code never touches it, so none of the usual hazards of a mutable
/// static apply; only the assembly below names it.
///
/// Its own section, so linker.ld can put the guard page right below it.
#[link_section = ".bss.boot_stack"]
static mut BOOT_STACK: Stack = Stack([0; STACK_SIZE]);

global_asm!(
    // In its own section so linker.ld can place it first.
    ".section .text.entry, \"ax\"",
    ".global _start",
    "_start:",
    // Stacks grow down, so RSP starts at the END of the array.
    // RIP-relative: correct wherever the kernel is mapped.
    "    lea rsp, [rip + {stack} + {size}]",
    // A zero frame pointer marks the bottom of the call chain, for
    // anything that later walks the stack.
    "    xor ebp, ebp",
    // RDI still holds the boot info address - the first argument.
    "    call {main}",
    // kernel_main never returns; if it somehow did, stop here.
    "2:  cli",
    "    hlt",
    "    jmp 2b",
    stack = sym BOOT_STACK,
    size = const STACK_SIZE,
    main = sym crate::kernel_main,
);
```

Rust features here:

- `global_asm!` puts assembly into the program at the top level, outside any function. `{stack}`, `{size}` and `{main}` are filled in by the compiler: `sym BOOT_STACK` is the symbol's address, `const STACK_SIZE` a constant number, `sym crate::kernel_main` the function's address.
- `#[repr(C, align(16))]` gives the struct C's layout and a 16-byte alignment, which the x86_64 calling convention requires of the stack.
- `struct Stack([u8; STACK_SIZE]);` is a **tuple struct** with one field, an array of `STACK_SIZE` bytes.
- `static mut` is a global variable that can be changed. Reading or writing one from Rust needs `unsafe`, because the compiler cannot prove no two parts change it at once. Here only the assembly touches it.
- `#[link_section = ".bss.boot_stack"]` names the section the variable goes into, so the linker script can place a guard page below it.
- `lea rsp, [rip + ...]` computes the address relative to the current instruction (`RIP`), so it is right wherever the kernel is mapped. That matters since section 12: the kernel may be loaded at a different place.

`kernel_main` is in `kernel/kernel64/src/main.rs`:

`kernel/kernel64/src/main.rs:84-91, 101-111`
```rust
extern "C" fn kernel_main(boot_info_address: u64) -> ! {
    arch::init_early_console();

    kprintln!();
    kprintln!("Hello from TheTaaJ!");
    // `{:p}` prints a pointer; the address shows the kernel really runs
    // in the higher half.
    kprintln!("64-bit kernel, kernel_main at {:p}", kernel_main as *const ());
// ...
    // SAFETY: the TaajBoot protocol guarantees RDI held the structure's
    // physical address, and that the first 4 GiB are identity-mapped -
    // which the physical offset (still 0) reflects.
    let info = match unsafe { BootInfo::from_physical(boot_info_address) } {
        Ok(info) => info,
        Err(error) => panic!("boot info at {boot_info_address:#x} is unusable: {error}"),
    };
    // Where the image really is (K135): before the memory manager maps it.
    arch::mmu::set_image_place(info.kernel_physical, info.kernel_virtual);

    report(info);
```

- `extern "C"` makes the function use the C calling convention, so the assembly's `call` with the argument in `RDI` works.
- `-> !` is the **never type**: the function never returns.
- `kprintln!` is the kernel's own print macro, writing to the serial port (COM1, I/O port `0x3F8`) and later the screen.
- `match ... { Ok(info) => info, Err(error) => panic!(...) }` handles both outcomes of a `Result`: the value or an error. `panic!` stops the kernel with a message.

`BootInfo::from_physical` checks the structure before trusting it:

`kernel/kernel64/src/bootinfo.rs:263-283`
```rust
    pub unsafe fn from_physical(address: u64) -> Result<&'static BootInfo, BootInfoError> {
        if address == 0 {
            return Err(BootInfoError::Null);
        }
        if !address.is_multiple_of(8) {
            return Err(BootInfoError::Misaligned);
        }

        // Check the header before trusting anything after it.
        let info = &*reach::<BootInfo>(address);
        if info.magic != MAGIC {
            return Err(BootInfoError::BadMagic(info.magic));
        }
        if info.version != VERSION {
            return Err(BootInfoError::UnsupportedVersion(info.version));
        }
        if (info.size as usize) < size_of::<BootInfo>() {
            return Err(BootInfoError::TooSmall(info.size));
        }
        Ok(info)
    }
```

- `unsafe fn` marks a function whose caller must promise something the compiler cannot check, here that the address really holds a boot info. The `# Safety` section of its comment says what.
- `Result<&'static BootInfo, BootInfoError>` is either a reference to the structure or an error. `'static` is a **lifetime**: the reference is valid for the rest of the program. The comment above explains why that holds (the loader's memory below 1 MiB is never reused) and when it stops holding.
- `return Err(...)` leaves early with an error; `Ok(info)` is the success value.
- `is_multiple_of(8)` checks alignment: a `u64` field must be at an address divisible by 8.

Then `report` (line 1119) prints the boot info: the loader's name and method, the kernel's size and place, the ramdisk, the ACPI pointer, the command line, the framebuffer and the memory map. It uses formats such as `{:#x}`, a number in hexadecimal with `0x` in front.

### Why this way

From entry 002:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Entry point | A few lines of assembly, then Rust | Rust from the first instruction: "Rust code assumes a valid stack from its very first instruction". |
| The boot stack | 64 KiB in `.bss` | In the kernel file: `.bss` "costs nothing in the kernel file, since `.bss` is just 'this much zeroed memory'". |
| First output | The serial port | The screen: COM1 is "the simplest output device there is", and QEMU, VMware and VirtualBox can all connect it to a file, so every test reads it. |
| Trusting the boot info | Checked at run time too: magic, version, size | Only the compile-time layout checks: those prove the two definitions agree, not that the loader filled the structure. |

### See it work

`make run64`, or `make boot64-test`. The first kernel lines in the serial log are:

```
Hello from TheTaaJ!
64-bit kernel, kernel_main at 0xffffffff801...
[cpu] GDT, TSS and IDT loaded
```

followed by `boot info:` and the `  loader`, `  kernel`, `  ramdisk` lines `report` prints. The `kernel_main` address starts with `0xffffffff80`: the kernel runs in the higher half. The CPU lines are explained in [03-x86_64-cpu](03-x86_64-cpu.md).

### Read more

- [002 A New Kernel: 64-bit, in Rust, Booted by the Same Loader](../docs/journal/002-the-64-bit-rust-kernel.md)

---

## 10. The boot menu and the command line

### The idea

A **boot menu** lets the person at the machine choose what to boot: another kernel, or the same kernel with different options. The options travel as a **command line**, a short string the kernel reads at boot. Linux's `quiet` or `single` are command-line words. Most loaders show a menu for a few seconds and then boot the default.

### An analogy

A boot menu is like the departures board at a station. Most days you take the usual train without looking. On a bad day you take the slow one that stops everywhere, which is the recovery start.

Where the analogy stops being accurate: here you can also rewrite a train's stops before it leaves (editing the command line with `e`), and the change is forgotten after that one trip.

### How TheTaaJ does it

Entry 256 (K133) added the menu to the PC's UEFI loader, in `src/boot/uefi/menu.h`. Its header describes the file it reads:

`bootloader/src/boot/uefi/menu.h:2-25`
```c
 *
 * If the ESP holds \kernel\menu.cfg, the loader lists its entries and
 * waits: a number key boots that entry, Enter the first, and after
 * `timeout` seconds with no key the first boots by itself. Any other
 * key stops the countdown. Each entry names a kernel file and the
 * command line it is given - "recovery", say. With no menu.cfg the
 * loader boots \kernel\kernel.elf at once, as it always did.
 *
 *     # comments
 *     timeout 3
 *     entry TheTaaJ | \kernel\kernel.elf |
 *     entry Recovery | \kernel\kernel.elf | recovery
 *
 * A line is at most 255 bytes; names over 47 bytes, paths over 95 and
 * command lines over 127 are cut. At most MENU_ENTRIES entries.
 *
 * The kernel "default" is the one A/B picks (K132, ab.h): the good
 * kernel, or the one being tried - \kernel\kernel.elf with no
 * boot.state.
 *
 * "e" at the menu edits an entry's command line before it boots (K133):
 * the entry's number, then the line - typed keys added, Backspace takes
 * the last off, Enter boots it. Nothing is saved: the next boot has the
 * file's line again. */
```

In `efi_main`, the menu chooses the kernel path and the command line:

`bootloader/src/boot/uefi/main.c:512-529`
```c
    if (!EFI_ERROR(ReadFile(MENU_PATH, &Menu, &MenuSize))) {
        int Timeout = 3;
        int Count = MenuParse((const char *)Menu, MenuSize, Entries, &Timeout);
        BS->FreePool(Menu);
        if (Count > 0) {
            int Chosen = MenuChoose(Entries, Count, Timeout);
            const CHAR16 *Path = Entries[Chosen].Path;
            const CHAR16 *Word = L"default";
            UINTN N = 0;
            while (Path[N] && Path[N] == Word[N]) N++;
            Default = Path[N] == 0 && Word[N] == 0;
            KernelPath = Default ? DefaultPath : Path;
            CommandLine = Entries[Chosen].CommandLine;
            Print(L"  booting ");
            PrintAscii(Entries[Chosen].Name);
            Print(L"\r\n");
        }
    }
```

The entry's kernel `default` means "whichever A/B picks" (section 11). The command line goes into the boot info's `CommandLine` field. The kernel prints it (`  command line   recovery`) and, since entry 258, sends it to init as a `cmdline` message. init reads two words from it:

- `recovery`: init starts no network and does not mark the kernel good. It says "[init] a recovery start: no network, and the kernel is not marked good".
- `slot=a` or `slot=b`: which kernel booted (section 11).

The UEFI loader itself looks for `place=random` (section 12), and the kernel reads options of its own, such as `aslr=off` ([16-security](16-security.md)).

`selftest=quick` (K259, entry 388) is the kernel's for boot time. With no option the kernel runs every one of its self-tests at each boot - about twenty-four checks that print `[selftest]` lines, some starting programs of their own - and the boot tests read those lines. They take most of a boot: under KVM the shell is ready about 7 s after QEMU starts with them, and about 2.3 s with `selftest=quick`, which keeps only the memory and timer checks and says so in one line. A menu entry gives it like any other option:

```
entry TheTaaJ | \kernel\kernel.elf | selftest=quick
```

`make boot-timeline` measures where a boot's time goes (`tools/boot-timeline.py`): the loader, the kernel's first line, the last self-test, `boot done`, the desktop's first frame, init's services and the shell, BIOS and UEFI, three boots each, and a UEFI boot with `selftest=quick`.

**Each service on the timeline, as a chart (`boot-8`, K259 step 1).** The milestones say when init had started everything, not how long each service took. So init now stamps each launch: one read of the system's clock (`taaj::monotonic_ns`) as the first thing `launch` does, and one at the end. After its `[init] started: ...; supervising` line it prints them all in one more line:

```
[init] start times, ms since boot: registry@760.0 fs@790.5 logd@830.0 shell@850.0 end@950.0
```

A launch's length is the gap to the next stamp: the process made, and the service's first answer where init waits for one. That clock starts with the kernel, so `boot-timeline.py` puts it on QEMU's time at the kernel's first line, `Hello from TheTaaJ!`. `--chart` then draws the boot as `systemd-analyze plot` does, a row each:

```
the boot as a chart (start and length in s; init's launches by its own clock):
  firmware and loader            0.000   0.950  ########################
  kernel                         0.950   0.700                          ##################
  init starts registry           1.710   0.030                                              #
  init starts fs                 1.740   0.040                                               #
  ...
  shell                          2.300   0.000                                                              |
```

- `--svg FILE` draws the same chart as a picture.
- `--save FILE` keeps a boot's stamped lines, and `--log FILE` charts them again later without booting.
- `--self-test` checks the reading of init's line and the chart on a made-up boot, with no QEMU. `tools/ready-check.py` runs it, so a change to init's line shows up the same day.

(The numbers above are the self-test's made-up boot, not a measurement.)

**By the system's own clock (boot-fast-1).** Serial stamps arrive late. The 8250 costs a VM exit per byte, and a boot writes about 19 KB, so the shell's line reached the host about 0.1 s after the shell printed it. Three moments now carry the system's own time:
- init's start (`init@` first in the start times line);
- the desktop's first frame (`[display] painted ...; N ms after the kernel started`);
- the shell's prompt (`[shell] ready ...; N ms after the kernel started`).

`boot-timeline.py` prints them under "by the system's own clock", and `--chart` adds "init's own start" and the two moments as rows.

They showed where user space waits on a boot with `selftest=quick`:
- init's own start took 16 ms. Most of it was asking keeper for channels an earlier init might have kept, one round trip each. On a first start nothing can be kept, so init answers those TAKEs itself (`Keeper::fresh`) until its first starts are done.
- The terminal's first frame waits for settingsd (its kept zoom and panes). settingsd waits for the file service's mount. And the shell waits for the file service (its private roots, its history). So the disk, the file service, the log service, settingsd, swapd and the shell are now started before the screen's driver and the other services that read the disk at their start. Their requests are then first in the file service's queue.
- The CPUs are busy the whole time: the 8250 alone costs about a VM exit per byte. So the file service, settingsd and the display have `weight 400`, four times a service's share while others are busy. This is systemd's StartupCPUWeight, but kept.

**The kernel's programs, packed (boot-fast-2).** The loader reads the whole kernel in one call, so its time is the file's size: about 18 MB a second from a CD through the firmware. 16.5 MB of the PC's kernel was the programs it carries.
- `tools/lz4pack.c` packs each into an LZ4 block (`build/packed64`). The kernel, built with its feature `packed-programs`, includes those, and the file goes from 19.4 to 12.1 MB.
- A program is unpacked once a boot, at its first start (`kernel64/src/lz4.rs`, about 2 GB a second). It goes into a sealed memory object that later starts share, as programs from the disk share their files' pages.
- A quick boot also leaves the timer's wiring checks and a display's screens' budget to the tests' boots, which run everything.

Together the kernel's first line comes about 0.4 s earlier, and init about 100 ms earlier after it.

**On AArch64** (entry 294), the kernel gets no `TaajBootInfo`, only a **device tree**: a data structure describing the hardware, which every AArch64 kernel reads. A command line goes where every AArch64 kernel looks for one, the tree's `/chosen` node, property `bootargs`. The AArch64 loader uses the same `menu.h`:

`bootloader/src/boot/uefi/aarch64.c:1-22`
```c
/* aarch64.c - TheTaaJBoot for UEFI on AArch64, as BOOTAA64.EFI.
 *
 * The AArch64 kernel is not started the way the x86_64 one is. It is a
 * flat image, entered at its first byte with the MMU off and the
 * address of a device tree in x0 - the way every AArch64 loader starts
 * a kernel (QEMU's -kernel, U-Boot, the Raspberry Pi's firmware), so
 * the kernel needs no loader of its own to run. This is one more such
 * loader, for machines whose firmware is UEFI:
 *
 *   0. if the partition has \kernel\menu.cfg, list it and let the user
 *      choose (K133, menu.h - the same menu as the PC's): a kernel
 *      file, and a command line
 *   1. read \kernel\Image (or the chosen file) from the partition
 *      this loader came from
 *   2. put it at an address of the kind its header asks for
 *   3. find the device tree the firmware has
 *   4. take the final memory map and exit boot services
 *   5. write a copy of the device tree that also lists the memory the
 *      firmware keeps for itself - and the chosen command line, as
 *      /chosen's "bootargs", where an AArch64 kernel looks for it
 *   6. turn the MMU off and jump
 *
```

**The BIOS loader** got the same menu in entry 1011 (journal NNN-k133-bios-1). Stage 2 reads `\kernel\menu.cfg` from the boot volume: the CD's ISO 9660 tree (`KERNEL/MENU.CFG`), or an installed disk's EFI partition, the very file the UEFI loader reads there. The rules are the UEFI loader's, written once more as pure C with no globals in `headers/boot/bootmenu.h`, so that the bootloader's host tests can drive them with keys of their own (`tests/bootmenu_test.c`):

`bootloader/headers/boot/bootmenu.h:9-14`

```c
 * The rules are the UEFI loader's (uefi/menu.h), so that one menu.cfg
 * means the same to both loaders:
 *
 *     # comments
 *     timeout 3
 *     entry TheTaaJ | \kernel\kernel.elf |
```

Stage 2 runs in protected mode, where the BIOS cannot be called. For the disk it already dropped back to real mode for each `int 13h` (`bios_transfer`). The menu's keys come the same way: `bios_wait_key` in `stage2.asm` goes down to real mode, polls `int 16h` for a key and halts between polls, counting the BIOS's clock ticks (18.2 a second, at `0040:006C`) until the timeout. One thing had to change on the way down. Stage 2 masks every interrupt line on the PIC before it enters protected mode, so the routine unmasks the clock (IRQ 0) and the keyboard (IRQ 1) for the wait and puts the old mask back after. Masked, the ticks never move and `hlt` never wakes. The disk never needed this, because BIOSes poll their disks.

An entry's path is written the UEFI way, `\kernel\kernel.elf`. Stage 2 turns it into its file systems' form: `kernel/kernel.elf` on FAT, which compares names without case, and `KERNEL/KERNEL.ELF` on the CD, whose names are upper case. The path `default` keeps the kernel stage 2 would boot with no menu. On an installed disk that is A/B's choice, and `slot=` goes after the entry's command line (`recovery slot=a`), as in the UEFI loader. A kernel named by its file is no A/B try, so it gets no `slot=`.

menu.cfg is ASCII, for both loaders (branch `k133-k106-2`). A tab is read as a space, and every other byte outside 0x20-0x7E (control bytes, DEL, UTF-8) becomes `?` before the menu draws it or hands it on. Both consoles would otherwise pass an Escape straight to a terminal. So a kernel file with a non-ASCII name cannot be named in menu.cfg.

### Why this way

Entries 256, 258 and 294 have no design-decision tables. These rows come from their "Why" and "What changed" sections:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the menu is | A text file on the ESP, `\kernel\menu.cfg` | Built into the loader: then changing it would mean rebuilding the loader. Inferred. With no file the loader boots `\kernel\kernel.elf` at once, as before (entry 256). |
| Edits at the menu | Not saved | Saved: "Nothing is saved: the next boot has the file's line again" (`menu.h`). Inferred reason: a mistyped line cannot break the next boot. |
| The command line to init | A `cmdline` message, sent before the devices | Reading it later: sent first, "so it always fits the channel's queue" (entry 258). |
| AArch64's command line | The device tree's `/chosen` `bootargs` | A TaajBootInfo on AArch64: the AArch64 kernel is given only a device tree, and `bootargs` is where every AArch64 kernel looks (entry 294). |
| The BIOS menu's keys | The BIOS's `int 16h`, in real mode | The keyboard controller's ports from protected mode: a PC's USB keyboard reaches a loader only as the BIOS presents it, through `int 16h` (entry 1011). |
| The BIOS menu's rules | One header with no I/O (`bootmenu.h`), also run by the host tests | Sharing `uefi/menu.h`: it is written in UEFI's 16-bit characters and calls the firmware's console (entry 1011). |

### See it work

```
make uefi-menu64-test
```

It boots an ESP with a `menu.cfg` several times, as far as the kernel's first lines: no key (the first entry), "2" (its command line `recovery` reaches the kernel), "3" (a kernel that is not there: `cannot read \kernel\nothere.elf`), and, since entry 258, a fourth boot that edits a command line ("Edit which? 1-3", then `command line   recovery debug`). Entry 256 says to look in `build/uefi-menu64/boot-2.log` for the menu's three lines, `booting Recovery`, and the kernel's `command line   recovery`. It needs clang and lld.

```
make aarch64-menu-test
```

The same three boots on AArch64; logs in `build/aarch64/menu/boot-{1,2,3}.log`. The kernel prints `  command line   ...` after `[tree] machine`.

```
make bios-menu64-test
```

The four boots again, with the BIOS loader and a `menu.cfg` in the CD's ISO 9660 tree (missing kernel: `cannot open KERNEL/NOTHERE.ELF`), and a fifth with no `menu.cfg`, which must boot as it always did, with no menu. Logs in `build/bios-menu64/boot-{1..5}.log`. `make ab64-test`'s steps 8 and 9 read a menu from an installed disk's FAT: `recovery slot=a` for the default kernel, and the entry's line alone for a kernel named by its file.

### Read more

- [256 A boot menu in the UEFI loader](../docs/journal/256-boot-menu.md)
- [258 Two kernels, A and B, and the rest of the boot menu](../docs/journal/258-boot-ab.md)
- [294 K133 on AArch64: the boot menu, its command line through the device tree](../docs/journal/294-boot-menu-a64.md)
- Journal NNN-k133-bios-1: the BIOS loader's menu

---

## 11. The installer, the EFI system partition and two kernels

### The idea

Running from a CD or a stick is fine for trying a system. To live on a machine's own disk, it needs:

- a **partition table**. The modern one is **GPT** (GUID Partition Table): a header and a table in sectors 1-33, with a "protective" MBR in sector 0 so old tools see the disk as in use;
- an **EFI system partition**: a FAT partition the UEFI firmware reads by itself;
- an **installer** that writes all of this;
- a safe way to **update the kernel**. If a new kernel does not start, the machine must not be left dead. The usual answer is **A/B**: keep two kernels, try the new one once, and go back to the old one by itself if the new one does not report success. Phones and Chromebooks update this way.

### An analogy

A/B kernels are like trying a new route to work while keeping the old one in mind. You try the new route once. If you arrive, it becomes your route. If you get lost, next morning you take the old route without having to think.

Where the analogy stops being accurate: here the try is counted *before* you set off. A kernel that hangs or resets the machine never gets to say it failed, so the loader writes "one try used" first.

### How TheTaaJ does it

**The installed disk** (entry 257, K12 and K134). `install` (in `user/src/bin/install.rs`) writes a GPT with two partitions:

- an EFI system partition of 64 MiB at 1 MiB, FAT, holding `\EFI\BOOT\BOOTX64.EFI`, `\kernel\kernel.elf` and `\kernel\menu.cfg` if `/boot` has one;
- TaajFS on the rest of the disk, with every file of the running system.

On its own, `install` only says what it would write. `install --erase-target` writes it. It reads the boot files from `/boot` before writing anything; without them the disk is untouched. The target is a second disk (virtio, SATA or NVMe), which init starts a driver for and registers as `install.disk`; only the shell's `install` is given that channel.

**Two kernels** (entry 258, K132). The ESP holds `\kernel\kernel.elf` (A), `\kernel\kernel-b.elf` (B), and a state file. Since entry 316 the format is one header both loaders include:

`bootloader/headers/boot/abstate.h:5-13, 44-56`
```c
 * \kernel\boot.state, 32 bytes of text, always written whole and at
 * that size:
 *
 *     good=a try=b left=1
 *
 *   good   the kernel that last booted and was marked good: a or b
 *   try    a new kernel to be tried, or - for none
 *   left   how many more times it may be tried (0-9)
 *
// ...
/* Reads boot.state's text: 1 if it is whole and sensible. */
static inline int AbParse(const char *Text, unsigned int Size, AbState *State)
{
    char Good = AbField(Text, Size, "good=");
    char Try = AbField(Text, Size, "try=");
    char Left = AbField(Text, Size, "left=");
    if ((Good != 'a' && Good != 'b') || (Try != 'a' && Try != 'b' && Try != '-') || Left < '0' || Left > '9')
        return 0;
    State->Good = Good;
    State->Try = Try;
    State->Left = Left - '0';
    return 1;
}
```

`AbField` finds the character after a key such as `good=`. `AbParse` refuses a file that is not whole and sensible; the loader then boots `\kernel\kernel.elf` as if there were no state. The file is always written whole at 32 bytes, so it can be rewritten in place without changing FAT's tables.

The UEFI loader takes the try off first:

`bootloader/src/boot/uefi/main.c:531-552`
```c
    /* A/B (K132): only when the default kernel boots does the state
     * move on - a kernel chosen by its file name is not a try. */
    static char WithSlot[sizeof Entries[0].CommandLine];
    if (HaveAb && Default) {
        char Text[AB_STATE_SIZE];
        if (Ab.Try != '-' && Ab.Left > 0) {
            /* A try taken off before the kernel runs: one that hangs or
             * resets the machine is not tried again and again. If that
             * cannot be written, the try is not made at all. */
            AbState Next = Ab;
            Next.Left--;
            AbFormat(&Next, Text);
            if (EFI_ERROR(WriteFileStart(AB_STATE_PATH, Text, sizeof Text))) {
                Print(L"  cannot write boot.state: not trying the new kernel\r\n");
                Slot = Ab.Good;
                KernelPath = AbPath(Slot);
            } else {
                Print(L"  trying kernel ");
                CHAR16 Name[] = { (CHAR16)(Slot - 'a' + 'A'), 0 };
                Print(Name);
                Print(L" (it boots this once unless marked good)\r\n");
            }
```

`AbState Next = Ab;` copies the struct; C structs are copied by value. `(CHAR16)(Slot - 'a' + 'A')` turns `a` into `A` for printing. If the state cannot be written, the try is not made, so a read-only ESP can never loop on a broken kernel.

**Marking a kernel good** is the running system's job, in `user/src/bin/kernels.rs`:

`user/src/bin/kernels.rs:1-55`
```rust
//! `kernels`: the system disk's two kernels, A and B (K132), on its EFI
//! system partition (K134).
//!
//! ```text
//!   kernels              which kernels there are, which is good, which is being tried
//!   kernels try [--sealed] FILE
//!                        FILE becomes the other kernel, tried once at the next start
//!                        (and the keyring's TPM copy is sealed for it, j102-reseal-1)
//!   kernels back [--sealed]
//!                        the kernel before, still in the other slot, tried once
//!                        again at the next start (j102-kernel-1)
//!   kernels good a|b     that kernel came up: it is the good one now (init runs this)
//! ```
//!
//! An update's kernel (J102, j102-kernel-1), in this order: the file is
//! copied to the slot that is not good (on the disk when the efi service
//! answers); it is read back from the partition and measured - SHA-256 of the bytes the
//! loader will hash, refused if they are not FILE's; keyd is asked to
//! seal the keyring's TPM copy for that measurement (keyring.kernels'
//! TpmNext) and the PCR 9 it sealed to is checked against the one
//! computed here (`tpm2::sealed_for_kernel`) - a copy sealed for another
//! value is refused, as `--sealed` refuses a copy that could not be
//! sealed (an unattended update must not wait for a passphrase); only
//! then are `\kernel\tried` and boot.state written, the switch. A
//! refusal leaves boot.state trying nothing, and has keyd let go of a
//! copy it sealed. `\kernel\tried` names the slot put up until a start
//! of it comes up, `\kernel\unrun` a slot whose kernel never came up
//! (taajfs::boot_state). keyd acts on nothing the partition says without
//! a check (review): `kernels good` has the slot's file checked against
//! PCR 9 (KernelUp) and, once boot.state is written, the copies settled
//! (KernelSettle), a copy never sealed for that file; `kernels back`
//! seals only for the bytes keyd recorded when that slot came up, the
//! other slot's record being the kernel running (KernelBack). What the
//! partition decides - which kernel boots - stays its own.
//!
//! A is `\kernel\kernel.elf`, B `\kernel\kernel-b.elf`; which boots is
//! in `\kernel\boot.state` - 32 bytes of text, "good=a try=b left=1",
//! read and written by the UEFI loader too (the bootloader's
//! `src/boot/uefi/ab.h`, which says what each field means). The loader
//! takes a try off before it boots the kernel being tried, and gives up
//! on it - back to the good one - when none are left. So a new kernel
//! that does not come up costs one failed start, and nothing more.
//!
//! "Came up" is init's to say: once it has started the shell, it starts
//! this program with `good` and the slot the loader named, the command
//! line's last word ("slot=b"). Not in a recovery start: that is not
//! the system working.
//!
//! The partition is written through the efi service (j67-taajfs-1), the
//! one writer of it while the system runs - mnt started as "efi", on the
//! system disk's EFI system partition. Until then this program mounted
//! the FAT itself, on the system disk's channel ("boot.disk"); with
//! /efi served too, that would have been two writers of one FAT. Every
//! change there is on the disk when the service answers (a FAT change
//! ends with the disk's FLUSH).
```

`kernels try FILE` checks that FILE is an x86_64 ELF64, writes it as `\kernel\new.elf` and then renames it into the slot. A full partition or a failing disk leaves the old kernel and a state that still names the good one. Since j102-kernel-1 (J102) the copy is read back from the partition through the efi service (its one writer, on whose answer each change is on the disk) and hashed before anything else: those are the bytes the loader will measure into PCR 9. keyd seals the keyring's TPM copy for that measurement, and `kernels` checks the PCR 9 keyd sealed to against its own `tpm2::loader_pcr9` before it writes `\kernel\tried` and `boot.state`. `kernels back` puts the kernel before, still in the other slot, up to be tried the same way. `\kernel\tried` exists because a loader that gives up on a try writes `try=-`: at that start `kernels good` would otherwise not know a try failed, and could not have keyd let go of the copy sealed for the kernel that never came up (`taajfs::boot_state`). Nothing on the ESP is authenticated, and the command line's `slot=` is not measured: which kernel boots stays the ESP's to say, but keyd acts on nothing it says without a check. init takes only the line's last word (the loader's own); `kernels good` has keyd check that slot's file against PCR 9 and record it (KernelUp), writes boot.state, and only then has keyd settle the copies (KernelSettle) - a copy is never sealed there for any kernel but the one running; `kernels back` seals only for the bytes keyd recorded when that slot last came up, the record bound to the TPM's epoch and the volume, its other entry the kernel running (KernelBack). Every copy is sealed to PCRs 0, 4, 7 and 9 - PCR 4 is the loader, so with Secure Boot off another loader faking PCR 9 does not unseal - and to the TPM's epoch, an NV counter moved on at every seal: when an update's kernel comes up, or a try falls back, keyd seals the first copy anew and moves the counter, and every copy sealed before, wherever its file was kept, no longer unseals. keyd seals nothing while PCR 9 is zero (a BIOS start) or says the kernel was not measured (j102-kernel-1's second review). Only a start that came up settles the copies: a try that unlocked the ring and then hung before "up" leaves the good kernel's copy as it was, so the fallback start needs no passphrase. A new seal is staged in `ring.tpm.new` and renamed into place only after the counter moved, and the ring's file records the counter's value: if another system undefines the counter, keyd tries no copy and asks for the passphrase (the third review). A seal moves the counter on once, and reads it back, before it seals anything, and seals for one above that (the eighth review): a copy for an epoch is only ever written after the counter was at the one below, so the next seal ends every copy sealed before - one staged by a seal whose last increment failed and kept aside too - whatever the ring's file says, even a file of keyd's put back from long before. Staged copies one above the counter are rolled forward at the next start, once one of them unseals and unlocks the ring (the fourth and fifth reviews); a seal cut off between its first increment and the staging has ended the copies in place and left none, and the next start asks for the passphrase. Copies an older keyd sealed with no epoch are sealed over, never removed before a new one is in place. `install` writes `good=a try=- left=0`, so A/B is on from the first boot.

**Installed disks by BIOS** (entry 316, K132/K134's BIOS half). An installed disk has no ISO 9660, so the CD's stage 1 cannot find stage 2 on it. The layout entry 316 gives:

```text
  sector 0      protective MBR, with mbr.bin's code; at 0x1B0: 34
  sectors 1-33  the GPT
  sectors 34-37 diskboot.bin: stage2's place and length written into it
  sectors 38-   stage2.bin (about 30 KiB)
  sector 2048   the EFI system partition (FAT): \kernel\kernel.elf (A),
                kernel-b.elf (B), boot.state; \EFI\BOOT\BOOTX64.EFI
  then          TaajFS
```

The same `mbr.asm` loads a different stage 1, `diskboot.asm`:

`bootloader/src/boot/stage1/diskboot.asm:1-23`
```nasm
; diskboot.asm - stage 1 of an installed disk, for a PC that boots by
; BIOS (TheTaaJ K134's BIOS half).
;
; An installed disk (`install`, K12) is a GPT: an EFI system partition
; with the kernels (K134), then TaajFS. UEFI firmware reads the EFI
; partition itself. A BIOS reads only the first sector - the protective
; MBR, whose code is mbr.asm's - and mbr.asm loads 2 KiB from the
; sector written at 0x1B0 to 0x7C00, as for a USB stick. On a stick that
; is the CD's stage1, which finds stage2 in ISO 9660. An installed disk
; has no ISO 9660: there it is this sector, which reads stage2 from the
; sectors right after its own 2 KiB - in the gap a GPT leaves between
; its table (sectors 2-33) and the first partition (sector 2048) - and
; starts it as stage1 would: at 0x0CC0:0000, the drive in AL.
;
; Where stage2 is, and how long: `stage2_lba` and `stage2_sectors`,
; just after the jump below, written by whoever writes the disk
; (`install`, tfstool's `gpt --bios`). 512-byte sectors.
;
; stage2 must know it came from here, not from a CD: an installed disk
; has its kernels in FAT, not ISO 9660. The 16 bytes at 0x4F0 are the
; BIOS's "inter-application communication area", left to programs:
; "TAAJDISK" and the drive go there, and stage2 reads them and wipes
; them (so that a restart from a CD does not find them).
```

Stage 2 then reads FAT (`fat.c`: FAT12, 16 or 32, with long names), follows `boot.state` with the same `abstate.h`, and rewrites `boot.state` in place with `int 13h` function `43h` (`bios_write`, beside `bios_read`). It prints the same lines as the UEFI loader, on the screen and the serial port. `install` writes this boot code when `/boot` has `mbr.bin`, `diskboot.bin` and `stage2.bin`, and then says "(UEFI or BIOS)".

### Why this way

From entries 257, 258 and 316, which have no decision tables; reasons quoted from their text:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where kernels live (K134) | The EFI system partition | A loader that reads TaajFS: UEFI firmware reads FAT anyway, "The loader needs no TaajFS reader, and the kernel is replaced by writing a file in FAT, which TheTaaJ's `fat` crate (J68) can do" (entry 257). |
| ESP size | 64 MiB (32 until j102-kernel-1) | Smaller: 32 MiB held about nine kernels of 3.4 MiB, enough for A, B and a few old ones (entry 257); at 16.8 MB a kernel it no longer held A and B, and the user chose 64 MiB (2026-12-26, j102-kernel-1). The PC's ISO keeps a 32 MiB EFI image: El Torito counts it in 16 bits of sectors, and it carries one kernel. |
| Confirmation | The flag `--erase-target`, no second question | "are you sure?": "so that a script and a test can run it. The flag's name says what it does" (entry 257). |
| When a try is counted | Before the kernel runs | After: "A kernel that hangs or resets the machine is not tried again and again" (entry 258). |
| What "came up" means | init has started every service, not in a recovery start | A stricter check: entry 258 lists it as a policy for later. |
| A/B rules on BIOS | One shared header, `abstate.h` | A second copy in `fat.c`: the two loaders would drift. Inferred from entry 316: "The rules are one header now". |
| The BIOS loader's one write | `boot.state`, in place, same size | General FAT writing: the size never changes, "so FAT's own tables are not touched" (entry 316). |
| Telling stage 2 it came from a disk | "TAAJDISK" at `0x4F0`, wiped after reading | Nothing: stage 2 must know to read FAT, not ISO 9660; wiping it means "a restart from a CD does not find them" (`diskboot.asm`). |

### See it work

```
make install64-test
```

Part of `make test64`. Entry 257's testing note: QEMU boots the ISO with the test disk and an empty 64 MiB NVMe disk, and runs `install` then `install --erase-target`. The host then checks the disk (`sgdisk -v` if installed, mtools for the ESP, tfstool for TaajFS). Then a q35 with OVMF boots from the NVMe disk alone, with no CD. Since entry 316 the installed disk also boots by SeaBIOS, and the test's last line ends "... and by BIOS too".

```
make ab64-test
```

Part of `make test64`. A disk made on the host (`tfstool gpt`) with `boot.state` "good=a try=b left=1" is booted four times by OVMF: B tried and marked good, then a new A put there by `kernels try`; A broken and given up on after one try; then B by itself; then a recovery start. Entry 258 lists log lines such as `trying kernel B (it boots this once unless marked good)`, `command line   slot=b` and `[kernels] kernel B came up: it is the good one now`. Since entry 316 it boots three more times by BIOS, and its last line is "by BIOS too: A tried and marked good, B broken and given up on after one try, A booted by itself".

On a running TheTaaJ booted from an installed disk, `kernels` lists A and B (entry 258).

### Read more

- [257 The installer, and the kernel on the EFI system partition](../docs/journal/257-boot-install.md)
- [258 Two kernels, A and B, and the rest of the boot menu](../docs/journal/258-boot-ab.md)
- [316 A kernel that runs where it is put, programs at random places, and installed disks that boot by BIOS](../docs/journal/316-boot-3.md)

---

## 12. A kernel that runs where it is put

### The idea

A kernel linked for one physical address can only run there. That is a problem in two cases:

- the firmware already uses that memory, so the loader cannot put the kernel there;
- an attacker who knows where the kernel is in memory has an easier time. **KASLR** (kernel address space layout randomisation) puts the kernel at a random place each boot.

A **relocatable** kernel can run at more than one place. One way is to keep the virtual addresses fixed and change only the physical place: the page tables map the same virtual window onto a different physical range, and the kernel only needs to know the difference.

### An analogy

It is like a shop that moves to another street but keeps its phone number. Customers (the kernel's code) still call the same number (virtual address). Only the exchange (the page tables) knows the new street.

Where the analogy stops being accurate: the shop itself sometimes needs its own street address, for deliveries. The kernel likewise needs physical addresses for device DMA and for its own page tables, so it must learn how far it was moved.

### How TheTaaJ does it

Entry 316 (K135) made the PC kernel movable by the UEFI loader. The loader asks the firmware for the kernel's pages at the linked place, then 2 MiB higher, and so on, inside the first GiB. With `place=random` on the command line it starts from a random place:

`bootloader/src/boot/uefi/main.c:146-155, 163-182`
```c
    /* Claim the physical pages. On the BIOS path the loader simply
     * writes at the linked place; here the firmware owns memory and must
     * be asked, and refuses where something of its own is already. So
     * each place a whole number of 2 MiB up (the window's pages) is
     * asked for in turn, inside the window's gigabyte (K135): from the
     * linked place up, or from a random one round. Before K135 a
     * firmware with anything at 1 MiB could not boot TheTaaJ. */
    uint64_t Base = Low & ~(uint64_t)(EFI_PAGE_SIZE - 1);
    UINTN Pages = (High - Base + EFI_PAGE_SIZE - 1) / EFI_PAGE_SIZE;
    uint64_t Places = (KERNEL_WINDOW_SIZE - High) / TWO_MIB + 1;
// ...
    uint64_t Others = Places - 1;
    uint64_t First = (Random && Others > 0) ? Entropy() % Others : 0;
    EFI_STATUS Status = EFI_NOT_FOUND;
    for (uint64_t n = 0; n < Places; n++) {
        uint64_t Moved = (Random && Others > 0)
            ? (n < Others ? 1 + (First + n) % Others : 0) * TWO_MIB
            : n * TWO_MIB;
        EFI_PHYSICAL_ADDRESS Address = Base + Moved;
        Status = BS->AllocatePages(AllocateAddress, EfiLoaderData, Pages, &Address);
        if (!EFI_ERROR(Status)) {
            g_Moved = Moved;
            break;
        }
    }
    if (EFI_ERROR(Status)) {
        Print(L"TheTaaJBoot: no room for the kernel in the first GiB, at ");
        PrintHex(Base);
        Print(L" or any 2 MiB step up\r\n");
        return Status;
    }
```

`AllocatePages(AllocateAddress, ...)` asks for pages at exactly that address; it fails where the firmware has something. The random start comes from `Entropy()`, which mixes `rdtsc` (the CPU's cycle counter) and `rdrand` (its random number instruction, where present) with **splitmix**, a small mixing function. A bug found in a night test (entry 332) shaped this loop: on a 1 GiB machine a random pick in the top of the first GiB, which the firmware keeps, went round and took the linked place, "one boot in a few dozen". Now the linked place is tried only if no moved one is free.

The step is 2 MiB because the window is mapped with 2 MiB pages: only a whole page can be moved by changing a page-directory entry.

**The BIOS loader moves it too (`boot-7`).** Until `boot-7` the BIOS loader always put the kernel at its linked place, and refused it ("not all in usable memory") on a machine whose memory map has a hole or a reserved range there. A PC whose firmware keeps something at 1 MiB could boot TheTaaJ by UEFI but not by BIOS. Now `load_elf64` works in two passes. The first reads each program header once, checks it, and keeps the loadable ones (at most 16). Then it finds the place: the linked one if every segment is in usable memory there, otherwise the first 2 MiB step up where they all are, inside the window's gigabyte. The second pass reads the segments to that place. `longmode.c` maps the window shifted by the same amount (`g_kernelMoved`), and the boot info's `KernelPhysical` says where the kernel is, exactly as from UEFI. Only a kernel all in the window is moved: an identity-mapped segment must sit at its linked address, so for one of those the hole is still a refusal. There is no `place=random` by BIOS. The BIOS loader's command line is the 16 bytes `fat.c` makes from `boot.state` (`slot=a`), and the move is for machines that need it, not for randomness.

`bootloader/src/boot/stage2/elf.c` (the place, between the two passes)
```c
	unsigned long long Moved = 0;
	for (;;) {
		int Fits = Highest + Moved <= LOAD_MAX_ADDRESS;
		for (int i = 0; i < Loaded && Fits; i++) {
			Fits = usable_memory(Kept[i].p_paddr + Moved, Kept[i].p_paddr + Kept[i].p_memsz + Moved);
		}
		if (Fits) {
			break;
		}
		if (!Movable || Highest + Moved + TWO_MIB > LOAD_MAX_ADDRESS) {
			/* refused, with the reason */
			return 0;
		}
		Moved += TWO_MIB;
	}
```

Nothing is written until the place is found, so a refused kernel leaves memory as it was. The host tests (`stage2-test`) load a kernel over a hole at 1 MiB + 4 KiB and check that its bytes are 2 MiB up, that nothing is written at the linked place, that the span handed over is the moved one, and that the window walks to it (`longmode_test.c`). QEMU's SeaBIOS keeps nothing at 1 MiB, so no boot test moves the kernel. The boot tests show only that a kernel with nothing in its way is still put where it is linked.

The kernel learns where it is from the boot info, as the first thing after reading it (`main.rs` line 109, in section 9):

`kernel/kernel64/src/arch/x86_64/mmu.rs:146-172`
```rust
/// How far the kernel's addresses are from where its bytes really are:
/// `virtual - physical`, for anything in the image. The kernel is linked
/// to run at KERNEL_WINDOW + 1 MiB, and is put at physical 1 MiB if that
/// is free, so this is KERNEL_WINDOW. Either loader may put it higher in
/// the first gigabyte, a whole number of 2 MiB pages up (K135): the UEFI
/// loader where the firmware gives it pages (or at random, `place=random`),
/// the BIOS loader where the memory map says the linked place is not all
/// usable. Each maps the window there; the boot info says where
/// (`set_image_place`).
static IMAGE_DELTA: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(crate::mm::KERNEL_WINDOW);

/// The 2 MiB pages the loaders map the window with: a moved image is
/// moved by whole ones.
const WINDOW_PAGE: u64 = 2 << 20;

/// Records where the loader put the image (K135), from the boot info:
/// called once, before anything below is asked. A place the window
/// cannot map is the loader's mistake, said at once.
pub fn set_image_place(physical: u64, virtual_address: u64) {
    let delta = virtual_address.wrapping_sub(physical);
    let moved = crate::mm::KERNEL_WINDOW.wrapping_sub(delta);
    assert!(
        virtual_address >= crate::mm::KERNEL_WINDOW && moved.is_multiple_of(WINDOW_PAGE) && moved < 1 << 30,
        "the loader put the kernel at physical {physical:#x} for virtual {virtual_address:#x}: not a whole number of 2 MiB pages up from where it is linked, inside the first GiB"
    );
    IMAGE_DELTA.store(delta, core::sync::atomic::Ordering::Relaxed);
}
```

- `AtomicU64` is a 64-bit integer that can be read and written safely from several CPUs at once; `store` and `load` take a memory **ordering**, here `Relaxed`, the weakest, enough for a value set once before other CPUs start.
- `wrapping_sub` subtracts with wrap-around, which is right for addresses near the top of the 64-bit range.
- `assert!` with a message panics with that message if the condition is false. A loader that put the kernel at a place the window cannot map is stopped at once, with a reason.

The BIOS loader does not move the kernel; it stays at 1 MiB. AArch64's kernel was already relocatable (entry 053).

The same entry made user programs position-independent and placed them at random addresses (K25). That is covered in [16-security](16-security.md).

### Why this way

Entry 316 has no decision table. From its text:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Steps of 2 MiB, within the first GiB | Yes | Any address: "the kernel's window is mapped with 2 MiB pages. Anything else stops the boot with a message saying so." |
| Its own step, with the boot tests watched | Done in entry 316, not with entry 255's ASLR | Together: "a mistake in a loader is a machine that does not boot". |
| Random only on request | `place=random` on the command line | Always random: inferred; the default first tries the linked place, which keeps ordinary boots as before. |
| The BIOS loader | Not moved | The journal does not give a reason; the BIOS loader writes at the linked place directly and has no firmware allocator to refuse it (`main.c`'s comment on the BIOS path). Inferred. |

### See it work

```
make uefi-place64-test
```

Four UEFI boots to the kernel's idle loop: the linked place, then `place=random` three times. Entry 316 saw places `0x3b300000`, `0x36500000` and `0x26900000`. The kernel reports `moved N MiB up from where it is linked (K135)`, and each boot passes the memory self-test. The test's line is "a relocatable kernel (K135): at its linked place ... with place=random at ...". It needs clang and lld.

#### The virtual move (K135's steps 1-3)

Moving only the physical place hides nothing: the kernel's virtual addresses, the ones an attacker aims at, stayed the linked ones. K135's later steps move those too, on the UEFI path:

1. **The kernel is linked position-independent** (`k135-kaslr-1`): 2,080 `R_X86_64_RELATIVE` relocations, all in data, none in `.text`. The UEFI loader checks every relocation before it applies any.
2. **The kernel runs moved** (`k135-kaslr-2`): the loader picks a random 2 MiB step inside the window's gigabyte, applies the relocations for it, maps the window and moves the entry by it. The kernel takes the move off wherever it compares an address with the linked ones (backtraces, the gdb stub's `qOffsets`), and reports `running N MiB up from its linked addresses (K135)`.
3. **The move is the default** (`k135-kaslr-3`): on every UEFI boot, unless the command line says `noslide`. A hibernation's resume comes back across two different moves: the restore accepts an image whose kernel is the same text moved by whole 2 MiB steps, and jumps into it at the image's own address.

`make uefi-place64-test` checks `noslide` and the default, and `make hibernate64-uefi-test` checks a resume across two moves.

4. **The BIOS loader moves it too** (`k135-bios-1`): stage 2 applies the relocations with the UEFI loader's own `relocate.h` (one copy of that code, host-tested once), picks the step the same way, and maps the window from the move up, with nothing below it. It has no command line a person types, so no `noslide`: a debugging boot at the linked addresses goes through the UEFI menu. `make stage2-test` checks the move on the build's real kernel, and every BIOS boot test now runs a moved kernel (`smp64-test` boots it 4, 356 and 656 MiB up).

### Read more

- [316 A kernel that runs where it is put, programs at random places, and installed disks that boot by BIOS](../docs/journal/316-boot-3.md)
- [332 What the night's test64 runs found (2026-12-03)](../docs/journal/332-test-day-fixes.md) (the `place=random` fix)

---

## 13. Secure Boot and measured boot

### The idea

Two different protections against a tampered boot:

- **Secure Boot** (verified boot) refuses to run code that is not signed by a trusted key. UEFI Secure Boot checks the signature of the EFI application it starts against keys in the firmware's database. Each stage must then check the next one, or the chain of trust ends there.
- **Measured boot** does not refuse anything. It records what ran. A **TPM** (Trusted Platform Module) keeps **PCRs** (platform configuration registers). A PCR cannot be set, only **extended**: `new = hash(old || hash(data))`. After boot, a PCR's value tells exactly which sequence of things was measured into it. A remote server, or a disk encryption key sealed to the PCR, can then check it.

A **digital signature** is made with a secret key and checked with the matching public key. **Ed25519** is a modern signature scheme with 32-byte public keys and 64-byte signatures.

### An analogy

Secure Boot is a bouncer with a guest list: no name, no entry. Measured boot is a guest book that every guest signs on the way in: nobody is turned away, but afterwards everyone can see who came.

Where the analogy stops being accurate: a guest book can be torn up. A PCR cannot be reset without a reboot, and each entry depends on all the ones before it.

### How TheTaaJ does it

Entry 349 (K107) added both to the UEFI loader, in `src/boot/uefi/verify.h`. Its header comment:

`bootloader/src/boot/uefi/verify.h:1-21`
```c
/*
 * verify.h - Secure Boot's second half, and measured boot (TheTaaJ K107).
 *
 * UEFI Secure Boot checks this loader's signature before running it;
 * nothing checks the kernel the loader then runs. So the loader does:
 * each kernel file has a detached Ed25519 signature beside it (FILE.sig,
 * "TAAJSIG1" and 64 bytes, made by TheTaaJ's tools/kernel-sign.c), and
 * the loader has the public key built in (kernel-key.h, written from the
 * build's key). Monocypher checks it - RFC 8032 Ed25519, the same code
 * TheTaaJ's crypto library calls its audited one.
 *
 * The rule: with Secure Boot on, a kernel without a good signature is not
 * booted - the chain of trust would end at the loader. With it off, the
 * kernel boots anyway, and the loader says what it found.
 *
 * Measured boot: the kernel is hashed into the TPM's PCR 9 (as Linux's
 * loaders measure what they load into 8 and 9), through the firmware's
 * TCG2 protocol, which also logs the event. A machine without a TPM is
 * said to have none and boots unmeasured. The loader reads PCR 9 back
 * and prints it, so what was measured can be checked from outside.
 */
```

The signature file is `TAAJSIG1` followed by 64 bytes. The check:

`bootloader/src/boot/uefi/verify.h:88-103`
```c
/* Whether the kernel `File` (`Size` bytes, read from `Path`) has a good
 * signature beside it, by the key built in. */
static int KernelSignature(const CHAR16 *Path, const void *File, UINTN Size)
{
    CHAR16 SigPath[128];
    if (!SignaturePath(Path, SigPath, sizeof SigPath / sizeof SigPath[0])) return SIGNATURE_NONE;
    void *Sig;
    UINTN SigSize;
    if (EFI_ERROR(ReadFile(SigPath, &Sig, &SigSize))) return SIGNATURE_NONE;
    const uint8_t *Bytes = (const uint8_t *)Sig;
    int Good = SigSize == SIGNATURE_SIZE;
    for (UINTN i = 0; Good && i < 8; i++) Good = Bytes[i] == (uint8_t)SIGNATURE_MAGIC[i];
    Good = Good && crypto_ed25519_check(Bytes + 8, TaajKernelKey, (const uint8_t *)File, Size) == 0;
    BS->FreePool(Sig);
    return Good ? SIGNATURE_GOOD : SIGNATURE_BAD;
}
```

`crypto_ed25519_check` returns 0 when the signature is good for that message and key. `TaajKernelKey` is the public key, compiled into the loader from `kernel-key.h`, which the build writes.

`KernelAllowed` (lines 117-138) applies the rule and prints one of three lines: `kernel signature: good (Ed25519, key <its first 8 bytes>)`, `kernel signature: none (<path>.sig)` or `kernel signature: does not match`, followed by `: not booting it under Secure Boot` or `: booting it, as Secure Boot is off`. It returns `!Secure` for anything but a good signature, so only Secure Boot makes a bad one fatal.

In `efi_main`, a new kernel being tried (A/B) that fails the check gives way to the good one instead of stopping the machine:

`bootloader/src/boot/uefi/main.c:590-600, 628-629`
```c
    /* Its signature (K107, verify.h): with Secure Boot on, only a kernel
     * signed by the build's key boots. A new kernel being tried (A/B,
     * K132) that is not gives way to the good one, as one that did not
     * come up would - the machine still starts; a kernel chosen by name,
     * or the good one, that is not: nothing boots. */
    int Secure = SecureBootOn();
    Print(Secure ? L"  Secure Boot: on\r\n" : L"  Secure Boot: off\r\n");
    if (!KernelAllowed(KernelPath, File, FileSize, Secure)) {
        BS->FreePool(File);
        if (!(HaveAb && Default && Slot != Ab.Good))
            FAIL(L"the kernel is not signed by this loader's key", EFI_SECURITY_VIOLATION);
// ...
    /* Measured (K107, verify.h): PCR 9 says which kernel ran. */
    MeasureKernel(File, FileSize);
```

`MeasureKernel` hashes the kernel into PCR 9 through the firmware's TCG2 protocol (`HashLogExtendEvent`, event type `EV_IPL`, "TheTaaJ kernel"), reads PCR 9 back (`TPM2_PCR_Read`, SHA-256 bank) and prints `measured the kernel into the TPM: PCR 9 is <hex>`. With no TPM it prints `no TPM: the kernel is not measured`. If the TPM is there but the measurement fails, PCR 9 is extended with the text "TheTaaJ kernel not measured" instead (j102-kernel-1), so that such a start is neither a zero PCR 9 nor any kernel's: keyd seals no key to either. `EFI_VOLUME_FULL` is not such a failure: the event log is full, but the PCR was extended, so the kernel counts as measured and no text is extended on top.

**Signing** is `tools/kernel-sign.c`, also with Monocypher:

- `keygen` makes a key pair in `build/keys/` (the secret file mode 0600), once;
- `header` writes the public key as `kernel-key.h`;
- `sign` writes `FILE.sig` and checks it before writing;
- `check` makes the same test the loader makes.

The `iso64` recipe signs the kernel (`$(KERNEL_SIGN) sign $(KERNEL_KEY) ...`, section 8). The key is never put in a repository, because the repositories are public (entry 349). `KERNEL_KEY=` names another key, which is what a real installation does. `make clean` makes a new pair, and a disk installed before then has kernels the new loader will not take under Secure Boot.

AArch64's loader does the same with `\kernel\Image` and `Image.sig`. It has no A/B, so a kernel that is not allowed under Secure Boot does not boot.

### Why this way

Entry 349 has no decision table. From its text:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who checks the kernel | The loader, with a key built in | Nobody: "UEFI Secure Boot checks one thing: that the loader the firmware runs is signed... The chain of trust ended at the loader" (entry 349). |
| Signature | Detached Ed25519 (`FILE.sig`), with a `TAAJSIG1` magic | Signing inside the ELF: not discussed. The magic "lets a later format be told apart". |
| Crypto code | Monocypher, as `ports/monocypher` already carries | A new implementation: inferred; the same code TheTaaJ's crypto library calls its audited one ([16-security](16-security.md)). |
| With Secure Boot off | Boot anyway, and say what was found | Refuse: inferred; a developer's unsigned build would not boot. The rule is in `verify.h`'s header. |
| A failed try under A/B | Fall back to the good kernel | Stop: "as one that never came up would - the machine still starts". A kernel chosen by name, or the good one, that fails: nothing boots. |
| Loader build without a key | Refused by the loader's Makefile | A default: "a loader that could not check a kernel would boot any kernel under Secure Boot". |
| PCR | 9 | Inferred from `verify.h`: "as Linux's loaders measure what they load into 8 and 9". |

Before this, entry 259 had recorded what was missing: OVMF's "snakeoil" Secure Boot firmware and its test key were on MaK-WSL, but no tool to sign a PE file (`sbsign`) and no TPM emulator (`swtpm`).

### See it work

```
make secureboot64-test
```

Part of `make test64`. OVMF's Secure Boot firmware with Debian's test key enrolled, and a TPM 2.0 from `swtpm`, four boots (logs in `build/secureboot64/boot-*.log`):

1. **signed:** `Secure Boot: on`, `kernel signature: good (Ed25519, key ...)`, `measured the kernel into the TPM: PCR 9 is ...`; the test computes the expected PCR value itself and compares;
2. **unsigned loader:** the firmware refuses it: `BdsDxe: failed to load Boot0002 ... Access Denied -- rejected probably by Secure Boot`;
3. **tampered kernel:** `kernel signature: does not match: not booting it under Secure Boot`, then `the kernel is not signed by this loader's key (status 0x800000000000001a)`;
4. **off:** `Secure Boot: off`, `kernel signature: none (\kernel\kernel.elf.sig): booting it, as Secure Boot is off`.

Entry 349 ran it in 32 s. `make aarch64-secureboot-test` does the same four boots on AArch64 (AAVMF, emulated) in 31 s, logs in `build/secureboot-a64/boot-*.log`. They need `sbsign` (to sign the loader with the test key) and `swtpm` (the TPM); entry 259 recorded that neither was installed on MaK-WSL at the time, and that installing them was the user's choice. On the host, `tools/kernel-sign check build/keys/kernel.key.pub build/iso64/kernel/kernel.elf` exits 0 for a good signature.

### Read more

- [349 Secure Boot's second half and measured boot](../docs/journal/349-boot-4.md)
- [259 The BIOS loader built with clang](../docs/journal/259-boot-secure.md) (what was missing before)

---

## 14. Outside QEMU: the first boot in VMware

### The idea

An emulator is one machine; real machines differ. Each firmware has its own quirks, each hypervisor reports clocks its own way, and code that worked by luck in one place fails in another. The first boot on a second platform always finds bugs.

A **hypervisor** runs virtual machines. A program can ask the CPU whether it runs under one: CPUID leaf 1 sets bit 31 of `ECX`, and leaves from `0x40000000` up describe the hypervisor. Leaf `0x40000000` gives a 12-byte name such as `VMwareVMware`.

### An analogy

Testing only in QEMU is like rehearsing a play in one theatre. The first night in another theatre finds the door that opens the other way and the stage that is a metre shorter.

Where the analogy stops being accurate: a theatre does not lie about its size. A virtual machine can give a timer measurement that is wrong (bug 2 below), and only the hypervisor's own answer is right.

### How TheTaaJ does it

Entry 091 converted the stick image to a VMware disk and booted it as a SATA disk in an "Other 64-bit" VM with BIOS firmware. The MBR, stage 1 and stage 2 loaded the kernel through `int 13h`, and the self-tests passed. Two things were wrong:

```
framebuffer: none
...
[irq] APIC timer at 100 Hz (bus clock 14 MHz), TSC 11122 MHz
```

**Bug 1: the video mode list.** VBE function `4F00h` returns `ModeListPtr`, a **far pointer**: a real-mode segment in the high 16 bits and an offset in the low 16. Stage 2 read the list at `[es:si]` with `ES` = 0, using only the offset. In QEMU that worked by luck, because SeaBIOS copies the list into the caller's buffer in segment 0. VMware's video BIOS keeps it in its own ROM. The fix (`headers/boot/stage2/asm_includes/vesa.inc`) splits the pointer: offset into `SI`, segment into `FS`, and the list is read at `[fs:si]`. Without a framebuffer, init had chosen a serial terminal, which exists only on AArch64, so nothing read the keyboard.

**Bug 2: the clock.** The kernel measured the TSC and APIC timer against the PIT (the old programmable interval timer). Under VMware that measurement was unreliable: "No CPU runs at 11 GHz." VMware states the frequencies in CPUID leaf `0x40000010`. The kernel now decodes that leaf, in `kernel/kernel64/src/hypervisor.rs`:

`kernel/kernel64/src/hypervisor.rs:18-26, 46-60`
```rust
/// The leaf with the frequencies.
pub const TIMING_LEAF: u32 = 0x4000_0010;

/// CPUID leaf 1, ECX: running under a hypervisor.
pub const HYPERVISOR_PRESENT: u32 = 1 << 31;

/// The hypervisors known to mean "timing information" by leaf
/// 0x4000_0010.
const TIMING_VENDORS: [&[u8; 12]; 3] = [b"VMwareVMware", b"KVMKVMKVM\0\0\0", b"TCGTCGTCGTCG"];
// ...
/// Whether to ask leaf 0x4000_0010 at all: a hypervisor is there, it
/// is one that means timing by it, and it has that many leaves.
/// `leaf1_ecx` is leaf 1's ECX, `top` leaf 0x4000_0000's answer.
pub fn has_timing(leaf1_ecx: u32, top: Answer) -> bool {
    leaf1_ecx & HYPERVISOR_PRESENT != 0 && top.eax >= TIMING_LEAF && TIMING_VENDORS.contains(&&vendor(top))
}

/// (TSC Hz, APIC timer input clock Hz) from leaf 0x4000_0010's answer,
/// or None when they make no sense: a leaf of zeros (KVM without the
/// option), a TSC outside 10 MHz - 100 GHz, an APIC clock under 1 MHz
/// or not slower than the TSC.
pub fn timing(answer: Answer) -> Option<(u64, u64)> {
    let (tsc_khz, bus_khz) = (u64::from(answer.eax), u64::from(answer.ebx));
    let sane = (10_000..100_000_000).contains(&tsc_khz) && bus_khz >= 1_000 && bus_khz < tsc_khz;
    sane.then_some((tsc_khz * 1000, bus_khz * 1000))
```

- `[&[u8; 12]; 3]` is an array of three references to 12-byte arrays; `b"VMwareVMware"` is a **byte string** literal of that type.
- `TIMING_VENDORS.contains(&&vendor(top))` needs two `&`: `contains` takes a reference to an element, and each element is itself a reference.
- `(10_000..100_000_000).contains(&tsc_khz)` checks a range; `_` in numbers only helps reading.
- `sane.then_some(x)` gives `Some(x)` when `sane` is true and `None` otherwise.

The module only decodes; the CPUID instruction itself is elsewhere, so the decoding can be tested on the host with answers real hypervisors give.

The same entry also found:

- **A tick at half speed** on some boots, not explained. Entry 091 recorded it with the boots lined up, rather than guessing a fix.
- **Four CPUs** started through INIT and SIPI on something other than QEMU for the first time; interrupts between CPUs took about 60 µs, against QEMU's 200-400 µs.
- **UEFI with USB 3.2**: the same VM booted by UEFI (Secure Boot off) with VMware's xHCI controller, and a USB enumeration bug was fixed ([09-drivers-and-devices](09-drivers-and-devices.md)).
- **`poweroff`** stopped the services in order and switched the VM off.

### Why this way

From entry 091's design decisions:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The half-speed tick | Recorded, not fixed | "One more guess at a fix would be a guess." |
| Clock frequencies | Believe the hypervisor over the measurement | Measuring only: "The hypervisor's number is the one its virtual clocks run at." Measuring is for machines that do not say. |
| Which hypervisors | Only named ones (VMware, KVM, QEMU's TCG) | Any: "Hyper-V's 0x40000010 is something else, and believing it would set the clock wrong in a way no test here would show." |
| The answer | Sanity limits: TSC within 10 MHz-100 GHz, bus clock slower | Trusting it: KVM without the option returns zeros. |
| Both numbers | Measured and stated, both logged | Only one: "If the two ever disagree badly on some machine, the log shows it without a debugger." |
| An x86 terminal without graphics | Not done here | With the VESA bug fixed, a machine without a framebuffer is rare; UEFI always gives one. |

### See it work

Entry 091's testing note, on a machine with VMware Workstation:

```
make stick64
qemu-img convert -f raw -O vmdk build/stick64.img build/stick64.vmdk
```

Make a VM ("Other 64-bit", 1-2 GB of memory) with `stick64.vmdk` attached as **SATA** (TheTaaJ has no driver for VMware's SCSI controllers) and BIOS firmware. Add a serial port that writes to a file to see the log. Look for:

| Look for | Meaning |
|---|---|
| `framebuffer    1024x768, 32 bpp, ...` | the loader found the video BIOS's mode list (bug 1) |
| `[irq] APIC timer at 100 Hz (bus clock 4 MHz), TSC ... MHz: stated by the hypervisor (the PIT measured ...)` | the frequencies came from CPUID leaf `0x40000010` (bug 2) |
| `[fs] TaajFS partition: sectors 20480 to 53247` | the stick's TaajFS partition |

The decoding is tested on the host by `make kernel64-test`, which runs the kernel crate's unit tests, among them `vmware_is_believed` and `others_are_not_asked` in `hypervisor.rs`.

### Read more

- [091 First boot outside QEMU: VMware](../docs/journal/091-first-boot-in-vmware.md)

---

## Summary

- A PC's firmware is either a BIOS (16-bit real mode, one 512-byte sector loaded to `0x7C00`) or UEFI (64-bit, reads FAT, starts `\EFI\BOOT\BOOTX64.EFI`). TheTaaJ boots from both, from one image.
- Every loader fills the same `TaajBootInfo` (136 bytes, and fields appended after them that `Size` says are there) and jumps with its address in `RDI`. The C and Rust definitions check each other's layout at compile time; the kernel checks magic, version and size at run time.
- The BIOS path is `mbr.asm` (sticks and disks only), stage 1 (finds `STAGE2.BIN` in ISO 9660) and stage 2 (memory map, A20, GDT, VESA, kernel, long mode). Since entry 259 stage 2's C is built by clang.
- Stage 2 reads every boot disk through `int 13h`, dropping to real mode for each call, 16 ISO sectors at a time into a buffer at `0x60000`. With `rep movs` and a quieter screen, an emulated boot reaches the kernel in 0.34 s and the shell in 3.8-3.9 s (entry 144).
- The kernel's size limit went from 2 MiB (entry 022) to 3 MiB (048) to 1 GiB (146): segments are read straight to their places, checked against the E820 map. The linker script fails the build before the loader would refuse.
- Stage 2's C is tested on the host as 32-bit programs at its own addresses (entry 142); the tests found 8 bugs, mostly bounds checks that could wrap.
- Long mode needs page tables first. The loaders map the first 4 GiB (BIOS) or all RAM (UEFI) one-to-one, plus the kernel window `0xFFFFFFFF80000000 + x` to physical `x` for 1 GiB, with 2 MiB pages, and five-level paging when the CPU has it.
- The UEFI loader reads the kernel through the firmware, takes the final memory map, calls `ExitBootServices` (retrying on a stale key) and translates the map into TaajBoot's types.
- The image is an ISO 9660 CD with El Torito BIOS and UEFI entries, an MBR in its system area, the ESP appended as partition 2, and on a stick a TaajFS partition 3. TheTaaJ writes it with its own `mkiso` (entry 330), reproducibly.
- The kernel starts in `_start` (64 KiB stack in `.bss`, then `kernel_main`), linked at `0xFFFFFFFF80100000` and loaded at 1 MiB.
- The UEFI loaders have a boot menu (`\kernel\menu.cfg`) with editable command lines; on AArch64 the line goes to the device tree's `/chosen` `bootargs`. init reads `recovery` and `slot=`.
- `install --erase-target` writes a GPT with a 64 MiB ESP and TaajFS. The ESP holds kernels A and B and `boot.state`; a try is counted before the kernel runs, and `kernels good` marks a kernel good once init has started every service. Installed disks boot by UEFI and, since entry 316, by BIOS.
- The UEFI loader can put the kernel at another 2 MiB step in the first GiB, at random with `place=random`; the kernel learns the offset from the boot info.
- With Secure Boot on, the loader boots only a kernel with a good Ed25519 signature, and measures the kernel into TPM PCR 9 either way (entry 349).
- The first boot outside QEMU, in VMware, found a far-pointer bug in the VESA code and an unreliable PIT measurement, fixed by reading clock frequencies from CPUID leaf `0x40000010`.

## Glossary

- **A20 line**: the 21st address line; off at power-on on a PC for 8086 compatibility, and switched on by the loader.
- **A/B kernels**: two kernels on the ESP; a new one is tried once and the loader goes back to the good one if it is not marked good.
- **ACPI RSDP**: the Root System Description Pointer, the entry point to the firmware's ACPI tables.
- **BIOS**: the original PC firmware; starts the OS in 16-bit real mode and offers services through software interrupts.
- **Boot catalog**: El Torito's list of boot entries on a CD.
- **Boot services**: UEFI functions available until `ExitBootServices`.
- **`boot.state`**: TheTaaJ's 32-byte A/B state file on the ESP, such as `good=a try=b left=1`.
- **Bounce buffer**: a buffer in reachable memory that data passes through on its way somewhere the device cannot reach.
- **Command line**: a short text the loader gives the kernel, with options such as `recovery`, `slot=a` or `place=random`.
- **DAP**: disk address packet; the structure that describes a read or write for `int 13h` functions `42h` and `43h`.
- **Device tree**: a data structure describing the hardware, given to AArch64 kernels instead of a boot info.
- **E820**: the BIOS call (`int 15h`, `EAX = 0xE820`) that lists memory regions and their types.
- **El Torito**: the standard for booting from a CD.
- **ELF**: the Executable and Linkable Format, the file format of TheTaaJ's kernel and programs.
- **ESP (EFI system partition)**: a FAT partition the UEFI firmware reads by itself; it holds the loader and, on TheTaaJ, the kernels.
- **`ExitBootServices`**: the UEFI call that ends the firmware's boot services and hands the machine to the loader.
- **Far pointer**: a real-mode address given as a segment and an offset in one 32-bit value.
- **Firmware**: the code in the motherboard's flash chip that starts the machine.
- **GDT**: Global Descriptor Table; the table of segments the CPU uses in protected and long mode.
- **GOP**: Graphics Output Protocol; UEFI's way to find and set the screen.
- **GPT**: GUID Partition Table; the modern disk partition format.
- **Higher half**: the top of the virtual address space, where the kernel is linked (`0xFFFFFFFF80000000` and up).
- **Hybrid image**: one file that is both a bootable CD image and a bootable disk image.
- **Hypervisor**: software that runs virtual machines, such as VMware or KVM.
- **Identity map**: page tables that map each virtual address to the same physical address.
- **`int 13h`**: the BIOS disk service; function `42h` reads and `43h` writes by sector number.
- **ISO 9660**: the CD file system; 2048-byte sectors, descriptors from sector 16.
- **Kernel window**: the mapping `0xFFFFFFFF80000000 + x` to physical `x`, for the first 1 GiB, that both loaders set up.
- **LA57**: five-level paging, for 57-bit virtual addresses.
- **Linker script**: a file telling the linker where each section of a program goes.
- **Long mode**: the x86_64 CPU's 64-bit mode; needs paging on.
- **Map key**: the UEFI number that changes when memory is allocated or freed; `ExitBootServices` needs the current one.
- **MBR**: master boot record; the first sector of a disk, with boot code and a four-entry partition table.
- **Measured boot**: recording a hash of each thing that ran in a TPM's PCRs.
- **mkiso**: TheTaaJ's own ISO 9660 writer, `tools/mkiso`.
- **OVMF / AAVMF**: UEFI firmware for QEMU's PC and AArch64 machines.
- **Paging**: the CPU's translation of virtual addresses to physical ones through page tables.
- **PCR**: a TPM's platform configuration register; can only be extended, not set.
- **PE**: the Windows executable format, which EFI applications use.
- **Protected mode**: the x86's 32-bit mode.
- **Real mode**: the x86's 16-bit mode at power-on; `segment * 16 + offset`, 1 MiB reachable.
- **Relocatable kernel**: a kernel that can run at more than one physical place.
- **SeaBIOS**: the BIOS QEMU uses.
- **Secure Boot**: firmware that runs only code signed by a trusted key.
- **Segment (ELF)**: a part of an ELF file loaded to one address range.
- **Stage 1 / stage 2**: the BIOS loader's small first program and its larger second one.
- **System area**: the first 32 KiB of an ISO 9660 image, unused by the file system; holds the MBR of a hybrid image.
- **TaajBootInfo**: the one structure every TheTaaJ loader hands the kernel.
- **TPM**: Trusted Platform Module; a chip, or emulated device, that keeps PCRs and keys.
- **Triple fault**: a fault while handling a fault while handling a fault; the CPU resets.
- **UEFI**: the modern firmware interface; starts EFI applications in 64-bit mode.
- **VBE / VESA**: the VESA BIOS Extensions, the BIOS's graphics-mode service.
