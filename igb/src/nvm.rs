//! The card's non-volatile memory: an EEPROM or flash (read a word at a
//! time through EERD) - or, on a flashless I210 and on every I211, the
//! iNVM: 64 one-time-programmed words of records. What the driver wants
//! from it is the Ethernet address (words 0-2 of its function's section)
//! and, where there is a checksum, that it is right.
//!
//! Everything here reads numbers and returns numbers: an NVM word is
//! never an index the driver follows (docs/design/igb.md).

use crate::reg;
use e1000::Bus;

/// The words the checksum covers, and what they sum to when right
/// (Linux's NVM_CHECKSUM_REG 0x3F, NVM_SUM 0xBABA).
pub const CHECKSUM_WORDS: u16 = 0x40;
pub const SUM: u16 = 0xBABA;

/// The sum of a section's 64 words: right if SUM.
pub fn checksum(words: &[u16; CHECKSUM_WORDS as usize]) -> u16 {
    words.iter().fold(0u16, |sum, &word| sum.wrapping_add(word))
}

/// Where function `function`'s section begins, on the chips that give
/// each port its own (82580, I350: Linux's NVM_82580_LAN_FUNC_OFFSET);
/// 0 on the others.
pub fn section(mac: crate::Mac, function: u8) -> u16 {
    match (mac, function) {
        (crate::Mac::I82580 | crate::Mac::I350, 1) => 0x80,
        (crate::Mac::I82580 | crate::Mac::I350, 2) => 0xC0,
        (crate::Mac::I82580 | crate::Mac::I350, 3) => 0x100,
        _ => 0,
    }
}

/// The address words 0-2 give (little-endian pairs), on an 82576's
/// second port with its last bit flipped (82576 datasheet 6.2.1: LAN1's
/// address is LAN0's with the last bit inverted).
pub fn address(words: [u16; 3], mac: crate::Mac, function: u8) -> [u8; 6] {
    let mut address = bytes(words);
    if mac == crate::Mac::I82576 && function == 1 {
        address[5] ^= 1;
    }
    address
}

/// Three NVM words as an address, each word's low byte first.
pub fn bytes(words: [u16; 3]) -> [u8; 6] {
    let [a, b, c] = words.map(u16::to_le_bytes);
    [a[0], a[1], b[0], b[1], c[0], c[1]]
}

/// An address a card may have: not a group's (bit 0 of the first byte),
/// not all zeroes. (Not all ones either: that is a group's.)
pub fn usable(address: [u8; 6]) -> bool {
    address[0] & 1 == 0 && address != [0; 6]
}

/// The alternate address's pointer (Linux's NVM_ALT_MAC_ADDR_PTR): on
/// an 82576 an OEM or blade board may give each port an address in place
/// of the one in words 0-2, at this word plus three for each function
/// (E1000_ALT_MAC_ADDRESS_OFFSET_LAN1 ...). 0 or 0xFFFF: none.
pub const ALT_POINTER: u16 = 0x37;

/// Where function `function`'s alternate address is, from the pointer
/// word: None if there is none, or if it would be past what EERD can
/// address (a pointer that lies).
pub fn alternate_at(pointer: u16, function: u8) -> Option<u16> {
    if pointer == 0 || pointer == 0xFFFF {
        return None;
    }
    let at = pointer.checked_add(3 * u16::from(function))?;
    (u32::from(at) + 2 <= reg::EERD_ADDR_MASK).then_some(at)
}

/// How long one EERD read may take, in ticks (the datasheet's
/// microseconds; Linux waits 100000 * 5 us at most).
pub const READ_WAIT: u64 = 10;

/// Why a word could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// EERD never said DONE.
    Timeout,
    /// No iNVM record for that word.
    NoRecord,
}

/// Word `address` of an EEPROM or flash, through EERD. The caller holds
/// the NVM's semaphore.
pub fn read_eerd<B: Bus>(bus: &mut B, address: u16) -> Result<u16, Error> {
    let address = u32::from(address) & reg::EERD_ADDR_MASK;
    bus.write(reg::EERD, address << reg::EERD_ADDR_SHIFT | reg::EERD_START);
    let deadline = bus.ticks() + READ_WAIT;
    loop {
        let value = bus.read(reg::EERD);
        // DONE, and for the word asked: a stale DONE of another read is
        // not taken.
        if value & reg::EERD_DONE != 0 && (value >> reg::EERD_ADDR_SHIFT) & reg::EERD_ADDR_MASK == address {
            return Ok((value >> reg::EERD_DATA_SHIFT) as u16);
        }
        if bus.ticks() >= deadline {
            return Err(Error::Timeout);
        }
        bus.pause();
    }
}

/// The iNVM's record types (I210 datasheet 6.3; Linux's
/// E1000_INVM_*_STRUCTURE): the end (nothing written from here), a word
/// the hardware loads, a register it loads (one more word of data), a
/// PHY register (no more), an RSA key's hash (eight more). The type is a
/// word's bits 2:0.
pub const INVM_END: u32 = 0;
pub const INVM_WORD: u32 = 1;
pub const INVM_CSR: u32 = 2;
pub const INVM_PHY: u32 = 3;
pub const INVM_RSA: u32 = 4;
/// Words a record takes after its first.
const fn invm_more(kind: u32) -> usize {
    match kind {
        INVM_CSR => 1,
        INVM_RSA => 8,
        _ => 0,
    }
}

/// NVM word `address` from the iNVM's words `invm` (as read from
/// INVM_DATA): the first word-autoload record for it - as Linux and
/// FreeBSD take it. The walk is bounded by the 64 words whatever the
/// records say: a record whose data would run past the end ends it.
pub fn invm_word(invm: &[u32; reg::INVM_WORDS], address: u16) -> Result<u16, Error> {
    let mut at = 0;
    while at < invm.len() {
        let word = invm[at];
        let kind = word & 0x7;
        if kind == INVM_END {
            break;
        }
        if kind == INVM_WORD && ((word >> 9) & 0x7F) as u16 == address {
            return Ok((word >> 16) as u16);
        }
        at += 1 + invm_more(kind);
    }
    Err(Error::NoRecord)
}

/// Reads the 64 iNVM words.
pub fn read_invm<B: Bus>(bus: &mut B) -> [u32; reg::INVM_WORDS] {
    core::array::from_fn(|n| bus.read(reg::invm_data(n)))
}
