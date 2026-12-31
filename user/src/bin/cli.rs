//! Tries to switch interrupts off. That is privileged on every CPU:
//! `cli` in ring 3 is a general protection fault on x86, and writing
//! the interrupt masks (`msr daifset`) at exception level 0 is a
//! trapped instruction on AArch64, and touching sstatus in user mode an
//! illegal instruction on RISC-V, writing Status a coprocessor
//! unusable fault on MIPS64, and `stnsm` in the problem state a
//! privileged-operation exception on s390x. On ARMv7 `cpsid i` is
//! ignored in user mode; writing SCTLR is an undefined instruction.
//! Either way the process is killed.
//! If user code could do this, any program could freeze the machine.

#![no_std]
#![no_main]
#![cfg_attr(any(target_arch = "mips64", target_arch = "sparc64"), feature(asm_experimental_arch))]

taaj::program!(main);

fn main() -> i64 {
    taaj::println!("[cli] trying to disable interrupts...");
    // SAFETY: none - this is meant to fault.
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    unsafe {
        core::arch::asm!("cli")
    };
    // SAFETY: none - this is meant to fault.
    #[cfg(target_arch = "aarch64")]
    unsafe {
        core::arch::asm!("msr daifset, #2")
    };
    // SAFETY: none - this is meant to fault.
    #[cfg(any(target_arch = "riscv64", target_arch = "riscv32"))]
    unsafe {
        core::arch::asm!("csrci sstatus, 2")
    };
    // SAFETY: none - this is meant to fault. LoongArch64 (K170): the
    // CSRs are the kernel's, so clearing CRMD.IE (bit 2) with `csrxchg`
    // at privilege level 3 is an instruction privilege error. The two
    // registers are named, not the compiler's choice: `csrxchg` with
    // $r0 or $r1 as its mask is a different instruction (csrrd, csrwr).
    #[cfg(target_arch = "loongarch64")]
    unsafe {
        core::arch::asm!("csrxchg $t1, $t0, 0", in("$t0") 4u64, inout("$t1") 0u64 => _)
    };
    // SAFETY: none - this is meant to fault: CP0 is the kernel's
    // (Status.CU0 clear), so `mtc0` in user mode is "coprocessor
    // unusable" on MIPS64.
    #[cfg(target_arch = "mips64")]
    unsafe {
        core::arch::asm!("mtc0 $zero, $12")
    };
    // SAFETY: none - this is meant to fault. s390x (K172): masking
    // interruptions in the PSW (`stnsm`) is privileged.
    #[cfg(target_arch = "s390x")]
    unsafe {
        let mut mask = 0u8;
        core::arch::asm!("stnsm 0({}), 0xfc", in(reg_addr) &raw mut mask)
    };
    // SAFETY: none - this is meant to fault. PowerPC64 (K171): writing
    // the MSR - here its EE bit off - is privileged (a program
    // interrupt in problem state).
    #[cfg(target_arch = "powerpc64")]
    unsafe {
        core::arch::asm!("li {0}, 0", "mtmsrd {0}, 1", out(reg) _)
    };
    // SAFETY: none - this is meant to fault. SPARC64 (K173): the
    // processor interrupt level is a privileged register, so `wrpr` to
    // it is a privileged opcode in user mode.
    #[cfg(target_arch = "sparc64")]
    unsafe {
        core::arch::asm!("wrpr %g0, 15, %pil")
    };
    // ARMv7-A (K175, k175-armv7-1): `cpsid i` in user mode is not a
    // fault but a no-op - the architecture ignores it there - so the I
    // bit is looked at, and then the privileged way to stop the machine
    // tried: writing SCTLR (the MMU and caches), an undefined
    // instruction in user mode.
    #[cfg(target_arch = "arm")]
    {
        let cpsr: u32;
        // SAFETY: none needed for these two: both are user mode's own.
        unsafe { core::arch::asm!("cpsid i", "mrs {}, cpsr", out(reg) cpsr) };
        if cpsr & 0x80 != 0 {
            taaj::println!("[cli] FAILED: interrupts are off");
            return 0;
        }
        taaj::println!("[cli] cpsid was ignored in user mode; writing SCTLR...");
        // SAFETY: none - this is meant to fault.
        unsafe { core::arch::asm!("mcr p15, 0, {}, c1, c0, 0", in(reg) 0u32) };
    }
    taaj::println!("[cli] FAILED: interrupts are off");
    0
}
