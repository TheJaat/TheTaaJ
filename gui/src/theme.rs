//! The theme as the machine's settings keep it (K231, theme-2): light or
//! dark, chosen in the settings window (`abi::display::THEME`) and kept
//! by settingsd (K150) as `desktop.theme`, so that a boot comes up in
//! the look the user chose - not only a display restart, which the
//! display's hold already covered (desktop-19).
//!
//! The colours themselves are `toolkit::Theme`'s (`new`, `light`,
//! `high_contrast`), each host-tested for WCAG AA there. This module is
//! only the kept value, read untrusted. It is not in `toolkit`, whose
//! interface is locked (K275): the display's reading of a setting is no
//! application's business.

/// The setting's name in settingsd: `light` or `dark`.
pub const SETTING: &str = "desktop.theme";

/// The value kept for a theme: `light` or `dark`.
pub fn value(light: bool) -> &'static str {
    if light {
        "light"
    } else {
        "dark"
    }
}

/// Why a kept value was refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refused {
    /// Not `light` or `dark`.
    NotLightOrDark,
}

/// The kept value, read untrusted - the file is anyone's who may change
/// settings, or a disk's after a crash: `light` (true) or `dark`
/// (false), spaces round it allowed (a file edited by hand). Anything
/// else is refused, and the display then keeps the theme it has: unlike
/// reduce motion, no choice of theme is the safer one, and high contrast
/// (which is) is a setting of its own.
pub fn read(value: &str) -> Result<bool, Refused> {
    match value.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\r' || c == '\n') {
        "light" => Ok(true),
        "dark" => Ok(false),
        _ => Err(Refused::NotLightOrDark),
    }
}

/// A watched change's text, `name=value` (`abi::settings::CHANGED`): the
/// value read, if it is the theme's - None for another setting (a watch
/// is by prefix: `desktop.theme-x` is not this one).
pub fn changed(text: &str) -> Option<Result<bool, Refused>> {
    let (name, value) = text.split_once('=')?;
    (name == SETTING).then(|| read(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_theme_is_read_whatever_the_file_holds() {
        assert_eq!(read("light"), Ok(true));
        assert_eq!(read("dark"), Ok(false));
        assert_eq!(read(" dark \r\n"), Ok(false), "a hand-edited line");
        for bad in ["", " ", "Light", "DARK", "1", "0", "on", "off", "true", "lig ht", "light dark", "lightt", "\u{1b}[2Jlight", "light\0", "\u{feff}dark", "-dark", "dárk", "contrast"] {
            assert_eq!(read(bad), Err(Refused::NotLightOrDark), "{bad:?}");
        }
        for light in [true, false] {
            assert_eq!(read(value(light)), Ok(light));
        }
    }

    #[test]
    fn a_watched_change_is_the_themes_only_by_its_exact_name() {
        assert_eq!(changed("desktop.theme=light"), Some(Ok(true)));
        assert_eq!(changed("desktop.theme=dark"), Some(Ok(false)));
        assert_eq!(changed("desktop.theme=pink"), Some(Err(Refused::NotLightOrDark)));
        assert_eq!(changed("desktop.theme-x=light"), None, "a longer name the prefix watch also gives");
        assert_eq!(changed("desktop.reduce-motion=on"), None);
        assert_eq!(changed("desktop.theme"), None, "no '=': not a change");
        assert_eq!(changed("desktop.theme=light=dark"), Some(Err(Refused::NotLightOrDark)), "only the first '=' splits");
    }

    #[test]
    fn the_value_written_is_what_the_display_reads_back() {
        // What `set_light` writes (`SETTING=value`) comes back through
        // `changed` as the same choice: a round trip through settingsd.
        for light in [true, false] {
            assert_eq!(changed(&format!("{SETTING}={}", value(light))), Some(Ok(light)));
        }
    }
}
