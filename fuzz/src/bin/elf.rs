//! The kernel's ELF reader (kernel/kernel64/src/elf.rs): every program
//! a process starts is a file anyone could have written.
#![no_main]
use kernel64::elf;

fuzz::fuzz_target!(|data: &[u8]| {
    // The user half's end, as the kernel has it. Each machine the reader
    // knows: x86_64, AArch64, RISC-V, LoongArch, and the ones whose
    // kernels do not exist yet (K172, K173) - s390x and SPARC64
    // big-endian, MIPS64 with its REL table and local GOT.
    const END: u64 = 0x0000_8000_0000_0000;
    for machine in [elf::EM_X86_64, elf::EM_AARCH64, elf::EM_RISCV, elf::EM_LOONGARCH, elf::EM_S390, elf::EM_MIPS, elf::EM_SPARCV9] {
        if let Ok(mut image) = elf::parse_for(data, END, machine) {
            // What the loader trusts: every relocation 8 aligned bytes
            // inside a segment, every segment's bytes inside the file.
            for r in &image.relocations {
                assert!(r.address % 8 == 0);
                assert!(image.segments.iter().any(|s| s.virtual_range.start <= r.address && r.address + 8 <= s.virtual_range.end));
            }
            for s in &image.segments {
                assert!(s.file_range.end <= data.len());
            }
            if image.movable && image.place(0x7_0000_0000, END).is_ok() {
                for s in &image.segments {
                    let _ = image.relocations_in(s.virtual_range.start & !(elf::PAGE - 1));
                }
            }
        }
    }
});
