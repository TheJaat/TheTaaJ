//! Contacts sorted and searched: text folded - case and Latin accents
//! ignored - so that "émile" sorts beside "Emma" and "lukasz" finds
//! "Łukasz".

use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;

use crate::Contact;

/// Latin Extended-A (U+0100-017F), each as its base letter; `*` for the
/// three of two letters (Ĳ ĳ, Œ œ: `fold` spells them).
const EXTENDED_A: &[u8; 128] = b"aaaaaaccccccccddddeeeeeeeeeegggggggghhhhiiiiiiiiii**jjkkkllllllllllnnnnnnnnnoooooo**rrrrrrssssssssttttttuuuuuuuuuuuuwwyyyzzzzzzs";

/// One lowercase character folded: its base letter for Latin-1 and
/// Latin Extended-A, nothing for a combining mark (U+0300-036F), else
/// itself.
fn fold_char(c: char, out: &mut String) {
    let base = match c {
        'à'..='å' => 'a',
        'æ' => return out.push_str("ae"),
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ð' => 'd',
        'ñ' => 'n',
        'ò'..='ö' | 'ø' => 'o',
        'ù'..='ü' => 'u',
        'ý' | 'ÿ' => 'y',
        'þ' => return out.push_str("th"),
        'ß' => return out.push_str("ss"),
        '\u{0132}' | '\u{0133}' => return out.push_str("ij"),
        '\u{0152}' | '\u{0153}' => return out.push_str("oe"),
        '\u{0100}'..='\u{017F}' => char::from(EXTENDED_A[c as usize - 0x100]),
        '\u{0300}'..='\u{036F}' => return,
        c => c,
    };
    out.push(base);
}

/// `text` folded: Unicode's simple lowercase, the accents off Latin
/// letters, combining marks dropped.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        for lower in c.to_lowercase() {
            fold_char(lower, &mut out);
        }
    }
    out
}

/// The order of the list: the folded name, then the name, then the UID -
/// a total order, so equal names keep one place.
pub fn order(a: &Contact, b: &Contact) -> Ordering {
    fold(&a.name).cmp(&fold(&b.name)).then_with(|| a.name.cmp(&b.name)).then_with(|| a.uid.cmp(&b.uid))
}

/// How much of the note is searched.
const NOTE_SEARCHED: usize = 256;

/// What a contact is searched by, made once when it is read or saved -
/// not at each key typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Searched {
    /// The folded name, company, emails and the note's start, each
    /// ended by a line break (a query never holds one, so it never
    /// matches across two).
    pub text: String,
    /// Each phone's digits, each ended by a space.
    pub digits: String,
}

impl Searched {
    pub fn of(contact: &Contact) -> Searched {
        let mut text = String::new();
        let mut note = contact.note.as_str();
        if note.len() > NOTE_SEARCHED {
            let mut end = NOTE_SEARCHED;
            while !note.is_char_boundary(end) {
                end -= 1;
            }
            note = &note[..end];
        }
        for part in [contact.name.as_str(), contact.company()].into_iter().chain(contact.emails.iter().map(|e| e.value.as_str())).chain([note]) {
            text.push_str(&fold(part).replace('\n', " "));
            text.push('\n');
        }
        let mut digits = String::new();
        for phone in &contact.phones {
            digits.extend(phone.value.chars().filter(char::is_ascii_digit));
            digits.push(' ');
        }
        Searched { text, digits }
    }
}

/// A search typed: folded once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    folded: String,
    /// Its digits, when it has no letters and three or more digits: a
    /// phone number, matched against the phones' digits.
    digits: Option<String>,
}

impl Query {
    pub fn new(typed: &str) -> Query {
        let folded = String::from(fold(typed).trim());
        let digits: String = typed.chars().filter(char::is_ascii_digit).collect();
        let phone = digits.len() >= 3 && !typed.chars().any(char::is_alphabetic);
        Query { folded, digits: phone.then_some(digits) }
    }

    pub fn is_empty(&self) -> bool {
        self.folded.is_empty()
    }

    /// Whether a contact (its `Searched`) matches: every contact does
    /// an empty query.
    pub fn matches(&self, searched: &Searched) -> bool {
        self.folded.is_empty() || searched.text.contains(self.folded.as_str()) || self.digits.as_ref().is_some_and(|d| searched.digits.contains(d.as_str()))
    }
}

/// The one contact `word` names, among those with an email (for `mail
/// send NAME`): the one whose folded name is the word, or - when none is
/// - the one with a word of its name starting with it. Err(how many
/// matched) when not exactly one: 0 none, 2 or more several - never a
/// guess.
pub fn find_by_name<'a>(contacts: &'a [Contact], word: &str) -> Result<&'a Contact, usize> {
    let word = fold(word.trim());
    if word.is_empty() {
        return Err(0);
    }
    let with_email: Vec<&Contact> = contacts.iter().filter(|c| !c.emails.is_empty()).collect();
    let whole: Vec<&Contact> = with_email.iter().copied().filter(|c| fold(&c.name) == word).collect();
    let found = if whole.is_empty() { with_email.iter().copied().filter(|c| fold(&c.name).split_whitespace().any(|w| w.starts_with(word.as_str()))).collect() } else { whole };
    match found.as_slice() {
        [one] => Ok(one),
        many => Err(many.len()),
    }
}
