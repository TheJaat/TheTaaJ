//! The `language` setting read (design section 5): a list of
//! preferences separated by ':', as gettext's LANGUAGE - `de_DE:de`,
//! `en@pseudo` - into the catalogue names to look for, in order.
//!
//! An entry is `ll`, `ll_CC` or `ll_NNN`, then an optional `@modifier`
//! (`ll` 2 or 3 lowercase letters, `CC` 2 uppercase letters, `NNN` 3
//! digits, the modifier 1 to 16 lowercase letters or digits); a
//! `.UTF-8` or `.utf8` after the country is dropped. Anything else is
//! ignored - nothing of it ever reaches a path. Each entry tries
//! `ll_CC@mod`, `ll@mod`, `ll_CC`, `ll` - GNU's order: the modifier
//! before the country, so `sr_RS@latin` falls to Latin `sr@latin`, not
//! Cyrillic `sr_RS`. English ends the list: `en`'s own catalogues
//! (`en_GB`, `en@pseudo`) are still tried, then bare `en` - the source -
//! ends it, as `C` and `POSIX` do. At most ENTRIES_MAX entries
//! are read.

use alloc::string::String;
use alloc::vec::Vec;

/// The most entries of the list read.
pub const ENTRIES_MAX: usize = 8;
/// The longest value read (settingsd's values are at most 256 bytes).
pub const VALUE_MAX: usize = 256;

/// An entry's parts, valid.
struct Entry<'a> {
    language: &'a str,
    country: Option<&'a str>,
    modifier: Option<&'a str>,
}

fn entry(text: &str) -> Option<Entry<'_>> {
    let (rest, modifier) = match text.split_once('@') {
        Some((rest, modifier)) => (rest, Some(modifier)),
        None => (text, None),
    };
    if let Some(modifier) = modifier {
        if modifier.is_empty() || modifier.len() > 16 || !modifier.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) {
            return None;
        }
    }
    let rest = match rest.split_once('.') {
        Some((rest, codeset)) if codeset.eq_ignore_ascii_case("utf-8") || codeset.eq_ignore_ascii_case("utf8") => rest,
        Some(_) => return None,
        None => rest,
    };
    let (language, country) = match rest.split_once('_') {
        Some((language, country)) => (language, Some(country)),
        None => (rest, None),
    };
    if !(2..=3).contains(&language.len()) || !language.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    if let Some(country) = country {
        let letters = country.len() == 2 && country.bytes().all(|b| b.is_ascii_uppercase());
        let digits = country.len() == 3 && country.bytes().all(|b| b.is_ascii_digit());
        if !letters && !digits {
            return None;
        }
    }
    Some(Entry { language, country, modifier })
}

/// The catalogue names `value` asks for, most wanted first, each once.
/// Empty means English: no catalogue is read.
pub fn wanted(value: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let value = value.get(..VALUE_MAX).unwrap_or(value);
    for text in value.split(':').map(str::trim).filter(|t| !t.is_empty()).take(ENTRIES_MAX) {
        if text == "C" || text == "POSIX" || text.starts_with("C.") {
            break;
        }
        let Some(e) = entry(text) else { continue };
        let mut tries: Vec<String> = Vec::new();
        if let (Some(country), Some(modifier)) = (e.country, e.modifier) {
            tries.push(alloc::format!("{}_{country}@{modifier}", e.language));
        }
        if let Some(modifier) = e.modifier {
            tries.push(alloc::format!("{}@{modifier}", e.language));
        }
        if let Some(country) = e.country {
            tries.push(alloc::format!("{}_{country}", e.language));
        }
        let english = e.language == "en";
        if !english {
            tries.push(String::from(e.language));
        }
        for name in tries {
            if !out.contains(&name) {
                out.push(name);
            }
        }
        if english {
            break;
        }
    }
    out
}

/// Whether `name` is one `wanted` could give: safe in a path.
pub fn is_catalogue_name(name: &str) -> bool {
    !name.contains(':') && wanted(name).first().is_some_and(|first| first == name)
}

/// Whether a domain's name may be used in a path: letters, digits,
/// '-' and '_', 1 to 32 of them.
pub fn is_domain(name: &str) -> bool {
    (1..=32).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(value: &str) -> Vec<String> {
        wanted(value)
    }

    #[test]
    fn fallback_chains() {
        assert_eq!(w("de"), ["de"]);
        assert_eq!(w("de_DE"), ["de_DE", "de"]);
        assert_eq!(w("de_DE:de:en"), ["de_DE", "de"]);
        assert_eq!(w("de_AT.UTF-8"), ["de_AT", "de"]);
        assert_eq!(w("sr_RS@latin"), ["sr_RS@latin", "sr@latin", "sr_RS", "sr"]);
        assert_eq!(w("es_419"), ["es_419", "es"]);
        assert_eq!(w("de_AT:fr"), ["de_AT", "de", "fr"]);
        assert_eq!(w("en@pseudo"), ["en@pseudo"]);
        assert_eq!(w("en_GB:de"), ["en_GB"], "English ends the list");
    }

    #[test]
    fn english_is_nothing_to_read() {
        for value in ["", "en", "en_US", "C", "POSIX", "C.UTF-8", "en:de", ":::", "C:de"] {
            let list = w(value);
            assert!(list.is_empty() || list == ["en_US"], "{value:?}: {list:?}");
        }
    }

    #[test]
    fn hostile_entries_are_ignored() {
        for bad in ["../../etc", "de/../x", "/de", "de_de", "DE", "d", "deut", "de_D", "de@", "de@Latin", "de.ISO-8859-1", "de\0", "de_DE@a/b", "de%", "de de", "é"] {
            assert!(w(bad).is_empty(), "{bad:?}");
        }
        assert_eq!(w("../x:de"), ["de"]);
        let long = "de:".repeat(100);
        assert_eq!(w(&long), ["de"]);
        assert_eq!(w("xx:yy:zz:aa:bb:cc:dd:ee:de"), ["xx", "yy", "zz", "aa", "bb", "cc", "dd", "ee"], "eight entries at most");
    }

    #[test]
    fn names_safe_in_paths() {
        for good in ["de", "de_DE", "sr@latin", "en@pseudo", "es_419"] {
            assert!(is_catalogue_name(good), "{good}");
        }
        for bad in ["", "..", "de/x", "de:fr", "en", "C"] {
            assert!(!is_catalogue_name(bad), "{bad}");
        }
        assert!(is_domain("taaj") && is_domain("my-app_2"));
        assert!(!is_domain("") && !is_domain("a/b") && !is_domain("..") && !is_domain(&"a".repeat(33)));
    }
}
