/* setjmp.h - setjmp(buffer) marks a place and returns 0; a later
 * longjmp(buffer, value) from any function called since then jumps
 * back there, so that setjmp returns again, with value (1 if value is
 * 0). How C programs get out of deep calls at once - on an error, say.
 * Local variables of the function that called setjmp, changed after
 * it, should be volatile if they are to be read after the jump.
 * (libc/c/setjmp.c) */
#ifndef _SETJMP_H
#define _SETJMP_H

#ifdef __cplusplus
extern "C" {
#endif

/* C11's _Noreturn is C++'s [[noreturn]]. */
#if defined(__cplusplus) && !defined(_Noreturn)
#define _Noreturn [[noreturn]]
#endif

/* What is kept: the registers a call must preserve, and where to go
 * back to - 8 of them on x86_64; 22 on AArch64, which preserves more;
 * 26 on RISC-V 64: s0-s11, ra, sp and fs0-fs11; 6 on i686 (K175):
 * ebx, esi, edi, ebp, esp and the return address. K166's CPUs
 * (setjmp.c says which registers): RISC-V 32 the same as RISC-V 64 in
 * 152 bytes, as long long so that its doubles are aligned; LoongArch64
 * 21; PowerPC64 64 (with the vector registers); s390x 18; MIPS64 20;
 * SPARC64 3 (the rest is in its register windows, on the stack);
 * ARMv7-A 26. */
#if defined(__aarch64__)
typedef long jmp_buf[22];
#elif defined(__riscv) && __riscv_xlen == 32
typedef long long jmp_buf[19];
#elif defined(__riscv)
typedef long jmp_buf[26];
#elif defined(__i386__)
typedef long jmp_buf[6];
#elif defined(__loongarch64)
typedef long jmp_buf[21];
#elif defined(__powerpc64__)
typedef long jmp_buf[64];
#elif defined(__s390x__)
typedef long jmp_buf[18];
#elif defined(__mips64)
typedef long jmp_buf[20];
#elif defined(__sparc__) && defined(__arch64__)
typedef long jmp_buf[3];
#elif defined(__arm__)
typedef long jmp_buf[26];
#elif defined(__x86_64__)
typedef long jmp_buf[8];
#else
#error "setjmp.h: no jmp_buf for this CPU (docs/port-contract.md, section 4)"
#endif

int setjmp(jmp_buf buffer);
_Noreturn void longjmp(jmp_buf buffer, int value);

/* sigsetjmp(buffer, save) is setjmp that, if save is not 0, also keeps
 * the blocked signals; siglongjmp(buffer, value) puts them back before
 * it jumps. The way out of a signal handler: the handler's signal is
 * blocked while it runs, and a jump out of it with plain longjmp leaves
 * it blocked. A macro, because setjmp must be called by the function
 * that is to be returned to, not by one in between. */
typedef struct {
    jmp_buf jump;
    int saved;
#if __SIZEOF_LONG__ == 4
    unsigned long long mask; /* a sigset_t (signal.h) */
#else
    unsigned long mask; /* a sigset_t (signal.h) */
#endif
} sigjmp_buf[1];

#if __SIZEOF_LONG__ == 4
void __taaj_sigjmp_save(unsigned long long *mask);
#else
void __taaj_sigjmp_save(unsigned long *mask);
#endif
#define sigsetjmp(buffer, save) \
    ((buffer)->saved = (save) != 0, (save) ? __taaj_sigjmp_save(&(buffer)->mask) : (void)0, setjmp((buffer)->jump))
_Noreturn void siglongjmp(sigjmp_buf buffer, int value);

#ifdef __cplusplus
}
#endif

#endif
