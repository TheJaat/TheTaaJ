//! jitrun: code made at run time behind the jit handle (jit-1), checked
//! by the kernel's own self-test on the CPUs whose boots have no disk of
//! C programs for jitcheck (ports-32-jit-1: i686, ARMv7, RV32;
//! ports-64-jit-1: PowerPC64, s390x, MIPS64, SPARC64). The
//! kernel starts it twice - with the jit handle as its first handle, and
//! with no handle at all.
//!
//! With the jit handle:
//!   - `return 42` written into a page of reserved read-write memory and
//!     made code straight from read-write (MEMORY_PROTECT's
//!     READ_EXECUTE): it runs and returns 42, and reads back as written;
//!     the same asked with a handle that is not the jit handle (0, and a
//!     number past every handle it holds) is AccessDenied first;
//!   - `return 7` in a second page made read-only first, then code: 7;
//!   - code stays code: read-write, read-only and none are AccessDenied,
//!     and it still returns 42; an access past the four is
//!     InvalidArgument (there is no "write and run").
//! Without it: READ_EXECUTE with every handle number below 64 is
//! AccessDenied, and the page stays writable.
//!
//! Exits 0 when every check passed, else the number of the first that
//! failed (and a line saying which).

#![no_std]
#![no_main]

use taaj::{println, Error};

taaj::program!(main);

/// `return VALUE` (VALUE < 256) in this CPU's machine code, written at
/// `at`; its length, or None where there is none here (the CPUs with no
/// kernel yet).
fn write_return(at: *mut u8, value: u8) -> Option<usize> {
    let bytes: &[u8] = if cfg!(any(target_arch = "x86", target_arch = "x86_64")) {
        // mov eax, VALUE; ret - the same bytes on i686 and x86_64.
        &[0xB8, value, 0, 0, 0, 0xC3]
    } else if cfg!(target_arch = "arm") {
        // A32: mov r0, #VALUE; bx lr.
        &[value, 0x00, 0xA0, 0xE3, 0x1E, 0xFF, 0x2F, 0xE1]
    } else if cfg!(target_arch = "aarch64") {
        // mov w0, #VALUE; ret.
        let mov = 0x5280_0000u32 | (u32::from(value) << 5);
        let [a, b, c, d] = mov.to_le_bytes();
        &[a, b, c, d, 0xC0, 0x03, 0x5F, 0xD6]
    } else if cfg!(any(target_arch = "riscv32", target_arch = "riscv64")) {
        // li a0, VALUE; ret.
        let li = 0x0000_0513u32 | (u32::from(value) << 20);
        let [a, b, c, d] = li.to_le_bytes();
        &[a, b, c, d, 0x67, 0x80, 0x00, 0x00]
    } else if cfg!(target_arch = "loongarch64") {
        // ori $a0, $zero, VALUE; jirl $zero, $ra, 0 (`ret`).
        let ori = 0x0380_0004u32 | (u32::from(value) << 10);
        let [a, b, c, d] = ori.to_le_bytes();
        let [e, f, g, h] = 0x4C00_0020u32.to_le_bytes();
        &[a, b, c, d, e, f, g, h]
    } else if cfg!(target_arch = "powerpc64") {
        // li r3, VALUE; blr - words in the CPU's byte order (ELFv2:
        // a function's address is its first instruction).
        let [a, b, c, d] = (0x3860_0000u32 | u32::from(value)).to_ne_bytes();
        let [e, f, g, h] = 0x4E80_0020u32.to_ne_bytes();
        &[a, b, c, d, e, f, g, h]
    } else if cfg!(target_arch = "s390x") {
        // lghi %r2, VALUE; br %r14.
        &[0xA7, 0x29, 0x00, value, 0x07, 0xFE]
    } else if cfg!(target_arch = "mips64") {
        // jr $ra; addiu $v0, $zero, VALUE (in the jump's delay slot).
        let [a, b, c, d] = 0x03E0_0008u32.to_ne_bytes();
        let [e, f, g, h] = (0x2402_0000u32 | u32::from(value)).to_ne_bytes();
        &[a, b, c, d, e, f, g, h]
    } else if cfg!(target_arch = "sparc64") {
        // retl; mov VALUE, %o0 (in the delay slot): big-endian words.
        let [a, b, c, d] = 0x81C3_E008u32.to_ne_bytes();
        let [e, f, g, h] = (0x9010_2000u32 | u32::from(value)).to_ne_bytes();
        &[a, b, c, d, e, f, g, h]
    } else {
        return None;
    };
    // SAFETY: `at` is a writable page of this program's, and the code is
    // shorter than a page.
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), at, bytes.len()) };
    Some(bytes.len())
}

/// Runs the code at `at` (made code by the caller).
fn run(at: *mut u8) -> u32 {
    // SAFETY: `at` holds a whole function of this CPU's, `return VALUE`,
    // in a page the kernel made read-and-run.
    let code: extern "C" fn() -> u32 = unsafe { core::mem::transmute(at) };
    code()
}

fn main() -> i64 {
    let jit = taaj::bootstrap();
    let page = taaj::page_size();
    let Ok(memory) = taaj::memory_reserve(2 * page, true) else {
        println!("[jitrun] FAILED: no memory reserved");
        return 1;
    };
    // SAFETY: the second page of the two reserved.
    let second = unsafe { memory.add(page as usize) };
    if write_return(memory, 42).is_none() {
        println!("[jitrun] no machine code for this CPU: nothing checked");
        return 0;
    }
    let status = if jit == 0 { without(memory, page) } else { with(jit, memory, second, page) };
    let _ = taaj::memory_unmap(memory);
    status
}

/// The checks with the jit handle; 0, or the failed check's number.
fn with(jit: taaj::Handle, memory: *mut u8, second: *mut u8, page: u64) -> i64 {
    let check = |n: i64, good: bool, what: &str| -> Result<(), i64> {
        if good {
            Ok(())
        } else {
            println!("[jitrun] FAILED ({n}): {what}");
            Err(n)
        }
    };
    let steps = || -> Result<(), i64> {
        // 0 is never a handle; jit + 64 is past every one this holds.
        for wrong in [0, jit + 64] {
            check(10, taaj::memory_protect_code(memory, page, wrong) == Err(Error::AccessDenied), "code made with a handle that is not the jit handle")?;
        }
        // The code's bytes, as written.
        let mut written = [0u8; 8];
        let length = write_return(written.as_mut_ptr(), 42).unwrap_or(0);
        let reads = || {
            // SAFETY: the first page, readable as read-write and as code.
            unsafe { core::slice::from_raw_parts(memory, length) }
        };
        check(11, reads() == &written[..length], "the refusals changed the page")?;
        check(12, taaj::memory_protect_code(memory, page, jit).is_ok(), "read-write to code refused")?;
        check(13, run(memory) == 42, "the code written did not return 42")?;
        check(14, reads() == &written[..length], "the code does not read back as written")?;
        // One way: never out of code again.
        for access in [abi::access::READ_WRITE, abi::access::READ, abi::access::NONE] {
            check(15, taaj::memory_protect(memory, page, access) == Err(Error::AccessDenied), "code made writable, read-only or none again")?;
        }
        check(16, taaj::memory_protect(memory, page, abi::access::READ_EXECUTE + 1) == Err(Error::InvalidArgument), "an access past the four taken")?;
        check(17, run(memory) == 42, "the code changed")?;
        // Read-only first, then code.
        write_return(second, 7);
        check(18, taaj::memory_protect(second, page, abi::access::READ).is_ok(), "read-write to read-only refused")?;
        check(19, taaj::memory_protect_code(second, page, jit).is_ok(), "read-only to code refused")?;
        check(20, run(second) == 7, "the second page's code did not return 7")?;
        Ok(())
    };
    match steps() {
        Ok(()) => {
            println!("[jitrun] code written at run time ran: 42 (from read-write) and 7 (from read-only); it stayed code; other handles refused");
            0
        }
        Err(n) => n,
    }
}

/// The checks without it.
fn without(memory: *mut u8, page: u64) -> i64 {
    for handle in 0..64 {
        if taaj::memory_protect_code(memory, page, handle) != Err(Error::AccessDenied) {
            println!("[jitrun] FAILED (30): code made with handle {handle}, and no jit handle held");
            return 30;
        }
    }
    // Still the program's to write.
    // SAFETY: reserved read-write, and never made anything else.
    unsafe { memory.add(100).write_volatile(1) };
    println!("[jitrun] without the jit handle READ_EXECUTE refused with every handle below 64");
    0
}
