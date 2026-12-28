//! stepee: the program `stepcheck` debugs (TheTaaJ K262, the kernel's
//! single-step and hardware slots). Its own `_start`, in assembly, so
//! that every instruction is known: a system call, a touch of a stack
//! page not yet there (a page fault the kernel fills), a store to a
//! watched word, an instruction to put a hardware breakpoint on, a
//! signal sent to itself and caught, and the exit (0).
//!
//! At `_start + 8` is a table, a word each, of where those are, each as
//! its distance from the word itself (a position-independent program's
//! addresses are not known until it is loaded): `stepcheck` reads it.
//!   0 code        the first instruction after the jump over the table
//!   1 syscall     a `yield`'s `syscall` / `svc`     2 after it
//!   3 fault       a store 64 KiB below the stack    4 after it
//!   5 watch       a store to `watched`              6 after it
//!   7 watched     the word (data)
//!   8 break       an instruction to break at        9 after it
//!  10 signal      the `signal_send(SELF, SIGUSR1)`'s system call
//!  11 handler     the signal's handler: straight back (signal_return)
//!  12 exit        the exit, with 0
//!  13 movss       x86: `mov ss` from `ss_word`, then a yield's
//!                 `syscall`; AArch64: a load of it, then the `svc`
//!  14 after it    (after the system call)
//!  15 ss_word     the word (data): a read watch on it is held back by
//!                 x86 past the `syscall` (CVE-2018-8897)
//!
//! Run by itself it just does all that and exits with 0. On RISC-V,
//! where the kernel cannot step a program or set its slots, it only
//! exits with 0 - and so on the 32-bit CPUs (K175: i686 and ARMv7, whose
//! user builds take every program; with no `_start` of its own there,
//! the link warned that it had none and made a program with no entry).

#![no_std]
#![no_main]

// The library is linked for its panic handler and the rest a program
// needs; its `_start` (taaj::program!) is not used.
use taaj as _;

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    r#"
    .section .text._start, "ax"
    .balign 16
    .global _start
_start:
    jmp     1f
    .balign 8
    .quad   2f - .
    .quad   10f - .
    .quad   11f - .
    .quad   12f - .
    .quad   13f - .
    .quad   14f - .
    .quad   15f - .
    .quad   stepee_watched - .
    .quad   16f - .
    .quad   17f - .
    .quad   18f - .
    .quad   19f - .
    .quad   20f - .
    .quad   21f - .
    .quad   22f - .
    .quad   stepee_ss - .
1:
2:  nop
    // The stack segment, for `mov ss` at 21 (stored now, before any
    // watch is set on it).
    mov     ax, ss
    mov     word ptr [rip + stepee_ss], ax
    // signal_setup(handler, caught = SIGUSR1, ignored = 0, on_stack = 0)
    lea     rdi, [rip + 19f]
    mov     esi, 1 << 10
    xor     edx, edx
    xor     r10d, r10d
    mov     eax, 35
    syscall
    nop
    mov     eax, 2                  // yield
10: syscall
11: nop
    lea     rbx, [rip + stepee_watched]
12: mov     byte ptr [rsp - 0x10000], 1
13: nop
14: mov     qword ptr [rbx], 7
15: nop
16: nop
17: nop
    mov     eax, 2                  // yield
21: mov     ss, word ptr [rip + stepee_ss]
    syscall
22: nop
    mov     rdi, -1                 // signal::SELF
    mov     esi, 10                 // SIGUSR1
    mov     eax, 36                 // signal_send
18: syscall
    nop
20: xor     edi, edi
    xor     eax, eax                // exit(0)
    syscall
    ud2
19: mov     rdi, rsi                // handler(signal, context)
    mov     eax, 37                 // signal_return(context)
    syscall
    ud2

    .section .data.stepee, "aw"
    .balign 8
    .global stepee_watched
stepee_watched:
    .quad   0
    .global stepee_ss
stepee_ss:
    .quad   0
"#
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    r#"
    .section .text._start, "ax"
    .balign 16
    .global _start
_start:
    b       1f
    .balign 8
    .quad   2f - .
    .quad   10f - .
    .quad   11f - .
    .quad   12f - .
    .quad   13f - .
    .quad   14f - .
    .quad   15f - .
    .quad   stepee_watched - .
    .quad   16f - .
    .quad   17f - .
    .quad   18f - .
    .quad   19f - .
    .quad   20f - .
    .quad   21f - .
    .quad   22f - .
    .quad   stepee_ss - .
1:
2:  nop
    // signal_setup(handler, caught = SIGUSR1, ignored = 0, on_stack = 0)
    adr     x0, 19f
    mov     x1, #(1 << 10)
    mov     x2, #0
    mov     x3, #0
    mov     x8, #35
    svc     #0
    nop
    mov     x8, #2                  // yield
10: svc     #0
11: nop
    sub     x9, sp, #16, lsl #12    // 64 KiB below the stack pointer
    mov     w10, #1
    adrp    x11, stepee_watched
    add     x11, x11, :lo12:stepee_watched
    mov     x12, #7
12: strb    w10, [x9]
13: nop
14: str     x12, [x11]
15: nop
16: nop
17: nop
    adrp    x13, stepee_ss
    add     x13, x13, :lo12:stepee_ss
    mov     x8, #2                  // yield
21: ldrh    w14, [x13]
    svc     #0
22: nop
    mov     x0, #-1                 // signal::SELF
    mov     x1, #10                 // SIGUSR1
    mov     x8, #36                 // signal_send
18: svc     #0
    nop
20: mov     x0, #0
    mov     x8, #0                  // exit(0)
    svc     #0
    udf     #0
19: mov     x0, x1                  // handler(signal, context)
    mov     x8, #37                 // signal_return(context)
    svc     #0
    udf     #0

    .section .data.stepee, "aw"
    .balign 8
    .global stepee_watched
stepee_watched:
    .quad   0
    .global stepee_ss
stepee_ss:
    .quad   0
"#
);

// i686 (K175): exit(0) - the call's number (EXIT, 0) in eax, its six
// arguments a block of zeros on the stack whose address is in ebx
// (user's syscall6 says the convention).
#[cfg(target_arch = "x86")]
core::arch::global_asm!(
    r#"
    .section .text._start, "ax"
    .balign 16
    .global _start
_start:
    xor     eax, eax
    .rept   12
    push    eax
    .endr
    mov     ebx, esp
    int     0x80
    ud2
"#
);

// ARMv7 (K175): exit(0) - the number (EXIT, 0) in r7, r0 the address of
// the six arguments, a block of zeros on the stack.
#[cfg(target_arch = "arm")]
core::arch::global_asm!(
    r#"
    .section .text._start, "ax"
    .balign 16
    .global _start
_start:
    mov     r0, #0
    mov     r1, #0
    mov     r2, #0
    mov     r3, #0
    push    {{r0-r3}}
    push    {{r0-r3}}
    push    {{r0-r3}}
    mov     r0, sp
    mov     r7, #0
    svc     #0
    udf     #0
"#
);

#[cfg(target_arch = "riscv64")]
core::arch::global_asm!(
    r#"
    .section .text._start, "ax"
    .balign 16
    .global _start
_start:
    li      a0, 0
    li      a7, 0                   // exit(0)
    ecall
    unimp
"#
);
