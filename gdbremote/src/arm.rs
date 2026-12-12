//! AArch64 instructions, as far as single-stepping needs them: where one
//! goes next (Arm ARM, C4.1 and C6). Every instruction is four bytes;
//! only branches go elsewhere.

use alloc::vec::Vec;

fn signed(value: u32, bits: u32) -> i64 {
    let shift = 32 - bits;
    i64::from(((value << shift) as i32) >> shift)
}

/// Where the instruction `word` at `pc` can go next. `register` gives
/// x0 to x30. None for an instruction a step cannot follow (eret and
/// the like, which a program does not have).
pub fn next(word: u32, pc: u64, register: impl Fn(u8) -> u64) -> Option<Vec<u64>> {
    let after = pc.wrapping_add(4);
    let relative = |offset: i64| pc.wrapping_add((offset * 4) as u64);
    // B, BL: imm26.
    if word & 0x7c00_0000 == 0x1400_0000 {
        return Some(alloc::vec![relative(signed(word & 0x03ff_ffff, 26))]);
    }
    // B.cond (imm19), CBZ and CBNZ (imm19), TBZ and TBNZ (imm14): taken
    // or not.
    if word & 0xff00_0010 == 0x5400_0000 || word & 0x7e00_0000 == 0x3400_0000 {
        return Some(alloc::vec![after, relative(signed((word >> 5) & 0x7_ffff, 19))]);
    }
    if word & 0x7e00_0000 == 0x3600_0000 {
        return Some(alloc::vec![after, relative(signed((word >> 5) & 0x3fff, 14))]);
    }
    // BR, BLR, RET: to a register (x30 for a plain RET).
    if matches!(word & 0xffff_fc1f, 0xd61f_0000 | 0xd63f_0000 | 0xd65f_0000) {
        let n = ((word >> 5) & 31) as u8;
        return (n != 31).then(|| alloc::vec![register(n)]);
    }
    // ERET, DRPS and the pointer-authenticated branches: not followed.
    if word & 0xfe00_0000 == 0xd600_0000 {
        return None;
    }
    Some(alloc::vec![after])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_branches_go() {
        let pc = 0x40_0000;
        let register = |n: u8| u64::from(n) * 0x1000;
        // Encodings from llvm-mc --triple=aarch64.
        assert_eq!(next(0xd503_201f, pc, register), Some(alloc::vec![pc + 4]), "nop");
        assert_eq!(next(0x1400_0004, pc, register), Some(alloc::vec![pc + 16]), "b .+16");
        assert_eq!(next(0x17ff_fffe, pc, register), Some(alloc::vec![pc - 8]), "b .-8");
        assert_eq!(next(0x9400_0010, pc, register), Some(alloc::vec![pc + 64]), "bl .+64");
        assert_eq!(next(0x5400_0080, pc, register), Some(alloc::vec![pc + 4, pc + 16]), "b.eq .+16");
        assert_eq!(next(0xb400_0040, pc, register), Some(alloc::vec![pc + 4, pc + 8]), "cbz x0, .+8");
        assert_eq!(next(0x3500_0060, pc, register), Some(alloc::vec![pc + 4, pc + 12]), "cbnz w0, .+12");
        assert_eq!(next(0x3600_0040, pc, register), Some(alloc::vec![pc + 4, pc + 8]), "tbz w0, #0, .+8");
        assert_eq!(next(0xb7f8_0040, pc, register), Some(alloc::vec![pc + 4, pc + 8]), "tbnz x0, #63, .+8");
        assert_eq!(next(0xd61f_0020, pc, register), Some(alloc::vec![0x1000]), "br x1");
        assert_eq!(next(0xd63f_0040, pc, register), Some(alloc::vec![0x2000]), "blr x2");
        assert_eq!(next(0xd65f_03c0, pc, register), Some(alloc::vec![30 * 0x1000]), "ret");
        assert_eq!(next(0xd69f_03e0, pc, register), None, "eret");
        assert_eq!(next(0x8b02_0020, pc, register), Some(alloc::vec![pc + 4]), "add x0, x1, x2");
    }
}
