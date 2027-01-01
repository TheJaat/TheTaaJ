//! heldback: the CVE-2018-8897 check (TheTaaJ K262). A debug exception
//! raised by `mov ss` - here by the trap flag, set with `popf` - is held
//! back by an x86 CPU until after the next instruction, so with a
//! `syscall` or `int3` there it arrives at the kernel's first
//! instruction, in ring 0, with this program's GS and tables still
//! loaded. The kernel's debug entry (idt.rs, `debug_entry`) must see
//! that and drop it; a kernel that trusted the saved CS would crash or
//! worse.
//!
//! It does both, then exits with 0: the kernel's self-test checks that
//! it got there and the machine is still up, and says how many were
//! dropped in the kernel's entry (an emulator may not hold the trap
//! back at all: then it comes in user mode, and is dropped there).
//!
//! On a CPU other than x86-64 there is nothing to do: 0 at once.

#![no_std]
#![no_main]

use taaj::println;

taaj::program!(main);

/// What `mov ss` loads: the stack segment it already has.
#[cfg(target_arch = "x86_64")]
static mut STACK_SEGMENT: u16 = 0;

#[cfg(target_arch = "x86_64")]
fn main() -> i64 {
    use core::arch::asm;
    let segment: u16;
    // SAFETY: reads SS.
    unsafe { asm!("mov {0:x}, ss", out(reg) segment, options(nomem, nostack, preserves_flags)) };
    // SAFETY: this program has one thread.
    unsafe { STACK_SEGMENT = segment };
    let at = &raw const STACK_SEGMENT;

    // The trap flag, `mov ss`, `syscall` (a yield). The kernel gives
    // back the flags without TF (syscall.rs, USER_FLAGS).
    // SAFETY: SS is loaded with the value it has; the yield changes
    // nothing of this program's; the system call clobbers RCX and R11.
    unsafe {
        asm!(
            "pushfq",
            "or qword ptr [rsp], 0x100",
            "popfq",
            "mov ss, word ptr [{at}]",
            "syscall",
            at = in(reg) at,
            inlateout("rax") abi::call::YIELD => _,
            out("rcx") _,
            out("r11") _,
        );
    }
    println!("heldback: mov ss; syscall with the trap flag - still here");

    // The trap flag, `mov ss`, `int3`: the #DB at the kernel's
    // breakpoint entry. Then the `int3` itself, which the kernel lets
    // go on (not debugged), and the trap flag it gives back, dropped at
    // the next instruction.
    // SAFETY: as above; `int3` changes no register.
    unsafe {
        asm!(
            "pushfq",
            "or qword ptr [rsp], 0x100",
            "popfq",
            "mov ss, word ptr [{at}]",
            "int3",
            "nop",
            at = in(reg) at,
        );
    }
    println!("heldback: mov ss; int3 with the trap flag - still here");

    // With FSGSBASE (K252, AT_HWCAP2 bit 1) this program may set its GS
    // base itself - to an address in the kernel's half too, which the
    // kernel's debug entry once took for its own CPU block. The same
    // `mov ss; syscall` with such a GS base: the entry must still see
    // that the GS loaded is the program's (it compares with the block
    // its GDT names), swap, and drop the exception.
    if taaj::cpu_features(abi::cpu_features::HWCAP2).is_ok_and(|bits| bits & 2 != 0) {
        const KERNEL_LOOKING: u64 = 0xffff_8000_0000_1000;
        let back: u64;
        // SAFETY: as above; GS's base is this program's, and nothing in
        // it reads through GS; put back to 0 after.
        unsafe {
            asm!(
                "wrgsbase {gs}",
                "pushfq",
                "or qword ptr [rsp], 0x100",
                "popfq",
                "mov ss, word ptr [{at}]",
                "syscall",
                "rdgsbase {gs}",
                at = in(reg) at,
                gs = inout(reg) KERNEL_LOOKING => back,
                inlateout("rax") abi::call::YIELD => _,
                out("rcx") _,
                out("r11") _,
            );
            asm!("wrgsbase {}", in(reg) 0u64, options(nomem, nostack, preserves_flags));
        }
        if back != KERNEL_LOOKING {
            println!("heldback: FAILED - the GS base came back {back:#x}, not {KERNEL_LOOKING:#x}");
            return 1;
        }
        println!("heldback: mov ss; syscall with the trap flag and a GS base in the kernel's half - still here, the GS base kept");
    }
    0
}

#[cfg(not(target_arch = "x86_64"))]
fn main() -> i64 {
    println!("heldback: nothing to check on this CPU");
    0
}
