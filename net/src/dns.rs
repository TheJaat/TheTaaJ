//! DNS's client half (K31, TheTaaJ net-2; dns6-1): a name's addresses,
//! IPv4 (A) or IPv6 (AAAA), and an address's name (PTR), asked of a name
//! server (RFC 1035, 3596), as bytes. `taaj::net` sends them over UDP -
//! and over TCP when an answer is cut short - and waits; nothing here
//! knows of sockets or clocks.
//!
//! A message is a header of six 16-bit numbers - an id, flags, and how
//! many questions, answers, authority and additional records follow -
//! then the records. A name is its labels, each a length and that many
//! bytes, ending in a 0; or, in an answer, a pointer (two bytes, the top
//! two bits set) to a name earlier in the message.
//!
//! Asked: one question, of one type. Taken from the answer: every record
//! of that type for the name, or for the names it is an alias of (CNAME,
//! a chain of them in any order), in the order given. Nothing in an
//! answer is trusted: every length and pointer is checked against the
//! message, a pointer may only point back (so a loop of them ends), a
//! name may be no longer than 255 bytes, and the question must be the
//! one that was asked.

use alloc::string::String;
use alloc::vec::Vec;

use crate::{Ip, Ipv4, Ipv6};

pub const PORT: u16 = 53;
/// The most a reply over UDP is read of: 512 bytes, as RFC 1035 has it.
pub const MESSAGE_MAX: usize = 512;
/// The most a reply over TCP is read of (it may be up to 65535): more
/// than any answer of addresses or a name here needs.
pub const TCP_MESSAGE_MAX: usize = 16 * 1024;
/// The longest name: 253 characters.
pub const NAME_MAX: usize = 253;
/// A name as it is on the wire, at most: 255 bytes.
const WIRE_NAME_MAX: usize = 255;

pub const TYPE_A: u16 = 1;
pub const TYPE_CNAME: u16 = 5;
pub const TYPE_PTR: u16 = 12;
pub const TYPE_AAAA: u16 = 28;
const CLASS_IN: u16 = 1;
/// Flags of a question: "recursion desired" - the server asks on.
const RD: u16 = 0x0100;
/// Flags of an answer: it is one; it was cut short (TC); its code (0 no
/// error, 3 no such name).
const QR: u16 = 0x8000;
const TC: u16 = 0x0200;
const RCODE: u16 = 0x000F;
const NXDOMAIN: u16 = 3;

/// Why a name has no address, or an address no name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The server says there is no such name.
    NoSuchName,
    /// It has the name, with no record of the type asked for.
    NoAddress,
    /// The server could not say (it failed, or refused).
    Server,
    /// The answer did not fit in a UDP message (TC): ask again over TCP.
    Truncated,
    /// The reply was not one to this question, or not well formed.
    Malformed,
}

/// A query for `name`'s A records with id `id`: its length in `out`
/// (MESSAGE_MAX bytes). None if the name is not one: too long, an empty
/// label, a label longer than 63.
pub fn query(out: &mut [u8], id: u16, name: &str) -> Option<usize> {
    query_for(out, id, name, TYPE_A)
}

/// As `query`, for records of type `kind` (TYPE_A, TYPE_AAAA, TYPE_PTR).
pub fn query_for(out: &mut [u8], id: u16, name: &str, kind: u16) -> Option<usize> {
    let name = name.strip_suffix('.').unwrap_or(name);
    if name.is_empty() || name.len() > NAME_MAX || out.len() < 12 + name.len() + 2 + 4 {
        return None;
    }
    out[..12].fill(0);
    out[..2].copy_from_slice(&id.to_be_bytes());
    out[2..4].copy_from_slice(&RD.to_be_bytes());
    out[4..6].copy_from_slice(&1u16.to_be_bytes());
    let mut at = 12;
    for label in name.split('.') {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        out[at] = label.len() as u8;
        out[at + 1..at + 1 + label.len()].copy_from_slice(label.as_bytes());
        at += 1 + label.len();
    }
    out[at] = 0;
    out[at + 1..at + 3].copy_from_slice(&kind.to_be_bytes());
    out[at + 3..at + 5].copy_from_slice(&CLASS_IN.to_be_bytes());
    Some(at + 5)
}

/// The name PTR is asked for to find `address`'s name: its bytes
/// backwards under in-addr.arpa, or its nibbles backwards under
/// ip6.arpa (RFC 3596).
pub fn reverse_name(address: Ip) -> String {
    let mut name = String::new();
    match address {
        Ip::V4(Ipv4(bytes)) => {
            for byte in bytes.iter().rev() {
                name.push_str(&alloc::format!("{byte}."));
            }
            name.push_str("in-addr.arpa");
        }
        Ip::V6(Ipv6(bytes)) => {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            for byte in bytes.iter().rev() {
                name.push(char::from(HEX[usize::from(byte & 0xF)]));
                name.push('.');
                name.push(char::from(HEX[usize::from(byte >> 4)]));
                name.push('.');
            }
            name.push_str("ip6.arpa");
        }
    }
    name
}

/// The name at `at` in `message`, lower-cased and dotted, and where it
/// ends in the message (past a pointer, not where it points). None if it
/// runs past the message, points forward (or at itself: a loop), has a
/// label of a kind not defined, or is longer than a name may be.
fn name_at(message: &[u8], mut at: usize) -> Option<(Vec<u8>, usize)> {
    let mut name = Vec::new();
    let mut end = None;
    // Pointers may only point back: each one moves `at` lower, so a loop
    // of them ends; the count is a second guard.
    for _ in 0..128 {
        let length = *message.get(at)?;
        match length {
            0 => return Some((name, end.unwrap_or(at + 1))),
            l if l & 0xC0 == 0xC0 => {
                let target = usize::from(u16::from_be_bytes([l, *message.get(at + 1)?]) & 0x3FFF);
                end.get_or_insert(at + 2);
                if target >= at {
                    return None;
                }
                at = target;
            }
            l if l & 0xC0 == 0 => {
                let label = message.get(at + 1..at + 1 + usize::from(l))?;
                if !name.is_empty() {
                    name.push(b'.');
                }
                name.extend(label.iter().map(u8::to_ascii_lowercase));
                if name.len() > WIRE_NAME_MAX {
                    return None;
                }
                at += 1 + usize::from(l);
            }
            _ => return None,
        }
    }
    None
}

/// A record of an answer: its owner, type, class, and where its data is.
struct Record<'a> {
    owner: Vec<u8>,
    kind: u16,
    class: u16,
    data: usize,
    value: &'a [u8],
}

/// The answer's records for the question asked (`name`, of type `kind`,
/// with id `id`), and the names that count: the name and every alias of
/// it (CNAME). The errors the header says, first.
fn records<'a>(reply: &'a [u8], id: u16, name: &str, kind: u16) -> Result<(Vec<Record<'a>>, Vec<Vec<u8>>), Failure> {
    let word = |at: usize| reply.get(at..at + 2).map(|w| u16::from_be_bytes([w[0], w[1]]));
    if reply.len() < 12 || word(0) != Some(id) || word(2).is_none_or(|flags| flags & QR == 0) {
        return Err(Failure::Malformed);
    }
    let flags = word(2).unwrap_or(0);
    match flags & RCODE {
        0 => {}
        NXDOMAIN => return Err(Failure::NoSuchName),
        _ => return Err(Failure::Server),
    }
    if flags & TC != 0 {
        return Err(Failure::Truncated);
    }
    let asked: Vec<u8> = name.strip_suffix('.').unwrap_or(name).bytes().map(|b| b.to_ascii_lowercase()).collect();
    // One question, the one asked: an answer to another is not this one's.
    if word(4) != Some(1) {
        return Err(Failure::Malformed);
    }
    let (question, end) = name_at(reply, 12).ok_or(Failure::Malformed)?;
    if question != asked || word(end) != Some(kind) || word(end + 2) != Some(CLASS_IN) {
        return Err(Failure::Malformed);
    }
    let answers = word(6).unwrap_or(0);
    let mut at = end + 4;
    let mut records = Vec::new();
    for _ in 0..answers {
        let (owner, end) = name_at(reply, at).ok_or(Failure::Malformed)?;
        let (kind, class) = (word(end).ok_or(Failure::Malformed)?, word(end + 2).ok_or(Failure::Malformed)?);
        let length = usize::from(word(end + 8).ok_or(Failure::Malformed)?);
        let data = end + 10;
        let value = reply.get(data..data + length).ok_or(Failure::Malformed)?;
        records.push(Record { owner, kind, class, data, value });
        at = data + length;
    }
    // Aliases may come in any order: followed until no new one is found
    // (each round adds a name or ends, so at most `answers` rounds).
    let mut wanted = alloc::vec![asked];
    loop {
        let before = wanted.len();
        for record in &records {
            if record.kind == TYPE_CNAME && record.class == CLASS_IN && wanted.contains(&record.owner) {
                let (target, _) = name_at(reply, record.data).ok_or(Failure::Malformed)?;
                if !wanted.contains(&target) {
                    wanted.push(target);
                }
            }
        }
        if wanted.len() == before {
            break;
        }
    }
    Ok((records, wanted))
}

/// The addresses of the name asked (A: IPv4's, AAAA: IPv6's), from the
/// server's `reply` to the question `name` of type `kind` with id `id`.
pub fn addresses(reply: &[u8], id: u16, name: &str, kind: u16) -> Result<Vec<Ip>, Failure> {
    let (records, wanted) = records(reply, id, name, kind)?;
    let found: Vec<Ip> = records
        .iter()
        .filter(|record| record.kind == kind && record.class == CLASS_IN && wanted.contains(&record.owner))
        .filter_map(|record| match (kind, record.value.len()) {
            (TYPE_A, 4) => Some(Ip::V4(Ipv4(record.value.try_into().ok()?))),
            (TYPE_AAAA, 16) => Some(Ip::V6(Ipv6(record.value.try_into().ok()?))),
            _ => None,
        })
        .collect();
    if found.is_empty() {
        return Err(Failure::NoAddress);
    }
    Ok(found)
}

/// The IPv4 addresses of the name asked, from the reply to `query`.
pub fn answer(reply: &[u8], id: u16, name: &str) -> Result<Vec<Ipv4>, Failure> {
    Ok(addresses(reply, id, name, TYPE_A)?.into_iter().filter_map(|ip| if let Ip::V4(v4) = ip { Some(v4) } else { None }).collect())
}

/// The name a PTR answer gives (the first, as text), from the reply to
/// the question `name` (a `reverse_name`) of type PTR with id `id`.
pub fn pointer(reply: &[u8], id: u16, name: &str) -> Result<String, Failure> {
    let (records, wanted) = records(reply, id, name, TYPE_PTR)?;
    let record = records
        .iter()
        .find(|record| record.kind == TYPE_PTR && record.class == CLASS_IN && wanted.contains(&record.owner))
        .ok_or(Failure::NoAddress)?;
    let (target, end) = name_at(reply, record.data).ok_or(Failure::Malformed)?;
    // The name is the whole of the record's data.
    if end != record.data + record.value.len() || target.is_empty() {
        return Err(Failure::Malformed);
    }
    String::from_utf8(target).map_err(|_| Failure::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reply to `question`: the question again, then `records`, each
    /// (owner as a pointer to the question's name or a name, type, data).
    fn reply(question: &[u8], code: u16, records: &[(&[u8], u16, &[u8])]) -> Vec<u8> {
        let mut out = question.to_vec();
        out[2..4].copy_from_slice(&(QR | RD | 0x0080 | code).to_be_bytes());
        out[6..8].copy_from_slice(&(records.len() as u16).to_be_bytes());
        for (owner, kind, data) in records {
            out.extend_from_slice(owner);
            out.extend_from_slice(&kind.to_be_bytes());
            out.extend_from_slice(&CLASS_IN.to_be_bytes());
            out.extend_from_slice(&300u32.to_be_bytes());
            out.extend_from_slice(&(data.len() as u16).to_be_bytes());
            out.extend_from_slice(data);
        }
        out
    }

    const AT_QUESTION: &[u8] = &[0xC0, 12];

    #[test]
    fn a_query_is_its_labels() {
        let mut out = [0u8; MESSAGE_MAX];
        let n = query(&mut out, 0x1234, "www.example.org.").unwrap();
        assert_eq!(&out[..12], &[0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&out[12..n], b"\x03www\x07example\x03org\x00\x00\x01\x00\x01");
        assert_eq!(query(&mut out, 1, ""), None);
        assert_eq!(query(&mut out, 1, "a..b"), None, "an empty label");
        assert_eq!(query(&mut out, 1, &"x".repeat(64)), None, "a label of 64");
    }

    #[test]
    fn answers_aliases_and_refusals() {
        let mut question = [0u8; MESSAGE_MAX];
        let n = query(&mut question, 7, "Www.Example.org").unwrap();
        let question = &question[..n];
        // Two addresses, the name's case not the question's.
        let two = reply(question, 0, &[(AT_QUESTION, TYPE_A, &[93, 184, 216, 34]), (AT_QUESTION, TYPE_A, &[93, 184, 216, 35])]);
        assert_eq!(answer(&two, 7, "www.example.org"), Ok(alloc::vec![Ipv4([93, 184, 216, 34]), Ipv4([93, 184, 216, 35])]));
        assert_eq!(answer(&two, 8, "www.example.org"), Err(Failure::Malformed), "another question's id");
        // An alias, its target by name, and the target's address.
        let target: &[u8] = b"\x04edge\x03net\x00";
        let mut aliased = reply(question, 0, &[(AT_QUESTION, TYPE_CNAME, target)]);
        let target_at = aliased.len() - target.len();
        aliased[6..8].copy_from_slice(&2u16.to_be_bytes());
        aliased.extend_from_slice(&[0xC0, target_at as u8]);
        aliased.extend_from_slice(&[0, 1, 0, 1, 0, 0, 1, 0, 0, 4, 1, 2, 3, 4]);
        assert_eq!(answer(&aliased, 7, "www.example.org"), Ok(alloc::vec![Ipv4([1, 2, 3, 4])]));
        // No such name; a name with no address; a server failing.
        assert_eq!(answer(&reply(question, 3, &[]), 7, "www.example.org"), Err(Failure::NoSuchName));
        assert_eq!(answer(&reply(question, 0, &[]), 7, "www.example.org"), Err(Failure::NoAddress));
        assert_eq!(answer(&reply(question, 2, &[]), 7, "www.example.org"), Err(Failure::Server));
        // A pointer to itself: not followed for ever.
        let mut looping = reply(question, 0, &[(AT_QUESTION, TYPE_A, &[1, 1, 1, 1])]);
        let owner = n;
        looping[owner..owner + 2].copy_from_slice(&[0xC0, owner as u8]);
        assert_eq!(answer(&looping, 7, "www.example.org"), Err(Failure::Malformed));
    }

    /// `question` asked for `kind`: a query of that type, as sent.
    fn asked(id: u16, name: &str, kind: u16) -> Vec<u8> {
        let mut out = [0u8; MESSAGE_MAX];
        let n = query_for(&mut out, id, name, kind).unwrap();
        out[..n].to_vec()
    }

    #[test]
    fn a_recorded_answer_with_both_kinds_of_record() {
        // An answer as a recursive server gives it (laid out as one was
        // recorded): www.example.org's AAAA, through a CNAME, the alias's
        // owner a pointer to the question and the target's to the alias's
        // data, then an authority record this does not look at.
        let reply: &[u8] = &[
            0xbe, 0xef, 0x81, 0x80, 0, 1, 0, 2, 0, 1, 0, 0, //
            3, b'w', b'w', b'w', 7, b'e', b'x', b'a', b'm', b'p', b'l', b'e', 3, b'o', b'r', b'g', 0, 0, 28, 0, 1, //
            0xc0, 12, 0, 5, 0, 1, 0, 0, 0x0e, 0x10, 0, 7, 4, b'e', b'd', b'g', b'e', 0xc0, 16, //
            0xc0, 45, 0, 28, 0, 1, 0, 0, 0x0e, 0x10, 0, 16, 0x26, 0x06, 0x28, 0, 0x02, 0x20, 0, 1, 0x2, 0x48, 0x18, 0x93, 0x25, 0xc8, 0x19, 0x46, //
            0xc0, 16, 0, 2, 0, 1, 0, 0, 0x0e, 0x10, 0, 2, 0xc0, 16,
        ];
        assert_eq!(
            addresses(reply, 0xbeef, "www.example.org", TYPE_AAAA),
            Ok(alloc::vec![Ip::V6(Ipv6([0x26, 0x06, 0x28, 0, 0x02, 0x20, 0, 1, 0x2, 0x48, 0x18, 0x93, 0x25, 0xc8, 0x19, 0x46]))])
        );
        // The same answer is not one to the A question.
        assert_eq!(addresses(reply, 0xbeef, "www.example.org", TYPE_A), Err(Failure::Malformed), "another question's type");
        assert_eq!(addresses(reply, 0xbeef, "other.example.org", TYPE_AAAA), Err(Failure::Malformed), "another question's name");
    }

    #[test]
    fn aaaa_a_chain_of_aliases_and_a_name_with_no_ipv6() {
        let question = asked(9, "a.test", TYPE_AAAA);
        let six = [0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5];
        assert_eq!(addresses(&reply(&question, 0, &[(AT_QUESTION, TYPE_AAAA, &six)]), 9, "a.test", TYPE_AAAA), Ok(alloc::vec![Ip::V6(Ipv6(six))]));
        // An AAAA record of the wrong length is not an address.
        assert_eq!(addresses(&reply(&question, 0, &[(AT_QUESTION, TYPE_AAAA, &six[..4])]), 9, "a.test", TYPE_AAAA), Err(Failure::NoAddress));
        // No AAAA at all: the name is there, with no IPv6 address.
        assert_eq!(addresses(&reply(&question, 0, &[]), 9, "a.test", TYPE_AAAA), Err(Failure::NoAddress));
        // a.test -> b.test -> c.test, given last first.
        let mut chain = reply(&question, 0, &[]);
        let start = chain.len();
        chain.extend_from_slice(b"\x01c\x04test\x00");
        chain.extend_from_slice(&[0, 28, 0, 1, 0, 0, 0, 60, 0, 16]);
        chain.extend_from_slice(&six);
        let b_at = chain.len();
        chain.extend_from_slice(b"\x01b\x04test\x00");
        chain.extend_from_slice(&[0, 5, 0, 1, 0, 0, 0, 60, 0, 2, 0xc0, start as u8]);
        chain.extend_from_slice(&[0xc0, 12, 0, 5, 0, 1, 0, 0, 0, 60, 0, 2, 0xc0, b_at as u8]);
        chain[6..8].copy_from_slice(&3u16.to_be_bytes());
        assert_eq!(addresses(&chain, 9, "a.test", TYPE_AAAA), Ok(alloc::vec![Ip::V6(Ipv6(six))]));
        // An alias of a name not asked about does not count.
        let mut stray = reply(&question, 0, &[]);
        stray.extend_from_slice(b"\x01z\x04test\x00\x00\x1c\x00\x01\x00\x00\x00\x3c\x00\x10");
        stray.extend_from_slice(&six);
        stray[6..8].copy_from_slice(&1u16.to_be_bytes());
        assert_eq!(addresses(&stray, 9, "a.test", TYPE_AAAA), Err(Failure::NoAddress));
    }

    #[test]
    fn cut_short_no_such_name_and_broken_answers() {
        let question = asked(3, "big.test", TYPE_A);
        // TC: said whatever else the answer has.
        let mut truncated = reply(&question, 0, &[(AT_QUESTION, TYPE_A, &[1, 2, 3, 4])]);
        truncated[2] |= (TC >> 8) as u8;
        assert_eq!(addresses(&truncated, 3, "big.test", TYPE_A), Err(Failure::Truncated));
        assert_eq!(addresses(&reply(&question, 3, &[]), 3, "big.test", TYPE_A), Err(Failure::NoSuchName));
        // A record's length past the end of the message.
        let mut long = reply(&question, 0, &[(AT_QUESTION, TYPE_A, &[1, 2, 3, 4])]);
        let length_at = long.len() - 6;
        long[length_at..length_at + 2].copy_from_slice(&200u16.to_be_bytes());
        assert_eq!(addresses(&long, 3, "big.test", TYPE_A), Err(Failure::Malformed));
        // More records said than there are.
        let mut more = reply(&question, 0, &[(AT_QUESTION, TYPE_A, &[1, 2, 3, 4])]);
        more[6..8].copy_from_slice(&5u16.to_be_bytes());
        assert_eq!(addresses(&more, 3, "big.test", TYPE_A), Err(Failure::Malformed));
        // Two pointers pointing at each other; and one pointing forward.
        let mut two = reply(&question, 0, &[(&[0xc0, 0], TYPE_A, &[1, 2, 3, 4])]);
        let owner = question.len();
        two[owner..owner + 2].copy_from_slice(&[0xc0, (owner + 2) as u8]);
        assert_eq!(addresses(&two, 3, "big.test", TYPE_A), Err(Failure::Malformed));
        // A label cut off by the end of the message.
        let mut cut = question.clone();
        cut[2..4].copy_from_slice(&(QR | RD).to_be_bytes());
        cut[6..8].copy_from_slice(&1u16.to_be_bytes());
        cut.extend_from_slice(&[9, b'a', b'b']);
        assert_eq!(addresses(&cut, 3, "big.test", TYPE_A), Err(Failure::Malformed));
        // A name longer than any can be (five labels of 63), each a label
        // and a pointer back to the one before, kept in a record of a
        // type nobody asks for; and four of them, 255 bytes, which is not
        // too long, read (and not the name asked).
        let mut huge = question.clone();
        huge[2..4].copy_from_slice(&(QR | RD).to_be_bytes());
        huge[6..8].copy_from_slice(&2u16.to_be_bytes());
        huge.extend_from_slice(&[0xc0, 12, 0, 99, 0, 1, 0, 0, 0, 1, 0, 0]);
        let length_at = huge.len() - 2;
        let mut starts: Vec<usize> = Vec::new();
        for n in 0..5 {
            starts.push(huge.len());
            huge.push(63);
            huge.extend_from_slice(&[b'a' + n as u8; 63]);
            match n {
                0 => huge.push(0),
                _ => huge.extend_from_slice(&[0xc0 | (starts[n - 1] >> 8) as u8, starts[n - 1] as u8]),
            }
        }
        let data = (huge.len() - length_at - 2) as u16;
        huge[length_at..length_at + 2].copy_from_slice(&data.to_be_bytes());
        let record = |owner: usize| [0xc0 | (owner >> 8) as u8, owner as u8, 0, 1, 0, 1, 0, 0, 0, 1, 0, 4, 1, 2, 3, 4];
        let mut too_long = huge.clone();
        too_long.extend_from_slice(&record(starts[4]));
        assert_eq!(addresses(&too_long, 3, "big.test", TYPE_A), Err(Failure::Malformed), "a name of 319 bytes");
        let mut long_enough = huge.clone();
        long_enough.extend_from_slice(&record(starts[3]));
        assert_eq!(addresses(&long_enough, 3, "big.test", TYPE_A), Err(Failure::NoAddress), "255 bytes: read, and not the name asked");
        // Too short to be an answer; not an answer at all.
        assert_eq!(addresses(&question[..8], 3, "big.test", TYPE_A), Err(Failure::Malformed));
        assert_eq!(addresses(&question, 3, "big.test", TYPE_A), Err(Failure::Malformed), "a question, not an answer");
    }

    #[test]
    fn names_for_reverse_lookups_and_their_answers() {
        assert_eq!(reverse_name(Ip::V4(Ipv4([10, 0, 2, 99]))), "99.2.0.10.in-addr.arpa");
        assert_eq!(
            reverse_name(Ip::V6(Ipv6::parse("2001:db8::567:89ab").unwrap())),
            "b.a.9.8.7.6.5.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.8.b.d.0.1.0.0.2.ip6.arpa"
        );
        let name = "99.2.0.10.in-addr.arpa";
        let question = asked(4, name, TYPE_PTR);
        assert_eq!(pointer(&reply(&question, 0, &[(AT_QUESTION, TYPE_PTR, b"\x04taaj\x04test\x00")]), 4, name), Ok(String::from("taaj.test")));
        assert_eq!(pointer(&reply(&question, 0, &[]), 4, name), Err(Failure::NoAddress));
        assert_eq!(pointer(&reply(&question, 3, &[]), 4, name), Err(Failure::NoSuchName));
        // A PTR record whose name does not fill its data, or is empty.
        assert_eq!(pointer(&reply(&question, 0, &[(AT_QUESTION, TYPE_PTR, b"\x04taaj\x00junk")]), 4, name), Err(Failure::Malformed));
        assert_eq!(pointer(&reply(&question, 0, &[(AT_QUESTION, TYPE_PTR, b"\x00")]), 4, name), Err(Failure::Malformed));
        // Classless delegation (RFC 2317): the PTR through a CNAME.
        let mut delegated = reply(&question, 0, &[(AT_QUESTION, TYPE_CNAME, b"\x0299\x050-127\x01x\x00")]);
        let target = delegated.len() - 12;
        delegated.extend_from_slice(&[0xc0, target as u8, 0, 12, 0, 1, 0, 0, 0, 60, 0, 6, 4, b'h', b'o', b's', b't', 0]);
        delegated[6..8].copy_from_slice(&2u16.to_be_bytes());
        assert_eq!(pointer(&delegated, 4, name), Ok(String::from("host")));
        // A query of each type says its type.
        assert_eq!(&asked(1, "x.y", TYPE_AAAA)[17..21], &[0, 28, 0, 1]);
        assert_eq!(&asked(1, "x.y", TYPE_PTR)[17..21], &[0, 12, 0, 1]);
    }
}
