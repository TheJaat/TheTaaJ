//! Contacts as vCards (contacts-1, K309): the model of a contact, vCards
//! read (`read`) and written (`write`), and contacts searched and sorted
//! (`order`). For `contacts`, the address book, and `mail` (a recipient
//! by name). No machine in it: tested on the host, and fuzzed
//! (fuzz/src/bin/vcard.rs). The design: docs/design/contacts.md.
//!
//! Written: vCard 4.0 (RFC 6350) only, one contact a card. Read: 4.0,
//! 3.0 (RFC 2426, what most phones export) and 2.1 (what Android's
//! export still writes, with QUOTED-PRINTABLE) - several cards a file.
//!
//! **A file read is untrusted.** Anyone made it; it may be any bytes.
//! The reader says "no" to what does not parse - a card at a time, so
//! one bad card does not take the others with it - and never panics,
//! loops, or takes memory or time past the caps below: memory at most a
//! few times the file's size (itself capped by the caller), time linear
//! in it.
//!
//! **Nothing is lost by editing.** What a `Contact` does not model - a
//! URL, a title, a second address, an X- property, a birthday it cannot
//! read - is kept as it came (`kept`) and written back; phones and
//! emails past what a window shows stay in their lists. Only inline
//! binary (2.1/3.0's base64 photos, sounds and keys) and any property
//! longer than `KEPT_MAX` are dropped, and `Parsed::dropped` counts them.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

pub mod order;
pub mod read;
pub mod text;
pub mod write;

pub use order::{find_by_name, fold, order, Query, Searched};
pub use read::{parse, Parsed, Refusal};
pub use write::{write, write_all};

/// The most bytes of one contact's file in the folder.
pub const FILE_MAX: usize = 1 << 20;
/// The most bytes of a file to import: an export of thousands of
/// contacts fits (a card is ~300 bytes without a photo).
pub const IMPORT_MAX: usize = 4 << 20;
/// The most cards read from one file, and contacts in the folder.
pub const CARDS_MAX: usize = 10_000;
/// The most properties (content lines) of one card.
pub const PROPERTIES_MAX: usize = 500;
/// The most bytes of one logical line (after unfolding). Past it, the
/// line is not gathered further and its card is refused.
pub const LINE_MAX: usize = 128 << 10;
/// The most bytes of a one-line value shown: a name, a company, a phone,
/// an email, a part of an address, the UID.
pub const FIELD_MAX: usize = 1024;
/// The most bytes of the note.
pub const NOTE_MAX: usize = 32 << 10;
/// The most bytes of a property kept as it came: a 4.0 photo as a
/// `data:` URI of a few KiB is kept, a large one dropped.
pub const KEPT_MAX: usize = 64 << 10;
/// The most phones, and emails, of one contact; past it, dropped.
pub const LIST_MAX: usize = 100;
/// The most parameters of a property, and values of a parameter.
pub const PARAMS_MAX: usize = 32;

/// What a phone or an email is for: TYPE's values, read loosely, written
/// as 4.0's lowercase words.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    Mobile,
    Home,
    Work,
    Fax,
    #[default]
    Other,
}

impl Kind {
    /// A phone's kinds, in the order a window's drop-down lists them.
    pub const ALL: [Kind; 5] = [Kind::Mobile, Kind::Home, Kind::Work, Kind::Fax, Kind::Other];
    /// An email's: no mobile or fax email.
    pub const EMAIL: [Kind; 3] = [Kind::Home, Kind::Work, Kind::Other];

    /// Its words in a window (plain English, for i18n-1's `tr!` later).
    pub fn name(self) -> &'static str {
        match self {
            Kind::Mobile => "Mobile",
            Kind::Home => "Home",
            Kind::Work => "Work",
            Kind::Fax => "Fax",
            Kind::Other => "Other",
        }
    }

    /// Its place in `ALL`.
    pub fn index(self) -> usize {
        Kind::ALL.iter().position(|&k| k == self).unwrap_or(4)
    }

    /// `ALL[index]`, Other past the end.
    pub fn at(index: usize) -> Kind {
        Kind::ALL.get(index).copied().unwrap_or(Kind::Other)
    }
}

/// What a phone, an email or the address came with beyond its value,
/// kind and preference - kept and written back: its group (Apple's
/// `item1.EMAIL` beside `item1.X-ABLabel`), its other TYPE words
/// (`voice`, `text`), its other parameters (`LABEL`, `GEO`, `ALTID`,
/// `LANGUAGE`, `PID`).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Extra {
    pub group: Option<String>,
    pub types: Vec<String>,
    pub params: Vec<Param>,
}

/// A phone number or an email, and what it is for.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Typed {
    pub kind: Kind,
    pub value: String,
    pub extra: Extra,
}

impl Typed {
    pub fn new(kind: Kind, value: &str) -> Typed {
        Typed { kind, value: String::from(value), extra: Extra::default() }
    }
}

/// A postal address: ADR's seven components (RFC 6350 6.3.1), each one
/// line of text (a component's list joined with ", ").
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Address {
    pub po_box: String,
    pub extended: String,
    pub street: String,
    pub locality: String,
    pub region: String,
    pub code: String,
    pub country: String,
}

impl Address {
    pub fn parts(&self) -> [&str; 7] {
        [&self.po_box, &self.extended, &self.street, &self.locality, &self.region, &self.code, &self.country]
    }

    pub fn is_empty(&self) -> bool {
        self.parts().iter().all(|part| part.is_empty())
    }
}

/// A birthday: a real day, with or without its year (4.0's `--MMDD`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Birthday {
    pub year: Option<u16>,
    pub month: u8,
    pub day: u8,
}

impl Birthday {
    /// A birthday, if it is a real day: a year of 1 to 9999 (the date
    /// picker's), February 29th only in a leap year or with no year.
    pub fn new(year: Option<u16>, month: u8, day: u8) -> Option<Birthday> {
        if year.is_some_and(|y| !(1..=9999).contains(&y)) || !(1..=12).contains(&month) || day == 0 {
            return None;
        }
        let leap = year.is_none_or(|y| (y % 4 == 0 && y % 100 != 0) || y % 400 == 0);
        let days = match month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        (day <= days).then_some(Birthday { year, month, day })
    }
}

/// A parameter of a kept property: its name (upper case) and values, as
/// read (RFC 6868's carets decoded in 4.0).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Param {
    pub name: String,
    pub values: Vec<String>,
}

/// A property kept as it came: its group, name (upper case),
/// parameters, and value as written - escaped, one line (QUOTED-PRINTABLE
/// decoded, line breaks as `\n`, control characters taken out).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Property {
    pub group: Option<String>,
    pub name: String,
    pub params: Vec<Param>,
    pub value: String,
}

/// A contact: what the address book shows and edits, and what it keeps.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Contact {
    /// UID: the card's, or made (`uuid`) for one that has none - empty
    /// until then.
    pub uid: String,
    /// FN: the name shown.
    pub name: String,
    /// N's five components (family, given, additional, prefixes,
    /// suffixes), each a list - as read, written back while the name is
    /// the one read with it (`n_name`).
    pub n: Option<Vec<Vec<String>>>,
    /// The name N came with: a name changed since gets an N made from it.
    pub n_name: String,
    /// ORG's components: the organisation, then its units. A window
    /// shows the first as the company.
    pub org: Vec<String>,
    /// TEL, the most preferred first.
    pub phones: Vec<Typed>,
    /// EMAIL, the most preferred first.
    pub emails: Vec<Typed>,
    /// The first ADR (the rest are kept).
    pub address: Option<Address>,
    /// Its group and other parameters.
    pub address_extra: Extra,
    pub birthday: Option<Birthday>,
    /// The first NOTE (the rest are kept).
    pub note: String,
    /// Every other property, as it came.
    pub kept: Vec<Property>,
}

impl Contact {
    /// The company: ORG's first component.
    pub fn company(&self) -> &str {
        self.org.first().map_or("", String::as_str)
    }

    /// The company set: ORG's first component, its units kept; none
    /// left when it is emptied and there are no units.
    pub fn set_company(&mut self, company: &str) {
        match self.org.first_mut() {
            Some(first) => *first = String::from(company),
            None if !company.is_empty() => self.org.push(String::from(company)),
            None => {}
        }
        if self.org.iter().all(String::is_empty) {
            self.org.clear();
        }
    }
}

/// A UID as RFC 4122's version 4 UUID, from 16 random bytes:
/// `urn:uuid:xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx`.
pub fn uuid(mut bytes: [u8; 16]) -> String {
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let mut out = String::from("urn:uuid:");
    for (n, byte) in bytes.iter().enumerate() {
        if matches!(n, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        out.push(hex(byte >> 4));
        out.push(hex(byte & 15));
    }
    out
}

/// A contact's file name in the folder, from 16 random bytes: 32
/// hexadecimal digits and `.vcf` - never anything from the card.
pub fn file_name(bytes: [u8; 16]) -> String {
    let mut out = String::with_capacity(36);
    for byte in bytes {
        out.push(hex(byte >> 4));
        out.push(hex(byte & 15));
    }
    out.push_str(".vcf");
    out
}

fn hex(nibble: u8) -> char {
    char::from(b"0123456789abcdef"[usize::from(nibble & 15)])
}

#[cfg(test)]
mod tests;
