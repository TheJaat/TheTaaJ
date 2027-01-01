//! The desktop's picture (K231): which of its pixels goes where on the
//! desk. The display draws it; this is the arithmetic, tested on the
//! host.
//!
//! "Cover", as other desktops' "fill": the picture made as big as the
//! desk needs, proportions kept, the middle shown and what is beyond the
//! desk's sides cut. Not stretched (faces would be wide or tall). A
//! window's picture (`view`'s `w`) is always shown so.
//!
//! The kept wallpaper (desktop-basics-1) may also be fitted - all of it
//! shown, as big as fits, the drawn wallpaper round it - or centred at
//! its own size (`Fit`, `place`). Which picture and how are two
//! settings, `SETTING` and `FIT_SETTING`, read here as untrusted text
//! - and the picture shown only from `PUBLIC_ROOTS` or the `STORE`
//! (`read_shown`, round 2):
//! `wallpaper` (the program) reads the file, decodes it - in its own
//! process, never the display's - and gives the display the pixels
//! (`protocol::DeskPicture`).

use alloc::string::String;

/// The part of a `picture` (width, height) shown on a `desk` of (width,
/// height), as (x, y, width, height) in the picture's pixels: the middle
/// of it, with the desk's proportions. None for an empty picture or desk.
pub fn cover(picture: (u32, u32), desk: (u32, u32)) -> Option<(u32, u32, u32, u32)> {
    let (pw, ph) = (u64::from(picture.0), u64::from(picture.1));
    let (dw, dh) = (u64::from(desk.0), u64::from(desk.1));
    if pw == 0 || ph == 0 || dw == 0 || dh == 0 {
        return None;
    }
    // Wider than the desk (pw/ph > dw/dh): all its height, the middle of
    // its width; else all its width, the middle of its height. At least
    // one pixel each way.
    let (vw, vh) = if pw * dh > ph * dw { (((ph * dw) / dh).max(1), ph) } else { (pw, ((pw * dh) / dw).max(1)) };
    Some((((pw - vw) / 2) as u32, ((ph - vh) / 2) as u32, vw as u32, vh as u32))
}

/// Which picture pixel, in one direction, the desk's pixel `at` shows:
/// `shown` = (first, count) from `cover`, over a desk `length` long.
/// Nearest, not averaged: the display samples once a pixel as it draws.
pub fn source(at: u32, length: u32, shown: (u32, u32)) -> u32 {
    let (first, count) = shown;
    first + ((u64::from(at.min(length.saturating_sub(1))) * u64::from(count)) / u64::from(length.max(1))) as u32
}

/// The setting naming the kept wallpaper (desktop-basics-1): `DRAWN`
/// (or none kept) for the drawn one, else a picture's absolute path.
pub const SETTING: &str = "desktop.wallpaper";
/// The setting saying how it is laid on the desk (`Fit::word`).
pub const FIT_SETTING: &str = "desktop.wallpaper-fit";
/// `SETTING`'s value for the drawn wallpaper.
pub const DRAWN: &str = "drawn";
/// The longest path `SETTING` holds - the shell's OPEN path's length.
pub const PATH_MAX: usize = 200;

/// The pictures Settings offers (desktop-basics-1): the samples the run
/// disk carries in /Samples/Pictures, each with its button's word. Any
/// other picture is kept with `wallpaper PATH` (the shell's).
/// Their names marked for translation (K307), shown through `intl::tr`.
pub const SAMPLES: [(&str, &str); 3] = [(intl::tr_noop!("Hills"), "/Samples/Pictures/hills.png"), (intl::tr_noop!("Dusk"), "/Samples/Pictures/dusk.png"), (intl::tr_noop!("TheTaaJ"), "/Samples/Pictures/taaj.png")];

/// The places a kept wallpaper is shown from (desktop-basics-1 round
/// 2): public pictures anyone may see - the samples, and pictures the
/// signed packages carry in /system - and the wallpaper's store.
///
/// Why: `SETTING` may be changed by anyone with `settings.change`, and
/// the picture is read at every boot by `wallpaper` started from the
/// first shell, which may read the whole disk. Were any path taken, a
/// program allowed to change settings but not to read
/// /home/ann/secret.png could name it and have the first shell's rights
/// put it on the screen - a confused deputy. So the boot and every
/// change read only from these; a person's own picture is copied into
/// the store first by `wallpaper PATH`, run with that person's rights
/// (so it reads only what they may), and the setting then names the
/// store.
pub const PUBLIC_ROOTS: [&str; 2] = ["/Samples/Pictures/", "/system/share/wallpapers/"];
/// The biggest picture file `wallpaper` reads, and the shell copies into
/// the store: a camera's JPEG is a few MiB.
pub const FILE_MAX: u64 = 16 << 20;

/// What a picture file is, by its first bytes - PNG's signature or
/// JPEG's start of image - and so the store's file it goes in: no
/// decoding, only the kind (the shell's copy, which never decodes).
pub fn store_file(first: &[u8]) -> Option<&'static str> {
    if first.starts_with(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n']) {
        Some(STORE_FILES[0])
    } else if first.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(STORE_FILES[1])
    } else {
        None
    }
}

/// The wallpaper's store: the directory the shell's `wallpaper PATH`
/// copies a person's picture into. It, and /var above it, must be
/// writable by their owner only: the checks of what is in it are by
/// path, and a writer of either could swap a link in between.
pub const STORE: &str = "/var/wallpaper";
/// The store's pictures, one for each kind `wallpaper` copies: the
/// setting names one of them, nothing else in the store.
pub const STORE_FILES: [&str; 2] = ["/var/wallpaper/current.png", "/var/wallpaper/current.jpg"];

/// The name of the shell's copy in the store while it is checked:
/// `new-PID-TICKS.saving`, a name of its own.
pub fn store_copy_name(process: u64, ticks: u64) -> String {
    alloc::format!("new-{process}-{ticks}.saving")
}

/// Whether `name` (in the store) has exactly `store_copy_name`'s shape -
/// a copy an earlier shell left there, to be swept; nothing else is.
pub fn is_store_copy(name: &str) -> bool {
    let number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    match name.strip_prefix("new-").and_then(|rest| rest.strip_suffix(".saving")) {
        Some(middle) => matches!(middle.split_once('-'), Some((process, ticks)) if number(process) && number(ticks)),
        None => false,
    }
}

/// Whether a picture at `path` (a `read` path) may be shown from where it
/// is: inside a public root, or one of the store's files. Every other
/// path is refused, and the drawn wallpaper shown.
pub fn may_show(path: &str) -> bool {
    STORE_FILES.contains(&path) || PUBLIC_ROOTS.iter().any(|root| path.len() > root.len() && path.starts_with(root))
}

/// `SETTING`'s value as the boot and the display's changes take it:
/// `read`, then only a picture that `may_show`. Err(()) for a value that
/// is no picture's path, or one outside those places.
pub fn read_shown(value: &str) -> Result<Choice, ()> {
    match read(value) {
        Some(Choice::Drawn) => Ok(Choice::Drawn),
        Some(Choice::Picture(path)) if may_show(&path) => Ok(Choice::Picture(path)),
        _ => Err(()),
    }
}

/// What Settings shows for `value` (`SETTING`'s, read untrusted): "drawn"
/// - for a value that is not shown too (`read_shown`) - a sample's word,
/// "your picture" for the store's, or the picture's file name.
pub fn shown(value: Option<&str>) -> String {
    match value.map_or(Ok(Choice::Drawn), read_shown) {
        Ok(Choice::Drawn) | Err(()) => String::from(intl::tr_noop!("drawn")),
        Ok(Choice::Picture(path)) => match SAMPLES.iter().find(|(_, sample)| *sample == path) {
            Some((word, _)) => String::from(*word),
            None if STORE_FILES.contains(&path.as_str()) => String::from(intl::tr_noop!("your picture")),
            None => String::from(path.rsplit('/').next().unwrap_or(&path)),
        },
    }
}

/// How a kept picture is laid on the desk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Fit {
    /// As big as the desk needs, the middle shown (`cover`): the
    /// default, as on other desktops - no bars.
    #[default]
    Fill,
    /// All of it, as big as fits, in the middle: the drawn wallpaper
    /// shows beside or above and below it.
    Fit,
    /// At its own size, in the middle: a smaller picture has the drawn
    /// wallpaper round it, a bigger one its middle shown.
    Centre,
}

impl Fit {
    pub const ALL: [Fit; 3] = [Fit::Fill, Fit::Fit, Fit::Centre];

    /// Its word in `FIT_SETTING`, and on the wire (`code`).
    pub fn word(self) -> &'static str {
        match self {
            Fit::Fill => intl::tr_noop!("fill"),
            Fit::Fit => intl::tr_noop!("fit"),
            Fit::Centre => intl::tr_noop!("centre"),
        }
    }

    /// The setting's word read - untrusted text: None for any other
    /// ("center", the American spelling, is taken too).
    pub fn read(word: &str) -> Option<Fit> {
        match word.trim() {
            "fill" => Some(Fit::Fill),
            "fit" => Some(Fit::Fit),
            "centre" | "center" => Some(Fit::Centre),
            _ => None,
        }
    }

    /// Its byte on the wire.
    pub fn code(self) -> u8 {
        match self {
            Fit::Fill => 0,
            Fit::Fit => 1,
            Fit::Centre => 2,
        }
    }

    pub fn from_code(code: u8) -> Option<Fit> {
        Fit::ALL.into_iter().find(|fit| fit.code() == code)
    }

    /// Said and shown: "Fill", "Fit", "Centre".
    pub fn label(self) -> &'static str {
        match self {
            Fit::Fill => intl::tr_noop!("Fill"),
            Fit::Fit => intl::tr_noop!("Fit"),
            Fit::Centre => intl::tr_noop!("Centre"),
        }
    }
}

/// What `SETTING` asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    Drawn,
    Picture(alloc::string::String),
}

/// `SETTING`'s value read - untrusted text: `DRAWN` or nothing is the
/// drawn wallpaper; a path must be absolute, at most PATH_MAX bytes, with
/// no control character and no `.` or `..` part. None for anything else.
pub fn read(value: &str) -> Option<Choice> {
    let value = value.trim();
    if value.is_empty() || value == DRAWN {
        return Some(Choice::Drawn);
    }
    let parts_ok = value.split('/').skip(1).all(|part| !part.is_empty() && part != "." && part != "..");
    let ok = value.starts_with('/') && value.len() <= PATH_MAX && !value.chars().any(char::is_control) && parts_ok;
    ok.then(|| Choice::Picture(alloc::string::String::from(value)))
}

/// The biggest picture sent to the display, either way: the window
/// protocol's SIZE_MAX - more than a 1920x1200 screen's desk, and a
/// 16 MiB memory object at most.
pub const SENT_MOST: u32 = crate::protocol::SIZE_MAX;

/// What of a decoded `picture` (width, height) `wallpaper` sends for
/// `fit`: (x, y, width, height), the part of it kept, then made (width,
/// height) - never bigger than it was, at most SENT_MOST a side, its
/// proportions kept. Filled or fitted: all of it, made smaller if it is
/// bigger than SENT_MOST. Centred: shown at its own size, so its middle,
/// cut to SENT_MOST, not made smaller. None for an empty picture.
pub fn to_send(picture: (u32, u32), fit: Fit) -> Option<((u32, u32, u32, u32), (u32, u32))> {
    let (pw, ph) = picture;
    if pw == 0 || ph == 0 {
        return None;
    }
    match fit {
        Fit::Fill | Fit::Fit => {
            let most = u64::from(SENT_MOST);
            let (w, h) = (u64::from(pw), u64::from(ph));
            let size = if w <= most && h <= most {
                (pw, ph)
            } else if w >= h {
                (SENT_MOST, ((h * most) / w).max(1) as u32)
            } else {
                (((w * most) / h).max(1) as u32, SENT_MOST)
            };
            Some(((0, 0, pw, ph), size))
        }
        Fit::Centre => {
            let (w, h) = (pw.min(SENT_MOST), ph.min(SENT_MOST));
            Some((((pw - w) / 2, (ph - h) / 2, w, h), (w, h)))
        }
    }
}

/// Where a picture goes on the desk: `at` (x, y, width, height) in the
/// desk's pixels, from its top-left corner, and `shown` (x, y, width,
/// height), the part of the picture stretched over `at`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub at: (u32, u32, u32, u32),
    pub shown: (u32, u32, u32, u32),
}

impl Placement {
    /// The picture's column (or row) the desk's `at` shows, if `at` is
    /// inside the placed part - `first`, `length` the placement's in
    /// that direction, `shown` the picture's.
    pub fn source(at: u32, first: u32, length: u32, shown: (u32, u32)) -> Option<u32> {
        (at >= first && at - first < length).then(|| source(at - first, length, shown))
    }

    /// The picture's column for desk column `x`, if it shows one.
    pub fn column(&self, x: u32) -> Option<u32> {
        Placement::source(x, self.at.0, self.at.2, (self.shown.0, self.shown.2))
    }

    /// The picture's row for desk row `y`, if it shows one.
    pub fn row(&self, y: u32) -> Option<u32> {
        Placement::source(y, self.at.1, self.at.3, (self.shown.1, self.shown.3))
    }

    /// Whether it covers the whole desk (no drawn wallpaper round it).
    pub fn covers(&self, desk: (u32, u32)) -> bool {
        self.at == (0, 0, desk.0, desk.1)
    }
}

/// Where `picture` (width, height) goes on a `desk` (width, height) laid
/// as `fit` says. None for an empty picture or desk.
pub fn place(picture: (u32, u32), desk: (u32, u32), fit: Fit) -> Option<Placement> {
    let (pw, ph) = picture;
    let (dw, dh) = desk;
    if pw == 0 || ph == 0 || dw == 0 || dh == 0 {
        return None;
    }
    match fit {
        Fit::Fill => Some(Placement { at: (0, 0, dw, dh), shown: cover(picture, desk)? }),
        Fit::Fit => {
            // Wider than the desk: all its width, a height in proportion;
            // else all its height. At least one pixel each way.
            let (w, h) = if u64::from(pw) * u64::from(dh) > u64::from(ph) * u64::from(dw) {
                (dw, ((u64::from(ph) * u64::from(dw)) / u64::from(pw)).max(1) as u32)
            } else {
                (((u64::from(pw) * u64::from(dh)) / u64::from(ph)).max(1) as u32, dh)
            };
            Some(Placement { at: ((dw - w) / 2, (dh - h) / 2, w, h), shown: (0, 0, pw, ph) })
        }
        Fit::Centre => {
            // Each way on its own: the picture's middle where it is the
            // bigger, the desk's middle where it is the smaller.
            let (w, h) = (pw.min(dw), ph.min(dh));
            Some(Placement { at: ((dw - w) / 2, (dh - h) / 2, w, h), shown: ((pw - w) / 2, (ph - h) / 2, w, h) })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_proportions_show_all_of_it() {
        assert_eq!(cover((1920, 1080), (1280, 720)), Some((0, 0, 1920, 1080)));
        assert_eq!(cover((640, 360), (1920, 1080)), Some((0, 0, 640, 360)));
    }

    #[test]
    fn a_wider_picture_loses_its_sides_a_taller_one_its_top_and_foot() {
        // 2:1 on 4:3 - all 600 rows, the middle 800 of 1200 columns.
        assert_eq!(cover((1200, 600), (1024, 768)), Some((200, 0, 800, 600)));
        // 1:2 on 4:3 - all 300 columns, the middle 225 of 600 rows.
        assert_eq!(cover((300, 600), (1024, 768)), Some((0, 187, 300, 225)));
    }

    #[test]
    fn nothing_to_show_or_nowhere_to_show_it() {
        assert_eq!(cover((0, 10), (100, 100)), None);
        assert_eq!(cover((10, 10), (100, 0)), None);
        // A line of a picture still shows one pixel's worth.
        assert_eq!(cover((1, 1000), (1000, 1)), Some((0, 499, 1, 1)));
    }

    #[test]
    fn each_desk_pixel_reads_inside_what_is_shown() {
        let (x, y, w, h) = cover((1200, 600), (1024, 768)).unwrap();
        // The corners map to the shown part's corners.
        assert_eq!(source(0, 1024, (x, w)), 200);
        assert_eq!(source(1023, 1024, (x, w)), 200 + 799);
        assert_eq!(source(0, 768, (y, h)), 0);
        assert_eq!(source(767, 768, (y, h)), 599);
        // Never past the end, whatever `at` is.
        for at in [0, 1, 511, 1023, 5000] {
            let sx = source(at, 1024, (x, w));
            assert!((200..1000).contains(&sx), "{at} -> {sx}");
        }
        // A small picture on a big desk: each pixel shown several times.
        assert_eq!((source(0, 1920, (0, 640)), source(2, 1920, (0, 640)), source(3, 1920, (0, 640))), (0, 0, 1));
    }
    #[test]
    fn the_settings_are_read_as_untrusted_text() {
        assert_eq!(read("drawn"), Some(Choice::Drawn));
        assert_eq!(read(""), Some(Choice::Drawn));
        assert_eq!(read("  /Samples/Pictures/lake.png "), Some(Choice::Picture("/Samples/Pictures/lake.png".into())));
        // Not absolute, a `..` or `.` part, an empty part, a control
        // character, too long: refused.
        for bad in ["lake.png", "/Samples/../etc/x.png", "/a/./b.png", "/a//b.png", "/a/b\u{1b}[2J.png", "/"] {
            assert_eq!(read(bad), None, "{bad:?}");
        }
        let long = alloc::format!("/{}", "a".repeat(PATH_MAX));
        assert_eq!(read(&long), None);
        assert!(read(&long[..PATH_MAX]).is_some());
        assert_eq!(Fit::read("fill"), Some(Fit::Fill));
        assert_eq!(Fit::read(" fit\n"), Some(Fit::Fit));
        assert_eq!(Fit::read("centre"), Some(Fit::Centre));
        assert_eq!(Fit::read("center"), Some(Fit::Centre));
        assert_eq!(Fit::read("stretch"), None);
        for fit in Fit::ALL {
            assert_eq!(Fit::read(fit.word()), Some(fit));
            assert_eq!(Fit::from_code(fit.code()), Some(fit));
        }
        assert_eq!(Fit::from_code(3), None);
        assert_eq!(Fit::default(), Fit::Fill);
    }

    #[test]
    fn fill_is_cover_over_the_whole_desk() {
        let placed = place((1200, 600), (1024, 768), Fit::Fill).unwrap();
        assert_eq!(placed, Placement { at: (0, 0, 1024, 768), shown: (200, 0, 800, 600) });
        assert!(placed.covers((1024, 768)));
        assert_eq!(placed.column(0), Some(200));
        assert_eq!(placed.column(1023), Some(999));
        assert_eq!(placed.column(1024), None);
    }

    #[test]
    fn fit_shows_all_of_it_in_the_middle() {
        // 2:1 on 4:3: all the width, 512 rows, 128 above and below.
        let placed = place((1200, 600), (1024, 768), Fit::Fit).unwrap();
        assert_eq!(placed, Placement { at: (0, 128, 1024, 512), shown: (0, 0, 1200, 600) });
        assert!(!placed.covers((1024, 768)));
        assert_eq!(placed.row(127), None);
        assert_eq!(placed.row(128), Some(0));
        assert_eq!(placed.row(639), Some(598));
        assert_eq!(placed.row(640), None);
        // 1:2 on 4:3: all the height, 384 columns, 320 each side.
        assert_eq!(place((300, 600), (1024, 768), Fit::Fit).unwrap().at, (320, 0, 384, 768));
        // The same proportions: the whole desk.
        assert!(place((640, 480), (1024, 768), Fit::Fit).unwrap().covers((1024, 768)));
        // A thread of a picture still a pixel wide.
        assert_eq!(place((1, 100_000), (1000, 100), Fit::Fit).unwrap().at, (499, 0, 1, 100));
    }

    #[test]
    fn centre_is_its_own_size_or_its_middle() {
        // Smaller: in the middle at its size.
        let placed = place((200, 100), (1024, 768), Fit::Centre).unwrap();
        assert_eq!(placed, Placement { at: (412, 334, 200, 100), shown: (0, 0, 200, 100) });
        assert_eq!(placed.column(412), Some(0));
        assert_eq!(placed.column(611), Some(199));
        assert_eq!(placed.column(612), None);
        // Bigger: its middle, the whole desk, one pixel for one.
        let placed = place((2000, 1000), (1024, 768), Fit::Centre).unwrap();
        assert_eq!(placed, Placement { at: (0, 0, 1024, 768), shown: (488, 116, 1024, 768) });
        assert_eq!(placed.column(5), Some(493));
        // Wider only: the desk's height not filled.
        assert_eq!(place((2000, 100), (1024, 768), Fit::Centre).unwrap(), Placement { at: (0, 334, 1024, 100), shown: (488, 0, 1024, 100) });
    }

    #[test]
    fn no_placement_without_a_picture_or_a_desk() {
        for fit in Fit::ALL {
            assert_eq!(place((0, 10), (100, 100), fit), None);
            assert_eq!(place((10, 10), (0, 100), fit), None);
        }
    }

    #[test]
    fn every_placement_stays_inside_the_desk_and_the_picture() {
        let sizes = [(1, 1), (3, 7), (640, 480), (1920, 1080), (2048, 2048), (7, 3000), (3000, 7)];
        for fit in Fit::ALL {
            for &picture in &sizes {
                for &desk in &sizes {
                    let p = place(picture, desk, fit).unwrap();
                    let (x, y, w, h) = p.at;
                    assert!(w >= 1 && h >= 1 && x + w <= desk.0 && y + h <= desk.1, "{fit:?} {picture:?} on {desk:?}: {p:?}");
                    let (sx, sy, sw, sh) = p.shown;
                    assert!(sw >= 1 && sh >= 1 && sx + sw <= picture.0 && sy + sh <= picture.1, "{fit:?} {picture:?} on {desk:?}: {p:?}");
                    for at in [x, x + w - 1] {
                        assert!(p.column(at).is_some_and(|c| c >= sx && c < sx + sw));
                    }
                    for at in [y, y + h - 1] {
                        assert!(p.row(at).is_some_and(|r| r >= sy && r < sy + sh));
                    }
                }
            }
        }
    }
    #[test]
    fn what_is_sent_is_at_most_sent_most_and_never_made_bigger() {
        // Small: as it is, whatever the fit.
        for fit in Fit::ALL {
            assert_eq!(to_send((640, 480), fit), Some(((0, 0, 640, 480), (640, 480))));
            assert_eq!(to_send((0, 480), fit), None);
        }
        // A camera's 6000x4000: made 2048x1365 to fill or fit ...
        assert_eq!(to_send((6000, 4000), Fit::Fill), Some(((0, 0, 6000, 4000), (2048, 1365))));
        assert_eq!(to_send((4000, 6000), Fit::Fit), Some(((0, 0, 4000, 6000), (1365, 2048))));
        // ... its middle 2048x2048 to centre, one pixel for one.
        assert_eq!(to_send((6000, 4000), Fit::Centre), Some(((1976, 976, 2048, 2048), (2048, 2048))));
        // A thread of a picture: still a pixel.
        assert_eq!(to_send((100_000, 1), Fit::Fit), Some(((0, 0, 100_000, 1), (2048, 1))));
        assert_eq!(to_send((1, 100_000), Fit::Centre), Some(((0, 48_976, 1, 2048), (1, 2048))));
        // Every answer fits the protocol and the picture.
        for picture in [(1, 1), (2048, 2048), (2049, 10), (16384, 16384), (3, 9000)] {
            for fit in Fit::ALL {
                let ((x, y, w, h), (sw, sh)) = to_send(picture, fit).unwrap();
                assert!(x + w <= picture.0 && y + h <= picture.1 && sw <= w && sh <= h);
                assert!((1..=SENT_MOST).contains(&sw) && (1..=SENT_MOST).contains(&sh), "{picture:?} {fit:?}");
            }
        }
    }
    #[test]
    fn only_public_pictures_and_the_store_are_shown() {
        for good in ["/Samples/Pictures/hills.png", "/Samples/Pictures/more/sea.jpg", "/system/share/wallpapers/sea.jpg", "/var/wallpaper/current.png", "/var/wallpaper/current.jpg"] {
            assert!(may_show(good), "{good:?}");
            assert_eq!(read_shown(good), Ok(Choice::Picture(String::from(good))), "{good:?}");
        }
        // A person's file, the whole disk's, something else in the store
        // or beside it, a root alone, a root's look-alike: refused.
        for bad in [
            "/home/ann/secret.png",
            "/etc/shadow",
            "/var/wallpaper/other.png",
            "/var/wallpaper/current.png.saving",
            "/var/wallpaper",
            "/var/wallpaperx/current.png",
            "/Samples/Pictures/",
            "/Samples/Pictures",
            "/Samples/Picturesx/a.png",
            "/Samples/a.png",
            "/system/share/wallpapers/",
            "/system/share/wallpapersx/a.png",
            "/samples/pictures/hills.png",
        ] {
            assert!(!may_show(bad), "{bad:?}");
            assert_eq!(read_shown(bad), Err(()), "{bad:?}");
        }
        // A `..` out of a root is refused by `read` before the root is
        // looked at.
        assert_eq!(read_shown("/Samples/Pictures/../../home/ann/secret.png"), Err(()));
        assert_eq!(read_shown("drawn"), Ok(Choice::Drawn));
        assert_eq!(read_shown(""), Ok(Choice::Drawn));
        assert_eq!(read_shown("not a path"), Err(()));
        for file in STORE_FILES {
            assert!(file.starts_with(STORE) && file[STORE.len()..].starts_with('/'));
        }
    }

    #[test]
    fn the_store_file_is_chosen_by_the_first_bytes_only() {
        assert_eq!(store_file(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n', 0, 0]), Some(STORE_FILES[0]));
        assert_eq!(store_file(&[0xFF, 0xD8, 0xFF, 0xE0]), Some(STORE_FILES[1]));
        for other in [&b"GIF89a"[..], b"\x89PNG\r\n", b"", b"\xFF\xD8", b"<svg", b"\x89PNG\r\n\x1a\x0b"] {
            assert_eq!(store_file(other), None, "{other:?}");
        }
        // As the image crate tells them apart.
        assert_eq!(STORE_FILES.map(|file| file.rsplit('.').next().unwrap()), ["png", "jpg"]);
    }

    #[test]
    fn only_the_shells_copies_are_swept() {
        assert_eq!(store_copy_name(27, 3928), "new-27-3928.saving");
        assert!(is_store_copy(&store_copy_name(27, 3928)));
        assert!(is_store_copy(&store_copy_name(0, u64::MAX)));
        for other in ["current.png", "current.jpg", "new-27-3928.saving.png", "new-27.saving", "new--3.saving", "new-2-.saving", "new-a-1.saving", "xnew-1-2.saving", "new-1-2-3.saving", "new-1-2.savingx", ".saving", "new-1-2", "NEW-1-2.saving"] {
            assert!(!is_store_copy(other), "{other:?}");
        }
    }

    #[test]
    fn settings_names_the_kept_wallpaper_shortly() {
        assert_eq!(shown(None), "drawn");
        assert_eq!(shown(Some("drawn")), "drawn");
        assert_eq!(shown(Some("../etc")), "drawn", "a value that cannot be read is the drawn one");
        assert_eq!(shown(Some(SAMPLES[1].1)), SAMPLES[1].0);
        assert_eq!(shown(Some("/home/ann/sea.jpg")), "drawn", "not shown from there");
        assert_eq!(shown(Some("/system/share/wallpapers/sea.jpg")), "sea.jpg");
        assert_eq!(shown(Some(STORE_FILES[0])), "your picture");
        assert_eq!(shown(Some(STORE_FILES[1])), "your picture");
        for (word, path) in SAMPLES {
            assert_eq!(read(path), Some(Choice::Picture(String::from(path))), "{word}");
            assert!(may_show(path), "{word}");
            assert!(word.len() <= 8, "fits its button");
        }
    }
}
