/* setjmp.c - setjmp and longjmp: a jump from deep inside nested calls
 * straight back to a place an outer function marked.
 *
 * setjmp(buffer) keeps what a function call must preserve - the
 * registers the calling convention calls "callee-saved", the stack
 * pointer, and where setjmp was called from - and returns 0. Later,
 * longjmp(buffer, value) puts all of that back and jumps to that
 * return address, so it is as if setjmp had returned a second time,
 * now with `value` (1 if `value` is 0: setjmp's 0 means "the first
 * time"). Everything the calls in between had on the stack is simply
 * abandoned. A compiler uses this for error recovery: TCC calls
 * longjmp when it finds an error, to get back to its top level.
 *
 * The other registers need no keeping: at a call, the caller has
 * already given them up. It cannot be written in C - C has no way to
 * name the stack pointer - so it is assembly, one version for each
 * machine. */

#if defined(__x86_64__)

/* jmp_buf: rbx, rbp, r12, r13, r14, r15, the stack pointer as it will
 * be after setjmp returns, and the return address.
 *
 * In AT&T syntax - source first, then destination; registers with %,
 * constants with $, and 8(%rdi) for [rdi + 8] - because it is the one
 * both clang and TCC's own assembler read. */
__asm__(
    ".text\n"
    ".global setjmp\n"
    ".type setjmp, @function\n"
    "setjmp:\n"
    "    movq %rbx, (%rdi)\n"
    "    movq %rbp, 8(%rdi)\n"
    "    movq %r12, 16(%rdi)\n"
    "    movq %r13, 24(%rdi)\n"
    "    movq %r14, 32(%rdi)\n"
    "    movq %r15, 40(%rdi)\n"
    "    leaq 8(%rsp), %rdx\n" /* the return address is popped by ret */
    "    movq %rdx, 48(%rdi)\n"
    "    movq (%rsp), %rdx\n"
    "    movq %rdx, 56(%rdi)\n"
    "    xorl %eax, %eax\n"
    "    ret\n"
    ".global longjmp\n"
    ".type longjmp, @function\n"
    "longjmp:\n"
    "    movl %esi, %eax\n"
    "    testl %eax, %eax\n"
    "    jnz 1f\n"
    "    incl %eax\n" /* longjmp(b, 0) makes setjmp return 1 */
    "1:  movq (%rdi), %rbx\n"
    "    movq 8(%rdi), %rbp\n"
    "    movq 16(%rdi), %r12\n"
    "    movq 24(%rdi), %r13\n"
    "    movq 32(%rdi), %r14\n"
    "    movq 40(%rdi), %r15\n"
    "    movq 48(%rdi), %rsp\n"
    "    jmp *56(%rdi)\n");

#elif defined(__aarch64__)

/* jmp_buf: x19 to x28, the frame pointer x29, the link register x30
 * (where setjmp returns to), the stack pointer, and d8 to d15 - the low
 * halves of v8 to v15, which this convention also counts as
 * callee-saved. */
__asm__(
    ".text\n"
    ".global setjmp\n"
    ".type setjmp, %function\n"
    "setjmp:\n"
    "    stp x19, x20, [x0]\n"
    "    stp x21, x22, [x0, #16]\n"
    "    stp x23, x24, [x0, #32]\n"
    "    stp x25, x26, [x0, #48]\n"
    "    stp x27, x28, [x0, #64]\n"
    "    stp x29, x30, [x0, #80]\n"
    "    mov x2, sp\n"
    "    str x2, [x0, #96]\n"
    "    stp d8, d9, [x0, #104]\n"
    "    stp d10, d11, [x0, #120]\n"
    "    stp d12, d13, [x0, #136]\n"
    "    stp d14, d15, [x0, #152]\n"
    "    mov w0, #0\n"
    "    ret\n"
    ".global longjmp\n"
    ".type longjmp, %function\n"
    "longjmp:\n"
    "    ldp x19, x20, [x0]\n"
    "    ldp x21, x22, [x0, #16]\n"
    "    ldp x23, x24, [x0, #32]\n"
    "    ldp x25, x26, [x0, #48]\n"
    "    ldp x27, x28, [x0, #64]\n"
    "    ldp x29, x30, [x0, #80]\n"
    "    ldr x2, [x0, #96]\n"
    "    mov sp, x2\n"
    "    ldp d8, d9, [x0, #104]\n"
    "    ldp d10, d11, [x0, #120]\n"
    "    ldp d12, d13, [x0, #136]\n"
    "    ldp d14, d15, [x0, #152]\n"
    /* value, or 1 if it is 0. A branch rather than cmp and csinc:
     * TCC's assembler for this CPU does not know those two. */
    "    cbnz w1, 1f\n"
    "    mov w1, #1\n"
    "1:  mov w0, w1\n"
    "    br x30\n");

#elif defined(__riscv) && __riscv_xlen == 64

/* RISC-V 64 (K169), lp64d: jmp_buf is s0 to s11, ra (where setjmp
 * returns to), sp, and fs0 to fs11 - the callee-saved FP registers of
 * the hard-float ABI. With the FP registers still off for this thread
 * (sstatus.FS), the first fsd traps and the kernel turns them on,
 * zeroed: setjmp works either way. */
__asm__(
    ".text\n"
    ".global setjmp\n"
    ".type setjmp, %function\n"
    "setjmp:\n"
    "    sd s0, 0(a0)\n"
    "    sd s1, 8(a0)\n"
    "    sd s2, 16(a0)\n"
    "    sd s3, 24(a0)\n"
    "    sd s4, 32(a0)\n"
    "    sd s5, 40(a0)\n"
    "    sd s6, 48(a0)\n"
    "    sd s7, 56(a0)\n"
    "    sd s8, 64(a0)\n"
    "    sd s9, 72(a0)\n"
    "    sd s10, 80(a0)\n"
    "    sd s11, 88(a0)\n"
    "    sd ra, 96(a0)\n"
    "    sd sp, 104(a0)\n"
    "    fsd fs0, 112(a0)\n"
    "    fsd fs1, 120(a0)\n"
    "    fsd fs2, 128(a0)\n"
    "    fsd fs3, 136(a0)\n"
    "    fsd fs4, 144(a0)\n"
    "    fsd fs5, 152(a0)\n"
    "    fsd fs6, 160(a0)\n"
    "    fsd fs7, 168(a0)\n"
    "    fsd fs8, 176(a0)\n"
    "    fsd fs9, 184(a0)\n"
    "    fsd fs10, 192(a0)\n"
    "    fsd fs11, 200(a0)\n"
    "    li a0, 0\n"
    "    ret\n"
    ".global longjmp\n"
    ".type longjmp, %function\n"
    "longjmp:\n"
    "    ld s0, 0(a0)\n"
    "    ld s1, 8(a0)\n"
    "    ld s2, 16(a0)\n"
    "    ld s3, 24(a0)\n"
    "    ld s4, 32(a0)\n"
    "    ld s5, 40(a0)\n"
    "    ld s6, 48(a0)\n"
    "    ld s7, 56(a0)\n"
    "    ld s8, 64(a0)\n"
    "    ld s9, 72(a0)\n"
    "    ld s10, 80(a0)\n"
    "    ld s11, 88(a0)\n"
    "    ld ra, 96(a0)\n"
    "    ld sp, 104(a0)\n"
    "    fld fs0, 112(a0)\n"
    "    fld fs1, 120(a0)\n"
    "    fld fs2, 128(a0)\n"
    "    fld fs3, 136(a0)\n"
    "    fld fs4, 144(a0)\n"
    "    fld fs5, 152(a0)\n"
    "    fld fs6, 160(a0)\n"
    "    fld fs7, 168(a0)\n"
    "    fld fs8, 176(a0)\n"
    "    fld fs9, 184(a0)\n"
    "    fld fs10, 192(a0)\n"
    "    fld fs11, 200(a0)\n"
    /* value, or 1 if it is 0 */
    "    seqz a0, a1\n"
    "    add a0, a0, a1\n"
    "    ret\n");

#elif defined(__i386__)

/* i686 (K175), the System V i386 convention: the arguments on the
 * stack, 4(%esp) the buffer and 8(%esp) the value. jmp_buf: ebx, esi,
 * edi, ebp, the stack pointer as it will be after setjmp returns, and
 * the return address. No absolute address, so position-independent as
 * it is. */
__asm__(
    ".text\n"
    ".global setjmp\n"
    ".type setjmp, @function\n"
    "setjmp:\n"
    "    movl 4(%esp), %eax\n"
    "    movl %ebx, (%eax)\n"
    "    movl %esi, 4(%eax)\n"
    "    movl %edi, 8(%eax)\n"
    "    movl %ebp, 12(%eax)\n"
    "    leal 4(%esp), %ecx\n" /* the return address is popped by ret */
    "    movl %ecx, 16(%eax)\n"
    "    movl (%esp), %ecx\n"
    "    movl %ecx, 20(%eax)\n"
    "    xorl %eax, %eax\n"
    "    ret\n"
    ".global longjmp\n"
    ".type longjmp, @function\n"
    "longjmp:\n"
    "    movl 4(%esp), %edx\n"
    "    movl 8(%esp), %eax\n"
    "    testl %eax, %eax\n"
    "    jnz 1f\n"
    "    incl %eax\n" /* longjmp(b, 0) makes setjmp return 1 */
    "1:  movl (%edx), %ebx\n"
    "    movl 4(%edx), %esi\n"
    "    movl 8(%edx), %edi\n"
    "    movl 12(%edx), %ebp\n"
    "    movl 16(%edx), %esp\n"
    "    jmp *20(%edx)\n");

#elif defined(__riscv) && __riscv_xlen == 32

/* RISC-V 32 (K166, for K175's RV32), ilp32d: RISC-V 64's registers,
 * the integer ones 4 bytes each - s0 to s11, ra, sp at 0 to 52 - and
 * fs0 to fs11 still 8 from 56: jmp_buf is long long there (setjmp.h),
 * so they are on their alignment. */
__asm__(
    ".text\n"
    ".global setjmp\n"
    ".type setjmp, %function\n"
    "setjmp:\n"
    "    sw s0, 0(a0)\n"
    "    sw s1, 4(a0)\n"
    "    sw s2, 8(a0)\n"
    "    sw s3, 12(a0)\n"
    "    sw s4, 16(a0)\n"
    "    sw s5, 20(a0)\n"
    "    sw s6, 24(a0)\n"
    "    sw s7, 28(a0)\n"
    "    sw s8, 32(a0)\n"
    "    sw s9, 36(a0)\n"
    "    sw s10, 40(a0)\n"
    "    sw s11, 44(a0)\n"
    "    sw ra, 48(a0)\n"
    "    sw sp, 52(a0)\n"
    "    fsd fs0, 56(a0)\n"
    "    fsd fs1, 64(a0)\n"
    "    fsd fs2, 72(a0)\n"
    "    fsd fs3, 80(a0)\n"
    "    fsd fs4, 88(a0)\n"
    "    fsd fs5, 96(a0)\n"
    "    fsd fs6, 104(a0)\n"
    "    fsd fs7, 112(a0)\n"
    "    fsd fs8, 120(a0)\n"
    "    fsd fs9, 128(a0)\n"
    "    fsd fs10, 136(a0)\n"
    "    fsd fs11, 144(a0)\n"
    "    li a0, 0\n"
    "    ret\n"
    ".global longjmp\n"
    ".type longjmp, %function\n"
    "longjmp:\n"
    "    lw s0, 0(a0)\n"
    "    lw s1, 4(a0)\n"
    "    lw s2, 8(a0)\n"
    "    lw s3, 12(a0)\n"
    "    lw s4, 16(a0)\n"
    "    lw s5, 20(a0)\n"
    "    lw s6, 24(a0)\n"
    "    lw s7, 28(a0)\n"
    "    lw s8, 32(a0)\n"
    "    lw s9, 36(a0)\n"
    "    lw s10, 40(a0)\n"
    "    lw s11, 44(a0)\n"
    "    lw ra, 48(a0)\n"
    "    lw sp, 52(a0)\n"
    "    fld fs0, 56(a0)\n"
    "    fld fs1, 64(a0)\n"
    "    fld fs2, 72(a0)\n"
    "    fld fs3, 80(a0)\n"
    "    fld fs4, 88(a0)\n"
    "    fld fs5, 96(a0)\n"
    "    fld fs6, 104(a0)\n"
    "    fld fs7, 112(a0)\n"
    "    fld fs8, 120(a0)\n"
    "    fld fs9, 128(a0)\n"
    "    fld fs10, 136(a0)\n"
    "    fld fs11, 144(a0)\n"
    "    seqz a0, a1\n"
    "    add a0, a0, a1\n"
    "    ret\n");

#elif defined(__loongarch64)

/* LoongArch64 (K166, for K170), lp64d: ra, sp, r21 (reserved by the
 * ABI, kept as musl keeps it), fp, s0 to s8, and fs0 to fs7 (f24-f31) -
 * 21 words. */
__asm__(
    ".text\n"
    ".global setjmp\n"
    ".type setjmp, @function\n"
    "setjmp:\n"
    "    st.d $ra, $a0, 0\n"
    "    st.d $sp, $a0, 8\n"
    "    st.d $r21, $a0, 16\n"
    "    st.d $fp, $a0, 24\n"
    "    st.d $s0, $a0, 32\n"
    "    st.d $s1, $a0, 40\n"
    "    st.d $s2, $a0, 48\n"
    "    st.d $s3, $a0, 56\n"
    "    st.d $s4, $a0, 64\n"
    "    st.d $s5, $a0, 72\n"
    "    st.d $s6, $a0, 80\n"
    "    st.d $s7, $a0, 88\n"
    "    st.d $s8, $a0, 96\n"
    "    fst.d $fs0, $a0, 104\n"
    "    fst.d $fs1, $a0, 112\n"
    "    fst.d $fs2, $a0, 120\n"
    "    fst.d $fs3, $a0, 128\n"
    "    fst.d $fs4, $a0, 136\n"
    "    fst.d $fs5, $a0, 144\n"
    "    fst.d $fs6, $a0, 152\n"
    "    fst.d $fs7, $a0, 160\n"
    "    move $a0, $zero\n"
    "    jr $ra\n"
    ".global longjmp\n"
    ".type longjmp, @function\n"
    "longjmp:\n"
    "    ld.d $ra, $a0, 0\n"
    "    ld.d $sp, $a0, 8\n"
    "    ld.d $r21, $a0, 16\n"
    "    ld.d $fp, $a0, 24\n"
    "    ld.d $s0, $a0, 32\n"
    "    ld.d $s1, $a0, 40\n"
    "    ld.d $s2, $a0, 48\n"
    "    ld.d $s3, $a0, 56\n"
    "    ld.d $s4, $a0, 64\n"
    "    ld.d $s5, $a0, 72\n"
    "    ld.d $s6, $a0, 80\n"
    "    ld.d $s7, $a0, 88\n"
    "    ld.d $s8, $a0, 96\n"
    "    fld.d $fs0, $a0, 104\n"
    "    fld.d $fs1, $a0, 112\n"
    "    fld.d $fs2, $a0, 120\n"
    "    fld.d $fs3, $a0, 128\n"
    "    fld.d $fs4, $a0, 136\n"
    "    fld.d $fs5, $a0, 144\n"
    "    fld.d $fs6, $a0, 152\n"
    "    fld.d $fs7, $a0, 160\n"
    /* value, or 1 if it is 0 */
    "    sltui $a0, $a1, 1\n"
    "    add.d $a0, $a0, $a1\n"
    "    jr $ra\n");

#elif defined(__powerpc64__)

/* PowerPC64 (K166, for K171), ELFv2, little- and big-endian: the stack
 * pointer r1, the TOC pointer r2, the link register, the condition
 * register (cr2-cr4 are callee-saved), r14 to r31, f14 to f31, and with
 * VSX (POWER8 on, as the targets ask) v20 to v31 - the vector registers
 * this ABI preserves, stored as vs52-vs63 by stxvd2x, which takes any
 * alignment (jmp_buf is a long's). 64 words. */
#define TAAJ_PPC_GPRS(op) \
    "    " op " 14, 32(3)\n    " op " 15, 40(3)\n    " op " 16, 48(3)\n    " op " 17, 56(3)\n" \
    "    " op " 18, 64(3)\n    " op " 19, 72(3)\n    " op " 20, 80(3)\n    " op " 21, 88(3)\n" \
    "    " op " 22, 96(3)\n    " op " 23, 104(3)\n    " op " 24, 112(3)\n    " op " 25, 120(3)\n" \
    "    " op " 26, 128(3)\n    " op " 27, 136(3)\n    " op " 28, 144(3)\n    " op " 29, 152(3)\n" \
    "    " op " 30, 160(3)\n    " op " 31, 168(3)\n"
#define TAAJ_PPC_FPRS(op) \
    "    " op " 14, 176(3)\n    " op " 15, 184(3)\n    " op " 16, 192(3)\n    " op " 17, 200(3)\n" \
    "    " op " 18, 208(3)\n    " op " 19, 216(3)\n    " op " 20, 224(3)\n    " op " 21, 232(3)\n" \
    "    " op " 22, 240(3)\n    " op " 23, 248(3)\n    " op " 24, 256(3)\n    " op " 25, 264(3)\n" \
    "    " op " 26, 272(3)\n    " op " 27, 280(3)\n    " op " 28, 288(3)\n    " op " 29, 296(3)\n" \
    "    " op " 30, 304(3)\n    " op " 31, 312(3)\n"
#if defined(__VSX__)
#define TAAJ_PPC_VRS(op) \
    "    addi 5, 3, 320\n" \
    "    " op " 52, 0, 5\n    addi 5, 5, 16\n    " op " 53, 0, 5\n    addi 5, 5, 16\n" \
    "    " op " 54, 0, 5\n    addi 5, 5, 16\n    " op " 55, 0, 5\n    addi 5, 5, 16\n" \
    "    " op " 56, 0, 5\n    addi 5, 5, 16\n    " op " 57, 0, 5\n    addi 5, 5, 16\n" \
    "    " op " 58, 0, 5\n    addi 5, 5, 16\n    " op " 59, 0, 5\n    addi 5, 5, 16\n" \
    "    " op " 60, 0, 5\n    addi 5, 5, 16\n    " op " 61, 0, 5\n    addi 5, 5, 16\n" \
    "    " op " 62, 0, 5\n    addi 5, 5, 16\n    " op " 63, 0, 5\n"
#else
#define TAAJ_PPC_VRS(op) ""
#endif
__asm__(
    ".text\n"
    ".global setjmp\n"
    ".type setjmp, @function\n"
    "setjmp:\n"
    "    std 1, 0(3)\n"
    "    std 2, 8(3)\n"
    "    mflr 0\n"
    "    std 0, 16(3)\n"
    "    mfcr 0\n"
    "    std 0, 24(3)\n"
    TAAJ_PPC_GPRS("std")
    TAAJ_PPC_FPRS("stfd")
    TAAJ_PPC_VRS("stxvd2x")
    "    li 3, 0\n"
    "    blr\n"
    ".global longjmp\n"
    ".type longjmp, @function\n"
    "longjmp:\n"
    "    ld 1, 0(3)\n"
    "    ld 2, 8(3)\n"
    "    ld 0, 16(3)\n"
    "    mtlr 0\n"
    "    ld 0, 24(3)\n"
    "    mtcrf 0x38, 0\n" /* cr2, cr3 and cr4 */
    TAAJ_PPC_GPRS("ld")
    TAAJ_PPC_FPRS("lfd")
    TAAJ_PPC_VRS("lxvd2x")
    /* value (an int: its low word, sign-extended), or 1 if it is 0 */
    "    extsw. 3, 4\n"
    "    bnelr\n"
    "    li 3, 1\n"
    "    blr\n");

#elif defined(__s390x__)

/* s390x (K166, for K172): r6 to r13, the return address r14 and the
 * stack pointer r15 in one store-multiple, then f8 to f15 - 18 words.
 * The thread pointer (access registers a0 and a1) is the thread's, not
 * the jump's: not kept. */
__asm__(
    ".text\n"
    ".global setjmp\n"
    ".type setjmp, @function\n"
    "setjmp:\n"
    "    stmg %r6, %r15, 0(%r2)\n"
    "    std %f8, 80(%r2)\n"
    "    std %f9, 88(%r2)\n"
    "    std %f10, 96(%r2)\n"
    "    std %f11, 104(%r2)\n"
    "    std %f12, 112(%r2)\n"
    "    std %f13, 120(%r2)\n"
    "    std %f14, 128(%r2)\n"
    "    std %f15, 136(%r2)\n"
    "    lghi %r2, 0\n"
    "    br %r14\n"
    ".global longjmp\n"
    ".type longjmp, @function\n"
    "longjmp:\n"
    "    lmg %r6, %r15, 0(%r2)\n"
    "    ld %f8, 80(%r2)\n"
    "    ld %f9, 88(%r2)\n"
    "    ld %f10, 96(%r2)\n"
    "    ld %f11, 104(%r2)\n"
    "    ld %f12, 112(%r2)\n"
    "    ld %f13, 120(%r2)\n"
    "    ld %f14, 128(%r2)\n"
    "    ld %f15, 136(%r2)\n"
    /* value (sign-extended from its int), or 1 if it is 0 */
    "    lgfr %r2, %r3\n"
    "    ltgr %r2, %r2\n"
    "    bnzr %r14\n"
    "    lghi %r2, 1\n"
    "    br %r14\n");

#elif defined(__mips64)

/* MIPS64 (K166, for K173), n64: s0 to s7, gp, sp, fp (s8), ra, and
 * f24 to f31, which n64 preserves - 20 words. The branch delay slots
 * are filled here (noreorder), not left to the assembler. gp is the
 * program's own, the same at both ends in a static program; kept as
 * musl does. */
__asm__(
    ".text\n"
    ".set push\n"
    ".set noreorder\n"
    ".global setjmp\n"
    ".type setjmp, @function\n"
    "setjmp:\n"
    "    sd $16, 0($4)\n"
    "    sd $17, 8($4)\n"
    "    sd $18, 16($4)\n"
    "    sd $19, 24($4)\n"
    "    sd $20, 32($4)\n"
    "    sd $21, 40($4)\n"
    "    sd $22, 48($4)\n"
    "    sd $23, 56($4)\n"
    "    sd $28, 64($4)\n"
    "    sd $29, 72($4)\n"
    "    sd $30, 80($4)\n"
    "    sd $31, 88($4)\n"
    "    sdc1 $f24, 96($4)\n"
    "    sdc1 $f25, 104($4)\n"
    "    sdc1 $f26, 112($4)\n"
    "    sdc1 $f27, 120($4)\n"
    "    sdc1 $f28, 128($4)\n"
    "    sdc1 $f29, 136($4)\n"
    "    sdc1 $f30, 144($4)\n"
    "    sdc1 $f31, 152($4)\n"
    "    jr $31\n"
    "    move $2, $0\n" /* in the delay slot */
    ".global longjmp\n"
    ".type longjmp, @function\n"
    "longjmp:\n"
    "    ld $16, 0($4)\n"
    "    ld $17, 8($4)\n"
    "    ld $18, 16($4)\n"
    "    ld $19, 24($4)\n"
    "    ld $20, 32($4)\n"
    "    ld $21, 40($4)\n"
    "    ld $22, 48($4)\n"
    "    ld $23, 56($4)\n"
    "    ld $28, 64($4)\n"
    "    ld $29, 72($4)\n"
    "    ld $30, 80($4)\n"
    "    ld $31, 88($4)\n"
    "    ldc1 $f24, 96($4)\n"
    "    ldc1 $f25, 104($4)\n"
    "    ldc1 $f26, 112($4)\n"
    "    ldc1 $f27, 120($4)\n"
    "    ldc1 $f28, 128($4)\n"
    "    ldc1 $f29, 136($4)\n"
    "    ldc1 $f30, 144($4)\n"
    "    ldc1 $f31, 152($4)\n"
    /* value, or 1 if it is 0 */
    "    sll $2, $5, 0\n"
    "    bnez $2, 1f\n"
    "    nop\n"
    "    li $2, 1\n"
    "1:  jr $31\n"
    "    nop\n"
    ".set pop\n");

#elif defined(__sparc__) && defined(__arch64__)

/* SPARC64 (K166, for K173), V9: a function's registers are its window,
 * and every FP register is the caller's to keep (none is callee-saved
 * in SPARC's ABI). setjmp, a leaf in its caller's window, keeps only
 * the stack pointer and its return address (and the frame pointer, for
 * a debugger). longjmp takes a window of its own, writes every window
 * to its place on the stack (flushw), and points its frame pointer at
 * the saved stack pointer: its `restore` (in the jump's delay slot)
 * then makes that the stack pointer and fills setjmp's caller's window
 * from the stack, where flushw put it - its locals and ins as they were
 * last saved, which is all C promises (setjmp.h: volatile). The return
 * address is 8 past the call, as every SPARC return. */
__asm__(
    ".text\n"
    ".global setjmp\n"
    ".type setjmp, #function\n"
    "setjmp:\n"
    "    stx %sp, [%o0 + 0]\n"
    "    stx %o7, [%o0 + 8]\n"
    "    stx %fp, [%o0 + 16]\n"
    "    retl\n"
    "    mov 0, %o0\n"
    ".global longjmp\n"
    ".type longjmp, #function\n"
    "longjmp:\n"
    "    save %sp, -192, %sp\n"
    "    flushw\n"
    "    ldx [%i0 + 0], %fp\n"
    "    ldx [%i0 + 8], %i7\n"
    /* value (sign-extended from its int), or 1 if it is 0 */
    "    sra %i1, 0, %i0\n"
    "    cmp %i0, 0\n"
    "    bne %icc, 1f\n"
    "    nop\n"
    "    mov 1, %i0\n"
    "1:  jmpl %i7 + 8, %g0\n"
    "    restore\n");

#elif defined(__arm__)

/* ARMv7-A (K166, for K175), AAPCS with VFP (hard float): r4 to r11,
 * the stack pointer (through ip: a store-multiple naming sp is
 * deprecated) and the link register, then d8 to d15 - 26 words. A32
 * code; bx returns to Thumb callers as well. */
__asm__(
    ".text\n"
    ".syntax unified\n"
    ".arm\n"
    ".global setjmp\n"
    ".type setjmp, %function\n"
    "setjmp:\n"
    "    mov ip, sp\n"
    "    stmia r0!, {r4-r11, ip, lr}\n"
#if defined(__ARM_FP)
    "    vstmia r0, {d8-d15}\n"
#endif
    "    mov r0, #0\n"
    "    bx lr\n"
    ".global longjmp\n"
    ".type longjmp, %function\n"
    "longjmp:\n"
    "    ldmia r0!, {r4-r11, ip, lr}\n"
    "    mov sp, ip\n"
#if defined(__ARM_FP)
    "    vldmia r0, {d8-d15}\n"
#endif
    /* value, or 1 if it is 0 */
    "    movs r0, r1\n"
    "    moveq r0, #1\n"
    "    bx lr\n");

#else
#error "setjmp and longjmp: no version for this CPU (docs/port-contract.md, section 4)"
#endif
