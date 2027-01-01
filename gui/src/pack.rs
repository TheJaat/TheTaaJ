//! Theme packs (look-1, docs/design/look.md §5): a desktop's look as one
//! small text file - the theme, the accent, the wallpaper, the face of
//! the frames' text, the corners, the shadows, animations and
//! transparency - to share, keep and put back in one go.
//!
//! **A pack is data, never code.** At most `SIZE_MAX` bytes of UTF-8, a
//! `key = value` a line, `#` comments (a line starting with `#`, or
//! from a `#` after a space in a value - an accent's `#rrggbb` is the
//! value); read strictly by `parse`: every
//! key at most once, `pack = 1` and a `name` required, nothing unknown,
//! nothing out of range, no control characters, no line over
//! `LINE_MAX` bytes - any of it refuses the whole pack (nothing is ever
//! applied in part). `write` writes it back normalised: for anything
//! `parse` takes, `parse(write(p)) == p` (the fuzz test's rule).
//!
//! **Applied by whoever reads it, never by the display:** `setting pack
//! load` parses it and writes each setting it names to settingsd, as
//! Settings writes them; the display watches them and follows. The
//! display never reads a pack, so a pack can do nothing a user could
//! not. A pack is refused whole or taken whole; its settings are then
//! written one by one, and if settingsd refuses one part-way, `setting`
//! says the pack was applied only in part.
//!
//! ```text
//! # TheTaaJ theme pack 1
//! pack = 1
//! name = Ocean
//! theme = dark            # dark | light
//! accent = #3484d8        # #rrggbb or a palette name
//! wallpaper = drawn       # drawn, or a picture where the desktop shows them from
//! font = truetype         # pixel | truetype
//! corners = 8             # 0..8
//! shadow = 2              # 0..3
//! animations = on         # on | off
//! transparency = on       # on | off
//! ```

use alloc::string::String;

/// The most bytes a pack may have: 4 KiB.
pub const SIZE_MAX: usize = 4096;
/// The most bytes a line may have, its comment included.
pub const LINE_MAX: usize = 128;
/// The most bytes a pack's name may have.
pub const NAME_MAX: usize = 32;
/// The pack format this reads and writes.
pub const VERSION: u32 = 1;
/// The corners' radius, at most (`look::RADIUS_MAX`).
pub const CORNERS_MAX: u8 = crate::look::RADIUS_MAX as u8;
/// The shadows' strength, at most: 0 none, 2 today's, 3 darker.
pub const SHADOW_MAX: u8 = 3;

/// The face of the frames' and the panel's text (`look::Face`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Font {
    Pixel,
    TrueType,
}

/// A pack as read: its name, and each setting it gives (None: the
/// pack leaves it as it is).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Pack {
    pub name: String,
    /// The light theme (true) or the dark.
    pub light: Option<bool>,
    /// The accent, 0xRRGGBB.
    pub accent: Option<u32>,
    /// The wallpaper: `wallpaper::DRAWN`, or a picture's path that
    /// `wallpaper::read_shown` takes.
    pub wallpaper: Option<String>,
    pub font: Option<Font>,
    pub corners: Option<u8>,
    pub shadow: Option<u8>,
    /// Animations on (reduce motion off) or off. On leaves a user's
    /// reduce motion as it is (`apply`'s rule): a pack never turns
    /// motion on for someone who asked for none.
    pub animations: Option<bool>,
    pub transparency: Option<bool>,
    /// The cursor's theme and the icons' (look-2): not the cursor's
    /// size, which is for the user's eyes, as reduce motion is.
    pub cursor: Option<crate::cursor::Theme>,
    pub icons: Option<crate::look::IconTheme>,
}

/// Why a pack was refused: the line (counted from 1) where, and what.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refused {
    /// Over SIZE_MAX bytes.
    TooBig,
    /// Not UTF-8.
    NotText,
    /// A line over LINE_MAX bytes.
    LineTooLong(usize),
    /// A control character (a tab is allowed, as a space).
    Control(usize),
    /// A line that is not `key = value`.
    NotASetting(usize),
    /// A key this does not know.
    Unknown(usize),
    /// A key given twice.
    Twice(usize),
    /// A value out of range or not of its kind.
    Value(usize),
    /// No `pack = 1` (or another version).
    NoVersion,
    /// No name, or one over NAME_MAX bytes.
    Name,
}

/// The keys, in the order `write` writes them.
const KEYS: [&str; 12] = ["pack", "name", "theme", "accent", "wallpaper", "font", "corners", "shadow", "animations", "transparency", "cursor", "icons"];

fn on_off(value: &str) -> Option<bool> {
    match value {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

fn number(value: &str, most: u8) -> Option<u8> {
    // Digits only - no sign, no spaces, no leading zeros but "0".
    if value.is_empty() || value.len() > 3 || !value.bytes().all(|b| b.is_ascii_digit()) || (value.len() > 1 && value.starts_with('0')) {
        return None;
    }
    value.parse::<u8>().ok().filter(|&n| n <= most)
}

/// A name: printable, no `#` or `=` (so it writes back as it reads),
/// no space at either end, 1 to NAME_MAX bytes - and none of Unicode's
/// format characters (a right-to-left override would show a name the
/// other way round; zero-width ones hide what is there).
fn name_ok(name: &str) -> bool {
    // Unicode's Cf (format) characters (General_Category=Cf, Unicode
    // 15): the tags among them, invisible.
    let format = |c: char| {
        matches!(c, '\u{AD}' | '\u{600}'..='\u{605}' | '\u{61C}' | '\u{6DD}' | '\u{70F}' | '\u{890}'..='\u{891}' | '\u{8E2}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}' | '\u{110BD}' | '\u{110CD}' | '\u{13430}'..='\u{1343F}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}' | '\u{E0001}' | '\u{E0020}'..='\u{E007F}')
    };
    !name.is_empty() && name.len() <= NAME_MAX && name.trim() == name && !name.chars().any(|c| c.is_control() || format(c) || c == '#' || c == '=')
}

/// Reads a pack, strictly: the whole pack, or why not.
pub fn parse(bytes: &[u8]) -> Result<Pack, Refused> {
    if bytes.len() > SIZE_MAX {
        return Err(Refused::TooBig);
    }
    let text = core::str::from_utf8(bytes).map_err(|_| Refused::NotText)?;
    // A byte order mark (an editor's) before the first line: not text.
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut pack = Pack::default();
    let mut seen = [false; KEYS.len()];
    let mut version = None;
    for (n, line) in text.split('\n').enumerate() {
        let at = n + 1;
        // A line ending "\r\n" (a file from elsewhere) is one line.
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.len() > LINE_MAX {
            return Err(Refused::LineTooLong(at));
        }
        if line.chars().any(|c| c.is_control() && c != '\t') {
            return Err(Refused::Control(at));
        }
        // A comment: a line that starts with `#`, or from a `#` that
        // follows a space or a tab in a value - not a value's own first
        // `#`, as an accent's `#3484d8`.
        let line = line.trim_matches([' ', '\t']);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line.split_once('=').ok_or(Refused::NotASetting(at))?;
        let value = value.trim_start_matches([' ', '\t']);
        let cut = value.char_indices().find(|&(at, c)| c == '#' && at > 0 && value[..at].ends_with([' ', '\t'])).map_or(value.len(), |(at, _)| at);
        let (key, value) = (key.trim_matches([' ', '\t']), value[..cut].trim_matches([' ', '\t']));
        let index = KEYS.iter().position(|&k| k == key).ok_or(Refused::Unknown(at))?;
        // As `write` writes it ("key = value"), the line within LINE_MAX
        // too: `parse(write(p)) == p` for whatever is taken.
        if key.len() + 3 + value.len() > LINE_MAX {
            return Err(Refused::LineTooLong(at));
        }
        if core::mem::replace(&mut seen[index], true) {
            return Err(Refused::Twice(at));
        }
        let bad = Refused::Value(at);
        match key {
            "pack" => version = Some(value),
            "name" => {
                if !name_ok(value) {
                    return Err(Refused::Name);
                }
                pack.name = String::from(value);
            }
            "theme" => {
                pack.light = Some(match value {
                    "light" => true,
                    "dark" => false,
                    _ => return Err(bad),
                })
            }
            "accent" => pack.accent = Some(crate::accent::read(value).map_err(|_| bad)?),
            // The drawn one by its word only (an empty value is no
            // choice), or a picture the desktop shows from where it is
            // (`wallpaper::read_shown`: public pictures and the store,
            // no `..`), kept as that reads it.
            "wallpaper" => {
                pack.wallpaper = Some(match crate::wallpaper::read_shown(value) {
                    Ok(crate::wallpaper::Choice::Drawn) if value == crate::wallpaper::DRAWN => String::from(value),
                    Ok(crate::wallpaper::Choice::Picture(path)) => path,
                    _ => return Err(bad),
                })
            }
            "font" => {
                pack.font = Some(match value {
                    "pixel" => Font::Pixel,
                    "truetype" => Font::TrueType,
                    _ => return Err(bad),
                })
            }
            "corners" => pack.corners = Some(number(value, CORNERS_MAX).ok_or(bad)?),
            "shadow" => pack.shadow = Some(number(value, SHADOW_MAX).ok_or(bad)?),
            "animations" => pack.animations = Some(on_off(value).ok_or(bad)?),
            "transparency" => pack.transparency = Some(on_off(value).ok_or(bad)?),
            "cursor" => pack.cursor = Some(crate::cursor::Theme::named(value).ok_or(bad)?),
            _ => pack.icons = Some(crate::look::IconTheme::named(value).ok_or(bad)?),
        }
    }
    if version != Some("1") {
        return Err(Refused::NoVersion);
    }
    if pack.name.is_empty() {
        return Err(Refused::Name);
    }
    Ok(pack)
}

/// The pack written, normalised: the heading, `pack = 1`, then each
/// setting it gives in `KEYS`' order, one a line.
pub fn write(pack: &Pack) -> String {
    let mut out = alloc::format!("# TheTaaJ theme pack {VERSION}\npack = {VERSION}\nname = {}\n", pack.name);
    let word = |on: bool| if on { "on" } else { "off" };
    if let Some(light) = pack.light {
        out += &alloc::format!("theme = {}\n", if light { "light" } else { "dark" });
    }
    if let Some(accent) = pack.accent {
        // A palette colour by its name, any other as #rrggbb.
        let value = crate::accent::value(accent);
        out += &alloc::format!("accent = {}\n", crate::accent::name(accent).unwrap_or(core::str::from_utf8(&value).unwrap_or("?")));
    }
    if let Some(wallpaper) = &pack.wallpaper {
        out += &alloc::format!("wallpaper = {wallpaper}\n");
    }
    if let Some(font) = pack.font {
        out += &alloc::format!("font = {}\n", if font == Font::Pixel { "pixel" } else { "truetype" });
    }
    if let Some(corners) = pack.corners {
        out += &alloc::format!("corners = {corners}\n");
    }
    if let Some(shadow) = pack.shadow {
        out += &alloc::format!("shadow = {shadow}\n");
    }
    if let Some(on) = pack.animations {
        out += &alloc::format!("animations = {}\n", word(on));
    }
    if let Some(on) = pack.transparency {
        out += &alloc::format!("transparency = {}\n", word(on));
    }
    if let Some(cursor) = pack.cursor {
        out += &alloc::format!("cursor = {}\n", cursor.name());
    }
    if let Some(icons) = pack.icons {
        out += &alloc::format!("icons = {}\n", icons.name());
    }
    out
}

/// What a refusal says, for the shell and Settings.
pub fn why(refused: Refused) -> String {
    match refused {
        Refused::TooBig => alloc::format!("over {SIZE_MAX} bytes"),
        Refused::NotText => String::from("not UTF-8 text"),
        Refused::LineTooLong(n) => alloc::format!("line {n}: over {LINE_MAX} bytes"),
        Refused::Control(n) => alloc::format!("line {n}: a control character"),
        Refused::NotASetting(n) => alloc::format!("line {n}: not key = value"),
        Refused::Unknown(n) => alloc::format!("line {n}: a key not known"),
        Refused::Twice(n) => alloc::format!("line {n}: a key given twice"),
        Refused::Value(n) => alloc::format!("line {n}: a value out of range"),
        Refused::NoVersion => alloc::format!("no \"pack = {VERSION}\""),
        Refused::Name => alloc::format!("no name, or one over {NAME_MAX} bytes"),
    }
}

/// The two packs the system comes with: today's look exactly (the
/// defaults of every setting it names), and a light one. Built in, so
/// that `setting pack load NAME` needs no file service.
pub const SYSTEM: [(&str, &str); 2] = [
    ("thetaaj", "# TheTaaJ theme pack 1\npack = 1\nname = TheTaaJ\ntheme = dark\naccent = amber\nwallpaper = drawn\nfont = pixel\ncorners = 8\nshadow = 2\nanimations = on\ntransparency = on\ncursor = thetaaj\nicons = thetaaj\n"),
    ("daylight", "# TheTaaJ theme pack 1\npack = 1\nname = Daylight\ntheme = light\naccent = blue\nwallpaper = drawn\nfont = truetype\ncorners = 8\nshadow = 1\nanimations = on\ntransparency = on\ncursor = thetaaj\nicons = thetaaj\n"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    const OCEAN: &str = "# TheTaaJ theme pack 1\npack = 1\nname = Ocean\ntheme = dark            # dark | light\naccent = #3484d8\nwallpaper = drawn\nfont = truetype\ncorners = 8\nshadow = 2\nanimations = on\ntransparency = on\ncursor = dark\nicons = mono\n";

    #[test]
    fn a_pack_is_read_whole() {
        let pack = parse(OCEAN.as_bytes()).unwrap();
        assert_eq!(
            pack,
            Pack { name: String::from("Ocean"), light: Some(false), accent: Some(0x3484D8), wallpaper: Some(String::from("drawn")), font: Some(Font::TrueType), corners: Some(8), shadow: Some(2), animations: Some(true), transparency: Some(true), cursor: Some(crate::cursor::Theme::Dark), icons: Some(crate::look::IconTheme::Mono) }
        );
        // The cursor's and the icons' themes by their names only (look-2);
        // no size.
        for bad in ["cursor = Dark", "cursor = ", "cursor = dark 2", "cursor = light", "icons = colour", "icons = mono mono", "size = 2"] {
            assert!(parse(alloc::format!("pack = 1\nname = x\n{bad}\n").as_bytes()).is_err(), "{bad}");
        }
        assert_eq!(parse(write(&pack).as_bytes()), Ok(pack.clone()));
        // Only the name and the version needed; spaces, tabs, CRLF,
        // comments and blank lines allowed; a palette name read.
        let small = parse(b"pack=1\r\n\n\t name\t=  Mine  # mine\naccent = teal\n").unwrap();
        assert_eq!((small.name.as_str(), small.accent, small.light), ("Mine", Some(0x1F7F78), None));
        assert_eq!(write(&small), "# TheTaaJ theme pack 1\npack = 1\nname = Mine\naccent = teal\n");
        assert!(write(&parse(b"pack = 1\nname = x\naccent = #123456").unwrap()).contains("accent = #123456\n"));
        // A colour's `#` is the value's; a comment's follows a space.
        assert_eq!(parse(b"pack = 1\nname = x\naccent = #3484d8 # blue\n").unwrap().accent, Some(0x3484D8));
        assert_eq!(parse(b"pack = 1\nname = x\naccent =#3484d8\n").unwrap().accent, Some(0x3484D8));
        assert_eq!(parse(b"pack = 1\nname = x\ntheme = dark# no space\n"), Err(Refused::Value(3)));
        // A sample picture taken as the wallpaper; the system's packs read.
        assert!(parse(b"pack = 1\nname = x\nwallpaper = /Samples/Pictures/hills.png").is_ok());
        for (file, text) in SYSTEM {
            assert_eq!(write(&parse(text.as_bytes()).unwrap()), text, "{file} is written as it is read");
        }
    }

    #[test]
    fn anything_wrong_refuses_the_whole_pack() {
        let base = "pack = 1\nname = x\n";
        let with = |line: &str| alloc::format!("{base}{line}\n");
        for (line, refused) in [
            ("colour = red", Refused::Unknown(3)),
            ("name = y", Refused::Twice(3)),
            ("theme = grey", Refused::Value(3)),
            ("accent = #12345", Refused::Value(3)),
            ("accent = ochre", Refused::Value(3)),
            ("corners = 9", Refused::Value(3)),
            ("corners = -1", Refused::Value(3)),
            ("corners = 08", Refused::Value(3)),
            ("corners = 1 2", Refused::Value(3)),
            ("shadow = 4", Refused::Value(3)),
            ("shadow = 300", Refused::Value(3)),
            ("animations = yes", Refused::Value(3)),
            ("transparency =", Refused::Value(3)),
            ("font = serif", Refused::Value(3)),
            ("wallpaper = /etc/shadow", Refused::Value(3)),
            ("wallpaper =", Refused::Value(3)),
            ("wallpaper = /Samples/Pictures/../../etc/x.png", Refused::Value(3)),
            ("just words", Refused::NotASetting(3)),
            ("theme = dark\u{7}", Refused::Control(3)),
            ("theme = dark\u{1b}[2J", Refused::Control(3)),
        ] {
            assert_eq!(parse(with(line).as_bytes()), Err(refused), "{line:?}");
        }
        assert_eq!(parse(with(&"#".repeat(LINE_MAX + 1)).as_bytes()), Err(Refused::LineTooLong(3)));
        assert!(parse(with(&"#".repeat(LINE_MAX)).as_bytes()).is_ok(), "a comment line of the most bytes");
        assert_eq!(parse(b"name = x\n"), Err(Refused::NoVersion));
        assert_eq!(parse(b"pack = 2\nname = x\n"), Err(Refused::NoVersion));
        assert_eq!(parse(b"pack = 1\n"), Err(Refused::Name));
        assert_eq!(parse(b"pack = 1\nname = a=b\n"), Err(Refused::Name));
        assert_eq!(parse("pack = 1\nname = a\u{202E}b\n".as_bytes()), Err(Refused::Name), "a right-to-left override");
        assert_eq!(parse("pack = 1\nname = a\u{E0041}b\n".as_bytes()), Err(Refused::Name), "a tag character");
        // A line `parse` takes only as written closely: "wallpaper=" and
        // 118 bytes is 128, but written "wallpaper = " 130 - refused.
        let long = alloc::format!("pack = 1\nname = x\nwallpaper=/{}\n", "a".repeat(117));
        assert_eq!(parse(long.as_bytes()), Err(Refused::LineTooLong(3)));
        assert!(parse("\u{FEFF}pack = 1\nname = x\n".as_bytes()).is_ok(), "a byte order mark");
        assert_eq!(parse(alloc::format!("pack = 1\nname = {}\n", "n".repeat(NAME_MAX + 1)).as_bytes()), Err(Refused::Name));
        assert!(parse(alloc::format!("pack = 1\nname = {}\n", "n".repeat(NAME_MAX)).as_bytes()).is_ok());
        assert_eq!(parse(&[b'#'; SIZE_MAX + 1]), Err(Refused::TooBig));
        assert_eq!(parse(b"pack = 1\nname = \xff\n"), Err(Refused::NotText));
        for refused in [Refused::TooBig, Refused::NotText, Refused::LineTooLong(1), Refused::Control(1), Refused::NotASetting(1), Refused::Unknown(1), Refused::Twice(1), Refused::Value(1), Refused::NoVersion, Refused::Name] {
            assert!(!why(refused).is_empty());
        }
    }

    /// The fuzz test: random packs, and every pack above mutated -
    /// bytes changed, lines dropped, doubled and swapped, cut anywhere.
    /// `parse` never panics; whatever it takes writes back as it is.
    #[test]
    fn a_fuzzed_pack_never_panics_and_what_is_taken_writes_back() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let check = |bytes: &[u8]| {
            if let Ok(pack) = parse(bytes) {
                let written = write(&pack);
                assert!(written.len() <= SIZE_MAX);
                assert_eq!(parse(written.as_bytes()), Ok(pack), "{:?}", String::from_utf8_lossy(bytes));
            }
        };
        let seeds: Vec<&str> = [OCEAN, SYSTEM[0].1, SYSTEM[1].1].into();
        let alphabet = b"pack=1\nname#theme light dark accent #0123456789abcdef wallpaper drawn font pixel truetype corners shadow animations transparency on off cursor icons thetaaj mono\r\t\x00\xff\xc3\xa9 /Samples/Pictures/hills.png";
        let rounds = if cfg!(debug_assertions) { 20_000 } else { 200_000 };
        let mut taken = 0;
        for round in 0..rounds {
            let base = seeds[round % seeds.len()];
            let mut bytes: Vec<u8> = base.as_bytes().to_vec();
            match next() % 6 {
                // A few bytes changed.
                0 => {
                    for _ in 0..1 + next() % 4 {
                        let at = (next() as usize) % bytes.len();
                        bytes[at] = alphabet[(next() as usize) % alphabet.len()];
                    }
                }
                // A line dropped, doubled or two swapped.
                1 | 2 => {
                    let mut lines: Vec<Vec<u8>> = bytes.split(|&b| b == b'\n').map(<[u8]>::to_vec).collect();
                    let (a, b) = ((next() as usize) % lines.len(), (next() as usize) % lines.len());
                    match next() % 3 {
                        0 => drop(lines.remove(a)),
                        1 => lines.insert(a, lines[b].clone()),
                        _ => lines.swap(a, b),
                    }
                    bytes = lines.join(&b'\n');
                }
                // Cut anywhere (in a character's middle too).
                3 => bytes.truncate((next() as usize) % (bytes.len() + 1)),
                // Bytes put in.
                4 => {
                    let at = (next() as usize) % (bytes.len() + 1);
                    let piece: Vec<u8> = (0..1 + next() % 12).map(|_| alphabet[(next() as usize) % alphabet.len()]).collect();
                    bytes.splice(at..at, piece);
                }
                // Random bytes from the alphabet.
                _ => bytes = (0..next() % 300).map(|_| alphabet[(next() as usize) % alphabet.len()]).collect(),
            }
            taken += usize::from(parse(&bytes).is_ok());
            check(&bytes);
        }
        // The mutations reached both sides.
        assert!(taken > rounds / 50 && taken < rounds, "{taken} of {rounds} taken");
    }
}
