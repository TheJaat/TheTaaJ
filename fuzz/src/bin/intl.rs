//! Translations' catalogues (intl/, K307, i18n-1): a `.mo` comes from a
//! package, which may be anyone's. The bytes read as a catalogue, then
//! every lookup and `fill` on what was accepted - in both syntaxes,
//! with the caller's strings taken from the input too; and the plural
//! rule and the language list on their own.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    if let Ok(catalogue) = intl::Catalogue::parse(data) {
        let _ = catalogue.len();
        let text = core::str::from_utf8(data).unwrap_or("");
        for (message, plural) in [("Settings", "Settingss"), ("%d file", "%d files"), ("{n} file", "{n} files"), (text, text)] {
            for syntax in [intl::Syntax::Braces, intl::Syntax::Printf] {
                if let Some(found) = catalogue.get(None, message, syntax) {
                    let _ = intl::fill(found, &[("n", &1), ("name", &"x")]);
                }
                let _ = catalogue.get(Some("menu"), message, syntax);
                for n in [0, 1, 2, 5, 11, 101, u64::MAX] {
                    let _ = catalogue.get_plural(None, message, plural, n, syntax);
                }
            }
        }
    }
    if let Ok(text) = core::str::from_utf8(data) {
        if let Some(rule) = intl::plural::Plural::new(3, text) {
            for n in [0, 1, 2, 3, 1000, u64::MAX] {
                let _ = rule.form(n);
            }
        }
        let _ = intl::plural::Plural::from_header(text);
        let _ = intl::language::wanted(text);
        let (a, b) = text.split_at(text.len() / 2 - (0..=text.len() / 2).find(|k| text.is_char_boundary(text.len() / 2 - k)).unwrap_or(0));
        let _ = intl::placeholder::printf_matches(a, b, false);
        let _ = intl::placeholder::braces_match(a, b, true);
        let _ = intl::fill(a, &[("", &b)]);
    }
});
