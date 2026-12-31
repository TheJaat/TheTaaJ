//! Tries to read kernel memory directly. The kernel's pages lack the
//! USER bit, so the CPU refuses with a page fault - and the kernel must
//! kill this process, not fall over.

#![no_std]
#![no_main]

taaj::program!(main);

/// Where the kernel's code is: the 64-bit kernels' image, or on 32 bits
/// (K175) the image in the kernel's half of the 2/2 split, at 1 MiB of
/// physical memory - on ARMv7's `virt` 2 MiB into the RAM, which is at
/// the direct map's start (k175-armv7-2).
/// PowerPC64 (K171): radix's quadrant 3, where the image is in the
/// direct map at its physical address (4 MiB) - an address a program can
/// name, whose pages are the kernel's alone (privileged).
#[cfg(all(target_pointer_width = "64", not(any(target_arch = "powerpc64", target_arch = "loongarch64"))))]
const KERNEL_CODE: usize = 0xFFFF_FFFF_8010_0000;
/// LoongArch64 (K170): the image's first page, in the kernel's window
/// (loongarch64.rs's KERNEL_WINDOW + TEXT_OFFSET) - mapped by the
/// kernel's own tables at privilege level 0 only.
#[cfg(target_arch = "loongarch64")]
const KERNEL_CODE: usize = 0xFFFF_FFFF_8020_0000;
#[cfg(target_arch = "powerpc64")]
const KERNEL_CODE: usize = 0xC000_0000_0040_0000;
#[cfg(all(target_pointer_width = "32", not(any(target_arch = "arm", target_arch = "riscv32"))))]
const KERNEL_CODE: usize = 0x8010_0000;
/// RV32's `virt` (k175-rv32-1): the image where OpenSBI put it, 4 MiB
/// into the RAM at 2 GiB - the kernel's half's own addresses.
#[cfg(target_arch = "riscv32")]
const KERNEL_CODE: usize = 0x8040_0000;
#[cfg(target_arch = "arm")]
const KERNEL_CODE: usize = 0x8020_0000;

fn main() -> i64 {
    taaj::println!("[peek] reading the kernel's code at {KERNEL_CODE:#x}...");
    // SAFETY: none - this is meant to fault.
    let value = unsafe { (KERNEL_CODE as *const u64).read_volatile() };
    taaj::println!("[peek] FAILED: read {value:#x}");
    0
}
