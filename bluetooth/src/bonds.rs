//! The bond table's form on disk (bt-bond-1, K219): what `le::Central`
//! and `classic::Pairer` keep of each paired device, as bytes btd hands
//! to the keyring to be sealed (AEAD) in a file, and read back strictly.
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
//!   0..4    magic and version: "TBB" 0x03
//!   4       count of LE entries, 0..=le::BONDS
//!   5       count of classic entries, 0..=classic::BONDS
//!   6..8    zero
//! LE entry, ENTRY bytes (56), as many as byte 4 says:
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
//! classic entry, CLASSIC_ENTRY bytes (28), as many as byte 5 says,
//! after the LE entries:
//!   0..6    the device's address
//!   6       flags: bit 0 authenticated (a type 8 key: protected
//!           against a man in the middle); others zero
//!   7       zero
//!   8..24   the link key
//!   24..27  its class of device (`classic::Bond::class`); zero if not
//!           known
//!   27      zero
//! ```
//!
//! The whole blob is `8 + le * 56 + classic * 28` bytes exactly:
//! `ENCODED_MAX` (680) for a full table.
//!
//! Version 3 (k219-reconnect-1) added the class of device: what the
//! device is (a keyboard, a headset) decides the profile btd runs on a
//! bond's link, and a bond read back after btd starts has no search to
//! tell it. **Version 2** (bt-keyring-1), every btd's before, is still
//! read, as strictly: the same table with classic entries of
//! `CLASSIC_ENTRY_V2` (24) bytes, the first 24 of version 3's, and every
//! class not known (0, which btd takes as before: a keyboard, unless a
//! search says audio). `encode` writes only version 3, so a version 2
//! table is written again as version 3 at btd's next store (`keep`'s
//! bytes differ), and a blob that decodes encodes back to the same bytes
//! for version 3 only.
//!
//! Version 1 (bt-bond-1-format) had no classic entries, and byte 5 was
//! zero. No btd ever wrote it: btd keeps the table from version 2 on
//! (bt-keyring-1), so version 1 is refused as any unknown version is.
//!
//! Also refused: `authenticated` other than what the method gives
//! (`Method::authenticated`, as smp.rs sets it), and two entries for
//! one device - as `Stored::matches` sees it, by address, identity
//! address or IRK - which `le::Central` never keeps; and two classic
//! entries for one address, which `classic::Pairer` never keeps.
//!
//! Only bonds (`bonding`) are kept: a pairing whose keys were for one
//! link is not written (`le::Central` never stores one either).
//!
//! The keys: `encode` builds each entry in a buffer of its own and wipes
//! it after; `decode`, failing part way, wipes the keys it had already
//! put in `out` before leaving it all None.

use crate::classic;
use crate::le::{Stored, BONDS};
use crate::smp::{self, Bond, Method, Secret};

/// The magic and version.
pub const MAGIC: [u8; 4] = *b"TBB\x03";
/// Version 2's magic: read, never written.
pub const MAGIC_V2: [u8; 4] = *b"TBB\x02";
/// The header's length.
pub const HEADER: usize = 8;
/// One LE entry's length.
pub const ENTRY: usize = 56;
/// One classic entry's length.
pub const CLASSIC_ENTRY: usize = 28;
/// One classic entry's length in version 2 (no class of device).
pub const CLASSIC_ENTRY_V2: usize = 24;
/// A full table's length.
pub const ENCODED_MAX: usize = HEADER + BONDS * ENTRY + classic::BONDS * CLASSIC_ENTRY;

/// Why `decode` took no table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The magic's "TBB", with a version this build does not read.
    Version(u8),
    /// Anything else not exactly what `encode` writes.
    Damaged,
}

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

/// Wipes a classic bond's key.
fn wipe_classic(bond: &mut classic::Bond) {
    wipe(&mut bond.key.0);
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
pub(crate) fn same_device(a: &Stored, b: &Stored) -> bool {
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

/// Writes the LE bonds (those with `bonding`) and the classic ones to
/// `out`; the length written. None, and nothing written, if `out` is too
/// short, more than `le::BONDS` LE or `classic::BONDS` classic bonds are
/// to be written, two are for one device, or one is not a bond this
/// format holds (its `authenticated` not its method's, a private
/// identity address).
pub fn encode(bonds: &[Stored], classic: &[classic::Bond], out: &mut [u8]) -> Option<usize> {
    let kept = || bonds.iter().filter(|s| s.bond.bonding);
    debug_assert!(bonds.iter().all(|s| s.bond.bonding), "le::Central keeps only bonds");
    let count = kept().count();
    if count > BONDS || kept().any(|s| !valid(s)) || classic.len() > classic::BONDS {
        return None;
    }
    for (i, a) in kept().enumerate() {
        if kept().skip(i + 1).any(|b| same_device(a, b)) {
            return None;
        }
    }
    for (i, a) in classic.iter().enumerate() {
        if classic[i + 1..].iter().any(|b| b.peer == a.peer) {
            return None;
        }
    }
    let le_end = HEADER + count * ENTRY;
    let length = le_end + classic.len() * CLASSIC_ENTRY;
    let out = out.get_mut(..length)?;
    out[..HEADER].fill(0);
    out[..4].copy_from_slice(&MAGIC);
    out[4] = count as u8;
    out[5] = classic.len() as u8;
    for (i, stored) in kept().enumerate() {
        let mut entry = [0u8; ENTRY];
        write_entry(stored, &mut entry);
        out[HEADER + i * ENTRY..HEADER + (i + 1) * ENTRY].copy_from_slice(&entry);
        wipe(&mut entry);
    }
    for (i, bond) in classic.iter().enumerate() {
        let e = &mut out[le_end + i * CLASSIC_ENTRY..le_end + (i + 1) * CLASSIC_ENTRY];
        e[0..6].copy_from_slice(&bond.peer.0);
        e[6] = u8::from(bond.authenticated) * flag::AUTHENTICATED;
        e[7] = 0;
        e[8..24].copy_from_slice(&bond.key.0);
        e[24..28].copy_from_slice(&(bond.class & 0xFF_FFFF).to_le_bytes());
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

/// Reads a table `encode` wrote into `out` (LE) and `classic_out`; the
/// counts. A version 2 table is read too, its classes 0 (not known).
/// Refused, and both all None, for anything else: `Version` for the
/// magic's "TBB" with a version other than 2 and 3 (an older or newer
/// build's table, which this one cannot read), `Damaged` for the rest - a wrong
/// magic, a count past `le::BONDS` or `classic::BONDS`, a length not the
/// counts', any entry not one `encode` would write, or two entries for
/// one device. Both are emptied first (the keys of any bond in them
/// wiped).
pub fn decode(bytes: &[u8], out: &mut [Option<Stored>; BONDS], classic_out: &mut [Option<classic::Bond>; classic::BONDS]) -> Result<(usize, usize), Refused> {
    clear(out);
    clear_classic(classic_out);
    if bytes.len() >= 4 && bytes[..3] == MAGIC[..3] && bytes[3] != MAGIC[3] && bytes[3] != MAGIC_V2[3] {
        return Err(Refused::Version(bytes[3]));
    }
    let counts = read(bytes, out, classic_out);
    if counts.is_none() {
        clear(out);
        clear_classic(classic_out);
    }
    counts.ok_or(Refused::Damaged)
}

/// Wipes the key of every classic bond in `out`, then empties it.
fn clear_classic(out: &mut [Option<classic::Bond>; classic::BONDS]) {
    for slot in out.iter_mut() {
        if let Some(bond) = slot.as_mut() {
            wipe_classic(bond);
        }
        *slot = None;
    }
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

fn read(bytes: &[u8], out: &mut [Option<Stored>; BONDS], classic_out: &mut [Option<classic::Bond>; classic::BONDS]) -> Option<(usize, usize)> {
    let header = bytes.get(..HEADER)?;
    let entry_length = match header[..4].try_into().ok()? {
        MAGIC => CLASSIC_ENTRY,
        MAGIC_V2 => CLASSIC_ENTRY_V2,
        _ => return None,
    };
    if header[6..].iter().any(|&b| b != 0) {
        return None;
    }
    let count = usize::from(header[4]);
    let classic_count = usize::from(header[5]);
    let le_end = HEADER + count * ENTRY;
    if count > BONDS || classic_count > classic::BONDS || bytes.len() != le_end + classic_count * entry_length {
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
    for i in 0..classic_count {
        let e = &bytes[le_end + i * entry_length..le_end + (i + 1) * entry_length];
        if e[6] & !flag::AUTHENTICATED != 0 || e[7] != 0 {
            return None;
        }
        // Version 3's class of device, its top byte zero; version 2 has
        // none (not known).
        let class = match e.get(24..28) {
            Some(&[c0, c1, c2, 0]) => u32::from_le_bytes([c0, c1, c2, 0]),
            Some(_) => return None,
            None => 0,
        };
        let mut peer = [0u8; 6];
        peer.copy_from_slice(&e[0..6]);
        let peer = crate::Address(peer);
        if classic_out[..i].iter().flatten().any(|b| b.peer == peer) {
            return None;
        }
        let mut key = [0u8; 16];
        key.copy_from_slice(&e[8..24]);
        classic_out[i] = Some(classic::Bond { peer, key: Secret(key), authenticated: e[6] & flag::AUTHENTICATED != 0, class });
        wipe(&mut key);
    }
    Some((count, classic_count))
}

#[cfg(test)]
#[path = "bonds_tests.rs"]
mod tests;
