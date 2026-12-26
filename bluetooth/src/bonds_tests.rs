//! The bond table's tests (bt-bond-1): round trips of every method and
//! flag, every truncation and single-bit change of a valid blob, and each
//! thing `decode` must refuse.

use super::*;
use crate::smp::Address;

/// An LE table alone: `encode` with no classic bonds.
fn enc(bonds: &[Stored], out: &mut [u8]) -> Option<usize> {
    encode(bonds, &[], out)
}

/// An LE table alone: `decode`'s LE count, a refusal as None (classic
/// left all None either way).
fn dec(bytes: &[u8], out: &mut [Option<Stored>; BONDS]) -> Option<usize> {
    let mut classic = [None; classic::BONDS];
    let got = decode(bytes, out, &mut classic);
    match got {
        Ok((le, 0)) => Some(le),
        Ok(_) => panic!("classic bonds in an LE table"),
        Err(_) => {
            assert!(classic.iter().all(Option::is_none));
            None
        }
    }
}

fn address(n: u8, random: bool) -> Address {
    // A random address here is static (top bits 11), unless changed.
    Address { bytes: [n, 0x10 + n, 0x20, 0x30, 0x40, if random { 0xC0 | n } else { n }], random }
}

fn stored(n: u8, method: Method, irk: bool, identity: Option<Address>) -> Stored {
    Stored {
        peer: address(n, n % 2 == 1),
        bond: Bond {
            ltk: Secret([n.wrapping_mul(17).wrapping_add(1); 16]),
            authenticated: method.authenticated(),
            method,
            bonding: true,
            peer_irk: irk.then(|| Secret([0xA0 | n; 16])),
            peer_identity: identity,
        },
    }
}

const METHODS: [Method; 5] = [
    Method::JustWorks,
    Method::NumericComparison,
    Method::Passkey { initiator_shows: false, typed_by_both: false },
    Method::Passkey { initiator_shows: true, typed_by_both: false },
    Method::Passkey { initiator_shows: false, typed_by_both: true },
];

/// Eight bonds, different devices: every method, with and without an
/// IRK and an identity (public and random static).
fn eight() -> Vec<Stored> {
    (0..8u8)
        .map(|n| {
            let identity = match n % 3 {
                0 => None,
                1 => Some(address(0x80 + n, false)),
                _ => Some(address(0x80 + n, true)),
            };
            stored(n, METHODS[usize::from(n) % 5], n % 2 == 0, identity)
        })
        .collect()
}

fn round_trip(bonds: &[Stored]) -> Vec<u8> {
    let mut blob = [0u8; ENCODED_MAX];
    let n = enc(bonds, &mut blob).expect("encodes");
    assert_eq!(n, HEADER + bonds.len() * ENTRY);
    let mut table = [None; BONDS];
    assert_eq!(dec(&blob[..n], &mut table), Some(bonds.len()));
    let back: Vec<Stored> = table.iter().flatten().copied().collect();
    assert_eq!(back, bonds);
    assert!(table[bonds.len()..].iter().all(Option::is_none));
    blob[..n].to_vec()
}

#[test]
fn round_trips_of_none_one_and_eight() {
    assert_eq!(round_trip(&[]), [b'T', b'B', b'B', 3, 0, 0, 0, 0]);
    round_trip(&[stored(1, Method::JustWorks, false, None)]);
    round_trip(&eight());
    assert_eq!(ENCODED_MAX, 680);
    assert_eq!(round_trip(&eight()).len(), HEADER + BONDS * ENTRY);
    // Every method, with and without each flag, one at a time.
    for method in METHODS {
        for irk in [false, true] {
            for identity in [None, Some(address(0x77, false)), Some(address(0x77, true))] {
                round_trip(&[stored(3, method, irk, identity)]);
            }
        }
    }
}

#[test]
fn the_layout_is_the_documented_one() {
    let s = stored(2, Method::Passkey { initiator_shows: true, typed_by_both: false }, true, Some(address(0x90, true)));
    let blob = round_trip(&[s]);
    let e = &blob[HEADER..];
    assert_eq!(e[0..6], s.peer.bytes);
    assert_eq!(e[6], 0);
    assert_eq!(e[7], flag::AUTHENTICATED | flag::BONDING | flag::IRK | flag::IDENTITY);
    assert_eq!((e[8], e[9]), (2, 1));
    assert_eq!(e[10..26], s.bond.ltk.0);
    assert_eq!(e[26..42], [0xA2; 16]);
    assert_eq!(e[42..48], address(0x90, true).bytes);
    assert_eq!(e[48], 1);
    assert!(e[49..56].iter().all(|&b| b == 0));
    let j = round_trip(&[stored(1, Method::JustWorks, false, None)]);
    assert_eq!(j[HEADER + 6..HEADER + 10], [1, flag::BONDING, 0, 0]);
}

#[test]
fn every_truncation_and_bit_flip_decodes_to_none_or_itself() {
    let blob = round_trip(&eight());
    let mut table = [None; BONDS];
    for n in 0..blob.len() {
        assert_eq!(dec(&blob[..n], &mut table), None, "cut to {n}");
        assert!(table.iter().all(Option::is_none));
    }
    let mut taken = 0;
    for bit in 0..blob.len() * 8 {
        let mut flipped = blob.clone();
        flipped[bit / 8] ^= 1 << (bit % 8);
        match dec(&flipped, &mut table) {
            None => assert!(table.iter().all(Option::is_none), "bit {bit}: never a partial table"),
            Some(count) => {
                taken += 1;
                let bonds: Vec<Stored> = table.iter().flatten().copied().collect();
                assert_eq!(bonds.len(), count);
                let mut again = [0u8; ENCODED_MAX];
                let n = enc(&bonds, &mut again).unwrap();
                // The version's bit 0: 3 made 2, a version 2 table of
                // the same LE bonds (it has no classic ones), written
                // back as version 3.
                if bit == 3 * 8 {
                    flipped[3] = MAGIC[3];
                }
                assert_eq!(again[..n], flipped[..], "bit {bit}");
            }
        }
    }
    // Addresses' and keys' bits are free; flags', the method's and the
    // padding's are not.
    assert!(taken > 0 && taken < blob.len() * 8, "{taken}");
}

#[test]
fn what_decode_refuses() {
    let mut table = [None; BONDS];
    let good = round_trip(&eight());
    let refused = |blob: &[u8], table: &mut [Option<Stored>; BONDS], what: &str| {
        assert_eq!(dec(blob, table), None, "{what}");
        assert!(table.iter().all(Option::is_none), "{what}");
    };
    let mut b = good.clone();
    b[3] = 4;
    refused(&b, &mut table, "an unknown version");
    let mut b = good.clone();
    b[0] = b'X';
    refused(&b, &mut table, "a wrong magic");
    let mut b = good.clone();
    b[4] = 9;
    // A ninth device, a good entry of its own.
    b.extend_from_slice(&round_trip(&[stored(9, Method::JustWorks, false, None)])[HEADER..]);
    refused(&b, &mut table, "a count of 9");
    let mut b = good.clone();
    b[4] = 7;
    refused(&b, &mut table, "a count short of the length");
    let mut b = good.clone();
    b.push(0);
    refused(&b, &mut table, "a byte past the end");
    for at in (5..HEADER).chain((HEADER + 49..HEADER + ENTRY).chain(good.len() - 7..good.len())) {
        let mut b = good.clone();
        b[at] = 0x01;
        refused(&b, &mut table, &format!("nonzero padding at {at}"));
    }
    // A flag that says none, and bytes there all the same.
    let one = stored(1, Method::JustWorks, false, None);
    let base = round_trip(&[one]);
    for at in [26, 41, 42, 47, 48] {
        let mut b = base.clone();
        b[HEADER + at] = 0x01;
        refused(&b, &mut table, &format!("a key or identity where the flags say none ({at})"));
    }
    for (at, value, what) in [
        (6, 2, "a peer type of 2"),
        (7, 0x10 | flag::BONDING, "an unknown flag"),
        (7, 0, "not a bond"),
        (7, flag::BONDING | flag::AUTHENTICATED, "authenticated by Just Works"),
        (8, 3, "a method of 3"),
        (9, 1, "Passkey's bits on Just Works"),
    ] {
        let mut b = base.clone();
        b[HEADER + at] = value;
        refused(&b, &mut table, what);
    }
    let passkey = round_trip(&[stored(1, Method::Passkey { initiator_shows: false, typed_by_both: false }, false, None)]);
    let mut b = passkey.clone();
    b[HEADER + 9] = 3;
    refused(&b, &mut table, "shows and typed by both");
    let mut b = passkey.clone();
    b[HEADER + 7] &= !flag::AUTHENTICATED;
    refused(&b, &mut table, "Passkey Entry not authenticated");
    // An identity address that is private: resolvable (01) or not (00).
    let with_identity = round_trip(&[stored(1, Method::JustWorks, true, Some(address(0x70, true)))]);
    for top in [0x40u8, 0x00, 0x80] {
        let mut b = with_identity.clone();
        b[HEADER + 47] = top | 0x01;
        refused(&b, &mut table, &format!("a private identity address ({top:02x})"));
    }
    let mut b = with_identity.clone();
    b[HEADER + 48] = 2;
    refused(&b, &mut table, "an identity type of 2");
    // And the good one still is.
    assert_eq!(dec(&good, &mut table), Some(8));
}

#[test]
fn one_device_twice_is_refused() {
    let mut table = [None; BONDS];
    let a = stored(1, Method::JustWorks, true, Some(address(0x60, false)));
    // The same address; its identity as another's address; its address
    // as another's identity; the same identity, by other addresses; an
    // address that resolves by its IRK.
    let mut same = stored(2, Method::JustWorks, false, None);
    same.peer = a.peer;
    let mut by_identity = stored(3, Method::JustWorks, false, None);
    by_identity.peer = address(0x60, false);
    let by_their_identity = stored(4, Method::JustWorks, false, Some(a.peer));
    let same_identity = stored(6, Method::JustWorks, false, a.bond.peer_identity);
    let prand = [0x11, 0x22, 0x63];
    let hash = smp::ah(&[0xA1; 16], &prand);
    let mut resolving = stored(5, Method::JustWorks, false, None);
    resolving.peer = Address { bytes: [hash[0], hash[1], hash[2], prand[0], prand[1], prand[2]], random: true };
    assert!(a.matches(&resolving.peer));
    for (n, other) in [same, by_identity, by_their_identity, same_identity, resolving].into_iter().enumerate() {
        let mut blob = [0u8; ENCODED_MAX];
        assert_eq!(enc(&[a, other], &mut blob), None, "case {n}: encode refuses it too");
        assert_eq!(enc(&[other, a], &mut blob), None, "case {n}, the other way");
        // Written by hand: two good entries for one device.
        let mut b = round_trip(&[a]);
        b[4] = 2;
        b.extend_from_slice(&round_trip(&[other])[HEADER..]);
        assert_eq!(dec(&b, &mut table), None, "case {n}");
        assert!(table.iter().all(Option::is_none));
        let mut b = round_trip(&[other]);
        b[4] = 2;
        b.extend_from_slice(&round_trip(&[a])[HEADER..]);
        assert_eq!(dec(&b, &mut table), None, "case {n}, the other way");
    }
}

#[test]
fn encode_skips_what_is_no_bond_and_refuses_what_does_not_fit() {
    let mut blob = [0u8; ENCODED_MAX + 8];
    let mut nine = eight();
    nine.push(stored(9, Method::JustWorks, false, None));
    assert_eq!(enc(&nine, &mut blob), None, "nine");
    assert_eq!(enc(&eight(), &mut blob[..HEADER + BONDS * ENTRY - 1]), None, "one byte short");
    assert!(blob.iter().all(|&b| b == 0), "nothing written");
    let mut private = stored(1, Method::JustWorks, false, Some(address(0x50, true)));
    private.peer_identity_top(0x40);
    assert_eq!(enc(&[private], &mut blob), None, "a private identity");
    let mut liar = stored(1, Method::JustWorks, false, None);
    liar.bond.authenticated = true;
    assert_eq!(enc(&[liar], &mut blob), None, "authenticated by Just Works");
}

#[test]
#[cfg(not(debug_assertions))]
fn a_bond_for_one_link_is_not_written() {
    let mut blob = [0u8; ENCODED_MAX];
    let mut once = stored(2, Method::NumericComparison, false, None);
    once.bond.bonding = false;
    let kept = stored(1, Method::JustWorks, false, None);
    let n = enc(&[once, kept], &mut blob).unwrap();
    assert_eq!(blob[..n], round_trip(&[kept])[..]);
}

trait Top {
    fn peer_identity_top(&mut self, top: u8);
}

impl Top for Stored {
    fn peer_identity_top(&mut self, top: u8) {
        if let Some(id) = self.bond.peer_identity.as_mut() {
            id.bytes[5] = id.bytes[5] & 0x3F | top;
        }
    }
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "keeps only bonds")]
fn a_bond_for_one_link_is_a_callers_mistake_in_debug_builds() {
    let mut once = stored(2, Method::NumericComparison, false, None);
    once.bond.bonding = false;
    enc(&[once], &mut [0u8; ENCODED_MAX]);
}

// bt-keyring-1: classic bonds (version 2); k219-reconnect-1: their
// class of device (version 3).

fn classic_bond(n: u8, authenticated: bool) -> classic::Bond {
    classic::Bond { peer: crate::Address([n, 0x51, 0x52, 0x53, 0x54, 0x55]), key: Secret([0x30 | n; 16]), authenticated, class: 0x24_0400 | u32::from(n) }
}

fn classic_eight() -> Vec<classic::Bond> {
    (0..8u8).map(|n| classic_bond(n, n % 2 == 0)).collect()
}

fn both_round_trip(le: &[Stored], classic: &[classic::Bond]) -> Vec<u8> {
    let mut blob = [0u8; ENCODED_MAX];
    let n = encode(le, classic, &mut blob).expect("encodes");
    assert_eq!(n, HEADER + le.len() * ENTRY + classic.len() * CLASSIC_ENTRY);
    let mut table = [None; BONDS];
    let mut classic_table = [None; classic::BONDS];
    assert_eq!(decode(&blob[..n], &mut table, &mut classic_table), Ok((le.len(), classic.len())));
    assert_eq!(table.iter().flatten().copied().collect::<Vec<_>>(), le);
    assert_eq!(classic_table.iter().flatten().copied().collect::<Vec<_>>(), classic);
    assert!(classic_table[classic.len()..].iter().all(Option::is_none));
    blob[..n].to_vec()
}

#[test]
fn classic_bonds_round_trip_beside_le_ones() {
    both_round_trip(&[], &[classic_bond(1, true)]);
    both_round_trip(&[], &[classic_bond(1, false)]);
    both_round_trip(&eight(), &classic_eight());
    assert_eq!(both_round_trip(&eight(), &classic_eight()).len(), ENCODED_MAX);
    both_round_trip(&eight()[..3], &classic_eight()[..5]);
}

#[test]
fn a_classic_entry_is_laid_out_as_documented() {
    let le = stored(1, Method::JustWorks, false, None);
    let blob = both_round_trip(&[le], &[classic_bond(4, true), classic_bond(5, false)]);
    assert_eq!(blob[..8], [b'T', b'B', b'B', 3, 1, 2, 0, 0]);
    let e = &blob[HEADER + ENTRY..];
    assert_eq!(e.len(), 2 * 28);
    assert_eq!(e[0..6], [4, 0x51, 0x52, 0x53, 0x54, 0x55]);
    assert_eq!((e[6], e[7]), (1, 0));
    assert_eq!(e[8..24], [0x34; 16]);
    // The class of device, 0x240404, little endian; then a zero.
    assert_eq!(e[24..28], [0x04, 0x04, 0x24, 0]);
    assert_eq!((e[CLASSIC_ENTRY + 6], e[CLASSIC_ENTRY + 7]), (0, 0));
    assert_eq!(e[CLASSIC_ENTRY + 8..CLASSIC_ENTRY + 24], [0x35; 16]);
    assert_eq!(e[CLASSIC_ENTRY + 24..], [0x05, 0x04, 0x24, 0]);
    // A class not known is written as zeros.
    let unknown = classic::Bond { class: 0, ..classic_bond(6, true) };
    let blob = both_round_trip(&[], &[unknown]);
    assert_eq!(blob[HEADER + 24..], [0, 0, 0, 0]);
}

/// A version 2 table (bt-keyring-1's, every btd's before
/// k219-reconnect-1), built byte by byte as that format's documentation
/// says: `le` LE entries, then 24-byte classic entries with no class.
fn version_2(le: &[Stored], classic: &[classic::Bond]) -> Vec<u8> {
    let mut blob = vec![b'T', b'B', b'B', 2, le.len() as u8, classic.len() as u8, 0, 0];
    let v3 = both_round_trip(le, &[]);
    blob.extend_from_slice(&v3[HEADER..]);
    for bond in classic {
        blob.extend_from_slice(&bond.peer.0);
        blob.push(u8::from(bond.authenticated));
        blob.push(0);
        blob.extend_from_slice(&bond.key.0);
    }
    assert_eq!(blob.len(), HEADER + le.len() * ENTRY + classic.len() * CLASSIC_ENTRY_V2);
    blob
}

#[test]
fn a_version_2_table_is_read_its_classes_not_known() {
    let le = &eight()[..2];
    let classic = [classic_bond(4, true), classic_bond(5, false)];
    let old = version_2(le, &classic);
    let mut table = [None; BONDS];
    let mut classic_table = [None; classic::BONDS];
    assert_eq!(decode(&old, &mut table, &mut classic_table), Ok((2, 2)));
    assert_eq!(table.iter().flatten().copied().collect::<Vec<_>>(), le);
    // The same bonds, every class 0: not known (btd: as before, a
    // keyboard unless a search says audio).
    let unknown: Vec<classic::Bond> = classic.iter().map(|b| classic::Bond { class: 0, ..*b }).collect();
    assert_eq!(classic_table.iter().flatten().copied().collect::<Vec<_>>(), unknown);
    // Written back as version 3, which reads back the same.
    let mut again = [0u8; ENCODED_MAX];
    let n = encode(le, &unknown, &mut again).unwrap();
    assert_eq!(again[..4], MAGIC);
    assert_eq!(n, HEADER + 2 * ENTRY + 2 * CLASSIC_ENTRY);
    assert_eq!(again[..n], both_round_trip(le, &unknown)[..]);
    // Empty and LE-only version 2 tables too.
    assert_eq!(decode(&version_2(&[], &[]), &mut table, &mut classic_table), Ok((0, 0)));
    assert_eq!(decode(&version_2(&eight(), &[]), &mut table, &mut classic_table), Ok((BONDS, 0)));
    assert_eq!(decode(&version_2(&[], &classic_eight()), &mut table, &mut classic_table), Ok((0, 8)));
    assert!(classic_table.iter().flatten().all(|b| b.class == 0));
}

#[test]
fn each_version_is_read_with_its_own_entries_only() {
    let mut table = [None; BONDS];
    let mut classic_table = [None; classic::BONDS];
    let classic = [classic_bond(4, true), classic_bond(5, false)];
    // Version 2's magic on version 3's entries, and the other way.
    let mut b = both_round_trip(&[], &classic);
    b[3] = 2;
    assert_eq!(decode(&b, &mut table, &mut classic_table), Err(Refused::Damaged), "version 2 with 28-byte entries");
    let mut b = version_2(&[], &classic);
    b[3] = 3;
    assert_eq!(decode(&b, &mut table, &mut classic_table), Err(Refused::Damaged), "version 3 with 24-byte entries");
    // Version 2 as strict as before: its padding and flags.
    for (offset, value) in [(6, 2), (7, 1)] {
        let mut b = version_2(&[], &classic);
        b[HEADER + CLASSIC_ENTRY_V2 + offset] = value;
        assert_eq!(decode(&b, &mut table, &mut classic_table), Err(Refused::Damaged), "byte {offset}");
        assert!(classic_table.iter().all(Option::is_none));
    }
    // Version 3's class: its top byte must be zero.
    let mut b = both_round_trip(&[], &classic);
    b[HEADER + 27] = 1;
    assert_eq!(decode(&b, &mut table, &mut classic_table), Err(Refused::Damaged), "a class past 24 bits");
}

#[test]
fn what_decode_refuses_of_classic_bonds() {
    let good = both_round_trip(&eight()[..2], &classic_eight()[..3]);
    let at = HEADER + 2 * ENTRY;
    let refused = |b: &[u8], what: &str| {
        let mut table = [None; BONDS];
        let mut classic_table = [None; classic::BONDS];
        assert_eq!(decode(b, &mut table, &mut classic_table), Err(Refused::Damaged), "{what}");
        assert!(table.iter().all(Option::is_none) && classic_table.iter().all(Option::is_none), "{what}: never a partial table");
    };
    for (offset, value, what) in [(6, 2, "an unknown flag"), (6, 0x81, "an unknown flag beside authenticated"), (7, 1, "nonzero padding")] {
        for entry in 0..3 {
            let mut b = good.clone();
            b[at + entry * CLASSIC_ENTRY + offset] = value;
            refused(&b, &format!("{what}, entry {entry}"));
        }
    }
    let mut b = good.clone();
    b[at + CLASSIC_ENTRY..at + CLASSIC_ENTRY + 6].copy_from_slice(&good[at..at + 6]);
    refused(&b, "one address twice");
    let mut b = good.clone();
    b[at + 2 * CLASSIC_ENTRY..at + 2 * CLASSIC_ENTRY + 6].copy_from_slice(&good[at..at + 6]);
    refused(&b, "one address twice, not next to each other");
    let mut b = good.clone();
    b[5] = 2;
    refused(&b, "a classic count short of the length");
    let mut b = good.clone();
    b[5] = 4;
    refused(&b, "a classic count past the length");
    let nine = both_round_trip(&[], &classic_eight());
    let mut b = nine.clone();
    b[5] = 9;
    b.extend_from_slice(&both_round_trip(&[], &[classic_bond(9, true)])[HEADER..]);
    refused(&b, "a classic count of 9");
    let mut b = good.clone();
    b.pop();
    refused(&b, "a classic entry cut short");
    // One bit anywhere in the classic entries: the same table back, or none.
    for bit in at * 8..good.len() * 8 {
        let mut flipped = good.clone();
        flipped[bit / 8] ^= 1 << (bit % 8);
        let mut table = [None; BONDS];
        let mut classic_table = [None; classic::BONDS];
        match decode(&flipped, &mut table, &mut classic_table) {
            Err(_) => assert!(table.iter().all(Option::is_none) && classic_table.iter().all(Option::is_none)),
            Ok((l, c)) => {
                let le: Vec<Stored> = table.iter().flatten().copied().collect();
                let cl: Vec<classic::Bond> = classic_table.iter().flatten().copied().collect();
                assert_eq!((le.len(), cl.len()), (l, c));
                let mut again = [0u8; ENCODED_MAX];
                let n = encode(&le, &cl, &mut again).unwrap();
                assert_eq!(again[..n], flipped[..], "bit {bit}");
            }
        }
    }
}

#[test]
fn another_version_is_told_apart_from_damage() {
    let good = both_round_trip(&eight()[..1], &classic_eight()[..1]);
    let mut table = [None; BONDS];
    let mut classic_table = [None; classic::BONDS];
    for version in [0u8, 1, 4, 0xFF] {
        let mut b = good.clone();
        b[3] = version;
        assert_eq!(decode(&b, &mut table, &mut classic_table), Err(Refused::Version(version)));
        assert!(table.iter().all(Option::is_none) && classic_table.iter().all(Option::is_none));
    }
    // bt-bond-1-format's version 1, a good table of its own: not read.
    let mut one = good[..HEADER + ENTRY].to_vec();
    one[3] = 1;
    one[5] = 0;
    assert_eq!(decode(&one, &mut table, &mut classic_table), Err(Refused::Version(1)));
    // Not the magic: damage, not a version.
    for (at, value) in [(0, b'X'), (1, b'b'), (2, 0)] {
        let mut b = good.clone();
        b[at] = value;
        assert_eq!(decode(&b, &mut table, &mut classic_table), Err(Refused::Damaged), "byte {at}");
    }
    // Another magic and another version: damage, the version unread.
    let mut b = good.clone();
    b[0] = b'X';
    b[3] = 4;
    assert_eq!(decode(&b, &mut table, &mut classic_table), Err(Refused::Damaged));
    for short in [&b""[..], b"T", b"TB", b"TBB"] {
        assert_eq!(decode(short, &mut table, &mut classic_table), Err(Refused::Damaged));
    }
    assert_eq!(decode(b"TBB\x05", &mut table, &mut classic_table), Err(Refused::Version(5)));
    assert_eq!(decode(b"TBB\x02", &mut table, &mut classic_table), Err(Refused::Damaged));
    assert_eq!(decode(b"TBB\x03", &mut table, &mut classic_table), Err(Refused::Damaged));
    // A table taken before is emptied by a refusal, never left half.
    assert!(decode(&good, &mut table, &mut classic_table).is_ok());
    let mut b = good.clone();
    b[3] = 9;
    assert!(decode(&b, &mut table, &mut classic_table).is_err());
    assert!(table.iter().all(Option::is_none) && classic_table.iter().all(Option::is_none));
}

#[test]
fn encode_refuses_classic_bonds_it_cannot_hold() {
    let mut blob = [0u8; ENCODED_MAX + 32];
    let mut nine = classic_eight();
    nine.push(classic_bond(9, true));
    assert_eq!(encode(&[], &nine, &mut blob), None, "nine");
    let twice = [classic_bond(3, true), classic_bond(4, true), classic_bond(3, false)];
    assert_eq!(encode(&[], &twice, &mut blob), None, "one address twice");
    assert_eq!(encode(&[], &twice[1..], &mut blob), Some(HEADER + 2 * CLASSIC_ENTRY));
    let full = HEADER + BONDS * ENTRY + 8 * CLASSIC_ENTRY;
    let mut blob = [0u8; ENCODED_MAX];
    assert_eq!(encode(&eight(), &classic_eight(), &mut blob[..full - 1]), None, "one byte short");
    assert!(blob.iter().all(|&b| b == 0), "nothing written");
}
