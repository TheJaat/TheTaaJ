//! The kernel's ELF reader (kernel/kernel64/src/elf.rs): every program
//! a process starts is a file anyone could have written.
#![no_main]
use kernel64::elf;

fuzz::fuzz_target!(|data: &[u8]| {
    // The user half's end, as the kernel has it. Each machine the reader
    // knows: x86_64, AArch64, RISC-V, LoongArch, and the ones whose
    // kernels do not exist yet (K172, K173) - s390x and SPARC64
    // big-endian, MIPS64 with its REL table and local GOT - and i686's
    // ELF32 (k175-3), REL with the addend in a 4-byte word.
    const END: u64 = 0x0000_8000_0000_0000;
    for machine in [elf::EM_X86_64, elf::EM_AARCH64, elf::EM_RISCV, elf::EM_LOONGARCH, elf::EM_S390, elf::EM_MIPS, elf::EM_SPARCV9, elf::EM_386] {
        if let Ok(mut image) = elf::parse_for(data, END, machine) {
            // What the loader trusts: every relocation a word (8 bytes,
            // 4 in an ELF32 file), aligned, inside a segment; every
            // segment's bytes inside the file; a 32-bit program below
            // 4 GiB.
            let word = image.class.word();
            let end = END.min(image.class.address_end());
            for r in &image.relocations {
                assert!(r.address % word == 0);
                assert!(image.segments.iter().any(|s| s.virtual_range.start <= r.address && r.address + word <= s.virtual_range.end));
            }
            for s in &image.segments {
                assert!(s.file_range.end <= data.len());
                assert!(s.virtual_range.end <= end);
            }
            // A 64-bit one high, as before; a 32-bit one below 4 GiB.
            let base = if word == 4 { 0x1000_0000 } else { 0x7_0000_0000 };
            if image.movable && image.place(base, END).is_ok() {
                assert!(image.span().end <= end);
                for s in &image.segments {
                    let _ = image.relocations_in(s.virtual_range.start & !(elf::PAGE - 1));
                }
            }
        }
    }
});
