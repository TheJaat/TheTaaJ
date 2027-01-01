//! A program's translations read (K307, i18n-1; docs/design/translation.md):
//! the `language` setting asked of settingsd, the catalogues read from
//! /system/share/locale/LANG/LC_MESSAGES/DOMAIN.mo through the packages
//! service, and installed for `tr!` and the rest (`intl`, re-exported
//! as `gui::intl`).
//!
//! ```ignore
//! taaj::intl::start("settings", "taaj"); // once, before the window
//! use gui::intl::tr;
//! Button::new(place, tr!("Back").as_bytes());
//! ```
//!
//! English - no setting, or one that asks for nothing valid - reads no
//! file and installs nothing: every lookup gives its original. Anything
//! that fails (no settings or packages name, no answer within PATIENCE,
//! a catalogue refused) is English for that part, and said in the log.
//! The system's domain (`intl::SYSTEM`, "taaj": the toolkit's own words)
//! is always read beside the program's.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::files::{FileError, Files, Status};
use crate::sync::Mutex;
use intl::{Catalogue, Domain, Translations};

/// The setting: a list of languages, `de_DE:de` (intl::language).
pub const SETTING: &str = "language";
/// Where the catalogues are, under /system.
pub const DIRECTORY: &str = "share/locale";
/// How long settingsd's answer, and each file, is waited for: 1 s.
pub const PATIENCE: u64 = abi::TICKS_PER_SECOND;
/// The most different misses logged (`[intl] ... not translated`).
const MISSES_LOGGED: usize = 32;

/// The program's name, for the log, and the misses already logged.
static PROGRAM: Mutex<String> = Mutex::new(String::new());
static MISSES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn log(line: &str) {
    let _ = crate::debug_write(format!("[intl] {line}\n").as_bytes());
}

/// A lookup no catalogue had, with one installed: logged once, the first
/// MISSES_LOGGED different ones - for translators, and for the
/// pseudo-locale's test (no string may be missed).
fn missed(message: &str) {
    let mut misses = MISSES.lock();
    if misses.len() >= MISSES_LOGGED || misses.iter().any(|m| m == message) {
        return;
    }
    misses.push(String::from(message));
    drop(misses);
    let program = PROGRAM.lock().clone();
    log(&format!("{program}: not translated: {message:?}"));
}

/// Reads the language and the catalogues of `domain` (and the system's)
/// and installs them; `program` names it in the log. The language
/// installed, or None for English.
pub fn start(program: &str, domain: &str) -> Option<&'static str> {
    let value = match crate::settings::get(SETTING, PATIENCE) {
        Ok(Some(value)) => value,
        Ok(None) => return None,
        // Not said: a program without the settings name, or started
        // before settingsd, is English as it always was - its log as it
        // always was too.
        Err(_) => return None,
    };
    if intl::language::wanted(&value).is_empty() {
        return None;
    }
    let Some(packages) = crate::services().and_then(|services| services.lookup("packages").ok()) else {
        log(&format!("{program}: {}: no /system to read catalogues from: English", intl::language::wanted(&value).join(":")));
        return None;
    };
    let files = Files::with_patience(packages, PATIENCE);
    let loaded = load(&files, program, &value, domain);
    let _ = crate::close(packages);
    let translations = loaded?;
    intl::install(intl::keep(translations));
    intl::language()
}

/// The translations `value` asks for, of `domain` and the system's, read
/// with `files` (the packages service's /system), or None when there is
/// not one catalogue for them. Each domain's catalogues logged.
pub fn load(files: &Files, program: &str, value: &str, domain: &str) -> Option<Translations> {
    load_checked(files, program, value, domain).ok().flatten()
}

/// `load`, telling apart "no catalogue" (Ok(None): English) and "none
/// read because a read failed" (Err: a slow /system, worth trying
/// again - the display does).
#[allow(clippy::result_unit_err)]
pub fn load_checked(files: &Files, program: &str, value: &str, domain: &str) -> Result<Option<Translations>, ()> {
    *PROGRAM.lock() = String::from(program);
    let wanted = intl::language::wanted(value);
    if wanted.is_empty() || !intl::language::is_domain(domain) {
        return Ok(None);
    }
    // The setting's value only as intl took it - checked names - in the
    // log and as the language's name (the code review's finding 6: a
    // value with a newline in it could have written a line of its own).
    let value = wanted.join(":");
    let mut domains = Vec::new();
    let mut found = 0;
    let mut failed = false;
    for name in [domain, intl::SYSTEM] {
        if domains.iter().any(|d: &Domain| d.name == name) {
            continue;
        }
        let mut catalogues = Vec::new();
        let mut said = Vec::new();
        for language in &wanted {
            let path = format!("{DIRECTORY}/{language}/LC_MESSAGES/{name}.mo");
            match read(files, &path) {
                Ok(Some(catalogue)) => {
                    said.push(format!("{language} {name}.mo, {} messages, {} refused", catalogue.len(), catalogue.refused));
                    catalogues.push(catalogue);
                }
                Ok(None) => {}
                Err((again, why)) => {
                    failed |= again;
                    said.push(format!("{language} {name}.mo not read: {why}"));
                }
            }
        }
        if !said.is_empty() {
            log(&format!("{program}: {}", said.join("; ")));
        }
        found += catalogues.len();
        domains.push(Domain { name: String::from(name), catalogues });
    }
    if found == 0 {
        log(&format!("{program}: {value}: no catalogue: English"));
        return if failed { Err(()) } else { Ok(None) };
    }
    Ok(Some(Translations { language: value, domains, missed: Some(missed) }))
}

/// The catalogue at `path` under /system: None if there is none; read
/// into one buffer of at most FILE_MAX and one more byte (that byte
/// means too big), parsed, and kept for good only if it is accepted.
/// Err says why, and whether reading again may help (a file service that
/// did not answer) - not for a catalogue refused, which stays so.
fn read(files: &Files, path: &str) -> Result<Option<Catalogue<'static>>, (bool, &'static str)> {
    let mut bytes = Vec::new();
    let got = files.read(path, |piece| {
        let room = (intl::mo::FILE_MAX + 1).saturating_sub(bytes.len());
        bytes.extend_from_slice(&piece[..piece.len().min(room)]);
    });
    match got {
        Ok(_) => {}
        Err(FileError::Refused(Status::NotFound)) => return Ok(None),
        Err(why) => return Err((true, why.describe())),
    }
    Catalogue::parse(&bytes).map_err(|refusal| (false, refusal.describe()))?;
    // Accepted: kept for the program's life (a lookup's &'static str
    // points into it), and parsed again from where it is kept.
    let kept: &'static [u8] = bytes.leak();
    Catalogue::parse(kept).map(Some).map_err(|refusal| (false, refusal.describe()))
}
