/* user.ld - where a TheTaaJ user program lives in its address space.
 *
 * At 4 MiB, far above the unmapped null region - or, built
 * position-independent (the Rust programs since K25, the C programs
 * since aslr-c-1; C++ and LLVM not yet), wherever the kernel puts it, at
 * random; 4 MiB is then only where it is with "aslr=off". Each kind of content in
 * its own page-aligned segment, so the kernel can map code read+execute,
 * constants read-only and data read+write - never writable and
 * executable at once (the kernel's loader refuses that outright). */

ENTRY(_start)

PHDRS
{
    text   PT_LOAD FLAGS(5);    /* R-X */
    rodata PT_LOAD FLAGS(4);    /* R-- */
    data   PT_LOAD FLAGS(6);    /* RW- */
    /* The thread-local template: .tdata's initial bytes and .tbss's
     * size, inside the data segment. libc's start makes each thread's
     * copy from it (libc/src/threads.rs). */
    tls    PT_TLS;
    /* A position-independent program's .dynamic: where the kernel's
     * loader finds its relocations (kernel64/src/elf.rs). Empty in a
     * program built for a fixed address. */
    dynamic PT_DYNAMIC;
    /* The ABI it was built for (libc/src/imaged.rs, ABI_NOTE): float
     * values in general or floating-point registers. ELF has no field
     * for it; imaged reads this before linking a program with
     * libraries, and refuses the other kind (K216). */
    note   PT_NOTE;
}

/* Between the segments: a new 4 KiB page - or, when the link defines
 * TAAJ_SEGMENT_SPACING (AArch64's, as 64 KiB: K205), the address moves
 * on to the next multiple of it, keeping its place inside a 4 KiB page,
 * so the file needs no padding. Then no two segments share a page of
 * any size up to 64 KiB, and a kernel with 16 or 64 KiB pages can give
 * each its own permissions; the loader copies segments in, so their
 * file offsets need only agree with their addresses within 4 KiB
 * (-z max-page-size=4096). */

SECTIONS
{
    . = 0x400000;
    .text : { *(.text .text.*) } :text

    . = DEFINED(TAAJ_SEGMENT_SPACING) ? ALIGN(TAAJ_SEGMENT_SPACING) + (. & 0xFFF) : ALIGN(4K);
    .rodata : { *(.rodata .rodata.*) } :rodata

    /* The constructors and destructors (libc/c/atexit.c calls them):
     * arrays of pointers to functions, which nothing writes once the
     * program is linked - so with the constants. KEEP, because nothing
     * refers to them by name, and --gc-sections would throw them out. */
    .init_array : {
        __init_array_start = .;
        KEEP(*(SORT_BY_INIT_PRIORITY(.init_array.*)))
        KEEP(*(.init_array))
        __init_array_end = .;
    } :rodata
    .fini_array : {
        __fini_array_start = .;
        KEEP(*(SORT_BY_INIT_PRIORITY(.fini_array.*)))
        KEEP(*(.fini_array))
        __fini_array_end = .;
    } :rodata

    /* A position-independent program's relocations, and the symbol
     * tables the linker puts beside them. The kernel reads them as it
     * loads; the program never does. */
    .dynsym : { *(.dynsym) } :rodata
    .gnu.hash : { *(.gnu.hash) } :rodata
    .hash : { *(.hash) } :rodata
    .dynstr : { *(.dynstr) } :rodata
    .rela.dyn : { *(.rela.dyn) *(.rela.*) } :rodata
    /* KEEP: nothing refers to it, and --gc-sections would throw it out;
     * before /DISCARD/, which throws out every other note. */
    .note.taaj : { KEEP(*(.note.taaj.abi)) } :rodata :note

    . = DEFINED(TAAJ_SEGMENT_SPACING) ? ALIGN(TAAJ_SEGMENT_SPACING) + (. & 0xFFF) : ALIGN(4K);
    .tdata : { *(.tdata .tdata.*) } :data :tls
    .tbss : { *(.tbss .tbss.*) *(.tcommon) } :data :tls
    .data : { *(.data .data.*) *(.got .got.*) } :data
    .dynamic : { *(.dynamic) } :data :dynamic
    .bss : { *(.bss .bss.*) *(COMMON) } :data

    /DISCARD/ : { *(.eh_frame .eh_frame_hdr) *(.comment) *(.note .note.*) }
}
