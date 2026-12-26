/* cxx.ld - user.ld for a C++ program: the same, and the tables that
 * tell how to unwind each function's stack frame, which user.ld throws
 * away. A C++ program needs them: a `throw` walks back up the stack
 * from function to function to the `catch`, and the compiler's tables
 * (.eh_frame) say, for every address, where that function keeps its
 * return address and the registers it saved. libunwind finds them
 * between the symbols defined here (_LIBUNWIND_IS_BAREMETAL, in
 * tools/build-cxx.sh) - and finds the right entry quickly through
 * .eh_frame_hdr, a sorted index the linker builds (--eh-frame-hdr).
 * Without the index (linked without the flag, it is empty) a throw
 * still works: libunwind then reads .eh_frame from the start for every
 * frame, which is slower.
 *
 * user.ld: where a TheTaaJ user program lives in its address space.
 *
 * At 4 MiB, far above the unmapped null region. Each kind of content in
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
    /* No contents: its size is the stack the program wants, which the
     * kernel reads (64 KiB if it is 0). lld leaves it 0 when PHDRS is
     * written out like this, even with -z stack-size; a big program's
     * build writes the size in afterwards (tools/build-llvm.py). */
    stack  PT_GNU_STACK FLAGS(6);
    /* The ABI it was built for (libc/src/imaged.rs, ABI_NOTE): float
     * values in general or floating-point registers. ELF has no field
     * for it; imaged reads this before linking a program with
     * libraries, and refuses the other kind (K216). Last, so that no
     * header before it moves. */
    note   PT_NOTE;
}

/* Between the segments: a new 4 KiB page - or, when the link defines
 * TAAJ_SEGMENT_SPACING (AArch64's, RISC-V's and LoongArch's, as 64 KiB:
 * K205), the address moves on to the next multiple of it, keeping its
 * place inside a 64 KiB stretch, so the file needs no padding. Then no
 * two segments share a page of any size up to 64 KiB, and a kernel with
 * 16 or 64 KiB pages can give each its own permissions.
 *
 * Every address is the same distance into a 64 KiB stretch as its byte's
 * offset into the file (k161-pagesize-2): the code starts just past the
 * headers (SIZEOF_HEADERS), not on 0x400000 itself, and each later
 * segment keeps its place inside 64 KiB, not 4 KiB. With -z
 * max-page-size=4096 lld then puts each segment straight after the last
 * in the file. That is what lets a kernel with 16 or 64 KiB pages map
 * the sealed file's own pages as the program's code and constants
 * (J29, K87): a file page is used only where the address and the offset
 * agree within the machine's page. Kept to 4 KiB (as until
 * k161-pagesize-2) they agreed only there, and at 16 and 64 KiB every
 * program's code was copied at each start. */

SECTIONS
{
    . = DEFINED(TAAJ_SEGMENT_SPACING) ? 0x400000 + SIZEOF_HEADERS : 0x400000;
    .text : { *(.text .text.*) } :text

    . = DEFINED(TAAJ_SEGMENT_SPACING) ? ALIGN(TAAJ_SEGMENT_SPACING) + (. & (TAAJ_SEGMENT_SPACING - 1)) : ALIGN(4K);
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

    /* The unwinding tables: read-only, with the constants too. */
    .eh_frame_hdr : {
        __eh_frame_hdr_start = .;
        *(.eh_frame_hdr)
        __eh_frame_hdr_end = .;
    } :rodata
    .eh_frame : {
        __eh_frame_start = .;
        KEEP(*(.eh_frame))
        __eh_frame_end = .;
    } :rodata
    /* KEEP: nothing refers to it; before /DISCARD/, which throws out
     * every other note. */
    .note.taaj : { KEEP(*(.note.taaj.abi)) } :rodata :note

    . = DEFINED(TAAJ_SEGMENT_SPACING) ? ALIGN(TAAJ_SEGMENT_SPACING) + (. & (TAAJ_SEGMENT_SPACING - 1)) : ALIGN(4K);
    .tdata : { *(.tdata .tdata.*) } :data :tls
    .tbss : { *(.tbss .tbss.*) *(.tcommon) } :data :tls
    .data : { *(.data .data.*) *(.got .got.*) } :data
    .bss : { *(.bss .bss.*) *(COMMON) } :data

    /DISCARD/ : { *(.comment) *(.note .note.*) }
}
