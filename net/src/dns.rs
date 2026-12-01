//! DNS's client half (K31, TheTaaJ net-2): a name's IPv4 addresses
//! asked of a name server (RFC 1035), as bytes. libc's getaddrinfo sends
//! them over UDP and waits; nothing here knows of sockets or clocks.
//!
//! A message is a header of six 16-bit numbers - an id, flags, and how
//! many questions, answers, authority and additional records follow -
//! then the records. A name is its labels, each a length and that many
//! bytes, ending in a 0; or, in an answer, a pointer (two bytes, the top
//! two bits set) to a name earlier in the message.
//!
//! Asked: one question, for the name's A records (IPv4 addresses).
//! Taken from the answer: every A record for the name, or for the names
//! it is an alias of (CNAME), in the order given.

use alloc::vec::Vec;

use crate::Ipv4;

pub const PORT: u16 = 53;
/// The most a reply here is read of: UDP's 512 bytes, as RFC 1035 has it.
pub const MESSAGE_MAX: usize = 512;
/// The longest name: 253 characters.
pub const NAME_MAX: usize = 253;

const TYPE_A: u16 = 1;
const TYPE_CNAME: u16 = 5;
const CLASS_IN: u16 = 1;
/// Flags of a question: "recursion desired" - the server asks on.
const RD: u16 = 0x0100;
/// Flags of an answer: it is one, and its code (0 no error, 3 no such name).
const QR: u16 = 0x8000;
const RCODE: u16 = 0x000F;
const NXDOMAIN: u16 = 3;

/// Why a name has no address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The server says there is no such name.
    NoSuchName,
    /// It has the name, with no IPv4 address.
    NoAddress,
    /// The server could not say (it failed, or refused).
    Server,
    /// The reply was not one to this question, or not well formed.
    Malformed,
}

/// A query for `name`'s A records with id `id`: its length in `out`
/// (MESSAGE_MAX bytes). None if the name is not one: too long, an empty
/// label, a label longer than 63.
pub fn query(out: &mut [u8], id: u16, name: &str) -> Option<usize> {
    let name = name.strip_suffix('.').unwrap_or(name);
    if name.is_empty() || name.len() > NAME_MAX {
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
    out[at + 1..at + 3].copy_from_slice(&TYPE_A.to_be_bytes());
    out[at + 3..at + 5].copy_from_slice(&CLASS_IN.to_be_bytes());
    Some(at + 5)
}

/// The name at `at` in `message`, lower-cased and dotted, and where it
/// ends in the message (past a pointer, not where it points).
fn name_at(message: &[u8], mut at: usize) -> Option<(Vec<u8>, usize)> {
    let mut name = Vec::new();
    let mut end = None;
    // Pointers may only point back: a loop of them is not followed for ever.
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
                at += 1 + usize::from(l);
            }
            _ => return None,
        }
    }
    None
}

/// The addresses of the name asked in `query` (id and question), from
/// the server's `reply`.
pub fn answer(reply: &[u8], id: u16, name: &str) -> Result<Vec<Ipv4>, Failure> {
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
    let (questions, answers) = (word(4).unwrap_or(0), word(6).unwrap_or(0));
    let mut at = 12;
    for _ in 0..questions {
        let (_, end) = name_at(reply, at).ok_or(Failure::Malformed)?;
        at = end + 4;
    }
    // The name, and the names it is an alias of: their A records.
    let mut wanted: Vec<Vec<u8>> = alloc::vec![name.strip_suffix('.').unwrap_or(name).bytes().map(|b| b.to_ascii_lowercase()).collect()];
    let mut records = Vec::new();
    for _ in 0..answers {
        let (owner, end) = name_at(reply, at).ok_or(Failure::Malformed)?;
        let (kind, class) = (word(end).ok_or(Failure::Malformed)?, word(end + 2).ok_or(Failure::Malformed)?);
        let length = usize::from(word(end + 8).ok_or(Failure::Malformed)?);
        let data = end + 10;
        let value = reply.get(data..data + length).ok_or(Failure::Malformed)?;
        records.push((owner, kind, class, data, value));
        at = data + length;
    }
    // Aliases may come in any order: followed until no new one is found.
    loop {
        let before = wanted.len();
        for (owner, kind, class, data, _) in &records {
            if *kind == TYPE_CNAME && *class == CLASS_IN && wanted.contains(owner) {
                let (target, _) = name_at(reply, *data).ok_or(Failure::Malformed)?;
                if !wanted.contains(&target) {
                    wanted.push(target);
                }
            }
        }
        if wanted.len() == before {
            break;
        }
    }
    let addresses: Vec<Ipv4> = records
        .iter()
        .filter(|(owner, kind, class, _, value)| *kind == TYPE_A && *class == CLASS_IN && value.len() == 4 && wanted.contains(owner))
        .map(|(_, _, _, _, value)| Ipv4([value[0], value[1], value[2], value[3]]))
        .collect();
    if addresses.is_empty() {
        return Err(Failure::NoAddress);
    }
    Ok(addresses)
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
}
