//! The accent colour (look-1, docs/design/look.md §1): the colour of the
//! window with the keys - its title bar and edge - the start button, the
//! focused task's mark, and in every program the focus ring and the
//! selection (`toolkit::Role::Accent`, `Focus`, `Selection`). One of
//! `PALETTE`'s eight or any other (`#rrggbb`), chosen in Settings'
//! Appearance page (`abi::display::ACCENT`), the shell (`display accent
//! blue`) or `search` ("accent blue"); kept by settingsd as
//! `desktop.accent`; told to every window (`protocol::Event::Accent`).
//! High contrast ignores it: its yellow is for those who need it.
//!
//! Any colour is allowed, so the colours drawn with it are worked out
//! here so that text on them is always readable (WCAG AA, 4.5:1): `ink`
//! picks the text's colour, `shades` the lighter and darker shades the
//! title bar's gradient, the frame's edge and the pressed start button
//! use - each kept AA with that ink.
//!
//! Like `theme`, outside `toolkit`, whose interface is locked (K275).

/// The setting's name in settingsd: `#rrggbb`.
pub const SETTING: &str = "desktop.accent";

/// Today's amber: the accent before one is chosen, and the one a program
/// that does not know `Event::Accent` keeps.
pub const DEFAULT: u32 = 0xE8A838;

/// The palette Settings offers, by the names the shell and `search`
/// take: hues spread round the wheel. Amber takes the theme's navy
/// text, the others white - each at least 4.8:1 (the host tests).
pub const PALETTE: [(&str, u32); 8] = [
    ("amber", DEFAULT),
    ("blue", 0x2B6CB0),
    ("teal", 0x1F7F78),
    ("green", 0x2E7D32),
    ("purple", 0x7A55C8),
    ("pink", 0xC2407F),
    ("red", 0xC0392B),
    ("graphite", 0x5A6478),
];

/// The theme's dark text (`toolkit::Theme::new`'s `title_text`): the
/// ink on an accent light enough for it.
pub const NAVY: u32 = 0x101830;
const WHITE: u32 = 0xFFFFFF;
const BLACK: u32 = 0x000000;

/// Why a kept value or a word was refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refused {
    /// Not `#` and six hex digits, nor a palette name.
    NotAColour,
}

/// A colour as the shell, `search` or a hand-edited file says it: a
/// palette name, or `#rrggbb` (either case) - spaces round it allowed.
/// Read untrusted: anything else is refused.
pub fn read(value: &str) -> Result<u32, Refused> {
    let value = value.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\r' || c == '\n');
    if let Some(&(_, rgb)) = PALETTE.iter().find(|(name, _)| *name == value) {
        return Ok(rgb);
    }
    let hex = value.strip_prefix('#').ok_or(Refused::NotAColour)?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Refused::NotAColour);
    }
    u32::from_str_radix(hex, 16).map_err(|_| Refused::NotAColour)
}

/// The value kept for `rgb`: `#rrggbb`, lower case.
pub fn value(rgb: u32) -> [u8; 7] {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = [b'#'; 7];
    for (n, byte) in out[1..].iter_mut().enumerate() {
        *byte = HEX[((rgb >> (20 - 4 * n)) & 0xF) as usize];
    }
    out
}

/// A watched change's text, `name=value` (`abi::settings::CHANGED`): the
/// colour read, if it is this setting's - None for another (a watch is
/// by prefix).
pub fn changed(text: &str) -> Option<Result<u32, Refused>> {
    let (name, value) = text.split_once('=')?;
    (name == SETTING).then(|| read(value))
}

/// The palette's name for `rgb`, if it is one of them.
pub fn name(rgb: u32) -> Option<&'static str> {
    PALETTE.iter().find(|(_, colour)| *colour == rgb).map(|(name, _)| *name)
}

/// The display's message and the window event carry it as three bytes.
pub fn bytes(rgb: u32) -> [u8; 3] {
    [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]
}

pub fn from_bytes(bytes: [u8; 3]) -> u32 {
    u32::from(bytes[0]) << 16 | u32::from(bytes[1]) << 8 | u32::from(bytes[2])
}

/// A colour's relative luminance (WCAG 2) as an integer, in units of
/// 1/(4095 x 10,000): each channel's linear light from
/// `gfx::srgb::TO_LINEAR` (0 to 4095), weighted 2126, 7152 and 722 (of
/// 10,000).
fn luminance(rgb: u32) -> u64 {
    let light = |shift: u32| u64::from(gfx::srgb::TO_LINEAR[((rgb >> shift) & 0xFF) as usize]);
    2126 * light(16) + 7152 * light(8) + 722 * light(0)
}

/// WCAG's contrast ratio of two colours, times 100 (rounded down):
/// (L1 + 0.05) / (L2 + 0.05), the lighter over the darker. Luminance
/// here is in units of 1/(4095 x 10,000), so 0.05 is 4095 x 500.
pub fn ratio(a: u32, b: u32) -> u32 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    let offset = 4095 * 500;
    ((hi + offset) * 100 / (lo + offset)) as u32
}

/// What a text must reach against what it is drawn on (AA: 4.5:1),
/// with a little room: the tables' 4096 levels are not exactly the
/// formula's, and the host tests check the pairs with the formula
/// itself.
const AA: u32 = 455;

/// The text's colour on `accent`: the theme's navy where it is AA,
/// else white where that is, else black - one of black and white is
/// always at least 4.58:1 against any colour, so if white is not AA,
/// black is.
pub fn ink(accent: u32) -> u32 {
    [NAVY, WHITE].into_iter().find(|&ink| ratio(ink, accent) >= AA).unwrap_or(BLACK)
}

/// `rgb` mixed towards `to` by `share` of 255, channel by channel,
/// rounded.
pub fn towards(rgb: u32, to: u32, share: u32) -> u32 {
    let share = share.min(255);
    let channel = |shift: u32| {
        let (a, b) = ((rgb >> shift) & 0xFF, (to >> shift) & 0xFF);
        ((a * (255 - share) + b * share + 127) / 255) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// The colours drawn from one accent (`toolkit::Theme::accented`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shades {
    /// The accent itself: the focused title bar's foot, the start button.
    pub accent: u32,
    /// The title bar's top: a quarter towards white with a dark ink -
    /// lighter only parts further from it - and the accent itself with
    /// white ink, which lightening would come closer to.
    pub top: u32,
    /// The frame's edge, the title bar's buttons and the pressed start
    /// button: a shade darker - by up to 18%, less where a dark ink
    /// would lose AA on it.
    pub dark: u32,
    /// Text on all three.
    pub ink: u32,
}

/// How much lighter the title bar's top is, and darker the edge, of 255.
const LIGHTER: u32 = 64;
const DARKER: u32 = 46;

/// The shades of `accent`, every one AA with `ink`.
pub fn shades(accent: u32) -> Shades {
    let ink = ink(accent);
    let dark_ink = ink != WHITE;
    let top = if dark_ink { towards(accent, WHITE, LIGHTER) } else { accent };
    // Darker moves away from white ink, so it keeps AA; towards a dark
    // ink it may not - the most of DARKER that keeps it (the accent
    // itself does, so 0 always will).
    let dark = (0..=DARKER).rev().map(|share| towards(accent, BLACK, share)).find(|&dark| !dark_ink || ratio(ink, dark) >= AA).unwrap_or(accent);
    Shades { accent, top, dark, ink }
}

/// `base` (a selection's colour without the focus) moved away from
/// `ink` until `ink` reads on it: towards black under white ink, towards
/// white under a dark one - `base` itself if it already does.
pub fn under(ink: u32, base: u32) -> u32 {
    let away = if ink == WHITE { BLACK } else { WHITE };
    (0..=255).map(|share| towards(base, away, share)).find(|&back| ratio(ink, back) >= AA).unwrap_or(away)
}

/// What a line or a mark must reach against what it is drawn on
/// (WCAG 1.4.11: 3:1), with the same little room as `AA`.
const SEEN: u32 = 305;

/// `accent` as a focus ring or a caret drawn on each of `backs` (the
/// window, a button, the panel, its focused task, the menu, its lit
/// row): itself where it is at least 3:1 against all of them, else moved
/// away from them - towards white on dark ones, towards black on light
/// ones - until it is. Backs both dark and light (high contrast's black
/// and yellow) may have no such shade one way: the other way is tried,
/// and if neither reaches all of them, the end of the first way.
pub fn seen(accent: u32, backs: &[u32]) -> u32 {
    let dark = backs.iter().map(|&back| luminance(back)).max().unwrap_or(0) < luminance(0x777777);
    let (first, second) = if dark { (WHITE, BLACK) } else { (BLACK, WHITE) };
    let along = |away: u32| (0..=255).map(move |share| towards(accent, away, share)).find(|&c| backs.iter().all(|&back| ratio(c, back) >= SEEN));
    along(first).or_else(|| along(second)).unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG's formula itself, in floating point (the toolkit's test's):
    /// the run-time `ratio` is checked against it.
    fn exact(a: u32, b: u32) -> f64 {
        fn luminance(pixel: u32) -> f64 {
            let channel = |shift: u32| {
                let c = f64::from((pixel >> shift) & 0xFF) / 255.0;
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        }
        let (la, lb) = (luminance(a), luminance(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn a_kept_accent_is_read_whatever_the_file_holds() {
        assert_eq!(read("#3484d8"), Ok(0x3484D8));
        assert_eq!(read("blue"), Ok(0x2B6CB0));
        assert_eq!(read("#3484D8"), Ok(0x3484D8), "either case");
        assert_eq!(read(" #000000 \r\n"), Ok(0), "a hand-edited line");
        assert_eq!(read("#ffffff"), Ok(0xFFFFFF));
        for (name, rgb) in PALETTE {
            assert_eq!(read(name), Ok(rgb));
            assert_eq!(super::name(rgb), Some(name));
        }
        assert_eq!(name(0x123456), None);
        for bad in ["", " ", "#", "#12345", "#1234567", "3484d8", "#3484dg", "##3484d", "# 3484d8", "#+3484d", "#-3484d", "Blue", "BLUE", "blue ish", "#3484d8\0", "\u{feff}#3484d8", "#３484d8", "rgb(1,2,3)", "0x3484d8"] {
            assert_eq!(read(bad), Err(Refused::NotAColour), "{bad:?}");
        }
    }

    #[test]
    fn the_value_written_is_what_is_read_back() {
        for rgb in [0, 0xFFFFFF, DEFAULT, 0x0A0B0C, 0xF0E0D0] {
            let kept = value(rgb);
            let text = core::str::from_utf8(&kept).unwrap();
            assert_eq!(text.len(), 7);
            assert_eq!(text, text.to_ascii_lowercase());
            assert_eq!(read(text), Ok(rgb));
            assert_eq!(changed(&alloc::format!("{SETTING}={text}")), Some(Ok(rgb)), "the round trip through settingsd");
            assert_eq!(from_bytes(bytes(rgb)), rgb);
        }
        assert_eq!(&value(0x3484D8), b"#3484d8");
        assert_eq!(bytes(0x123456), [0x12, 0x34, 0x56]);
    }

    #[test]
    fn a_watched_change_is_this_settings_only_by_its_exact_name() {
        assert_eq!(changed("desktop.accent=teal"), Some(Ok(0x1F7F78)));
        assert_eq!(changed("desktop.accent=nope"), Some(Err(Refused::NotAColour)));
        assert_eq!(changed("desktop.accent-x=#000000"), None, "a longer name the prefix watch also gives");
        assert_eq!(changed("desktop.theme=light"), None);
        assert_eq!(changed("desktop.accent"), None, "no '=': not a change");
    }

    #[test]
    fn the_ratio_is_wcag_s() {
        // The tables' ratio within a hundredth or so of the formula's,
        // never above it by more - so `AA`'s room covers it.
        let colours = [0, 0xFFFFFF, NAVY, DEFAULT, 0x808080, 0x777777, 0x3484D8, 0xFF0000, 0x00FF00, 0x0000FF, 0x123456, 0xFEDCBA];
        for a in colours {
            for b in colours {
                let got = f64::from(ratio(a, b)) / 100.0;
                let want = exact(a, b);
                assert!((got - want).abs() < 0.03, "{a:06X} on {b:06X}: {got} against {want}");
            }
        }
        assert_eq!(ratio(0, 0xFFFFFF), 2100);
        assert_eq!(ratio(0x808080, 0x808080), 100);
    }

    #[test]
    fn mixing_towards_a_colour() {
        assert_eq!(towards(0x102030, 0xFFFFFF, 0), 0x102030);
        assert_eq!(towards(0x102030, 0xFFFFFF, 255), 0xFFFFFF);
        assert_eq!(towards(0x102030, 0, 255), 0);
        assert_eq!(towards(0xFFFFFF, 0, 128), 0x7F7F7F);
        assert_eq!(towards(0x000000, 0xFFFFFF, 999), 0xFFFFFF, "a share past 255 is 255");
    }

    /// Every pair drawn with an accent's shades: the title on the bar's
    /// foot and top, the start button's name on its face and pressed -
    /// at least 4.5:1 by the formula itself.
    fn check(accent: u32) {
        let s = shades(accent);
        for (what, back) in [("the accent", s.accent), ("the top", s.top), ("the dark shade", s.dark)] {
            let r = exact(s.ink, back);
            assert!(r >= 4.5, "accent {accent:06X}: ink {:06X} on {what} {back:06X} is {r:.2}:1", s.ink);
        }
    }

    #[test]
    fn every_palette_accent_reads_well() {
        for (name, rgb) in PALETTE {
            check(rgb);
            let s = shades(rgb);
            assert_ne!(s.dark, s.accent, "{name}: the edge is a shade darker");
        }
        // Today's amber: the theme's navy on it, as before.
        assert_eq!(ink(DEFAULT), NAVY);
        for (name, rgb) in &PALETTE[1..] {
            assert_eq!(ink(*rgb), WHITE, "{name} takes white");
        }
        // A blue too light for white: the navy, just.
        assert_eq!(ink(0x3484D8), NAVY);
        check(0x3484D8);
    }

    #[test]
    fn any_custom_accent_reads_well() {
        // A sweep of the colour cube, every 8th value of each channel and
        // the extremes.
        let steps: alloc::vec::Vec<u32> = (0..=255).step_by(8).chain([255]).collect();
        for &r in &steps {
            for &g in &steps {
                for &b in &steps {
                    check(r << 16 | g << 8 | b);
                }
            }
        }
        // And the hardest: the grey where black and white are equal.
        for grey in 0x70..0x80u32 {
            check(grey * 0x010101);
        }
    }

    #[test]
    fn any_accent_s_focus_ring_is_seen_on_both_themes() {
        // look-1: `seen` over a sweep of the colour cube, against the six
        // colours a mark lies on in the dark and the light theme.
        let dark = [0x283044, 0x405880, 0x0E1528, 0x2A385A, 0x141C30, 0x2C3C62];
        let light = [0xF2F0EA, 0xDCE4F0, 0xF6F4EE, 0xD6DEEC, 0xFAF8F4, 0xDCE6F4];
        // (The themes' own: `Theme::dark` and `Theme::light`'s panel, button,
        // band, band_active, menu, menu_lit.)
        let steps: alloc::vec::Vec<u32> = (0..=255).step_by(16).chain([255]).collect();
        for backs in [dark, light] {
            for &r in &steps {
                for &g in &steps {
                    for &b in &steps {
                        let accent = r << 16 | g << 8 | b;
                        let c = seen(accent, &backs);
                        for back in backs {
                            assert!(ratio(c, back) >= 300, "#{accent:06x} on #{back:06x}: #{c:06x}");
                        }
                    }
                }
            }
        }
        // Black and yellow (high contrast's): a light grey, too light on
        // the yellow, is darkened until it is seen on both.
        let mixed = [0x000000, 0xFFFF00];
        let c = seen(0xC0C0C0, &mixed);
        assert!(mixed.iter().all(|&back| ratio(c, back) >= 300), "#{c:06x}");
        // Backs no colour is 3:1 against all of (black, white and the
        // grey between): neither way reaches it - the first way's end.
        assert_eq!(seen(0x2B6CB0, &[0x000000, 0xFFFFFF, 0x777777]), BLACK);
        // Nothing at all: the accent itself.
        assert_eq!(seen(0x2B6CB0, &[]), 0x2B6CB0);
    }
}
