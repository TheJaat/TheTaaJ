//! The release key (K106's rest, k106-rest-1's design; docs/signatures.md):
//! a root key kept off every machine that builds, which signs only two
//! things - a certificate for each release line's intermediate key, and
//! the list of keys revoked. The intermediate signs the release's
//! packages and its `/bin/signed`, as a work tree's own key does today.
//!
//! ```text
//!   packages/roots/NAME.pub      a root: trusted to certify, nothing else
//!   packages/trusted/NAME.cert   an intermediate, certified by a root:
//!     TheTaaJ key 1                  the first line: what it is
//!     line LINE                      the release line it signs for
//!     key HEX                        its public key, lower-case hex
//!     signature block                context "TheTaaJ key 1", by a root
//!   packages/revoked             the keys no longer trusted:
//!     TheTaaJ revoked keys 1         the first line
//!     key HEXID                      each key's id, sorted, once each
//!     signature block                context "TheTaaJ revoked keys 1",
//!                                    by a root
//! ```
//!
//! A root is never among the keys a package, an index or a list of
//! programs is checked against: those are the `.pub` files in
//! `packages/trusted` (a development build's own key) and the keys the
//! certificates there carry. So a root signs packages for no machine,
//! even one that trusts it; a stolen intermediate is replaced by a new
//! certificate and the old key's id in `revoked`, and the roots machines
//! trust stay as they are.
//!
//! A revoked list that is there and does not check takes every
//! certificate's trust away: which keys it revokes cannot be told, and
//! the answer to that is never to trust more. It takes nothing from a
//! `.pub` key it cannot name (a development build has no roots).

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crypto::Suite;

use crate::signature::{self, Policy, PublicKey, Refused, Signer};

/// What a certificate's signature signs, and its first line.
pub const CERTIFICATE: &str = "TheTaaJ key 1";
/// What a revoked list's signature signs, and its first line.
pub const REVOKED: &str = "TheTaaJ revoked keys 1";
/// Where the roots are, from the disk's root.
pub const ROOTS: &str = "packages/roots";
/// The revoked list's place, from the disk's root.
pub const REVOKED_LIST: &str = "packages/revoked";
/// A certificate's file name ends so, in `packages/trusted`.
pub const CERTIFICATE_SUFFIX: &str = ".cert";
/// The longest certificate taken: a hybrid key in hex, a hybrid block,
/// and the lines, with room to spare.
pub const CERTIFICATE_MAX: usize = 16 * 1024;
/// The longest revoked list taken, and the most keys it names.
pub const REVOKED_MAX: usize = 512 * 1024;
pub const REVOKED_KEYS_MAX: usize = 4096;
/// The longest release line's name.
pub const LINE_MAX: usize = 32;

/// Why a certificate or a revoked list is not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Signature(Refused),
    TooBig,
    Format(&'static str),
    /// A certificate for a key the revoked list names, or by a root it
    /// names.
    Revoked,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Signature(refused) => write!(f, "{}", crate::Error::Signature(*refused)),
            Refusal::TooBig => write!(f, "larger than it may be"),
            Refusal::Format(what) => write!(f, "not in its format: {what}"),
            Refusal::Revoked => write!(f, "its key is revoked"),
        }
    }
}

/// A release line's name: 1 to 32 bytes of lower-case letters, digits,
/// '-' and '.', a letter or digit first.
pub fn valid_line(line: &str) -> bool {
    let mut bytes = line.bytes();
    matches!(bytes.next(), Some(b'a'..=b'z' | b'0'..=b'9')) && line.len() <= LINE_MAX && bytes.all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.'))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| alloc::format!("{b:02x}")).collect()
}

/// Lower-case hex only, an even count: one spelling for each value.
fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 || !text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()).collect()
}

/// An intermediate key, as its certificate says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Certificate {
    pub line: String,
    pub key: PublicKey,
}

impl Certificate {
    /// Its text, as the file holds it before its signature.
    pub fn text(&self) -> String {
        alloc::format!("{CERTIFICATE}\nline {}\nkey {}\n", self.line, hex(&self.key.to_bytes()))
    }

    /// The text read strictly: three lines, in order, nothing else.
    pub fn parse(text: &str) -> Result<Certificate, Refusal> {
        let body = text.strip_suffix('\n').ok_or(Refusal::Format("its last line is not ended"))?;
        let lines: Vec<&str> = body.split('\n').collect();
        let [first, line, key] = lines[..] else {
            return Err(Refusal::Format("not three lines"));
        };
        if first != CERTIFICATE {
            return Err(Refusal::Format("its first line is not \"TheTaaJ key 1\""));
        }
        let line = line.strip_prefix("line ").filter(|line| valid_line(line)).ok_or(Refusal::Format("no release line, or one not allowed"))?;
        let key = key
            .strip_prefix("key ")
            .and_then(unhex)
            .and_then(|bytes| PublicKey::from_bytes(&bytes))
            .ok_or(Refusal::Format("no key, or one that is not a public key"))?;
        Ok(Certificate { line: String::from(line), key })
    }
}

/// A certificate for `key`, the intermediate of release line `line`,
/// signed by the root `root`. None if the line's name is not allowed.
pub fn certify<S: Suite>(line: &str, key: &PublicKey, root: &Signer, random: &[u8; 32]) -> Option<Vec<u8>> {
    if !valid_line(line) {
        return None;
    }
    let mut bytes = Certificate { line: String::from(line), key: key.clone() }.text().into_bytes();
    let block = signature::sign::<S>(CERTIFICATE, &bytes, root, random);
    bytes.extend_from_slice(&block);
    Some(bytes)
}

/// The certificate in `bytes` checked: the signature first, by one of
/// `roots`, then the text. Revocation is [`trusted`]'s.
pub fn open_certificate<S: Suite>(bytes: &[u8], roots: &[PublicKey], policy: Policy) -> Result<(Certificate, PublicKey), Refusal> {
    if bytes.len() > CERTIFICATE_MAX {
        return Err(Refusal::TooBig);
    }
    let (text, root) = signature::verify::<S>(CERTIFICATE, bytes, roots, policy).map_err(Refusal::Signature)?;
    let text = core::str::from_utf8(text).map_err(|_| Refusal::Format("not text"))?;
    Ok((Certificate::parse(text)?, root))
}

/// A revoked list's text read strictly: sorted ids, each once.
pub fn parse_revoked(text: &str) -> Result<Vec<[u8; 32]>, Refusal> {
    let body = text.strip_suffix('\n').ok_or(Refusal::Format("its last line is not ended"))?;
    let mut lines = body.split('\n');
    if lines.next() != Some(REVOKED) {
        return Err(Refusal::Format("its first line is not \"TheTaaJ revoked keys 1\""));
    }
    let mut ids: Vec<[u8; 32]> = Vec::new();
    for line in lines {
        let id: [u8; 32] = line
            .strip_prefix("key ")
            .and_then(unhex)
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(Refusal::Format("a line that is not \"key\" and a key's id"))?;
        if ids.last().is_some_and(|last| *last >= id) {
            return Err(Refusal::Format("ids not sorted, or one twice"));
        }
        if ids.len() == REVOKED_KEYS_MAX {
            return Err(Refusal::TooBig);
        }
        ids.push(id);
    }
    Ok(ids)
}

/// The revoked list of `ids` (sorted here, each once), signed by `root`.
/// None if there are too many.
pub fn revoke<S: Suite>(ids: &[[u8; 32]], root: &Signer, random: &[u8; 32]) -> Option<Vec<u8>> {
    let mut ids = ids.to_vec();
    ids.sort();
    ids.dedup();
    if ids.len() > REVOKED_KEYS_MAX {
        return None;
    }
    let mut text = alloc::format!("{REVOKED}\n");
    for id in &ids {
        text.push_str(&alloc::format!("key {}\n", hex(id)));
    }
    let mut bytes = text.into_bytes();
    let block = signature::sign::<S>(REVOKED, &bytes, root, random);
    bytes.extend_from_slice(&block);
    Some(bytes)
}

/// The revoked list in `bytes` checked: signed by one of `roots`.
pub fn open_revoked<S: Suite>(bytes: &[u8], roots: &[PublicKey], policy: Policy) -> Result<Vec<[u8; 32]>, Refusal> {
    if bytes.len() > REVOKED_MAX {
        return Err(Refusal::TooBig);
    }
    let (text, _) = signature::verify::<S>(REVOKED, bytes, roots, policy).map_err(Refusal::Signature)?;
    let text = core::str::from_utf8(text).map_err(|_| Refusal::Format("not text"))?;
    parse_revoked(text)
}

/// What [`trusted`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trusted {
    /// The keys packages, indexes and lists of programs are checked
    /// against: the direct keys not revoked, then each certified key.
    pub keys: Vec<PublicKey>,
    /// Each certificate not taken (its index among those given), and why.
    pub refused: Vec<(usize, Refusal)>,
    /// Why the revoked list was not taken, if it was there and was not.
    pub revoked_refused: Option<Refusal>,
}

/// The keys a machine trusts: `direct` (the `.pub` keys in
/// `packages/trusted`) and each of `certificates` signed by one of
/// `roots`, under `policy`, less every key `revoked` (the revoked list's
/// bytes, if there is one) names. A root the list names certifies
/// nothing; a list there that does not check leaves no certified key.
pub fn trusted<S: Suite>(direct: &[PublicKey], roots: &[PublicKey], certificates: &[&[u8]], revoked: Option<&[u8]>, policy: Policy) -> Trusted {
    let mut out = Trusted::default();
    let revoked_ids = match revoked.map(|bytes| open_revoked::<S>(bytes, roots, policy)) {
        None => Some(Vec::new()),
        Some(Ok(ids)) => Some(ids),
        Some(Err(why)) => {
            out.revoked_refused = Some(why);
            None
        }
    };
    let is_revoked = |key: &PublicKey| revoked_ids.as_ref().is_some_and(|ids| ids.binary_search(&key.id::<S>()).is_ok());
    out.keys.extend(direct.iter().filter(|key| !is_revoked(key)).cloned());
    let live_roots: Vec<PublicKey> = roots.iter().filter(|root| !is_revoked(root)).cloned().collect();
    for (at, bytes) in certificates.iter().enumerate() {
        // No list to tell revoked keys by: no certificate is taken.
        if let Some(why) = out.revoked_refused {
            out.refused.push((at, why));
            continue;
        }
        match open_certificate::<S>(bytes, roots, policy) {
            Ok((_, root)) if !live_roots.contains(&root) => out.refused.push((at, Refusal::Revoked)),
            Ok((certificate, _)) if is_revoked(&certificate.key) => out.refused.push((at, Refusal::Revoked)),
            Ok((certificate, _)) => {
                if !out.keys.contains(&certificate.key) {
                    out.keys.push(certificate.key);
                }
            }
            Err(why) => out.refused.push((at, why)),
        }
    }
    out
}

#[cfg(test)]
mod tests;
