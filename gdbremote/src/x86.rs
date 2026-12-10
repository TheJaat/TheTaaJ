//! x86-64 instructions, as far as single-stepping needs them: how long
//! each is, and where it can go next (Intel's SDM volume 2, chapter 2
//! and appendix A). Prefixes, REX, VEX and EVEX, the one-byte map and
//! the 0F, 0F38 and 0F3A maps, ModRM, SIB, displacements and
//! immediates - in 64-bit mode only.
//!
//! What a step cannot follow - far jumps and calls, `iret`, `int n` - is
//! `Flow::Unknown`, and the step is refused rather than guessed.

/// Where an operand is: a register (0 rax, 1 rcx, 2 rdx, 3 rbx, 4 rsp,
/// 5 rbp, 6 rsi, 7 rdi, 8-15 r8-r15), or memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operand {
    Register(u8),
    Memory {
        base: Option<u8>,
        /// The index register and its scale (1, 2, 4, 8).
        index: Option<(u8, u8)>,
        displacement: i64,
        /// Relative to the next instruction (rip-relative).
        rip: bool,
        /// An fs or gs override (0x64, 0x65): their bases are not known
        /// here.
        segment: Option<u8>,
        /// Under a 0x67 prefix: 32-bit addressing.
        address32: bool,
    },
}

/// Where an instruction goes next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    /// The next instruction.
    Next,
    /// Relative, always: jmp.
    Jump(i64),
    /// Relative, or the next: jcc, loop, jrcxz.
    Branch(i64),
    /// Relative: call.
    Call(i64),
    /// To the address at the stack's top: ret.
    Return,
    /// To an operand's value: jmp and call through a register or memory.
    JumpTo(Operand),
    CallTo(Operand),
    /// Anywhere: far transfers, iret, int n.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instruction {
    pub length: usize,
    pub flow: Flow,
}

/// The longest an instruction may be.
pub const LONGEST: usize = 15;

/// An immediate's size.
#[derive(Clone, Copy)]
enum Imm {
    None,
    Byte,
    Word,
    /// 16 or 32 bits, by the operand size.
    Z,
    /// B8-BF: 16, 32 or 64 bits.
    V,
    /// A0-A3: an address, 8 bytes (4 under 0x67).
    Offset,
    /// enter: a word and a byte.
    Enter,
}

/// The one-byte map: whether a ModRM follows, and the immediate. None
/// for what is not an instruction in 64-bit mode (and the prefixes,
/// which are taken before).
fn one_byte(op: u8) -> Option<(bool, Imm)> {
    use Imm::*;
    Some(match op {
        0x06 | 0x07 | 0x0e | 0x16 | 0x17 | 0x1e | 0x1f | 0x27 | 0x2f | 0x37 | 0x3f | 0x60 | 0x61 | 0x82 | 0x9a | 0xce | 0xd4 | 0xd5 | 0xd6 | 0xea => return Option::None,
        // The arithmetic rows: r/m forms, then AL/eAX with an immediate.
        0x00..=0x3f => match op & 7 {
            0..=3 => (true, None),
            4 => (false, Byte),
            5 => (false, Z),
            _ => return Option::None,
        },
        0x40..=0x4f => return Option::None,
        0x50..=0x5f => (false, None),
        0x63 => (true, None),
        0x68 => (false, Z),
        0x69 => (true, Z),
        0x6a => (false, Byte),
        0x6b => (true, Byte),
        0x6c..=0x6f => (false, None),
        0x70..=0x7f => (false, Byte),
        0x80 | 0x83 => (true, Byte),
        0x81 => (true, Z),
        0x84..=0x8f => (true, None),
        0x90..=0x9f => (false, None),
        0xa0..=0xa3 => (false, Offset),
        0xa4..=0xa7 | 0xaa..=0xaf => (false, None),
        0xa8 => (false, Byte),
        0xa9 => (false, Z),
        0xb0..=0xb7 => (false, Byte),
        0xb8..=0xbf => (false, V),
        0xc0 | 0xc1 | 0xc6 => (true, Byte),
        0xc2 | 0xca => (false, Word),
        0xc3 | 0xc9 | 0xcb | 0xcc | 0xcf => (false, None),
        0xc7 => (true, Z),
        0xc8 => (false, Enter),
        0xcd => (false, Byte),
        0xd0..=0xd3 | 0xd8..=0xdf => (true, None),
        0xd7 => (false, None),
        0xe0..=0xe7 | 0xeb => (false, Byte),
        // call and jmp rel32: 32 bits in 64-bit mode, 0x66 or not.
        0xe8 | 0xe9 => (false, Imm::Z),
        0xec..=0xef | 0xf1 | 0xf4 | 0xf5 | 0xf8..=0xfd => (false, None),
        0xf6 | 0xf7 | 0xfe | 0xff => (true, None),
        _ => return Option::None,
    })
}

/// The 0F map: whether a ModRM follows, and an immediate byte's size.
fn two_byte(op: u8) -> (bool, usize) {
    match op {
        0x05..=0x09 | 0x0b | 0x0e | 0x30..=0x37 | 0x77 | 0xa0..=0xa2 | 0xa8..=0xaa | 0xc8..=0xcf => (false, 0),
        // jcc rel32.
        0x80..=0x8f => (false, 4),
        0x70..=0x73 | 0xa4 | 0xac | 0xba | 0xc2 | 0xc4..=0xc6 => (true, 1),
        // 3DNow!: a ModRM, then the operation as a byte.
        0x0f => (true, 1),
        _ => (true, 0),
    }
}

/// A ModRM (and SIB and displacement) at `at`: its length, its reg
/// field (with REX.R) and the operand its r/m names.
fn modrm(code: &[u8], at: usize, rex: u8, segment: Option<u8>, address32: bool) -> Option<(usize, u8, Operand)> {
    let byte = *code.get(at)?;
    let mode = byte >> 6;
    let reg = (byte >> 3) & 7 | (rex & 4) << 1;
    let rm = byte & 7;
    if mode == 3 {
        return Some((1, reg, Operand::Register(rm | (rex & 1) << 3)));
    }
    let mut length = 1;
    let mut base = Some(rm | (rex & 1) << 3);
    let mut index = None;
    let mut rip = false;
    let mut size = match mode {
        0 => 0,
        1 => 1,
        _ => 4,
    };
    if rm == 4 {
        let sib = *code.get(at + 1)?;
        length += 1;
        let which = (sib >> 3) & 7 | (rex & 2) << 2;
        // rsp as the index (without REX.X) is "none"; r12 is an index.
        if which != 4 {
            index = Some((which, 1 << (sib >> 6)));
        }
        base = Some(sib & 7 | (rex & 1) << 3);
        if sib & 7 == 5 && mode == 0 {
            base = None;
            size = 4;
        }
    } else if rm == 5 && mode == 0 {
        base = None;
        rip = true;
        size = 4;
    }
    let bytes = code.get(at + length..at + length + size)?;
    let displacement = match size {
        0 => 0,
        1 => i64::from(bytes[0] as i8),
        _ => i64::from(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])),
    };
    Some((length + size, reg, Operand::Memory { base, index, displacement, rip, segment, address32 }))
}

fn signed(bytes: &[u8]) -> i64 {
    match bytes.len() {
        1 => i64::from(bytes[0] as i8),
        2 => i64::from(i16::from_le_bytes([bytes[0], bytes[1]])),
        4 => i64::from(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])),
        _ => 0,
    }
}

/// Decodes the instruction at the start of `code` (up to `LONGEST`
/// bytes). None for bytes that are not one, or are cut off.
pub fn decode(code: &[u8]) -> Option<Instruction> {
    let code = &code[..code.len().min(LONGEST)];
    let mut at = 0;
    let mut operand16 = false;
    let mut address32 = false;
    let mut segment = None;
    loop {
        match *code.get(at)? {
            0x66 => operand16 = true,
            0x67 => address32 = true,
            prefix @ (0x64 | 0x65) => segment = Some(prefix),
            0x2e | 0x36 | 0x3e | 0x26 | 0xf0 | 0xf2 | 0xf3 => {}
            _ => break,
        }
        at += 1;
    }
    let mut rex = 0;
    if let Some(&byte @ 0x40..=0x4f) = code.get(at) {
        rex = byte;
        at += 1;
    }
    let z = if operand16 { 2 } else { 4 };
    let op = *code.get(at)?;
    at += 1;
    // VEX (C4, C5) and EVEX (62): their maps, ModRM, an imm8 in map 3 and
    // for the few of map 1 that have one. Never a jump.
    let vex = match op {
        0xc5 => Some((1u8, 1)),
        0xc4 => Some((code.get(at)? & 0x1f, 2)),
        0x62 => Some((code.get(at)? & 7, 3)),
        _ => None,
    };
    if let Some((map, extra)) = vex {
        at += extra;
        let op = *code.get(at)?;
        at += 1;
        // vzeroupper and vzeroall: no ModRM.
        if map == 1 && op == 0x77 {
            return Some(Instruction { length: at, flow: Flow::Next });
        }
        let (length, _, _) = modrm(code, at, 0, segment, address32)?;
        at += length;
        let immediate = match map {
            3 => 1,
            1 if matches!(op, 0x70..=0x73 | 0xc2 | 0xc4..=0xc6) => 1,
            1..=3 | 5 | 6 => 0,
            _ => return None,
        };
        at += immediate;
        return (at <= code.len()).then_some(Instruction { length: at, flow: Flow::Next });
    }
    if op == 0x0f {
        let second = *code.get(at)?;
        at += 1;
        let (has_modrm, immediate) = match second {
            0x38 => {
                at += 1;
                (true, 0)
            }
            0x3a => {
                at += 1;
                (true, 1)
            }
            _ => two_byte(second),
        };
        if has_modrm {
            at += modrm(code, at, rex, segment, address32)?.0;
        }
        let value = code.get(at..at + immediate)?;
        at += immediate;
        let flow = match second {
            0x80..=0x8f => Flow::Branch(signed(value)),
            // sysret, and the far ones: not a program's.
            0x07 | 0x34 | 0x35 => Flow::Unknown,
            _ => Flow::Next,
        };
        return Some(Instruction { length: at, flow });
    }
    let (has_modrm, immediate) = one_byte(op)?;
    let mut operand = None;
    let mut reg = 0;
    if has_modrm {
        let (length, r, o) = modrm(code, at, rex, segment, address32)?;
        at += length;
        reg = r & 7;
        operand = Some(o);
    }
    let size = match immediate {
        Imm::None => 0,
        Imm::Byte => 1,
        Imm::Word => 2,
        Imm::Z => {
            if matches!(op, 0xe8 | 0xe9) {
                4
            } else {
                z
            }
        }
        Imm::V => {
            if rex & 8 != 0 {
                8
            } else {
                z
            }
        }
        Imm::Offset => {
            if address32 {
                4
            } else {
                8
            }
        }
        Imm::Enter => 3,
    };
    // test r/m, imm: only F6 and F7 with reg 0 or 1 have one.
    let size = match op {
        0xf6 if reg <= 1 => 1,
        0xf7 if reg <= 1 => z,
        _ => size,
    };
    let value = code.get(at..at + size)?;
    at += size;
    let flow = match op {
        0x70..=0x7f | 0xe0..=0xe3 => Flow::Branch(signed(value)),
        0xeb | 0xe9 => Flow::Jump(signed(value)),
        0xe8 => Flow::Call(signed(value)),
        0xc2 | 0xc3 => Flow::Return,
        0xca | 0xcb | 0xcd | 0xcf => Flow::Unknown,
        0xff => match (reg, operand) {
            (2, Some(operand)) => Flow::CallTo(operand),
            (4, Some(operand)) => Flow::JumpTo(operand),
            (3 | 5, _) => Flow::Unknown,
            _ => Flow::Next,
        },
        _ => Flow::Next,
    };
    Some(Instruction { length: at, flow })
}

/// Where the instruction at `pc` can go next: one place or, for a
/// conditional branch, two. `register` gives a register's value by its
/// x86 number; `read` a word of memory. None if it cannot be known.
pub fn next(code: &[u8], pc: u64, register: impl Fn(u8) -> u64, read: impl Fn(u64) -> Option<u64>) -> Option<alloc::vec::Vec<u64>> {
    let instruction = decode(code)?;
    let after = pc.wrapping_add(instruction.length as u64);
    let relative = |offset: i64| after.wrapping_add(offset as u64);
    let value = |operand: Operand| -> Option<u64> {
        match operand {
            Operand::Register(n) => Some(register(n)),
            Operand::Memory { base, index, displacement, rip, segment, address32 } => {
                if segment.is_some() {
                    return None;
                }
                let mut address = if rip { after } else { base.map_or(0, &register) };
                if let Some((n, scale)) = index {
                    address = address.wrapping_add(register(n).wrapping_mul(u64::from(scale)));
                }
                address = address.wrapping_add(displacement as u64);
                if address32 {
                    address &= 0xffff_ffff;
                }
                read(address)
            }
        }
    };
    Some(match instruction.flow {
        Flow::Next => alloc::vec![after],
        Flow::Jump(offset) | Flow::Call(offset) => alloc::vec![relative(offset)],
        Flow::Branch(offset) => alloc::vec![after, relative(offset)],
        Flow::Return => alloc::vec![read(register(4))?],
        Flow::JumpTo(operand) | Flow::CallTo(operand) => alloc::vec![value(operand)?],
        Flow::Unknown => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn length(bytes: &[u8]) -> usize {
        decode(bytes).unwrap_or_else(|| panic!("{bytes:02x?}")).length
    }

    #[test]
    fn lengths_of_everyday_instructions() {
        for (bytes, n) in [
            (&[0x90][..], 1),                                                   // nop
            (&[0x55], 1),                                                       // push rbp
            (&[0x48, 0x89, 0xe5], 3),                                           // mov rbp, rsp
            (&[0x48, 0x83, 0xec, 0x20], 4),                                     // sub rsp, 32
            (&[0x48, 0x81, 0xec, 0x00, 0x01, 0x00, 0x00], 7),                   // sub rsp, 256
            (&[0x8b, 0x45, 0xfc], 3),                                           // mov eax, [rbp-4]
            (&[0x48, 0x8b, 0x05, 1, 2, 3, 4], 7),                               // mov rax, [rip+x]
            (&[0x8b, 0x04, 0x24], 3),                                           // mov eax, [rsp]
            (&[0x8b, 0x44, 0x24, 0x08], 4),                                     // mov eax, [rsp+8]
            (&[0x8b, 0x04, 0x25, 1, 2, 3, 4], 7),                               // mov eax, [abs32]
            (&[0x48, 0xb8, 1, 2, 3, 4, 5, 6, 7, 8], 10),                        // movabs rax, imm64
            (&[0xb8, 1, 2, 3, 4], 5),                                           // mov eax, imm32
            (&[0x66, 0xb8, 1, 2], 4),                                           // mov ax, imm16
            (&[0xc7, 0x45, 0xfc, 1, 0, 0, 0], 7),                               // mov dword [rbp-4], 1
            (&[0x66, 0xc7, 0x45, 0xfc, 1, 0], 6),                               // mov word [rbp-4], 1
            (&[0xf6, 0xc1, 0x01], 3),                                           // test cl, 1
            (&[0xf7, 0xc1, 1, 0, 0, 0], 6),                                     // test ecx, 1
            (&[0xf7, 0xd9], 2),                                                 // neg ecx: no immediate
            (&[0x0f, 0xb6, 0xc0], 3),                                           // movzx eax, al
            (&[0x0f, 0x05], 2),                                                 // syscall
            (&[0x0f, 0x1f, 0x44, 0x00, 0x00], 5),                               // nop dword [rax+rax]
            (&[0x66, 0x0f, 0x1f, 0x84, 0x00, 0, 0, 0, 0], 9),                   // the long nop
            (&[0xf3, 0x0f, 0x1e, 0xfa], 4),                                     // endbr64
            (&[0x66, 0x0f, 0x6f, 0x05, 1, 2, 3, 4], 8),                         // movdqa xmm0, [rip+x]
            (&[0x66, 0x0f, 0x3a, 0x0f, 0xc1, 0x08], 6),                         // palignr xmm0, xmm1, 8
            (&[0x66, 0x0f, 0x38, 0x00, 0xc1], 5),                               // pshufb xmm0, xmm1
            (&[0x66, 0x0f, 0x70, 0xc0, 0x00], 5),                               // pshufd xmm0, xmm0, 0
            (&[0xc5, 0xfd, 0x6f, 0x06], 4),                                     // vmovdqa ymm0, [rsi]
            (&[0xc4, 0xe2, 0x7d, 0x78, 0xc0], 5),                               // vpbroadcastb ymm0, xmm0
            (&[0xc4, 0xe3, 0x7d, 0x39, 0xc1, 0x01], 6),                         // vextracti128 xmm1, ymm0, 1
            (&[0xc5, 0xf8, 0x77], 3),                                           // vzeroupper
            (&[0x62, 0xf1, 0x7d, 0x48, 0x6f, 0x06], 6),                         // vmovdqa32 zmm0, [rsi]
            (&[0xf3, 0x48, 0xa5], 3),                                           // rep movsq
            (&[0xa1, 1, 2, 3, 4, 5, 6, 7, 8], 9),                               // mov eax, [moffs64]
            (&[0xc8, 0x10, 0x00, 0x00], 4),                                     // enter 16, 0
            (&[0xc2, 0x08, 0x00], 3),                                           // ret 8
            (&[0xd9, 0xee], 2),                                                 // fldz
            (&[0x42, 0x8b, 0x04, 0xa0], 4),                                     // mov eax, [rax+r12*4]
        ] {
            assert_eq!(length(bytes), n, "{bytes:02x?}");
        }
    }

    #[test]
    fn cut_off_or_not_instructions() {
        for bytes in [&[][..], &[0x48], &[0x0f], &[0xb8, 1, 2], &[0x8b, 0x44], &[0x8b, 0x04], &[0x66; 15], &[0xc4, 0xe2], &[0xe8, 0, 0], &[0x06], &[0x40, 0x40]] {
            assert!(decode(bytes).is_none(), "{bytes:02x?}");
        }
    }

    #[test]
    fn where_jumps_go() {
        // rax = 0x1000, rsp = 0x7000 holding 0x401234; [0x2000] = 0x405000.
        let register = |n: u8| match n {
            0 => 0x1000,
            4 => 0x7000,
            1 => 2,
            _ => 0,
        };
        let read = |address: u64| match address {
            0x7000 => Some(0x401234),
            0x2000 => Some(0x405000),
            0x1010 => Some(0x406000),
            _ => None,
        };
        let pc = 0x400000;
        let at = |bytes: &[u8]| next(bytes, pc, register, read);
        assert_eq!(at(&[0x90]), Some(alloc::vec![0x400001]));
        assert_eq!(at(&[0xeb, 0xfe]), Some(alloc::vec![0x400000]), "jmp to itself");
        assert_eq!(at(&[0xe9, 0x10, 0, 0, 0]), Some(alloc::vec![0x400015]));
        assert_eq!(at(&[0x74, 0x05]), Some(alloc::vec![0x400002, 0x400007]), "je: both ways");
        assert_eq!(at(&[0x0f, 0x85, 0xf0, 0xff, 0xff, 0xff]), Some(alloc::vec![0x400006, 0x3ffff6]), "jne rel32 back");
        assert_eq!(at(&[0xe8, 0x00, 0x10, 0, 0]), Some(alloc::vec![0x401005]), "call: into it");
        assert_eq!(at(&[0xc3]), Some(alloc::vec![0x401234]), "ret: the stack's top");
        assert_eq!(at(&[0xff, 0xe0]), Some(alloc::vec![0x1000]), "jmp rax");
        assert_eq!(at(&[0xff, 0x50, 0x10]), Some(alloc::vec![0x406000]), "call [rax+16]");
        assert_eq!(at(&[0xff, 0x24, 0x8d, 0xf8, 0x1f, 0, 0]), Some(alloc::vec![0x405000]), "jmp [rcx*4+0x1ff8]");
        assert_eq!(at(&[0xff, 0x15, 0x00, 0x00, 0x10, 0x00]), None, "call [rip+0x100000]: not readable here");
        assert_eq!(at(&[0xff, 0x15, 0xfa, 0x1f, 0xc0, 0xff]), Some(alloc::vec![0x405000]), "call [rip-0x3fe006]: [0x2000]");
        assert_eq!(at(&[0x64, 0xff, 0x20]), None, "jmp fs:[rax]: fs's base unknown");
        assert_eq!(at(&[0xcd, 0x80]), None, "int 0x80");
        assert_eq!(at(&[0x0f, 0x05]), Some(alloc::vec![0x400002]), "syscall comes back after itself");
        // What a step cannot follow; and the rarer encodings.
        assert_eq!(at(&[0xcb]), None, "far ret");
        assert_eq!(at(&[0x48, 0x0f, 0x07]), None, "sysret");
        assert_eq!(at(&[0xff, 0x28]), None, "jmp far [rax]");
        assert_eq!(at(&[0x66, 0xe9, 0x10, 0x00, 0x00, 0x00]), Some(alloc::vec![0x400016]), "jmp rel32 under 0x66: still 32 bits");
        assert_eq!(at(&[0x67, 0xff, 0x20]), None, "jmp [eax]: [0x1000] not readable here");
        assert_eq!(at(&[0x67, 0xff, 0x60, 0x10]), Some(alloc::vec![0x406000]), "jmp [eax+16], 32-bit addressing");
        assert_eq!(at(&[0xfe, 0xc0]), Some(alloc::vec![0x400002]), "inc al: FE is no jump");
        assert_eq!(length(&[0x66, 0x6b, 0xc0, 0x05]), 4, "imul ax, ax, 5");
        assert_eq!(length(&[0x6c]), 1, "insb");
        assert_eq!(length(&[0xd7]), 1, "xlat");
        assert_eq!(length(&[0x0f, 0x0f, 0xc1, 0xb4]), 4, "3DNow!");
        assert!(decode(&[0xc4, 0xe4, 0x7d, 0x00, 0xc0]).is_none(), "VEX map 4: none");
    }
}
