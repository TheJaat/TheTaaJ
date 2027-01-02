/* musl.h - what musl's own internal headers give the files in this
 * directory (UPSTREAM lists them), and nothing else: `hidden`,
 * `weak_alias`, and the lock random.c takes (LOCK, UNLOCK). */
#ifndef _TAAJ_MUSL_H
#define _TAAJ_MUSL_H

#define hidden __attribute__((__visibility__("hidden")))
#define weak_alias(old, new) extern __typeof(old) new __attribute__((__weak__, __alias__(#old)))

/* A lock of one int, spun on: random() holds it for a few instructions.
 * musl's is the same word with a futex behind it; nothing here holds
 * one long enough for a sleep to pay. */
#define LOCK(x)                                                        \
    do {                                                               \
        while (__atomic_exchange_n((x), 1, __ATOMIC_ACQUIRE))          \
            _taaj_spin_hint();                         \
    } while (0)
#define UNLOCK(x) __atomic_store_n((x), 0, __ATOMIC_RELEASE)
#if defined(__x86_64__) || defined(__i386__)
#define _taaj_spin_hint() __builtin_ia32_pause()
#elif defined(__riscv)
/* Zihintpause's `pause`, written as its word: rv64gc's assembler does
 * not know the name, and on a core without the extension the word is a
 * `fence` that orders nothing - a no-op, as the hint is meant to be. */
#define _taaj_spin_hint() __asm__ volatile(".4byte 0x0100000f")
#elif defined(__loongarch64)
/* LoongArch64 (K170): no spin hint in the base ISA; Linux's cpu_relax
 * there is a compiler barrier alone (its `ibar 0` is for code written,
 * not for waiting). */
#define _taaj_spin_hint() __asm__ volatile("" ::: "memory")
#elif defined(__s390x__) || defined(__mips64) || defined(__sparc__)
/* s390x (K172) has no spin hint; Linux's cpu_relax there is a compiler
 * barrier alone - and on MIPS64 and SPARC64 (K173): MIPS's `yield` is
 * the MT extension's, a reserved instruction on the cores here. */
#define _taaj_spin_hint() __asm__ volatile("" ::: "memory")
#elif defined(__powerpc64__)
/* PowerPC64 (K171, k171-2): Linux's cpu_relax - this thread's priority
 * low, then back to medium. */
#define _taaj_spin_hint() __asm__ volatile("or 1,1,1\n\tor 2,2,2" ::: "memory")
#else
#define _taaj_spin_hint() __asm__ volatile("yield")
#endif

#endif
