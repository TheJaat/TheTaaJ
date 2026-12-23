//! The bond table's form on disk (bt-bond-1, K219): what `le::Central`
//! keeps of each paired device, as bytes btd hands to the keyring to be
//! sealed (AEAD) in a file, and read back strictly.
//!
//! The keyring's seal says the bytes are the ones this host wrote, so
//! `decode` is not the only line of defence; it is strict all the same.
//! A seal key that leaks, a file from an older build, or a bug in what
//! wrote it must give no table at all rather than a wrong one: a bond
//! taken wrongly is a device that can type into this host. So `decode`
//! takes exactly what `encode` makes, and nothing else - every byte
//! has its one meaning, every unused byte must be zero, and a blob that
//! decodes encodes back to the same bytes (the tests and the fuzz
//! target check it).
//!
//! The layout, all fixed-size, multi-byte values as on the air (little
//! endian, addresses least significant byte first):
//!
//! ```text
//! header, 8 bytes:
//!   0..4    magic and version: "TBB" 0x01
//!   4       count of entries, 0..=le::BONDS
//!   5..8    zero
//! entry, ENTRY bytes (56), `count` of them:
//!   0..6    the peer's address as connected to
//!   6       its type: 0 public, 1 random
//!   7       flags: bit 0 authenticated, bit 1 bonding (always set),
//!           bit 2 has IRK, bit 3 has identity address; others zero
//!   8       method: 0 Just Works, 1 Numeric Comparison, 2 Passkey Entry
//!   9       Passkey Entry's: bit 0 initiator shows, bit 1 typed by both
//!           (not both); zero for the other methods
//!   10..26  the LTK
//!   26..42  the peer's IRK; zero if none
//!   42..48  the peer's identity address; zero if none
//!   48      its type: 0 public, 1 random (then random static: its top
//!           two bits 11, as smp.rs takes one); zero if none
//!   49..56  zero
//! ```
//!
//! The whole blob is `8 + count * 56` bytes exactly: `ENCODED_MAX` (456)
//! for a full table.
//!
//! Also refused: `authenticated` other than what the method gives
//! (`Method::authenticated`, as smp.rs sets it), and two entries for
//! one device - as `Stored::matches` sees it, by address, identity
//! address or IRK - which `le::Central` never keeps.
//!
//! Only bonds (`bonding`) are kept: a pairing whose keys were for one
//! link is not written (`le::Central` never stores one either).
//!
//! The keys: `encode` builds each entry in a buffer of its own and wipes
//! it after; `decode`, failing part way, wipes the keys it had already
//! put in `out` before leaving it all None.

use crate::le::{Stored, BONDS};
use crate::smp::{self, Bond, Method, Secret};

/// The magic and version.
pub const MAGIC: [u8; 4] = *b"TBB\x01";
/// The header's length.
pub const HEADER: usize = 8;
/// One entry's length.
pub const ENTRY: usize = 56;
/// A full table's length.
pub const ENCODED_MAX: usize = HEADER + BONDS * ENTRY;

mod flag {
    pub const AUTHENTICATED: u8 = 0x01;
    pub const BONDING: u8 = 0x02;
    pub const IRK: u8 = 0x04;
    pub const IDENTITY: u8 = 0x08;
    pub const ALL: u8 = 0x0F;
}

mod method {
    pub const JUST_WORKS: u8 = 0;
    pub const NUMERIC_COMPARISON: u8 = 1;
    pub const PASSKEY: u8 = 2;
    pub const INITIATOR_SHOWS: u8 = 0x01;
    pub const TYPED_BY_BOTH: u8 = 0x02;
}

/// Zeros over a secret, not taken out as a dead store (smp.rs's way).
fn wipe(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: a valid, aligned, exclusive reference to a byte.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

/// Wipes a bond's keys.
fn wipe_stored(stored: &mut Stored) {
    wipe(&mut stored.bond.ltk.0);
    if let Some(Secret(irk)) = stored.bond.peer_irk.as_mut() {
        wipe(irk);
    }
}

/// Whether two bonds are for one device (`le::Central::keep`'s test,
/// both ways).
fn same_device(a: &Stored, b: &Stored) -> bool {
    let one_way = |x: &Stored, y: &Stored| x.matches(&y.peer) || y.bond.peer_identity.is_some_and(|id| x.matches(&id));
    one_way(a, b) || one_way(b, a)
}

/// Whether an identity address is one: public, or random static.
fn identity_valid(address: &smp::Address) -> bool {
    !address.random || address.bytes[5] >> 6 == 0b11
}

/// Whether a bond is one this format holds, as `decode` would take it.
fn valid(stored: &Stored) -> bool {
    let bond = &stored.bond;
    bond.bonding
        && bond.authenticated == bond.method.authenticated()
        && !matches!(bond.method, Method::Passkey { initiator_shows: true, typed_by_both: true })
        && bond.peer_identity.as_ref().map_or(true, identity_valid)
}

/// Writes the bonds (those with `bonding`) to `out`; the length written.
/// None, and nothing written, if `out` is too short, more than `BONDS`
/// are to be written, two are for one device, or one is not a bond this
/// format holds (its `authenticated` not its method's, a private
/// identity address).
pub fn encode(bonds: &[Stored], out: &mut [u8]) -> Option<usize> {
    let kept = || bonds.iter().filter(|s| s.bond.bonding);
    debug_assert!(bonds.iter().all(|s| s.bond.bonding), "le::Central keeps only bonds");
    let count = kept().count();
    if count > BONDS || kept().any(|s| !valid(s)) {
        return None;
    }
    for (i, a) in kept().enumerate() {
        if kept().skip(i + 1).any(|b| same_device(a, b)) {
            return None;
        }
    }
    let length = HEADER + count * ENTRY;
    let out = out.get_mut(..length)?;
    out[..HEADER].fill(0);
    out[..4].copy_from_slice(&MAGIC);
    out[4] = count as u8;
    for (i, stored) in kept().enumerate() {
        let mut entry = [0u8; ENTRY];
        write_entry(stored, &mut entry);
        out[HEADER + i * ENTRY..HEADER + (i + 1) * ENTRY].copy_from_slice(&entry);
        wipe(&mut entry);
    }
    Some(length)
}

fn write_entry(stored: &Stored, e: &mut [u8; ENTRY]) {
    let bond = &stored.bond;
    e[0..6].copy_from_slice(&stored.peer.bytes);
    e[6] = u8::from(stored.peer.random);
    let mut flags = flag::BONDING;
    if bond.authenticated {
        flags |= flag::AUTHENTICATED;
    }
    if bond.peer_irk.is_some() {
        flags |= flag::IRK;
    }
    if bond.peer_identity.is_some() {
        flags |= flag::IDENTITY;
    }
    e[7] = flags;
    (e[8], e[9]) = match bond.method {
        Method::JustWorks => (method::JUST_WORKS, 0),
        Method::NumericComparison => (method::NUMERIC_COMPARISON, 0),
        Method::Passkey { initiator_shows, typed_by_both } => {
            (method::PASSKEY, u8::from(initiator_shows) * method::INITIATOR_SHOWS | u8::from(typed_by_both) * method::TYPED_BY_BOTH)
        }
    };
    e[10..26].copy_from_slice(&bond.ltk.0);
    if let Some(Secret(irk)) = &bond.peer_irk {
        e[26..42].copy_from_slice(irk);
    }
    if let Some(id) = &bond.peer_identity {
        e[42..48].copy_from_slice(&id.bytes);
        e[48] = u8::from(id.random);
    }
}

fn read_entry(e: &[u8]) -> Option<Stored> {
    let address = |bytes: &[u8], kind: u8| -> Option<smp::Address> {
        let mut b = [0u8; 6];
        b.copy_from_slice(bytes);
        match kind {
            0 | 1 => Some(smp::Address { bytes: b, random: kind == 1 }),
            _ => None,
        }
    };
    let peer = address(&e[0..6], e[6])?;
    let flags = e[7];
    if flags & !flag::ALL != 0 || flags & flag::BONDING == 0 || e[49..ENTRY].iter().any(|&b| b != 0) {
        return None;
    }
    let method = match (e[8], e[9]) {
        (method::JUST_WORKS, 0) => Method::JustWorks,
        (method::NUMERIC_COMPARISON, 0) => Method::NumericComparison,
        (method::PASSKEY, bits @ 0..=2) => {
            Method::Passkey { initiator_shows: bits & method::INITIATOR_SHOWS != 0, typed_by_both: bits & method::TYPED_BY_BOTH != 0 }
        }
        _ => return None,
    };
    let mut ltk = [0u8; 16];
    ltk.copy_from_slice(&e[10..26]);
    let irk = &e[26..42];
    let peer_irk = if flags & flag::IRK != 0 {
        let mut k = [0u8; 16];
        k.copy_from_slice(irk);
        Some(Secret(k))
    } else if irk.iter().any(|&b| b != 0) {
        return None;
    } else {
        None
    };
    let peer_identity = if flags & flag::IDENTITY != 0 {
        Some(address(&e[42..48], e[48])?)
    } else if e[42..49].iter().any(|&b| b != 0) {
        return None;
    } else {
        None
    };
    let stored = Stored {
        peer,
        bond: Bond { ltk: Secret(ltk), authenticated: flags & flag::AUTHENTICATED != 0, method, bonding: true, peer_irk, peer_identity },
    };
    wipe(&mut ltk);
    if !valid(&stored) {
        let mut stored = stored;
        wipe_stored(&mut stored);
        return None;
    }
    Some(stored)
}

/// Reads a table `encode` wrote into `out`; the count. None, and `out`
/// all None, for anything else: a wrong magic or version, a count past
/// `BONDS`, a length not the count's, any entry not one `encode` would
/// write, or two entries for one device. `out` is emptied first (the
/// keys of any bond in it wiped).
pub fn decode(bytes: &[u8], out: &mut [Option<Stored>; BONDS]) -> Option<usize> {
    clear(out);
    let count = read(bytes, out);
    if count.is_none() {
        clear(out);
    }
    count
}

/// Wipes the keys of every bond in `out`, then empties it.
fn clear(out: &mut [Option<Stored>; BONDS]) {
    for slot in out.iter_mut() {
        if let Some(stored) = slot.as_mut() {
            wipe_stored(stored);
        }
        *slot = None;
    }
}

fn read(bytes: &[u8], out: &mut [Option<Stored>; BONDS]) -> Option<usize> {
    let header = bytes.get(..HEADER)?;
    if header[..4] != MAGIC || header[5..].iter().any(|&b| b != 0) {
        return None;
    }
    let count = usize::from(header[4]);
    if count > BONDS || bytes.len() != HEADER + count * ENTRY {
        return None;
    }
    for i in 0..count {
        let mut stored = read_entry(&bytes[HEADER + i * ENTRY..HEADER + (i + 1) * ENTRY])?;
        let duplicate = out[..i].iter().flatten().any(|s| same_device(s, &stored));
        if !duplicate {
            out[i] = Some(stored);
        }
        wipe_stored(&mut stored);
        if duplicate {
            return None;
        }
    }
    Some(count)
}

#[cfg(test)]
#[path = "bonds_tests.rs"]
mod tests;
