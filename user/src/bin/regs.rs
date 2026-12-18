//! Checks what the kernel does with a program's registers.
//!
//! **At the start** they must hold nothing: the two arguments, and
//! zero everywhere else. Whatever else were there would be the
//! kernel's - a number left over from the thread's life before it
//! became this program - and none of a program's business.
//!
//! **After that** they must be the program's own. It enters the
//! kernel two ways: by asking (a system call) and without asking (an
//! interrupt, wherever it happens to be). Both times the kernel saves
//! every register the program has, uses them for its own work, and
//! must put each one back - or the program goes on with a wrong number
//! somewhere, and fails much later, somewhere else. So: a known value
//! in every register, then into the kernel both ways, then count the
//! registers that hold something else. The stack pointer too - a
//! program's is a register of its own on AArch64 (`SP_EL0`), saved
//! and restored apart from the rest.
//!
//! AArch64 and RISC-V 64 (K169). On x86_64 this would need its own assembly;
//! there the `gs` program checks the one thing most likely to go
//! wrong on that CPU's way in and out.

#![no_std]
#![no_main]

#[cfg(not(any(target_arch = "aarch64", target_arch = "riscv64")))]
taaj::program!(main);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    r#"
    // Where the kernel starts this program - not the usual `_start`
    // (taaj::program!), which is Rust and has used half the registers
    // before its first line. Counts the registers other than the two
    // arguments that are not zero, adds 100 if the stack pointer is
    // not a multiple of 16 (the calling convention's rule), and goes
    // on to Rust with the count as a third argument.
    .section .text._start, "ax"
    .global _start
_start:
    cmp     x2, #0
    cset    x2, ne
    .irp    n, 3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30
    cmp     x\n, #0
    cinc    x2, x2, ne
    .endr
    mov     x3, sp
    tst     x3, #15
    b.eq    1f
    add     x2, x2, #100
1:
    b       regs_start

    // u64 regs_round_trip(u64 ticks_call, u64 wait)
    //
    // Register n gets 0xA00 + n, for n = 9 to 30 except the three the
    // loop needs (19, 20 and 21: the call number, the tick to wait
    // for, and the stack pointer as it was). Then system calls - "what
    // time is it?" - one after another until `wait` more ticks have
    // passed, so that timer interrupts arrive in between as well.
    // Returns how many registers changed, plus 100 if the stack
    // pointer did.
    //
    // The system call's own registers (x0 to x8) are loaded with known
    // values before every call and checked after it: the kernel
    // promises to change x0 and nothing else.
    .section .text.regs_round_trip, "ax"
    .global regs_round_trip
regs_round_trip:
    stp     x29, x30, [sp, #-96]!
    stp     x19, x20, [sp, #16]
    stp     x21, x22, [sp, #32]
    stp     x23, x24, [sp, #48]
    stp     x25, x26, [sp, #64]
    stp     x27, x28, [sp, #80]
    mov     x19, x0                 // the call number
    mov     x22, x1
    mov     x21, sp
    mov     x8, x19
    svc     #0
    add     x20, x0, x22            // the tick to wait for
    .irp    n, 9,10,11,12,13,14,15,16,17,18,22,23,24,25,26,27,28,29,30
    mov     x\n, #(0xA00 + \n)
    .endr
    mov     x9, #0                  // x9 counts what the calls changed
2:
    .irp    n, 1,2,3,4,5,6,7
    mov     x\n, #(0xB00 + \n)
    .endr
    mov     x8, x19
    svc     #0
    .irp    n, 1,2,3,4,5,6,7
    cmp     x\n, #(0xB00 + \n)
    cinc    x9, x9, ne
    .endr
    cmp     x8, x19
    cinc    x9, x9, ne
    cmp     x0, x20
    b.lo    2b
    mov     x0, x9
    .irp    n, 10,11,12,13,14,15,16,17,18,22,23,24,25,26,27,28,29,30
    cmp     x\n, #(0xA00 + \n)
    cinc    x0, x0, ne
    .endr
    mov     x1, sp
    cmp     x1, x21
    b.eq    3f
    add     x0, x0, #100
    mov     sp, x21
3:
    ldp     x27, x28, [sp, #80]
    ldp     x25, x26, [sp, #64]
    ldp     x23, x24, [sp, #48]
    ldp     x21, x22, [sp, #32]
    ldp     x19, x20, [sp, #16]
    ldp     x29, x30, [sp], #96
    ret
"#
);

// RISC-V 64 (K169): the same two checks. RISC-V compares no register
// with an immediate, so each check subtracts the value it expects
// (`addi`, which takes 12 bits: hence 0x400 + n and 0x600 + n, not
// AArch64's 0xA00 and 0xB00), turns the difference into 0 or 1
// (`snez`) and adds that to the count - using up the register, which
// is reloaded before it is needed again.
#[cfg(target_arch = "riscv64")]
core::arch::global_asm!(
    r#"
    // Where the kernel starts this program: counts the registers other
    // than the two arguments (a0, a1) and the stack pointer that are not
    // zero - 28: ra, gp, tp, t0-t6, s0-s11, a2-a7 - adds 100 if the
    // stack pointer is not a multiple of 16, and goes on to Rust with
    // the count as a third argument, in a2.
    .section .text._start, "ax"
    .global _start
_start:
    snez    a2, a2
    .irp    n, 1,3,4,5,6,7,8,9,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    snez    x\n, x\n
    add     a2, a2, x\n
    .endr
    andi    t0, sp, 15
    beqz    t0, 1f
    addi    a2, a2, 100
1:
    tail    regs_start

    // u64 regs_round_trip(u64 ticks_call, u64 wait)
    //
    // Register n gets 0x400 + n - ra, gp, tp, t1, t2, s0 and s2, s5 to
    // s11, t3 to t6: 18 - all but the four the loop needs (t0 counts,
    // s1 is the call number, s3 the stack pointer as it was, s4 the
    // tick to wait for). Then system calls - "what time is it?" - until
    // `wait` more ticks have passed, so that timer interrupts arrive in
    // between as well. a1 to a6 get 0x600 + n before every call and are
    // checked after it, with a7 (the call number): the kernel promises
    // to change a0 and nothing else. Returns how many registers changed,
    // plus 100 if the stack pointer did. ra, gp, tp and s0-s11 are put
    // back as they were (gp and tp are Rust's, for its thread-locals).
    .section .text.regs_round_trip, "ax"
    .global regs_round_trip
regs_round_trip:
    addi    sp, sp, -128
    sd      ra, 0(sp)
    sd      gp, 8(sp)
    sd      tp, 16(sp)
    sd      s0, 24(sp)
    sd      s1, 32(sp)
    sd      s2, 40(sp)
    sd      s3, 48(sp)
    sd      s4, 56(sp)
    sd      s5, 64(sp)
    sd      s6, 72(sp)
    sd      s7, 80(sp)
    sd      s8, 88(sp)
    sd      s9, 96(sp)
    sd      s10, 104(sp)
    sd      s11, 112(sp)
    mv      s1, a0                  // the call number
    mv      s3, sp
    mv      s4, a1
    mv      a7, s1
    ecall
    add     s4, a0, s4              // the tick to wait for
    .irp    n, 1,3,4,6,7,8,18,21,22,23,24,25,26,27,28,29,30,31
    li      x\n, (0x400 + \n)
    .endr
    li      t0, 0                   // t0 counts what the calls changed
2:
    .irp    n, 11,12,13,14,15,16
    li      x\n, (0x600 + \n)
    .endr
    mv      a7, s1
    ecall
    .irp    n, 11,12,13,14,15,16
    addi    x\n, x\n, -(0x600 + \n)
    snez    x\n, x\n
    add     t0, t0, x\n
    .endr
    xor     a7, a7, s1
    snez    a7, a7
    add     t0, t0, a7
    bltu    a0, s4, 2b
    mv      a0, t0
    .irp    n, 1,3,4,6,7,8,18,21,22,23,24,25,26,27,28,29,30,31
    addi    x\n, x\n, -(0x400 + \n)
    snez    x\n, x\n
    add     a0, a0, x\n
    .endr
    beq     sp, s3, 3f
    addi    a0, a0, 100
    mv      sp, s3
3:
    ld      ra, 0(sp)
    ld      gp, 8(sp)
    ld      tp, 16(sp)
    ld      s0, 24(sp)
    ld      s1, 32(sp)
    ld      s2, 40(sp)
    ld      s3, 48(sp)
    ld      s4, 56(sp)
    ld      s5, 64(sp)
    ld      s6, 72(sp)
    ld      s7, 80(sp)
    ld      s8, 88(sp)
    ld      s9, 96(sp)
    ld      s10, 104(sp)
    ld      s11, 112(sp)
    addi    sp, sp, 128
    ret
"#
);

#[cfg(any(target_arch = "aarch64", target_arch = "riscv64"))]
extern "C" {
    fn regs_round_trip(ticks_call: u64, wait: u64) -> u64;
}

/// The rest of what `taaj::program!` would have done.
#[cfg(any(target_arch = "aarch64", target_arch = "riscv64"))]
#[no_mangle]
extern "C" fn regs_start(startup_handles: u64, argument: u64, not_fresh: u64) -> ! {
    taaj::set_startup(startup_handles, argument);
    taaj::exit(main(not_fresh))
}

/// What the two checks look at, as the messages say it: the registers
/// `_start` counts, and those the round trip fills.
#[cfg(target_arch = "aarch64")]
const AT_START: u32 = 29;
#[cfg(target_arch = "aarch64")]
const ROUND_TRIP: u32 = 26;
#[cfg(target_arch = "riscv64")]
const AT_START: u32 = 28;
#[cfg(target_arch = "riscv64")]
const ROUND_TRIP: u32 = 25;

#[cfg(any(target_arch = "aarch64", target_arch = "riscv64"))]
fn main(not_fresh: u64) -> i64 {
    if not_fresh != 0 {
        taaj::println!("[regs] FAILED at the start: {not_fresh} (registers that were not zero, plus 100 for a misaligned stack pointer)");
        return 2;
    }
    taaj::println!("[regs] at the start: {AT_START} registers zero, the stack pointer a multiple of 16");
    #[cfg(target_arch = "aarch64")]
    if !id_registers() {
        return 3;
    }
    // SAFETY: the function keeps to the calling convention.
    let changed = unsafe { regs_round_trip(taaj::call::TICKS, 5) };
    if changed == 0 {
        taaj::println!("[regs] {ROUND_TRIP} registers and the stack pointer, through system calls and timer interrupts for 5 ticks: none changed");
        0
    } else {
        taaj::println!("[regs] FAILED: {changed} (the number of registers that changed, plus 100 for the stack pointer)");
        1
    }
}

/// The CPU's ID registers, read as a crypto library reads them (K181):
/// each `mrs` traps, and the kernel answers it (FEAT_IDST's trap on
/// `max`, the instruction itself on cortex-a72 and a53). The checks
/// hold on every CPU TheTaaJ runs on: FP and AdvSIMD there, what the
/// kernel hides reading 0, a register outside those shown reading 0,
/// the same answer twice, and `xzr` as the target taken.
#[cfg(target_arch = "aarch64")]
fn id_registers() -> bool {
    let (pfr0, isar0, isar1, isar0_again, afr0): (u64, u64, u64, u64, u64);
    // SAFETY: reads only; the kernel answers each (or ends the program,
    // which the self-test then reports).
    unsafe {
        core::arch::asm!(
            "mrs {0}, id_aa64pfr0_el1",
            "mrs {1}, id_aa64isar0_el1",
            "mrs {2}, id_aa64isar1_el1",
            "mrs xzr, id_aa64isar1_el1",
            "mrs {3}, id_aa64isar0_el1",
            "mrs {4}, id_aa64afr0_el1",
            out(reg) pfr0, out(reg) isar0, out(reg) isar1, out(reg) isar0_again, out(reg) afr0,
            options(nomem, nostack),
        );
    }
    let field = |value: u64, at: u32| (value >> at) & 0xF;
    let checks = [
        (field(pfr0, 16) != 0xF && field(pfr0, 20) != 0xF, "FP and AdvSIMD there"),
        (field(pfr0, 32) == 0 && field(pfr0, 24) == 0, "SVE and the GIC hidden"),
        (field(isar0, 56) == 0 && field(isar1, 4) == 0 && field(isar1, 8) == 0, "TLB and pointer authentication hidden"),
        (isar0 == isar0_again, "the same answer twice"),
        (afr0 == 0, "a register not shown reads 0"),
    ];
    // And CPU_FEATURES (hwcap-1), Linux's AT_HWCAP: what the registers
    // just read say, in Linux's bits - FP 0, ASIMD 1, AES 3, SHA2 6,
    // CRC32 7, CPUID 11 - and never SVE (22), PACA or PACG (30, 31).
    let hwcap = taaj::cpu_features(abi::cpu_features::HWCAP).unwrap_or(0);
    let hwcap2 = taaj::cpu_features(abi::cpu_features::HWCAP2);
    let bit = |n: u32| hwcap >> n & 1 == 1;
    let hwcap_checks = [
        (bit(0) && bit(1) && bit(11), "HWCAP's FP, ASIMD and CPUID set"),
        (bit(3) == (field(isar0, 4) >= 1), "HWCAP's AES as ISAR0 says"),
        (bit(6) == (field(isar0, 12) >= 1), "HWCAP's SHA2 as ISAR0 says"),
        (bit(7) == (field(isar0, 16) >= 1), "HWCAP's CRC32 as ISAR0 says"),
        (!bit(22) && !bit(30) && !bit(31), "HWCAP without SVE or pointer authentication"),
        (hwcap2.is_ok() && taaj::cpu_features(2).is_err(), "HWCAP2 there, a third word refused"),
    ];
    for (held, what) in hwcap_checks {
        if !held {
            taaj::println!("[regs] FAILED: CPU_FEATURES: not {what} (HWCAP {hwcap:#x}, HWCAP2 {hwcap2:?}, ISAR0 {isar0:#x})");
            return false;
        }
    }
    for (held, what) in checks {
        if !held {
            taaj::println!("[regs] FAILED: the ID registers: not {what} (PFR0 {pfr0:#x}, ISAR0 {isar0:#x}, ISAR1 {isar1:#x}, AFR0 {afr0:#x})");
            return false;
        }
    }
    taaj::println!("[regs] ID registers read from the program: PFR0 {pfr0:#x}, ISAR0 {isar0:#x} (AES {}, SHA2 {}), ISAR1 {isar1:#x}; hidden fields 0", field(isar0, 4), field(isar0, 12));
    taaj::println!("[regs] CPU_FEATURES: HWCAP {hwcap:#x}, HWCAP2 {:#x}, as the ID registers say", hwcap2.unwrap_or(0));
    true
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "riscv64")))]
fn main() -> i64 {
    taaj::println!("[regs] not written for this CPU yet");
    0
}
