//! Subpixel text as the machine's settings keep it (K231, m8-small-1):
//! grey (the default), or for an LCD whose stripes are red, green, blue
//! from the left (`rgb`, most) or blue, green, red (`bgr`). Chosen in
//! the settings window (`abi::display::SUBPIXEL`), the shell (`display
//! text grey|rgb|bgr`) or `setting set desktop.text rgb`; kept by
//! settingsd (K150) as `desktop.text`; the display draws its own text so
//! and tells every window (`protocol::Event::Subpixel`), whose program
//! draws its text so too - one that does not know the event stays grey.
//!
//! One setting for every monitor: the panels of a machine are nearly
//! always alike, and a projector or a CRT (no stripes) is better served
//! by grey, which is the default. The drawing is text-1's
//! (`ttf::Render::subpixel`, FreeType's filter) and `gfx`'s
//! `coverage_rgb`, which blends each stripe in linear light.
//!
//! Like `theme`, outside `toolkit`, whose interface is locked (K275).

use ttf::Render;

/// The setting's name in settingsd: `grey`, `rgb` or `bgr`.
pub const SETTING: &str = "desktop.text";

/// How text is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Subpixel {
    /// One coverage a pixel: right on every screen.
    #[default]
    Grey,
    /// Three, for stripes red, green, blue from the left.
    Rgb,
    /// Three, for stripes blue, green, red from the left.
    Bgr,
}

/// Why a kept value or a message's byte was refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refused {
    /// Not `grey`, `rgb` or `bgr` (or a byte past 2).
    NotGreyRgbOrBgr,
}

impl Subpixel {
    /// The value kept, and the word the shell takes.
    pub fn value(self) -> &'static str {
        match self {
            Subpixel::Grey => "grey",
            Subpixel::Rgb => "rgb",
            Subpixel::Bgr => "bgr",
        }
    }

    /// The byte of the display's message and the window event: 0 grey,
    /// 1 RGB, 2 BGR.
    pub fn byte(self) -> u8 {
        self as u8
    }

    pub fn from_byte(byte: u8) -> Result<Subpixel, Refused> {
        match byte {
            0 => Ok(Subpixel::Grey),
            1 => Ok(Subpixel::Rgb),
            2 => Ok(Subpixel::Bgr),
            _ => Err(Refused::NotGreyRgbOrBgr),
        }
    }

    /// `render` drawn this way: its hinting and darkening kept.
    pub fn render(self, render: Render) -> Render {
        Render { subpixel: self != Subpixel::Grey, bgr: self == Subpixel::Bgr, ..render }
    }

    /// The way `render` draws.
    pub fn of(render: Render) -> Subpixel {
        match (render.subpixel, render.bgr) {
            (false, _) => Subpixel::Grey,
            (true, false) => Subpixel::Rgb,
            (true, true) => Subpixel::Bgr,
        }
    }
}

/// The kept value, read untrusted (settingsd's file is anyone's who may
/// change settings): `grey`, `rgb` or `bgr`, spaces round it allowed (a
/// file edited by hand); `gray` too, as the shell takes it. Anything else
/// is refused, and text stays as it is drawn.
pub fn read(value: &str) -> Result<Subpixel, Refused> {
    match value.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\r' || c == '\n') {
        "grey" | "gray" => Ok(Subpixel::Grey),
        "rgb" => Ok(Subpixel::Rgb),
        "bgr" => Ok(Subpixel::Bgr),
        _ => Err(Refused::NotGreyRgbOrBgr),
    }
}

/// A watched change's text, `name=value`: the value read, if it is this
/// setting's - None for another (a watch is by prefix).
pub fn changed(text: &str) -> Option<Result<Subpixel, Refused>> {
    let (name, value) = text.split_once('=')?;
    (name == SETTING).then(|| read(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Subpixel; 3] = [Subpixel::Grey, Subpixel::Rgb, Subpixel::Bgr];

    #[test]
    fn a_kept_value_is_read_whatever_the_file_holds() {
        assert_eq!(read("grey"), Ok(Subpixel::Grey));
        assert_eq!(read("gray"), Ok(Subpixel::Grey));
        assert_eq!(read("rgb"), Ok(Subpixel::Rgb));
        assert_eq!(read(" bgr \r\n"), Ok(Subpixel::Bgr), "a hand-edited line");
        for bad in ["", " ", "RGB", "Bgr", "1", "0", "on", "off", "lcd", "rgbx", "r g b", "rgb bgr", "\u{1b}[2Jrgb", "rgb\0", "\u{feff}grey", "-rgb", "grëy", "brg", "vrgb"] {
            assert_eq!(read(bad), Err(Refused::NotGreyRgbOrBgr), "{bad:?}");
        }
        for way in ALL {
            assert_eq!(read(way.value()), Ok(way));
        }
    }

    #[test]
    fn a_watched_change_is_this_settings_only_by_its_exact_name() {
        assert_eq!(changed("desktop.text=rgb"), Some(Ok(Subpixel::Rgb)));
        assert_eq!(changed("desktop.text=pink"), Some(Err(Refused::NotGreyRgbOrBgr)));
        assert_eq!(changed("desktop.text-size=rgb"), None, "a longer name the prefix watch also gives");
        assert_eq!(changed("desktop.theme=light"), None);
        assert_eq!(changed("desktop.text"), None, "no '=': not a change");
        assert_eq!(changed("desktop.text=rgb=bgr"), Some(Err(Refused::NotGreyRgbOrBgr)), "only the first '=' splits");
        for way in ALL {
            assert_eq!(changed(&format!("{SETTING}={}", way.value())), Some(Ok(way)), "the round trip through settingsd");
        }
    }

    #[test]
    fn the_byte_and_the_render_say_the_same_way() {
        for way in ALL {
            assert_eq!(Subpixel::from_byte(way.byte()), Ok(way));
            let render = way.render(Render::DEFAULT);
            assert_eq!(Subpixel::of(render), way);
            assert_eq!((render.hinting, render.darken), (true, true), "hinting and darkening kept");
            assert_eq!(Subpixel::of(way.render(Render::PLAIN)), way);
        }
        assert_eq!([Subpixel::Grey.byte(), Subpixel::Rgb.byte(), Subpixel::Bgr.byte()], [0, 1, 2]);
        for byte in 3..=255 {
            assert_eq!(Subpixel::from_byte(byte), Err(Refused::NotGreyRgbOrBgr));
        }
        assert_eq!(Subpixel::Grey.render(Render { subpixel: true, bgr: true, ..Render::DEFAULT }), Render::DEFAULT);
        assert_eq!(Subpixel::default(), Subpixel::Grey);
    }
}
