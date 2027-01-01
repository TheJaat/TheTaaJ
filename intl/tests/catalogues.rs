//! The catalogues tools/i18n.py compiled (K307, i18n-1), read by this
//! reader: `make i18n-host-test` compiles locale/*.po into
//! build/locale/ and runs this with INTL_CATALOGUES set to it. Without
//! it (a plain `cargo test`), nothing to read: passes.

use intl::mo::{Catalogue, Syntax};

fn read(name: &str) -> Option<Vec<u8>> {
    let dir = std::env::var("INTL_CATALOGUES").ok()?;
    Some(std::fs::read(format!("{dir}/{name}/LC_MESSAGES/taaj.mo")).unwrap_or_else(|why| panic!("{dir}/{name}: {why}")))
}

#[test]
fn german_is_read_whole() {
    let Some(data) = read("de") else { return };
    let de = Catalogue::parse(&data).expect("de.mo refused");
    assert_eq!(de.refused, 0, "entries of de.mo refused");
    assert!(de.len() > 150, "de.mo: only {} entries", de.len());
    assert_eq!(de.get(None, "Settings", Syntax::Braces), Some("Einstellungen"));
    assert_eq!(de.get(None, "Remove {name}?", Syntax::Braces), Some("{name} entfernen?"));
    let one = "{n} window is open: work not saved in it is lost.";
    let many = "{n} windows are open: work not saved in them is lost.";
    assert!(de.get_plural(None, one, many, 1, Syntax::Braces).unwrap().starts_with("{n} Fenster ist"));
    assert!(de.get_plural(None, one, many, 3, Syntax::Braces).unwrap().starts_with("{n} Fenster sind"));
}

#[test]
fn the_pseudo_locale_is_read_whole_and_marks_every_string() {
    let Some(data) = read("en@pseudo") else { return };
    let pseudo = Catalogue::parse(&data).expect("en@pseudo.mo refused");
    assert_eq!(pseudo.refused, 0);
    let shown = pseudo.get(None, "Type to search", Syntax::Braces).unwrap();
    assert!(shown.starts_with('[') && shown.ends_with(']') && shown.chars().count() >= "Type to search".len() * 14 / 10, "{shown}");
    assert!(pseudo.get(None, "Remove {name}?", Syntax::Braces).unwrap().contains("{name}"));
}
