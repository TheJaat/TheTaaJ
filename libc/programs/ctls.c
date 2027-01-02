/* ctls.c - checks the C library's thread-local storage (threads.rs):
 * each thread's copy of the program's _Thread_local variables, laid
 * out as the CPU's ELF ABI says, and errno its own.
 *
 * Written for RISC-V 64's first programs (K169, user-riscv64-1), where
 * the layout is new - variant I with no gap, the TCB below tp - but
 * the same on every CPU. It needs no terminal: the exit code says what
 * failed, one bit per check, and 0 is all well; the kernel's boot
 * check reads it.
 *
 *   1   the main thread's initial values (.tdata) are wrong
 *   2   its zeros (.tbss) are not zero
 *   4   the 64-byte-aligned variable is not on 64 bytes
 *   8   a new thread does not start with the initial values
 *  16   a new thread's copy is at the main thread's address
 *  32   a thread's writes reached the other thread's copy
 *  64   errno is shared between threads
 * 128   pthread_create or pthread_join failed
 * 256   built with CTLS_OFFSET, but the template is not that far off its
 *       alignment - the case below was not tested
 * 512   RISC-V (k175-rv32-2) and LoongArch64 (K170): the thread
 *       pointer, read from tp, is not where the C library put this
 *       thread's block (variant I: the block at tp plus the template's
 *       offset from its alignment), or a new thread has the main
 *       thread's tp
 *
 * The template's offset: a thread-local block is placed by the
 * template's address modulo its alignment, which the linker counted
 * with (on AArch64 and RISC-V; threads.rs, area_layout). A template on
 * its alignment, as the linker leaves it unless told otherwise, does
 * not tell a right placement from one that ignores the offset. So the
 * Makefile's RISC-V build links ctls with its .tdata put CTLS_OFFSET
 * (32) bytes past a multiple of 64, and compiles it with
 * -DCTLS_OFFSET=32: this checks the template really is there, and the
 * 64-byte-aligned variable then lands on 64 bytes only if the block
 * was placed by that rule.
 */

#include <elf.h>
#include <errno.h>
#include <link.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>

static _Thread_local int counter = 7;
static _Thread_local char zeros[100];
/* volatile: never written, it was a constant to the compiler (clang 21 at
 * -O2 folded it away), so the template had no 64-byte-aligned variable,
 * its alignment was 4, and the offset check (256) failed. */
static _Thread_local _Alignas(64) volatile long aligned = 0x1234;

static int fresh(void)
{
    int failed = 0;
    if (counter != 7 || aligned != 0x1234)
        failed |= 1;
    for (unsigned i = 0; i < sizeof zeros; i++)
        if (zeros[i] != 0)
            failed |= 2;
    if ((uintptr_t)&aligned % 64 != 0)
        failed |= 4;
    return failed;
}

static void *main_counter;

#if defined(__riscv) || defined(__loongarch64)
/* Where the C library put this thread's block (dl_iterate_phdr's
 * dlpi_tls_data, from the thread's own record, not from tp), and the
 * template's offset from its alignment. */
struct tls_view {
    uintptr_t data;
    uintptr_t offset;
    int found;
};
static void *main_tp;

static int tls_header(struct dl_phdr_info *info, size_t size, void *data)
{
    (void)size;
    struct tls_view *view = data;
    for (int i = 0; i < info->dlpi_phnum; i++)
        if (info->dlpi_phdr[i].p_type == PT_TLS && info->dlpi_phdr[i].p_align) {
            view->offset = (uintptr_t)(info->dlpi_phdr[i].p_vaddr % info->dlpi_phdr[i].p_align);
            view->data = (uintptr_t)info->dlpi_tls_data;
            view->found = 1;
        }
    return 1;
}

static void *thread_pointer(void)
{
    void *tp;
#if defined(__loongarch64)
    __asm__ volatile("move %0, $tp" : "=r"(tp));
#else
    __asm__ volatile("mv %0, tp" : "=r"(tp));
#endif
    return tp;
}

/* Variant I with no gap (the RISC-V psABI, and LoongArch's the same;
 * lld counts the template's offset in): the block starts at tp plus the template's offset from
 * its alignment. The thread-locals' addresses are tp plus constants the
 * linker chose, so they alone cannot tell a wrong tp; the library's own
 * record of the block can. */
static int tp_holds(void)
{
    struct tls_view view = { 0, 0, 0 };
    dl_iterate_phdr(tls_header, &view);
    uintptr_t tp = (uintptr_t)thread_pointer();
    return tp != 0 && view.found && view.data != 0 && view.data == tp + view.offset;
}
#endif

#ifdef CTLS_OFFSET
/* The PT_TLS header's address modulo its alignment, or -1. */
static int template_offset(struct dl_phdr_info *info, size_t size, void *data)
{
    (void)size;
    for (int i = 0; i < info->dlpi_phnum; i++)
        if (info->dlpi_phdr[i].p_type == PT_TLS && info->dlpi_phdr[i].p_align)
            *(long *)data = (long)(info->dlpi_phdr[i].p_vaddr % info->dlpi_phdr[i].p_align);
    return 1;
}
#endif

static void *other(void *unused)
{
    (void)unused;
    int failed = fresh() ? 8 : 0;
    if ((void *)&counter == main_counter)
        failed |= 16;
#if defined(__riscv) || defined(__loongarch64)
    if (!tp_holds() || thread_pointer() == main_tp)
        failed |= 512;
#endif
    counter = 200;
    zeros[0] = 1;
    errno = EINVAL;
    return (void *)(intptr_t)failed;
}

int main(void)
{
    int failed = fresh();
#ifdef CTLS_OFFSET
    long offset = -1;
    dl_iterate_phdr(template_offset, &offset);
    if (offset != CTLS_OFFSET)
        failed |= 256;
#endif
#if defined(__riscv) || defined(__loongarch64)
    main_tp = thread_pointer();
    if (!tp_holds())
        failed |= 512;
#endif
    main_counter = &counter;
    counter = 100;
    errno = 0;
    pthread_t thread;
    void *result = (void *)(intptr_t)128;
    if (pthread_create(&thread, NULL, other, NULL) != 0 || pthread_join(thread, &result) != 0)
        return failed | 128;
    failed |= (int)(intptr_t)result;
    if (counter != 100 || zeros[0] != 0)
        failed |= 32;
    if (errno != 0)
        failed |= 64;
    printf("[ctls] %s (%d)\n", failed ? "FAILED" : "each thread its own thread-locals and errno", failed);
    return failed;
}
