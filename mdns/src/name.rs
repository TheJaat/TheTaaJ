//! Names: labels of bytes, compared without ASCII case (RFC 6762 §16).
//!
//! A DNS-SD instance name is UTF-8 and may hold dots and spaces (RFC 6763
//! §4.1.1: "Printer 2.1 on the 3rd floor" is one label), so a name is
//! kept as its labels, never as one dotted string. Text is turned into a
//! name only where it is a host or a service type (`Name::parse`), and an
//! instance is joined to its type label by label (`Name::instance`).

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

/// The most bytes a name takes on the wire: each label's length byte
/// and bytes, and the root's zero (RFC 1035 §2.3.4).
pub const WIRE_MAX: usize = 255;
/// The longest label.
pub const LABEL_MAX: usize = 63;

#[derive(Clone, Debug, Default)]
pub struct Name {
    labels: Vec<Vec<u8>>,
}

impl Name {
    /// The root: no labels.
    pub fn root() -> Name {
        Name { labels: Vec::new() }
    }

    /// A name from its labels, None if one is empty or too long, or the
    /// whole would not fit on the wire.
    pub fn from_labels(labels: Vec<Vec<u8>>) -> Option<Name> {
        let name = Name { labels };
        (name.labels.iter().all(|label| !label.is_empty() && label.len() <= LABEL_MAX) && name.wire_len() <= WIRE_MAX).then_some(name)
    }

    /// `text` split at its dots (one at the end is allowed): for host
    /// names and service types, whose labels hold no dot. None if a label
    /// is empty or too long, or the name too long.
    pub fn parse(text: &str) -> Option<Name> {
        let text = text.strip_suffix('.').unwrap_or(text);
        if text.is_empty() {
            return None;
        }
        Name::from_labels(text.split('.').map(|label| label.as_bytes().to_vec()).collect())
    }

    /// `instance` (one label, whatever its bytes) before `kind`
    /// (`_ipp._tcp.local`).
    pub fn instance(instance: &str, kind: &Name) -> Option<Name> {
        let mut labels = alloc::vec![instance.as_bytes().to_vec()];
        labels.extend(kind.labels.iter().cloned());
        Name::from_labels(labels)
    }

    /// This name with `suffix`'s labels after it.
    pub fn join(&self, suffix: &Name) -> Option<Name> {
        let mut labels = self.labels.clone();
        labels.extend(suffix.labels.iter().cloned());
        Name::from_labels(labels)
    }

    pub fn labels(&self) -> &[Vec<u8>] {
        &self.labels
    }

    pub(crate) fn push(&mut self, label: Vec<u8>) {
        self.labels.push(label);
    }

    /// The bytes it takes on the wire, uncompressed.
    pub fn wire_len(&self) -> usize {
        self.labels.iter().map(|label| 1 + label.len()).sum::<usize>() + 1
    }

    /// Uncompressed, as on the wire (for the tie-break's bytes, §8.2).
    pub fn write_plain(&self, out: &mut Vec<u8>) {
        for label in &self.labels {
            out.push(label.len() as u8);
            out.extend_from_slice(label);
        }
        out.push(0);
    }

    /// Whether the name ends in `.local` (RFC 6762 §3).
    pub fn is_local(&self) -> bool {
        self.labels.last().is_some_and(|label| label.eq_ignore_ascii_case(b"local"))
    }

    /// Whether `suffix` is the end of this name (or all of it).
    pub fn ends_with(&self, suffix: &Name) -> bool {
        self.labels.len() >= suffix.labels.len()
            && self.labels[self.labels.len() - suffix.labels.len()..].iter().zip(&suffix.labels).all(|(a, b)| a.eq_ignore_ascii_case(b))
    }

    /// The first label, as text (lossy): an instance's name.
    pub fn first(&self) -> String {
        self.labels.first().map(|label| String::from_utf8_lossy(label).into_owned()).unwrap_or_default()
    }

    /// The name without its first label.
    pub fn parent(&self) -> Name {
        Name { labels: self.labels.iter().skip(1).cloned().collect() }
    }

    /// Lower-cased labels: a key two names equal without case share.
    pub fn key(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.wire_len());
        for label in &self.labels {
            out.push(label.len() as u8);
            out.extend(label.iter().map(u8::to_ascii_lowercase));
        }
        out
    }
}

impl PartialEq for Name {
    fn eq(&self, other: &Name) -> bool {
        self.labels.len() == other.labels.len() && self.labels.iter().zip(&other.labels).all(|(a, b)| a.eq_ignore_ascii_case(b))
    }
}

impl Eq for Name {}

impl fmt::Display for Name {
    /// Dotted; a dot or backslash inside a label escaped with a
    /// backslash, a byte that is not printable ASCII as `\DDD` - unless
    /// it is part of valid UTF-8, which is shown as it is (an instance's
    /// name is for people).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.labels.is_empty() {
            return f.write_str(".");
        }
        for (n, label) in self.labels.iter().enumerate() {
            if n > 0 {
                f.write_str(".")?;
            }
            match core::str::from_utf8(label) {
                Ok(text) => {
                    for c in text.chars() {
                        match c {
                            '.' | '\\' => write!(f, "\\{c}")?,
                            c if c.is_control() => write!(f, "\\{:03}", c as u32)?,
                            // Invisible formatting (bidi, zero-width): its
                            // bytes, as escape() shows them (review 2).
                            c if crate::client::formatting(c) => {
                                let mut buffer = [0u8; 4];
                                for byte in c.encode_utf8(&mut buffer).bytes() {
                                    write!(f, "\\{byte:03}")?;
                                }
                            }
                            c => write!(f, "{c}")?,
                        }
                    }
                }
                Err(_) => {
                    for &byte in label {
                        match byte {
                            b'.' | b'\\' => write!(f, "\\{}", byte as char)?,
                            0x21..=0x7E => write!(f, "{}", byte as char)?,
                            byte => write!(f, "\\{byte:03}")?,
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
