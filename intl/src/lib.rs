//! Translations (K307, i18n-1; docs/design/translation.md): the user
//! interface in the language the `language` setting asks for.
//!
//! - `mo`: a GNU `.mo` catalogue, read strictly - catalogues come from
//!   packages, so they are untrusted.
//! - `plural`: gettext's plural rule, a bounded evaluator.
//! - `placeholder`: a translation may not change what is formatted -
//!   checked at each lookup against the caller's own strings - and
//!   `fill`, which puts a Rust message's named arguments into it.
//! - `language`: the setting's list of preferences, into catalogue names.
//!
//! And the program's translations: `install`ed once they are read (by
//! `taaj::intl::start`, which does the reading), looked up by the
//! macros below. Before that, or in English, every lookup gives the
//! original. The default domain is the program's; `SYSTEM` ("taaj") is
//! the toolkit's and the system's own, looked up with `dtr`.
//!
//! ```ignore
//! tr!("Settings")                      // &'static str
//! trc!("menu", "Open")                 // with a context
//! trn!("{n} file", "{n} files", count) // &'static str, the form for count
//! trf!("Remove {name}?", name = name)  // String, filled in
//! trnf!("{n} file", "{n} files", count, n = count)
//! tr_noop!("Pointer speed")            // the literal, marked for extraction
//! ```
//!
//! `tools/i18n.py extract` finds the strings in these macros (and in
//! `tr_noop!`), so each must be a literal.

#![no_std]

extern crate alloc;

pub mod language;
pub mod mo;
pub mod placeholder;
pub mod plural;

pub use mo::{Catalogue, Refusal, Syntax};
pub use placeholder::fill;

use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicPtr, Ordering};

/// The system's own domain: the toolkit's words, the display, the
/// system's programs.
pub const SYSTEM: &str = "taaj";

/// A domain's catalogues, the most wanted language first.
pub struct Domain {
    pub name: String,
    pub catalogues: Vec<Catalogue<'static>>,
}

impl Domain {
    /// `message`'s translation in the first catalogue that has one.
    pub fn get(&self, context: Option<&str>, message: &str, syntax: Syntax) -> Option<&'static str> {
        self.catalogues.iter().find_map(|c| c.get(context, message, syntax))
    }

    /// The form of `message`/`plural` for `n` in the first catalogue
    /// that has one.
    pub fn get_plural(&self, context: Option<&str>, message: &str, plural: &str, n: u64, syntax: Syntax) -> Option<&'static str> {
        self.catalogues.iter().find_map(|c| c.get_plural(context, message, plural, n, syntax))
    }
}

/// A program's translations: the language asked for, its domains (the
/// first the default), and what to call with a lookup none had.
pub struct Translations {
    pub language: String,
    pub domains: Vec<Domain>,
    pub missed: Option<fn(&str)>,
}

/// The program's translations: null for none (English). Only ever a
/// pointer from `Box::leak` - never freed - so a `&'static` to it, and
/// to the strings in it, stays valid for the program's life.
static CURRENT: AtomicPtr<Translations> = AtomicPtr::new(core::ptr::null_mut());

/// `translations` made the program's. They are kept for good: what a
/// lookup gave (`&'static str`) may be held anywhere. A program that
/// changes its language (the display) keeps what it made for each
/// language and installs it again, rather than making it again.
pub fn install(translations: &'static Translations) {
    CURRENT.store(translations as *const Translations as *mut Translations, Ordering::Release);
}

/// Back to English: nothing installed. Earlier translations stay valid.
pub fn uninstall() {
    CURRENT.store(core::ptr::null_mut(), Ordering::Release);
}

/// `translations` kept for the program's life.
pub fn keep(translations: Translations) -> &'static Translations {
    alloc::boxed::Box::leak(alloc::boxed::Box::new(translations))
}

fn current() -> Option<&'static Translations> {
    let pointer = CURRENT.load(Ordering::Acquire);
    // SAFETY: CURRENT holds null or a pointer `install` was given from a
    // `&'static Translations` (`keep`: Box::leak), which is never freed
    // or written through; so a shared `&'static` to it is sound.
    unsafe { pointer.as_ref() }
}

/// The language installed (the setting's value), if not English.
pub fn language() -> Option<&'static str> {
    current().map(|t| t.language.as_str())
}

fn domain(translations: &'static Translations, name: Option<&str>) -> Option<&'static Domain> {
    match name {
        None => translations.domains.first(),
        Some(name) => translations.domains.iter().find(|d| d.name == name),
    }
}

/// The domains a lookup tries: `name`'s; or for the default domain, the
/// program's and then the system's - the toolkit's own words (the
/// panel's, a dialog's Cancel) are looked up in the default domain by
/// gui's helpers, and a packaged program's default domain is its own
/// (the code review's finding 9).
fn domains(translations: &'static Translations, name: Option<&str>) -> impl Iterator<Item = &'static Domain> {
    let first = domain(translations, name);
    let system = match (name, first) {
        (None, Some(d)) if d.name != SYSTEM => domain(translations, Some(SYSTEM)),
        _ => None,
    };
    first.into_iter().chain(system)
}

/// The lookup behind every macro: `message` (in `context`) in `name`'s
/// catalogues (None: the default domain), or `message` itself.
/// `quiet`: a miss is not reported (a string that was never meant to be
/// in a catalogue: a package's menu entry's name).
pub fn lookup<'a>(name: Option<&str>, context: Option<&str>, message: &'a str, quiet: bool) -> &'a str {
    if message.is_empty() {
        return message;
    }
    let Some(translations) = current() else { return message };
    if let Some(found) = domains(translations, name).find_map(|d| d.get(context, message, Syntax::Braces)) {
        return found;
    }
    if let (false, Some(missed)) = (quiet, translations.missed) {
        missed(message);
    }
    message
}

/// The plural lookup: the form for `n`, or English's rule.
pub fn lookup_plural<'a>(name: Option<&str>, context: Option<&str>, message: &'a str, plural: &'a str, n: u64) -> &'a str {
    let english = if n == 1 { message } else { plural };
    let Some(translations) = current() else { return english };
    if let Some(found) = domains(translations, name).find_map(|d| d.get_plural(context, message, plural, n, Syntax::Braces)) {
        return found;
    }
    if let Some(missed) = translations.missed {
        missed(message);
    }
    english
}

/// `message` in the default domain.
pub fn tr(message: &str) -> &str {
    lookup(None, None, message, false)
}

/// `message` in the default domain, a miss not reported.
pub fn tr_quiet(message: &str) -> &str {
    lookup(None, None, message, true)
}

/// `message` in domain `name` (the toolkit's words: `SYSTEM`).
pub fn dtr<'a>(name: &str, message: &'a str) -> &'a str {
    lookup(Some(name), None, message, false)
}

/// `message` in domain `name`, a miss not reported.
pub fn dtr_quiet<'a>(name: &str, message: &'a str) -> &'a str {
    lookup(Some(name), None, message, true)
}

/// `message` in the default domain, in `context`.
pub fn trc<'a>(context: &str, message: &'a str) -> &'a str {
    lookup(None, Some(context), message, false)
}

/// The form of `message`/`plural` for `n`, in the default domain.
pub fn trn<'a>(message: &'a str, plural: &'a str, n: u64) -> &'a str {
    lookup_plural(None, None, message, plural, n)
}

/// `dtr`'s plural.
pub fn dtrn<'a>(name: &str, message: &'a str, plural: &'a str, n: u64) -> &'a str {
    lookup_plural(Some(name), None, message, plural, n)
}

#[macro_export]
macro_rules! tr {
    ($message:literal) => {
        $crate::tr($message)
    };
}

#[macro_export]
macro_rules! trc {
    ($context:literal, $message:literal) => {
        $crate::trc($context, $message)
    };
}

#[macro_export]
macro_rules! trn {
    ($message:literal, $plural:literal, $n:expr) => {
        $crate::trn($message, $plural, ($n) as u64)
    };
}

/// A message with named arguments, filled in: a String.
#[macro_export]
macro_rules! trf {
    ($message:literal $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::fill($crate::tr($message), &[$((stringify!($name), &$value as &dyn core::fmt::Display)),*])
    };
}

/// A plural message with named arguments, filled in: a String.
#[macro_export]
macro_rules! trnf {
    ($message:literal, $plural:literal, $n:expr $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::fill($crate::trn($message, $plural, ($n) as u64), &[$((stringify!($name), &$value as &dyn core::fmt::Display)),*])
    };
}

/// The literal itself, marked for extraction: for a table of strings
/// that is translated where it is used (`tr`, `dtr`).
#[macro_export]
macro_rules! tr_noop {
    ($message:literal) => {
        $message
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    static MISSES: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

    fn missed(_: &str) {
        MISSES.fetch_add(1, Ordering::Relaxed);
    }

    /// One test, since the translations are the program's (one global).
    #[test]
    fn installed_translations() {
        assert_eq!(tr!("Settings"), "Settings", "English before anything is installed");
        assert_eq!(trn!("{n} file", "{n} files", 1), "{n} file");
        assert_eq!(trn!("{n} file", "{n} files", 2), "{n} files");
        assert_eq!(language(), None);
        let header = mo::tests::HEADER;
        let de: &'static [u8] = mo::tests::build(
            &[(b"", header), (b"Settings", "Einstellungen".as_bytes()), (b"{n} file\0{n} files", "{n} Datei\0{n} Dateien".as_bytes()), (b"Remove {name}?", "{name} entfernen?".as_bytes()), (b"menu\x04Open", "Öffnen".as_bytes())],
            false,
        )
        .leak();
        let taaj: &'static [u8] = mo::tests::build(&[(b"", header), (b", button", ", Schaltfläche".as_bytes())], false).leak();
        let fr: &'static [u8] = mo::tests::build(&[(b"", b"Plural-Forms: nplurals=2; plural=(n > 1);\n"), (b"Settings", "Paramètres".as_bytes()), (b"Quit", "Quitter".as_bytes())], false).leak();
        let t = keep(Translations {
            language: String::from("de:fr"),
            domains: vec![
                Domain { name: String::from("app"), catalogues: vec![Catalogue::parse(de).unwrap(), Catalogue::parse(fr).unwrap()] },
                Domain { name: String::from(SYSTEM), catalogues: vec![Catalogue::parse(taaj).unwrap()] },
            ],
            missed: Some(missed),
        });
        install(t);
        assert_eq!(language(), Some("de:fr"));
        assert_eq!(tr!("Settings"), "Einstellungen");
        assert_eq!(tr!("Quit"), "Quitter", "German lacks it: French, the next language");
        assert_eq!(trc!("menu", "Open"), "Öffnen");
        assert_eq!(dtr(SYSTEM, ", button"), ", Schaltfläche");
        assert_eq!(dtr(SYSTEM, "Settings"), "Settings", "not in that domain");
        assert_eq!(tr!(", button"), ", Schaltfläche", "the default domain's miss looked up in the system's");
        assert_eq!(dtr("app", ", button"), ", button", "a domain named: that one only");
        assert_eq!(dtr("nobody", "Settings"), "Settings");
        assert_eq!(trf!("Remove {name}?", name = "a.txt"), "a.txt entfernen?");
        assert_eq!(trnf!("{n} file", "{n} files", 3, n = 3), "3 Dateien");
        assert_eq!(trnf!("{n} file", "{n} files", 1, n = 1), "1 Datei");
        assert_eq!(tr!(""), "", "never the header");
        let before = MISSES.load(Ordering::Relaxed);
        assert_eq!(tr!("Nowhere"), "Nowhere");
        assert_eq!(tr_quiet("Nowhere"), "Nowhere");
        assert_eq!(MISSES.load(Ordering::Relaxed), before + 1, "one miss reported, the quiet one not");
        assert_eq!(tr_noop!("Pointer speed"), "Pointer speed");
        uninstall();
        assert_eq!(tr!("Settings"), "Settings");
    }
}
