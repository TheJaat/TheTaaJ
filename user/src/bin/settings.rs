//! settings - the user's settings in a window (K121), on the toolkit:
//! the pointer's speed, high contrast, the theme (dark or light), the
//! magnifier, the keyboard's layout. Each button asks the window server
//! (`Request::Setting`), as the shell's `display accel`, `contrast`, `zoom` and `layout` do.
//! Tab and Enter work them from the keyboard.
//!
//! "About this system" (K227) shows what `sysinfo` says: the release and
//! the build, the machine, its firmware, the CPU, memory and uptime -
//! read from the kernel (`taaj::machine`) with the system's handle, to
//! look. "Back" returns to the settings.
//!
//! "Keyboard access" (K127, k127-settings-1) is a page of sticky keys,
//! slow keys, bounce keys and mouse keys, each off or on - asked of the
//! window server as the shell's `display sticky|slowkeys|bouncekeys|
//! mousekeys` does. The window server keeps them in settingsd
//! (`desktop.access`), so they are on again at the next boot; the page
//! shows what is kept, read from settingsd when it opens.
//!
//! m8-small-1 (K127): the page has a sixth row, mouse keys' speed (0
//! slowest to 4 fastest, `display mousekeys speed N`), kept with them;
//! and "Voice", beside "Volume and mute", is a page of the screen
//! reader's voice - its speed, pitch and loudness - written to settingsd
//! (`speech.rate`, `speech.pitch`, `speech.volume`), which the speaker
//! watches: the next words are in the new voice, and it is the voice at
//! the next start. The page shows what is kept, read untrusted
//! (`speech::Voice::take`) as the speaker reads it.
//!
//! "Sound" (K237, settings-sound-1) shows the whole sound's volume and
//! changes it: 10 quieter or louder, a level from 0 to 100, mute and
//! unmute - told to the audio service (`mixer`) at once, so it is
//! heard, and kept in settingsd's `audio.volume` for the next start, as
//! the shell's `volume` does (`taaj::audio::keep_volume`).
//!
//! The kept write is not waited for (settings-sound-2): a slow settingsd
//! would freeze the page for up to 5 s a click. It is sent, and its
//! answer taken in the event loop; a click while one is out is held, a
//! newer click replacing it, and sent when the one out ends
//! (`taaj::latest_write`). A failure shows in the status line.
//!
//! "Font" (K272, ui-font-setting-1): the windows' and the panel's
//! lettering - the pixel font (TheTaaJ's bitmap letters, the default) or
//! TrueType (DejaVu Sans Mono, smooth). Kept in settingsd's
//! `desktop.chrome-font` the same way, not waited for; the display
//! watches it and draws in the new face at once. The row shows what is
//! kept, read untrusted (`gui::look::kept_face`) as the window opens.
//!
//! "Wallpaper" (desktop-basics-1): a page of the desktop's picture - the
//! drawn one or one of the sample pictures (`gui::wallpaper::SAMPLES`),
//! and how it is laid: fill, fit or centre. Written to settingsd
//! (`desktop.wallpaper`, `desktop.wallpaper-fit`), not waited for, as
//! the Voice page writes; the display watches them and has `wallpaper`
//! decode the picture and give it - the drawn one again if it cannot.
//! Kept for the next start. Any other picture: `wallpaper PATH` in the
//! terminal.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gui::intl::{self, tr, trf};
use gui::toolkit::Button;
use gui::widgets::{column, inset, row, Form, FormEvent, Size, TextField, Widget};
use taaj::app::{App, AppEvent, Next};
use taaj::audio::{keep_volume, kept_answer, send_keep_volume, Audio, KEEP_PATIENCE};
use taaj::latest_write::LatestWrite;
use input::access_kept::Kept as AccessKept;
use gui::look::{Face, CHROME_SETTING, FACE_BUTTONS};
use taaj::{eprintln, Buffer, Handle};

taaj::program!(main);

/// A button's word as shown (K307, i18n-1): translated - but for a
/// number, or a keyboard layout's code ("de", "ru"), which read the same
/// in every language.
fn shown(word: &'static str, kind: u8) -> &'static str {
    if kind == abi::display::LAYOUT || !word.bytes().any(|b| b.is_ascii_alphabetic()) {
        word
    } else {
        intl::tr(word)
    }
}

/// 520 since layouts-2: "colemak" beside "us" and "dvorak" in the
/// Keyboard row - in 440 pixels the row's three buttons were 74 pixels
/// each, too narrow for its 7 characters of 12 pixels (84).
const WIDTH: u32 = 520;
/// Nine rows of settings, the Keyboard access, Sound and About buttons
/// and the status line, each row at least as tall as when there were
/// five (32 pixels: theme-1, then settings-layouts-1, layouts-2 and
/// settings-sound-1 each a row and its gap taller; 16 on each side,
/// eleven rows with 12 between, the 24 of the status line: 553 gives
/// rows of 33). mak-1222: layouts-2's eighth row and settings-sound-1's
/// Sound button met here, each having made 464 alone; k127-settings-1's
/// Keyboard access row made it 553 (one row and its gap, 45); and
/// m8-small-1's Text row (subpixel text, K231) 598; ui-font-setting-1's
/// Font row (K272) 643; desktop-basics-1's Desktop row (Wallpaper) 688
/// - still within a 1024x768 screen under the panel (704 at most).
const HEIGHT: u32 = 688;
/// The heights asked for in turn when the screen is too short for the
/// last (ui-font-setting-1): the window server refuses a window taller
/// than the room under the panel, and has no way to say that room. 536
/// is 800x600's (600 less the 40-pixel panel and the 24 of a title bar
/// and frame), 416 640x480's. The rows' spacing tightens to fit
/// (`gui::widgets::spacing_to_fit`, host-tested at each), rows of 24
/// pixels at the least.
const HEIGHTS: [u32; 3] = [HEIGHT, 536, 416];
/// The least height of a row of buttons: the 16-pixel text and a little.
const ROW_LEAST: u32 = 24;

/// The Sound page's buttons: what each does to (level, muted).
#[derive(Clone, Copy)]
enum Change {
    By(i8),
    To(u8),
    Mute,
    Unmute,
}

/// Its two rows of buttons.
const STEPS: [(&str, Change); 4] = [("-10", Change::By(-10)), ("+10", Change::By(10)), (intl::tr_noop!("mute"), Change::Mute), (intl::tr_noop!("unmute"), Change::Unmute)];
const LEVELS: [(&str, Change); 5] = [("0", Change::To(0)), ("25", Change::To(25)), ("50", Change::To(50)), ("75", Change::To(75)), ("100", Change::To(100))];

impl Change {
    /// The volume after it, 0 to 100: a step past either end stops there.
    fn applied(self, (level, muted): (u8, bool)) -> (u8, bool) {
        match self {
            Change::By(step) => ((i16::from(level) + i16::from(step)).clamp(0, 100) as u8, muted),
            Change::To(to) => (to.min(100), muted),
            Change::Mute => (level, true),
            Change::Unmute => (level, false),
        }
    }
}

/// A row: its name, and its buttons' words, messages and values.
type Row = (&'static str, &'static [(&'static str, u8, u8)]);

/// Each row: its name, and its buttons - their words, and the setting
/// each asks for (the display's message, and its value).
///
/// "Theme" (K231, theme-1; asked for by Track F, the desktop's): the light
/// theme, which desktop-4 made and told every window of, chosen here
/// rather than only from the shell. High contrast, when on, still wins.
///
/// "More layouts" (K234, settings-layouts-1): desktop-5's German and
/// French and layouts-1's UK, Spanish and Italian, their places in
/// `input::Layout::ALL` (2 to 6). A row of their own: seven buttons
/// beside a label in 440 pixels would be too narrow for "dvorak". A
/// display without layouts-1 refuses 4 to 6 and keeps its layout.
///
/// layouts-2 (K234): Colemak in the Keyboard row (7), and a row
/// "Others" with Swiss German, Swedish, Finnish, Portuguese and Russian
/// (11, 8, 9, 10, 12 - their places in `Layout::ALL`, ordered here as
/// the buttons read). k234-scripts-1: Greek and Ukrainian at its end
/// (13, 14) - seven buttons of 37 pixels (520 less the margins' 32, the
/// label's 170 and seven gaps of 8, shared by seven), each name two
/// characters of 12 pixels (24), so the window keeps its size.
/// k234-ime-2: Bulgarian and Serbian after them (15, 16) - nine buttons
/// of 27 pixels (520 - 32 - 170 - 9 gaps of 8 = 246, by nine), still
/// more than two characters' 24.
///
/// "Text" (K231, m8-small-1): text in grey, or drawn for an LCD whose
/// stripes are red, green, blue from the left (most) or the other way
/// (`gui::subpixel`); the display keeps it (`desktop.text`) and tells
/// every window.
const ROWS: [Row; 9] = [
    (intl::tr_noop!("Pointer speed"), &[("0", abi::display::ACCEL, 0), ("1", abi::display::ACCEL, 1), ("2", abi::display::ACCEL, 2), ("3", abi::display::ACCEL, 3)]),
    (intl::tr_noop!("High contrast"), &[(intl::tr_noop!("off"), abi::display::CONTRAST, 0), (intl::tr_noop!("on"), abi::display::CONTRAST, 1)]),
    (intl::tr_noop!("Theme"), &[(intl::tr_noop!("dark"), abi::display::THEME, 0), (intl::tr_noop!("light"), abi::display::THEME, 1)]),
    (intl::tr_noop!("Text"), &[(intl::tr_noop!("grey"), abi::display::SUBPIXEL, 0), (intl::tr_noop!("LCD rgb"), abi::display::SUBPIXEL, 1), (intl::tr_noop!("LCD bgr"), abi::display::SUBPIXEL, 2)]),
    (intl::tr_noop!("Magnifier"), &[("1", abi::display::ZOOM, 1), ("2", abi::display::ZOOM, 2), ("3", abi::display::ZOOM, 3)]),
    (intl::tr_noop!("Keyboard"), &[("us", abi::display::LAYOUT, 0), ("dvorak", abi::display::LAYOUT, 1), ("colemak", abi::display::LAYOUT, 7)]),
    (
        intl::tr_noop!("More layouts"),
        &[("de", abi::display::LAYOUT, 2), ("fr", abi::display::LAYOUT, 3), ("uk", abi::display::LAYOUT, 4), ("es", abi::display::LAYOUT, 5), ("it", abi::display::LAYOUT, 6)],
    ),
    (
        intl::tr_noop!("Others"),
        &[("ch", abi::display::LAYOUT, 11), ("se", abi::display::LAYOUT, 8), ("fi", abi::display::LAYOUT, 9), ("pt", abi::display::LAYOUT, 10), ("ru", abi::display::LAYOUT, 12), ("gr", abi::display::LAYOUT, 13), ("ua", abi::display::LAYOUT, 14), ("bg", abi::display::LAYOUT, 15), ("rs", abi::display::LAYOUT, 16)],
    ),
    (intl::tr_noop!("Screen reader"), &[(intl::tr_noop!("off"), abi::display::READER, 0), (intl::tr_noop!("on"), abi::display::READER, 1)]),
];

/// The Keyboard access page's rows (K127, k127-settings-1): each off or
/// on, the display's message and its value - as `ROWS`. Slow and bounce
/// keys' "on" is the shell's `on`: the display's defaults, 300 ms, in
/// ticks (`display slowkeys MS` sets another delay).
///
/// "Mouse speed" (m8-small-1): mouse keys' speed, a level of
/// `input::mousekeys::SPEEDS` - 2 is X's acceleration, the default.
const ACCESS_ROWS: [Row; 5] = [
    (intl::tr_noop!("Sticky keys"), &[(intl::tr_noop!("off"), abi::display::STICKY_KEYS, 0), (intl::tr_noop!("on"), abi::display::STICKY_KEYS, 1)]),
    (intl::tr_noop!("Slow keys"), &[(intl::tr_noop!("off"), abi::display::SLOW_KEYS, 0), (intl::tr_noop!("on"), abi::display::SLOW_KEYS, input::access::SLOW_DEFAULT as u8)]),
    (intl::tr_noop!("Bounce keys"), &[(intl::tr_noop!("off"), abi::display::BOUNCE_KEYS, 0), (intl::tr_noop!("on"), abi::display::BOUNCE_KEYS, input::access::BOUNCE_DEFAULT as u8)]),
    (intl::tr_noop!("Mouse keys"), &[(intl::tr_noop!("off"), abi::display::MOUSE_KEYS, 0), (intl::tr_noop!("on"), abi::display::MOUSE_KEYS, 1)]),
    (
        intl::tr_noop!("Mouse speed"),
        &[
            ("0", abi::display::MOUSE_KEYS_SPEED, 0),
            ("1", abi::display::MOUSE_KEYS_SPEED, 1),
            ("2", abi::display::MOUSE_KEYS_SPEED, 2),
            ("3", abi::display::MOUSE_KEYS_SPEED, 3),
            ("4", abi::display::MOUSE_KEYS_SPEED, 4),
        ],
    ),
];
// A button for each speed level, in order.
const _: () = assert!(input::access_kept::SPEED_MAX == 4);

/// The Voice page's rows (K127, m8-small-1): each a setting of the
/// screen reader's voice, its name in settingsd, and its buttons - the
/// word and the value written. Inside the speaker's ranges
/// (`speech::RATE_RANGE` and the others); the middle of each is
/// `speech::Voice::default()`'s.
type VoiceRow = (&'static str, &'static str, &'static [(&'static str, u16)]);
const VOICE_ROWS: [VoiceRow; 3] = [
    (intl::tr_noop!("Speed"), "speech.rate", &[(intl::tr_noop!("slow"), 90), (intl::tr_noop!("normal"), 130), (intl::tr_noop!("fast"), 200), (intl::tr_noop!("fastest"), 300)]),
    (intl::tr_noop!("Pitch"), "speech.pitch", &[(intl::tr_noop!("low"), 85), (intl::tr_noop!("normal"), 115), (intl::tr_noop!("high"), 160)]),
    (intl::tr_noop!("Loudness"), "speech.volume", &[(intl::tr_noop!("quiet"), 40), (intl::tr_noop!("normal"), 80), (intl::tr_noop!("loud"), 100)]),
];
// Every button inside its setting's range, so what is written is what
// the speaker uses (not brought in), and the middle the default.
const _: () = {
    let ranges = [speech::RATE_RANGE, speech::PITCH_RANGE, speech::VOLUME_RANGE];
    let mut n = 0;
    while n < VOICE_ROWS.len() {
        let mut b = 0;
        while b < VOICE_ROWS[n].2.len() {
            let value = VOICE_ROWS[n].2[b].1;
            assert!(value >= ranges[n].0 && value <= ranges[n].1);
            b += 1;
        }
        n += 1;
    }
    assert!(VOICE_ROWS[0].2[1].1 == 130 && VOICE_ROWS[1].2[1].1 == 115 && VOICE_ROWS[2].2[1].1 == 80);
};
// The defaults fit the message's one byte of ticks.
const _: () = assert!(input::access::SLOW_DEFAULT <= 255 && input::access::BOUNCE_DEFAULT <= 255);

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<128>::new();
        let _ = write!(line, "[settings] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

// The Network page (settings-net-1).
#[path = "settings/network.rs"]
mod network;

/// The settings' labels' width: 15 characters of 12 pixels and a little
/// ("Keyboard access", "Font: TrueType"). 170 cut "Keyboard access" to
/// "Keyboard acces"; the Others row's nine buttons are still 26 wide.
const LABEL: u32 = 182;

/// What a widget of the form is.
#[derive(Clone, Copy)]
enum Part {
    /// A label: nothing to do.
    Text,
    /// Button `b` of row `n`.
    Setting(usize, usize),
    /// The Font row's button `b` (`gui::look::FACE_BUTTONS`).
    Face(usize),
    /// "About this system", and "Back" from it.
    About,
    Back,
    /// "Volume and mute", and a button of the Sound page.
    Sound,
    /// "Voice", and button `b` of the Voice page's row `n`.
    Voice,
    VoiceSetting(usize, usize),
    Volume(Change),
    /// "Sticky, slow, mouse keys", and button `b` of the Keyboard
    /// access page's row `n`.
    Access,
    AccessSetting(usize, usize),
    /// "Wallpaper", and the Wallpaper page's buttons: the drawn one
    /// (None) or sample `n`; a fit.
    Wallpaper,
    Picture(Option<usize>),
    Fit(gui::wallpaper::Fit),
    /// "Appearance" (look-1), and its page's palette button `n`
    /// (`gui::accent::PALETTE`), the custom colour's field and its "Use".
    Appearance,
    Accent(usize),
    Custom,
    /// The Appearance page's transparency button: what a click asks
    /// for (the other of what is kept).
    Transparency(bool),
    /// "Network" (settings-net-1), and a widget of its pages.
    Network,
    Net(network::Click),
}

/// The settings: a row each, "About this system", and the status line
/// (the last widget).
fn settings(bounds: gfx::Rect, face: &Result<Option<Face>, &'static str>) -> (Form, Vec<Part>) {
    let mut sizes = Vec::from([Size::Fill(1); ROWS.len() + 5]);
    sizes.push(Size::Fixed(24));
    // As roomy as the window's height allows (a short screen's is less).
    let (margin, gap) = gui::widgets::spacing_to_fit(bounds.height, sizes.len() as u32, (ROWS.len() + 5) as u32, 24, ROW_LEAST);
    let parts = column(inset(bounds, margin), &sizes, gap);
    let mut widgets = Vec::new();
    let mut what = Vec::new();
    for (n, (name, buttons)) in ROWS.iter().enumerate() {
        let mut sizes = Vec::from([Size::Fixed(LABEL)]);
        sizes.extend(buttons.iter().map(|_| Size::Fill(1)));
        let places = row(parts[n], &sizes, 8);
        widgets.push(Widget::Label { rect: places[0], text: String::from(tr(name)) });
        what.push(Part::Text);
        for (b, (word, kind, _)) in buttons.iter().enumerate() {
            widgets.push(Widget::Button(Button::new(places[b + 1], shown(word, *kind).as_bytes())));
            what.push(Part::Setting(n, b));
        }
    }
    // The Font row (K272): its label says the face kept.
    let mut sizes = Vec::from([Size::Fixed(LABEL)]);
    sizes.extend(FACE_BUTTONS.iter().map(|_| Size::Fill(1)));
    let places = row(parts[ROWS.len()], &sizes, 8);
    widgets.push(Widget::Label { rect: places[0], text: face_text(face) });
    what.push(Part::Text);
    for (b, (word, _)) in FACE_BUTTONS.iter().enumerate() {
        widgets.push(Widget::Button(Button::new(places[b + 1], tr(word).as_bytes())));
        what.push(Part::Face(b));
    }
    let places = row(parts[ROWS.len() + 1], &[Size::Fixed(LABEL), Size::Fill(1)], 8);
    widgets.push(Widget::Label { rect: places[0], text: String::from(intl::tr!("Keyboard access")) });
    what.push(Part::Text);
    widgets.push(Widget::Button(Button::new(places[1], intl::tr!("Sticky, slow, mouse keys").as_bytes())));
    what.push(Part::Access);
    let places = row(parts[ROWS.len() + 2], &[Size::Fixed(LABEL), Size::Fill(2), Size::Fill(1)], 8);
    widgets.push(Widget::Label { rect: places[0], text: String::from(intl::tr!("Sound")) });
    what.push(Part::Text);
    widgets.push(Widget::Button(Button::new(places[1], intl::tr!("Volume and mute").as_bytes())));
    what.push(Part::Sound);
    widgets.push(Widget::Button(Button::new(places[2], intl::tr!("Voice").as_bytes())));
    what.push(Part::Voice);
    let places = row(parts[ROWS.len() + 3], &[Size::Fixed(LABEL), Size::Fill(1), Size::Fill(1)], 8);
    widgets.push(Widget::Label { rect: places[0], text: String::from(intl::tr!("Desktop")) });
    what.push(Part::Text);
    widgets.push(Widget::Button(Button::new(places[1], intl::tr!("Wallpaper").as_bytes())));
    what.push(Part::Wallpaper);
    widgets.push(Widget::Button(Button::new(places[2], intl::tr!("Appearance").as_bytes())));
    what.push(Part::Appearance);
    // "Network" (settings-net-1) beside "About this system": the rows
    // stay as many, so the window fits the screens it fitted.
    let places = row(parts[ROWS.len() + 4], &[Size::Fixed(LABEL), Size::Fill(2), Size::Fill(3)], 8);
    widgets.push(Widget::Label { rect: places[0], text: String::from(intl::tr!("This system")) });
    what.push(Part::Text);
    widgets.push(Widget::Button(Button::new(places[1], intl::tr!("Network").as_bytes())));
    what.push(Part::Network);
    widgets.push(Widget::Button(Button::new(places[2], intl::tr!("About this system").as_bytes())));
    what.push(Part::About);
    widgets.push(Widget::Label { rect: parts[ROWS.len() + 5], text: String::from(intl::tr!("Tab, Enter: from the keyboard")) });
    what.push(Part::Text);
    (Form::new(widgets), what)
}

/// The About page: what `sysinfo` says, a line each, and "Back".
fn about(bounds: gfx::Rect) -> (Form, Vec<Part>) {
    let mut lines = about_lines();
    // Spaced to fit a short window (ui-font-setting-1: 416 on 640x480),
    // and lines that still do not fit left out - "Back" always shows.
    let count = lines.len() as u32 + 2;
    let (margin, gap) = gui::widgets::spacing_to_fit(bounds.height, count, lines.len() as u32, 28, 18);
    let (margin, gap) = (margin.min(16), gap.min(4));
    let room = |n: u32| 2 * margin + n * 18 + (n + 1) * gap + 28;
    while !lines.is_empty() && room(lines.len() as u32) > bounds.height {
        lines.pop();
    }
    let mut sizes = Vec::from([Size::Fixed(18)]).repeat(lines.len());
    sizes.push(Size::Fill(1));
    sizes.push(Size::Fixed(28));
    let parts = column(inset(bounds, margin), &sizes, gap);
    let mut widgets = Vec::new();
    let mut what = Vec::new();
    for (n, line) in lines.into_iter().enumerate() {
        widgets.push(Widget::Label { rect: parts[n], text: line });
        what.push(Part::Text);
    }
    let back = row(parts[parts.len() - 1], &[Size::Fill(1), Size::Fixed(100)], 8);
    widgets.push(Widget::Button(Button::new(back[1], intl::tr!("Back").as_bytes())));
    what.push(Part::Back);
    (Form::new(widgets), what)
}

/// The Sound page: the volume now, a row of steps, a row of levels,
/// "Back", and its status line (the last widget). `now` is why not,
/// without an audio service: then only that, and "Back".
fn sound(bounds: gfx::Rect, now: Result<(u8, bool), &'static str>) -> (Form, Vec<Part>) {
    let parts = column(inset(bounds, 16), &[Size::Fixed(24), Size::Fixed(32), Size::Fixed(32), Size::Fill(1), Size::Fixed(28), Size::Fixed(24)], 12);
    let mut widgets = Vec::new();
    let mut what = Vec::new();
    widgets.push(Widget::Label { rect: parts[0], text: volume_text(now) });
    what.push(Part::Text);
    if now.is_ok() {
        for (n, buttons) in [&STEPS[..], &LEVELS[..]].into_iter().enumerate() {
            let places = row(parts[1 + n], &Vec::from([Size::Fill(1)]).repeat(buttons.len()), 8);
            for (place, (word, change)) in places.into_iter().zip(buttons) {
                widgets.push(Widget::Button(Button::new(place, shown(word, 0).as_bytes())));
                what.push(Part::Volume(*change));
            }
        }
    }
    let back = row(parts[4], &[Size::Fill(1), Size::Fixed(100)], 8);
    widgets.push(Widget::Button(Button::new(back[1], intl::tr!("Back").as_bytes())));
    what.push(Part::Back);
    widgets.push(Widget::Label { rect: parts[5], text: String::new() });
    what.push(Part::Text);
    (Form::new(widgets), what)
}

/// The Keyboard access page (K127, k127-settings-1): what is kept now
/// (`now`, read from settingsd as the page opened, or why not), a row
/// each for sticky, slow, bounce and mouse keys, "Back", and its status
/// line (the last widget).
fn access(bounds: gfx::Rect, now: &Result<AccessKept, &'static str>) -> (Form, Vec<Part>) {
    let mut sizes = Vec::from([Size::Fixed(24)]);
    sizes.extend([Size::Fixed(33); ACCESS_ROWS.len()]);
    sizes.extend([Size::Fill(1), Size::Fixed(28), Size::Fixed(24)]);
    let parts = column(inset(bounds, 16), &sizes, 12);
    let mut widgets = Vec::new();
    let mut what = Vec::new();
    widgets.push(Widget::Label { rect: parts[0], text: access_text(now) });
    what.push(Part::Text);
    for (n, (_, buttons)) in ACCESS_ROWS.iter().enumerate() {
        // 240: "Bounce keys: 2550 ms", 20 characters of 12 pixels.
        let mut sizes = Vec::from([Size::Fixed(240)]);
        sizes.extend(buttons.iter().map(|_| Size::Fill(1)));
        let places = row(parts[1 + n], &sizes, 8);
        widgets.push(Widget::Label { rect: places[0], text: access_row_text(n, now) });
        what.push(Part::Text);
        for (b, (word, kind, _)) in buttons.iter().enumerate() {
            widgets.push(Widget::Button(Button::new(places[b + 1], shown(word, *kind).as_bytes())));
            what.push(Part::AccessSetting(n, b));
        }
    }
    let back = row(parts[parts.len() - 2], &[Size::Fill(1), Size::Fixed(100)], 8);
    widgets.push(Widget::Button(Button::new(back[1], intl::tr!("Back").as_bytes())));
    what.push(Part::Back);
    widgets.push(Widget::Label { rect: parts[parts.len() - 1], text: String::from(intl::tr!("Kept for the next start")) });
    what.push(Part::Text);
    (Form::new(widgets), what)
}

/// The page's first line: what its rows say is kept - or why it is
/// not known.
fn access_text(now: &Result<AccessKept, &'static str>) -> String {
    match now {
        Ok(_) => String::from(intl::tr!("Kept for the next start:")),
        Err(why) => trf!("Kept: not known ({why})", why = why),
    }
}

/// Row `n`'s label: its name, and what is kept for it ("Slow keys: 300
/// ms", "Mouse keys: off"), or the name alone if that is not known.
fn access_row_text(n: usize, now: &Result<AccessKept, &'static str>) -> String {
    let name = tr(ACCESS_ROWS[n].0);
    let Ok(kept) = now else { return String::from(name) };
    let on = |on: bool| String::from(if on { tr("on") } else { tr("off") });
    let delay = |ms: Option<u16>| ms.map_or_else(|| String::from(tr("off")), |ms| trf!("{ms} ms", ms = ms));
    let state = match n {
        0 => on(kept.sticky),
        1 => delay(kept.slow_ms),
        2 => delay(kept.bounce_ms),
        3 => on(kept.mouse_keys),
        _ => String::from(tr(input::access_kept::SPEED_WORDS[usize::from(kept.mouse_speed_level().min(input::access_kept::SPEED_MAX))])),
    };
    trf!("{name}: {state}", name = name, state = state)
}

/// The Font row's label: "Font: pixel", "Font: TrueType", or the name
/// alone when settingsd did not say or keeps a value it cannot read.
fn face_text(face: &Result<Option<Face>, &'static str>) -> String {
    match face {
        Ok(Some(face)) => trf!("Font: {face}", face = tr(face.word())),
        _ => String::from(intl::tr!("Font")),
    }
}

/// The face settingsd keeps (`desktop.chrome-font`), read untrusted:
/// none kept is the pixel font; Ok(None) a value it cannot read.
fn kept_face() -> Result<Option<Face>, &'static str> {
    Ok(gui::look::kept_face(kept_value(CHROME_SETTING)?.as_deref()))
}

/// How long the page waits for settingsd's answer as it opens, in
/// ticks: 1 s. A slow settingsd costs the page its first line, not the
/// window.
const ACCESS_PATIENCE: u64 = abi::TICKS_PER_SECOND;

/// What settingsd keeps for keyboard access (`desktop.access`), read
/// untrusted (`input::access_kept::read`): none kept is all off.
fn kept_access() -> Result<AccessKept, &'static str> {
    match kept_value(input::access_kept::SETTING)? {
        Some(text) => input::access_kept::read(&text).map_err(|_| "not a value it can read"),
        None => Ok(AccessKept::default()),
    }
}

/// The screen reader's voice as settingsd keeps it (m8-small-1): each
/// `speech.` setting read as the speaker reads it (`Voice::take`: past
/// its range brought in, not a number left at the default). The first
/// failure to ask is why not.
fn kept_voice() -> Result<speech::Voice, &'static str> {
    let mut voice = speech::Voice::default();
    for (_, name, _) in VOICE_ROWS {
        if let Some(text) = kept_value(name)? {
            let _ = voice.take(name, &text);
        }
    }
    Ok(voice)
}

/// Row `n` of the Voice page's label: "Speed: 130", or the name alone.
fn voice_row_text(n: usize, now: &Result<speech::Voice, &'static str>) -> String {
    let name = tr(VOICE_ROWS[n].0);
    let Ok(voice) = now else { return String::from(name) };
    let value = match n {
        0 => voice.rate,
        1 => voice.pitch,
        _ => u16::from(voice.volume),
    };
    // Its button's word too, when it is one of them.
    match VOICE_ROWS[n].2.iter().find(|(_, v)| *v == value) {
        Some((word, _)) => trf!("{name}: {word} ({value})", name = name, word = tr(word), value = value),
        None => trf!("{name}: {value}", name = name, value = value),
    }
}

/// The Voice page (m8-small-1): what is kept (`now`), a row for each of
/// VOICE_ROWS, "Back", and its status line (the last widget).
fn voice(bounds: gfx::Rect, now: &Result<speech::Voice, &'static str>) -> (Form, Vec<Part>) {
    let mut sizes = Vec::from([Size::Fixed(24)]);
    sizes.extend([Size::Fixed(33); VOICE_ROWS.len()]);
    sizes.extend([Size::Fill(1), Size::Fixed(28), Size::Fixed(24)]);
    let parts = column(inset(bounds, 16), &sizes, 12);
    let mut widgets = Vec::new();
    let mut what = Vec::new();
    widgets.push(Widget::Label { rect: parts[0], text: voice_text(now) });
    what.push(Part::Text);
    for (n, (_, _, buttons)) in VOICE_ROWS.iter().enumerate() {
        // 216: "Loudness: normal (80)", 18 characters of 12 pixels.
        let mut sizes = Vec::from([Size::Fixed(216)]);
        sizes.extend(buttons.iter().map(|_| Size::Fill(1)));
        let places = row(parts[1 + n], &sizes, 8);
        widgets.push(Widget::Label { rect: places[0], text: voice_row_text(n, now) });
        what.push(Part::Text);
        for (b, (word, _)) in buttons.iter().enumerate() {
            widgets.push(Widget::Button(Button::new(places[b + 1], tr(word).as_bytes())));
            what.push(Part::VoiceSetting(n, b));
        }
    }
    let back = row(parts[parts.len() - 2], &[Size::Fill(1), Size::Fixed(100)], 8);
    widgets.push(Widget::Button(Button::new(back[1], intl::tr!("Back").as_bytes())));
    what.push(Part::Back);
    widgets.push(Widget::Label { rect: parts[parts.len() - 1], text: String::from(intl::tr!("Heard at once, kept for the next start")) });
    what.push(Part::Text);
    (Form::new(widgets), what)
}

/// The wallpaper kept: settingsd's two values, read untrusted - the
/// picture as `SETTING` says (None: the drawn one), the fit.
#[derive(Clone)]
struct WallKept {
    picture: Option<String>,
    fit: gui::wallpaper::Fit,
}

fn kept_wallpaper() -> Result<WallKept, &'static str> {
    use gui::wallpaper::{read, Choice, Fit, FIT_SETTING, SETTING};
    let picture = match kept_value(SETTING)?.as_deref().map(read) {
        Some(Some(Choice::Picture(path))) => Some(path),
        _ => None,
    };
    let fit = kept_value(FIT_SETTING)?.as_deref().and_then(Fit::read).unwrap_or_default();
    Ok(WallKept { picture, fit })
}

/// The Wallpaper page's first line.
fn wallpaper_text(now: &Result<WallKept, &'static str>) -> String {
    match now {
        Ok(kept) => trf!("Wallpaper: {picture}, {fit}", picture = intl::tr_quiet(&gui::wallpaper::shown(kept.picture.as_deref())), fit = tr(kept.fit.word())),
        Err(why) => trf!("Wallpaper: not known ({why})", why = why),
    }
}

/// The Wallpaper page (desktop-basics-1): what is kept, a row of
/// pictures (drawn, the samples), a row of fits, how to keep any other
/// picture, "Back", and its status line (the last widget).
fn wallpaper(bounds: gfx::Rect, now: &Result<WallKept, &'static str>) -> (Form, Vec<Part>) {
    let parts = column(inset(bounds, 16), &[Size::Fixed(24), Size::Fixed(33), Size::Fixed(33), Size::Fixed(24), Size::Fill(1), Size::Fixed(28), Size::Fixed(24)], 12);
    let mut widgets = Vec::new();
    let mut what = Vec::new();
    widgets.push(Widget::Label { rect: parts[0], text: wallpaper_text(now) });
    what.push(Part::Text);
    // 84: "Picture", 7 characters of 12 pixels.
    let mut sizes = Vec::from([Size::Fixed(84)]);
    sizes.extend([Size::Fill(1); 1 + gui::wallpaper::SAMPLES.len()]);
    let places = row(parts[1], &sizes, 8);
    widgets.push(Widget::Label { rect: places[0], text: String::from(intl::tr!("Picture")) });
    what.push(Part::Text);
    widgets.push(Widget::Button(Button::new(places[1], intl::tr!("Drawn").as_bytes())));
    what.push(Part::Picture(None));
    for (n, (word, _)) in gui::wallpaper::SAMPLES.iter().enumerate() {
        widgets.push(Widget::Button(Button::new(places[2 + n], tr(word).as_bytes())));
        what.push(Part::Picture(Some(n)));
    }
    let mut sizes = Vec::from([Size::Fixed(84)]);
    sizes.extend([Size::Fill(1); gui::wallpaper::Fit::ALL.len()]);
    let places = row(parts[2], &sizes, 8);
    widgets.push(Widget::Label { rect: places[0], text: String::from(intl::tr!("Fit")) });
    what.push(Part::Text);
    for (n, fit) in gui::wallpaper::Fit::ALL.iter().enumerate() {
        widgets.push(Widget::Button(Button::new(places[1 + n], tr(fit.label()).as_bytes())));
        what.push(Part::Fit(*fit));
    }
    widgets.push(Widget::Label { rect: parts[3], text: String::from(intl::tr!("Any picture: wallpaper PATH")) });
    what.push(Part::Text);
    let back = row(parts[5], &[Size::Fill(1), Size::Fixed(100)], 8);
    widgets.push(Widget::Button(Button::new(back[1], intl::tr!("Back").as_bytes())));
    what.push(Part::Back);
    widgets.push(Widget::Label { rect: parts[6], text: String::from(intl::tr!("Shown at once, kept for the next start")) });
    what.push(Part::Text);
    (Form::new(widgets), what)
}

/// The Appearance page's first line (look-1): the accent kept.
fn appearance_text(kept: &Result<Option<String>, &'static str>) -> String {
    match kept {
        Ok(Some(text)) => match gui::accent::read(text) {
            Ok(rgb) => alloc::format!("Accent: {}", gui::accent::name(rgb).map_or_else(|| String::from(core::str::from_utf8(&gui::accent::value(rgb)).unwrap_or("?")), String::from)),
            Err(_) => String::from("Accent: amber (the kept value is not a colour)"),
        },
        Ok(None) => String::from("Accent: amber"),
        Err(why) => alloc::format!("Accent: not known ({why})"),
    }
}

/// The Appearance page (look-1, docs/design/look.md): the accent kept,
/// the palette in two rows of four, a custom colour (#rrggbb) and "Use",
/// "Back", and its status line (the last widget).
fn appearance(bounds: gfx::Rect, kept: &Result<Option<String>, &'static str>, transparent: bool) -> (Form, Vec<Part>) {
    let parts = column(inset(bounds, 16), &[Size::Fixed(24), Size::Fixed(33), Size::Fixed(33), Size::Fixed(33), Size::Fixed(24), Size::Fill(1), Size::Fixed(28), Size::Fixed(24)], 12);
    let mut widgets = Vec::new();
    let mut what = Vec::new();
    widgets.push(Widget::Label { rect: parts[0], text: appearance_text(kept) });
    what.push(Part::Text);
    for (line, names) in gui::accent::PALETTE.chunks(4).enumerate() {
        let places = row(parts[1 + line], &[Size::Fill(1); 4], 8);
        for (n, (name, _)) in names.iter().enumerate() {
            widgets.push(Widget::Button(Button::new(places[n], name.as_bytes())));
            what.push(Part::Accent(4 * line + n));
        }
    }
    // 84: "Custom", 6 characters of 12 pixels and a little.
    let places = row(parts[3], &[Size::Fixed(84), Size::Fill(1), Size::Fixed(80)], 8);
    widgets.push(Widget::Label { rect: places[0], text: String::from("Custom") });
    what.push(Part::Text);
    widgets.push(Widget::Field(TextField::new(places[1], 8)));
    what.push(Part::Custom);
    widgets.push(Widget::Button(Button::new(places[2], b"Use")));
    what.push(Part::Custom);
    widgets.push(Widget::Label { rect: parts[4], text: String::from("Custom: # and six hex digits, as #3a7bd5") });
    what.push(Part::Text);
    // Transparency (look-1): the button says what it is now; a click
    // turns it the other way.
    let back = row(parts[6], &[Size::Fixed(220), Size::Fill(1), Size::Fixed(100)], 8);
    widgets.push(Widget::Button(Button::new(back[0], if transparent { b"Transparency: on" } else { b"Transparency: off" })));
    what.push(Part::Transparency(!transparent));
    widgets.push(Widget::Button(Button::new(back[2], b"Back")));
    what.push(Part::Back);
    widgets.push(Widget::Label { rect: parts[7], text: String::from("Title bars, the start button, focus and selections") });
    what.push(Part::Text);
    (Form::new(widgets), what)
}

/// Transparency as kept (look-1): on unless settingsd says off -
/// the display's default, and what it does with a value it refuses.
fn kept_transparency() -> bool {
    !matches!(kept_value(gui::blur::SETTING), Ok(Some(text)) if gui::blur::read(&text) == Ok(false))
}

/// The custom colour typed on the Appearance page, kept in settingsd if
/// it is one (`gui::accent::read`, as the display reads it): the
/// display, which watches `desktop.accent`, takes it from there. What to
/// show and say.
fn use_custom(form: &Form, what: &[Part]) -> String {
    let typed = what.iter().position(|p| matches!(p, Part::Custom)).and_then(|at| match form.widgets.get(at) {
        Some(Widget::Field(field)) => Some(field.text()),
        _ => None,
    });
    let typed = typed.unwrap_or_default();
    match gui::accent::read(&typed) {
        Ok(rgb) => {
            let value = gui::accent::value(rgb);
            let value = core::str::from_utf8(&value).unwrap_or("?");
            if keep_setting(&alloc::format!("{}={value}", gui::accent::SETTING)) {
                alloc::format!("Accent: {value}")
            } else {
                String::from("Accent: not kept (no settings service)")
            }
        }
        Err(_) => alloc::format!("Not a colour: {typed:?} - # and six hex digits"),
    }
}

/// What the custom colour's "Use" said, on the status line - and on the
/// page's first line when it is the new accent.
fn show_accent(form: &mut Form, said: &str) {
    if said.starts_with("Accent: #") {
        if let Some(Widget::Label { text, .. }) = form.widgets.first_mut() {
            *text = String::from(said);
        }
    }
    if let Some(Widget::Label { text, .. }) = form.widgets.last_mut() {
        *text = String::from(said);
    }
}

/// The Voice page's first line.
fn voice_text(now: &Result<speech::Voice, &'static str>) -> String {
    match now {
        Ok(_) => String::from(intl::tr!("The screen reader's voice:")),
        Err(why) => trf!("The voice kept: not known ({why})", why = why),
    }
}

/// `name=value` written to settingsd (m8-small-1), its answer not
/// waited for: settingsd's log says it was kept, the speaker hears of
/// it on its watch. False if there is no settings service or it did
/// not take the write.
fn keep_setting(text: &str) -> bool {
    let Some(settings) = taaj::services().and_then(|services| services.lookup("settings").ok()) else { return false };
    let sent = taaj::settings::set_on(settings, text);
    let _ = taaj::close(settings);
    sent
}

/// What settingsd keeps for `name`: Some(text), None if it keeps
/// nothing for it, Err why it did not say (waited for ACCESS_PATIENCE).
fn kept_value(name: &str) -> Result<Option<String>, &'static str> {
    let settings = taaj::services().and_then(|services| services.lookup("settings").ok()).ok_or("no settings service")?;
    let (answer, theirs) = taaj::channel_create().map_err(|_| {
        let _ = taaj::close(settings);
        "no channel"
    })?;
    let mut request = alloc::vec![abi::settings::GET];
    request.extend_from_slice(name.as_bytes());
    let sent = taaj::send(settings, &request, &[theirs]);
    let _ = taaj::close(settings);
    if sent.is_err() {
        let _ = taaj::close(theirs);
        let _ = taaj::close(answer);
        return Err("settingsd did not take the request");
    }
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + ACCESS_PATIENCE);
    let _ = taaj::close(answer);
    match got {
        Ok((n, _)) if n >= 1 && reply[0] == abi::settings::OK => core::str::from_utf8(&reply[1..n]).map(|text| Some(String::from(text))).map_err(|_| "not text"),
        Ok((n, _)) if n >= 1 && reply[0] == abi::settings::NO_SUCH => Ok(None),
        _ => Err("no answer from settingsd"),
    }
}

/// "Volume: 70%" (", muted"), or why there is none.
fn volume_text(now: Result<(u8, bool), &'static str>) -> String {
    match now {
        Ok((level, false)) => trf!("Volume: {level}%", level = level),
        Ok((level, true)) => trf!("Volume: {level}%, muted", level = level),
        Err(why) => trf!("No volume to set: {why}", why = why),
    }
}

/// The audio service, and the whole sound's volume.
fn card() -> Result<(Audio, (u8, bool)), &'static str> {
    let card = Audio::find().map_err(|why| why.describe())?;
    let (all, _) = card.volume().map_err(|why| why.describe())?;
    Ok((card, all))
}

/// The lines of the About page.
fn about_lines() -> Vec<String> {
    let build = taaj::build!();
    let mut lines = Vec::from([
        trf!("TheTaaJ {release}, built {date}", release = taaj::machine::RELEASE, date = build.date),
        alloc::format!("TheTaaJ {}, TheKernel {}", build.commit, build.kernel_commit),
    ]);
    let Some(system) = taaj::services().and_then(|services| services.lookup("system").ok()) else {
        lines.push(String::from(intl::tr!("(not given the system's handle: no more to say)")));
        return lines;
    };
    match taaj::machine::Machine::read(system) {
        Ok(machine) => {
            lines.push(trf!("Machine: {product}", product = machine.product()));
            lines.push(trf!("Firmware: {firmware}", firmware = machine.firmware()));
            lines.push(trf!("CPU: {cpu}", cpu = machine.cpu()));
            // The machine's own words (taaj::machine): not translated yet.
            lines.push(machine.cores());
            lines.push(trf!("Booted by {loader} ({arch})", loader = machine.loader(), arch = machine.get("arch")));
        }
        Err(error) => lines.push(trf!("The kernel did not say: {error}", error = alloc::format!("{error:?}"))),
    }
    if let Ok(info) = taaj::system_info(system) {
        const MIB: u64 = 1024 * 1024;
        let page = taaj::page_size();
        lines.push(trf!("Memory: {total} MiB, {free} MiB free", total = info.frames_total * page / MIB, free = info.frames_free * page / MIB));
        lines.push(trf!("Up {duration}", duration = taaj::machine::duration(info.ticks / info.ticks_per_second.max(1))));
    }
    lines
}

/// Kept writes to settingsd (settings-sound-2): the one out and what is
/// held behind it, and the channel its answer comes on - one for the
/// volume, one for the font (ui-font-setting-1), each with how it is
/// sent (`send`), how its answer is read (`answered`) and how the held
/// one is kept, waited for, at the window's end (`keep_now`).
struct Keeping<T: Copy + PartialEq> {
    writes: LatestWrite<T>,
    answer: Option<Handle>,
    send: fn(T) -> Option<Handle>,
    answered: fn(Handle) -> Option<bool>,
    keep_now: fn(T) -> bool,
}

/// The volume's: `audio.volume`.
fn volume_keeping() -> Keeping<(u8, bool)> {
    Keeping { writes: LatestWrite::new(KEEP_PATIENCE), answer: None, send: |(level, muted)| send_keep_volume(level, muted), answered: kept_answer, keep_now: |(level, muted)| keep_volume(level, muted) }
}

/// The font's: `desktop.chrome-font`.
fn face_keeping() -> Keeping<Face> {
    Keeping { writes: LatestWrite::new(KEEP_PATIENCE), answer: None, send: |face| taaj::settings::send_set(&face.setting()), answered: taaj::settings::answered, keep_now: keep_face_now }
}

/// `face` kept at the window's end, waited for as `keep_volume` waits
/// (KEEP_PATIENCE at most): whether settingsd said it was kept.
fn keep_face_now(face: Face) -> bool {
    let Some(answer) = taaj::settings::send_set(&face.setting()) else { return false };
    let _ = taaj::object_wait_until(&[answer], taaj::ticks() + KEEP_PATIENCE);
    let kept = taaj::settings::answered(answer) == Some(true);
    let _ = taaj::close(answer);
    kept
}

/// How a write of the kept volume ended.
#[derive(Clone, Copy)]
enum Kept {
    Yes,
    Refused,
    NoAnswer,
    NotSent,
}

impl<T: Copy + PartialEq> Keeping<T> {
    /// The last value settingsd said it kept, if any since the window
    /// opened.
    fn kept(&self) -> Option<T> {
        self.writes.kept()
    }

    /// `value` kept: sent now, or held behind the write out. A write
    /// that could not be sent ends at once: Some(value, NotSent).
    fn want(&mut self, value: T) -> Option<(T, Kept)> {
        let now = taaj::ticks();
        let value = self.writes.want(value, now)?;
        self.send(value, now)
    }

    /// Sends `value`, the write out. One that cannot be sent ends at
    /// once; nothing is held behind it (a value is held only while a
    /// write is out), so nothing else is tried.
    fn send(&mut self, value: T, now: u64) -> Option<(T, Kept)> {
        if let Some(answer) = (self.send)(value) {
            self.answer = Some(answer);
            return None;
        }
        let _ = self.writes.ended(false, now);
        Some((value, Kept::NotSent))
    }

    /// The write out, if its answer has come or its time is up: ended,
    /// and the held value sent. Some only when the last value's write
    /// ended - an older one's end is not shown, as a newer one is out.
    fn settle(&mut self) -> Option<(T, Kept)> {
        let (answer, value) = (self.answer?, self.writes.out()?);
        let now = taaj::ticks();
        let how = match (self.answered)(answer) {
            Some(true) => Kept::Yes,
            Some(false) => Kept::Refused,
            None if self.writes.expired(now) => Kept::NoAnswer,
            None => return None,
        };
        let _ = taaj::close(answer);
        self.answer = None;
        match self.writes.ended(matches!(how, Kept::Yes), now) {
            Some(next) => self.send(next, now),
            None => Some((value, how)),
        }
    }

    /// At the window's end: the held value, if any, not lost - the
    /// write out waited for (until its due tick), then the held one
    /// sent and waited for, as `volume` does. The window is already
    /// closed, so nobody sees the wait. Whether a held one was kept.
    fn finish(mut self) -> Option<(T, bool)> {
        let answer = self.answer.take()?;
        if self.writes.held().is_some() {
            let _ = taaj::object_wait_until(&[answer], self.writes.due().unwrap_or(0));
        }
        let kept = (self.answered)(answer) == Some(true);
        let _ = taaj::close(answer);
        let held = self.writes.ended(kept, taaj::ticks())?;
        Some((held, (self.keep_now)(held)))
    }
}

/// Both kept writes ended at the window's end, each held value logged.
fn finish_keeping(volume: Keeping<(u8, bool)>, face: Keeping<Face>) {
    if let Some(((level, muted), kept)) = volume.finish() {
        log!("at the end: volume {level}{} {}", if muted { " muted" } else { "" }, if kept { "kept" } else { "not kept" });
    }
    if let Some((face, kept)) = face.finish() {
        log!("at the end: font {} {}", face.value(), if kept { "kept" } else { "not kept" });
    }
}

/// What the status line says of a write of the kept volume that ended:
/// nothing more when it was kept.
fn kept_text(value: (u8, bool), how: Kept) -> Option<String> {
    let why = match how {
        Kept::Yes => return None,
        Kept::Refused => intl::tr!("settingsd refused it"),
        Kept::NoAnswer => intl::tr!("no answer from settingsd in 5 s"),
        Kept::NotSent => intl::tr!("no settings service"),
    };
    Some(trf!("{volume} (not kept for the next start: {why})", volume = volume_text(Ok(value)), why = why))
}

/// The window's next event, or None when the kept volume's answer has
/// come or its time is up: then `Keeping::settle` looks. The toolkit
/// waits on the window and the answer together (`App::next_or`,
/// app-wait-1): a window message that makes no event, such as the
/// screen reader turned on, no longer holds the answer back until the
/// next event.
///
/// `page`: what the Network page waits on (settings-net-1) - its
/// answers, and when it next looks.
fn next_or_answer(app: &mut App, keeping: &Keeping<(u8, bool)>, face: &Keeping<Face>, page: (Vec<Handle>, Option<u64>)) -> Option<AppEvent> {
    let out = [(keeping.answer, keeping.writes.due()), (face.answer, face.writes.due())];
    let mut answers: Vec<Handle> = out.iter().filter_map(|&(answer, due)| due.and(answer)).collect();
    answers.extend(page.0);
    let Some(due) = out.iter().filter_map(|&(answer, due)| answer.and(due)).chain(page.1).min() else { return Some(app.next()) };
    match app.next_or(&answers, Some(due)) {
        Next::Event(event) => Some(event),
        Next::Ready(_) | Next::Timeout => None,
        // Not to be: the answer's channel is this program's own. Waiting
        // on the window alone rather than looping on the error; the
        // answer is looked at after the next event, or given up on.
        Next::Failed(_) => Some(app.next()),
    }
}

/// A write of the kept volume ended: logged, and a failure said in the
/// status line - the Sound page's, or the settings' if the user has gone
/// back (About has none) - and to the screen reader.
fn said_kept(app: &mut App, form: &mut Form, value: (u8, bool), how: Kept) {
    let Some(text) = kept_text(value, how) else {
        log!("kept: {}", volume_text(Ok(value)));
        return;
    };
    log!("{text}");
    if let Some(Widget::Label { text: line, .. }) = form.widgets.last_mut() {
        line.clone_from(&text);
        app.draw(form);
    }
    app.say(&text);
}

/// The Font row's label set to `face`'s, if the settings page is shown.
fn show_face(form: &mut Form, what: &[Part], face: &Result<Option<Face>, &'static str>) {
    if let Some(Widget::Label { text, .. }) = what.iter().position(|p| matches!(p, Part::Face(0))).and_then(|at| form.widgets.get_mut(at.wrapping_sub(1))) {
        *text = face_text(face);
    }
}

/// What the status line says of a font write that ended: nothing more
/// when it was kept.
fn face_kept_text(face: Face, how: Kept) -> Option<String> {
    let why = match how {
        Kept::Yes => return None,
        Kept::Refused => intl::tr!("settingsd refused it"),
        Kept::NoAnswer => intl::tr!("no answer from settingsd in 5 s"),
        Kept::NotSent => intl::tr!("no settings service"),
    };
    Some(trf!("Font: {face} (not kept: {why})", face = tr(face.word()), why = why))
}

/// A font write ended: logged, and a failure said in the status line
/// (the settings page's, whichever page is shown) and to the screen
/// reader.
fn said_face_kept(app: &mut App, form: &mut Form, face: Face, how: Kept) {
    let Some(text) = face_kept_text(face, how) else {
        log!("kept: font {}", face.value());
        return;
    };
    log!("{text}");
    if let Some(Widget::Label { text: line, .. }) = form.widgets.last_mut() {
        line.clone_from(&text);
        app.draw(form);
    }
    app.say(&text);
}

fn main() -> i64 {
    // The language (K307): read before anything is shown.
    taaj::intl::start("settings", intl::SYSTEM);
    // The tallest window the screen has room for (`HEIGHTS`).
    let mut opened = Err(taaj::window::WindowError::Invalid);
    for height in HEIGHTS {
        opened = App::open(b"settings", WIDTH, height);
        // Only "too big" tries a smaller one; any other refusal is final.
        let too_big = gui::desktop::Refusal::TooBig.describe().as_bytes();
        if !matches!(&opened, Err(taaj::window::WindowError::Refused(why, n)) if why.get(..*n) == Some(too_big)) {
            break;
        }
    }
    let mut app = match opened {
        Ok(app) => app,
        Err(error) => {
            eprintln!("settings: no window: {:?}", error);
            return 1;
        }
    };
    // The font kept (K272), read as the window opens; then as clicked.
    let mut face_now = kept_face();
    // What settingsd kept as the window opened: the label goes back to
    // it, or to the last write it said it kept since (an intermediate
    // one too: `LatestWrite::kept`), when a write is refused or not
    // answered.
    let face_opened = face_now;
    let (mut form, mut what) = settings(app.bounds(), &face_now);
    // The audio service while the Sound page is shown, and the volume.
    let mut audio: Option<(Audio, (u8, bool))> = None;
    // What is kept for keyboard access, while its page is shown.
    let mut access_now: Result<AccessKept, &'static str> = Err("not read");
    // The voice kept, while its page is shown.
    let mut voice_now: Result<speech::Voice, &'static str> = Err("not read");
    // The wallpaper kept, while its page is shown.
    let mut wall_now: Result<WallKept, &'static str> = Err("not read");
    let mut keeping = volume_keeping();
    let mut face_keeping = face_keeping();
    // The Network page, while one of its views is shown (settings-net-1).
    let mut network: Option<network::Page> = None;
    app.draw(&form);
    log!("window {} open, {}x{}", app.window.id(), WIDTH, app.bounds().height);
    loop {
        if let Some((value, how)) = keeping.settle() {
            said_kept(&mut app, &mut form, value, how);
        }
        if let Some((face, how)) = face_keeping.settle() {
            if !matches!(how, Kept::Yes) {
                face_now = face_keeping.kept().map_or(face_opened, |kept| Ok(Some(kept)));
                show_face(&mut form, &what, &face_now);
            }
            said_face_kept(&mut app, &mut form, face, how);
        }
        // The Network page's answers and looks (settings-net-1).
        if let Some(page) = network.as_mut() {
            if page.turn(&mut app, &mut form, &mut what) {
                app.draw(&form);
            }
        }
        let waits = network.as_ref().map_or((Vec::new(), None), network::Page::waits);
        let Some(event) = next_or_answer(&mut app, &keeping, &face_keeping, waits) else { continue };
        let event = match event {
            // The passphrase's keys are the page's own, never the field's.
            AppEvent::Key(key) if network.as_mut().is_some_and(|page| page.key(key, &mut app, &mut form, &mut what)) => FormEvent::Redraw,
            AppEvent::Key(key) => {
                let shift = app.shift;
                form.key(key, shift)
            }
            AppEvent::Pointer { x, y, buttons } => form.pointer(x, y, buttons),
            AppEvent::Close | AppEvent::Escape => {
                log!("closed");
                if let Some(page) = network.take() {
                    page.close();
                }
                drop(app);
                finish_keeping(keeping, face_keeping);
                return 0;
            }
            AppEvent::Gone => {
                if let Some(page) = network.take() {
                    page.close();
                }
                drop(app);
                finish_keeping(keeping, face_keeping);
                return 2;
            }
            // High contrast (K127) or the light theme (K231) - asked
            // for here or anywhere: drawn again in the new colours.
            AppEvent::Theme => FormEvent::Redraw,
            _ => FormEvent::Nothing,
        };
        match event {
            FormEvent::Clicked(index) => {
                match what[index] {
                    Part::Setting(n, b) => {
                        let (name, buttons) = ROWS[n];
                        let (word, kind, value) = buttons[b];
                        app.window.setting(kind, value);
                        log!("asked: {name} {word}");
                        // Shown and said in the language (K307); logged in English.
                        let said = trf!("{name}: {word}", name = tr(name), word = shown(word, kind));
                        if let Some(Widget::Label { text, .. }) = form.widgets.last_mut() {
                            text.clone_from(&said);
                        }
                        app.say(&said);
                    }
                    Part::Face(b) => {
                        let (word, face) = FACE_BUTTONS[b];
                        // Kept, not waited for: the display watches it
                        // and draws in the new face; a failure comes in
                        // the loop (`said_face_kept`).
                        face_now = Ok(Some(face));
                        let said = match face_keeping.want(face) {
                            Some((face, how)) => {
                                // Not even sent: the label as kept.
                                face_now = face_keeping.kept().map_or(face_opened, |kept| Ok(Some(kept)));
                                face_kept_text(face, how).unwrap_or_else(|| trf!("Font: {face}", face = tr(word)))
                            }
                            None => trf!("Font: {face}", face = tr(word)),
                        };
                        log!("asked: Font {word} ({})", face.setting());
                        show_face(&mut form, &what, &face_now);
                        if let Some(Widget::Label { text, .. }) = form.widgets.last_mut() {
                            text.clone_from(&said);
                        }
                        app.say(&said);
                    }
                    Part::About => {
                        (form, what) = about(app.bounds());
                        log!("about: {} lines", what.len() - 1);
                        app.say(intl::tr!("About this system"));
                    }
                    Part::Back => {
                        audio = None;
                        if let Some(page) = network.take() {
                            page.close();
                        }
                        (form, what) = settings(app.bounds(), &face_now);
                        log!("back to the settings");
                    }
                    Part::Sound => {
                        let found = card();
                        (form, what) = sound(app.bounds(), found.as_ref().map(|(_, now)| *now).map_err(|why| *why));
                        let text = volume_text(found.as_ref().map(|(_, now)| *now).map_err(|why| *why));
                        log!("sound: {text}");
                        app.say(&text);
                        audio = found.ok();
                    }
                    Part::Access => {
                        access_now = kept_access();
                        (form, what) = access(app.bounds(), &access_now);
                        let text = access_text(&access_now);
                        log!("keyboard access: {text}");
                        app.say(&text);
                    }
                    Part::AccessSetting(n, b) => {
                        let (name, buttons) = ACCESS_ROWS[n];
                        let (word, kind, value) = buttons[b];
                        app.window.setting(kind, value);
                        log!("asked: {name} {word}");
                        // The display keeps it: shown as it will be kept
                        // (the delays as the buttons set them).
                        if let Ok(kept) = access_now.as_mut() {
                            let ms = |ticks: u8| (ticks > 0).then(|| (u64::from(ticks) * 1000 / abi::TICKS_PER_SECOND) as u16);
                            match kind {
                                abi::display::STICKY_KEYS => kept.sticky = value == 1,
                                abi::display::SLOW_KEYS => kept.slow_ms = ms(value),
                                abi::display::BOUNCE_KEYS => kept.bounce_ms = ms(value),
                                abi::display::MOUSE_KEYS_SPEED => *kept = kept.with_mouse_speed(value),
                                _ => kept.mouse_keys = value == 1,
                            }
                        }
                        // The row's label: the widget before its first button.
                        if let Some(Widget::Label { text, .. }) = what.iter().position(|p| matches!(p, Part::AccessSetting(row, 0) if *row == n)).and_then(|at| form.widgets.get_mut(at.wrapping_sub(1))) {
                            *text = access_row_text(n, &access_now);
                        }
                        // Shown and said in the language (K307); logged in English.
                        let said = trf!("{name}: {word}", name = tr(name), word = shown(word, kind));
                        if let Some(Widget::Label { text, .. }) = form.widgets.last_mut() {
                            text.clone_from(&said);
                        }
                        app.say(&said);
                    }
                    Part::Voice => {
                        voice_now = kept_voice();
                        (form, what) = voice(app.bounds(), &voice_now);
                        let text = voice_text(&voice_now);
                        log!("voice: {text}");
                        app.say(&text);
                    }
                    Part::VoiceSetting(n, b) => {
                        let (name, setting, buttons) = VOICE_ROWS[n];
                        let (word, value) = buttons[b];
                        let kept = keep_setting(&alloc::format!("{setting}={value}"));
                        log!("asked: {name} {word} ({setting}={value}){}", if kept { "" } else { " - not taken by settingsd" });
                        if kept {
                            if let Ok(voice) = voice_now.as_mut() {
                                let _ = voice.take(setting, &alloc::format!("{value}"));
                            }
                        }
                        if let Some(Widget::Label { text, .. }) = what.iter().position(|p| matches!(p, Part::VoiceSetting(row, 0) if *row == n)).and_then(|at| form.widgets.get_mut(at.wrapping_sub(1))) {
                            *text = voice_row_text(n, &voice_now);
                        }
                        let said = if kept { trf!("{name}: {word}", name = tr(name), word = tr(word)) } else { trf!("{name}: not kept (no settings service)", name = tr(name)) };
                        if let Some(Widget::Label { text, .. }) = form.widgets.last_mut() {
                            text.clone_from(&said);
                        }
                        app.say(&said);
                    }
                    Part::Volume(change) => {
                        if let Some((card, now)) = audio.as_mut() {
                            let wanted = change.applied(*now);
                            let said = match card.set_volume(true, wanted.0, wanted.1) {
                                Ok(()) => {
                                    *now = wanted;
                                    // Kept for the next start, not waited
                                    // for (settings-sound-2): the answer
                                    // comes in the loop, and only a
                                    // failure is shown. The change is
                                    // heard either way.
                                    match keeping.want(wanted) {
                                        Some((value, how)) => kept_text(value, how).unwrap_or_else(|| volume_text(Ok(wanted))),
                                        None => volume_text(Ok(wanted)),
                                    }
                                }
                                Err(why) => trf!("Not changed: {why}", why = why.describe()),
                            };
                            log!("{said}");
                            if let Some(Widget::Label { text, .. }) = form.widgets.first_mut() {
                                *text = volume_text(Ok(*now));
                            }
                            if let Some(Widget::Label { text, .. }) = form.widgets.last_mut() {
                                text.clone_from(&said);
                            }
                            app.say(&said);
                        }
                    }
                    Part::Wallpaper => {
                        wall_now = kept_wallpaper();
                        (form, what) = wallpaper(app.bounds(), &wall_now);
                        let text = wallpaper_text(&wall_now);
                        log!("wallpaper: {text}");
                        app.say(&text);
                    }
                    Part::Appearance => {
                        let kept = kept_value(gui::accent::SETTING);
                        (form, what) = appearance(app.bounds(), &kept, kept_transparency());
                        let text = appearance_text(&kept);
                        log!("appearance: {text}");
                        app.say(&text);
                    }
                    // A palette colour: asked of the display, which keeps
                    // it (as the theme's buttons are).
                    Part::Accent(n) => {
                        let (name, _) = gui::accent::PALETTE[n];
                        app.window.setting(abi::display::ACCENT, n as u8);
                        log!("asked: accent {name}");
                        let said = alloc::format!("Accent: {name}");
                        if let Some(Widget::Label { text, .. }) = form.widgets.first_mut() {
                            text.clone_from(&said);
                        }
                        if let Some(Widget::Label { text, .. }) = form.widgets.last_mut() {
                            text.clone_from(&said);
                        }
                        app.say(&said);
                    }
                    Part::Custom => {
                        let said = use_custom(&form, &what);
                        log!("{said}");
                        show_accent(&mut form, &said);
                        app.say(&said);
                    }
                    // Asked of the display, which keeps it; the page
                    // drawn again with the button the other way.
                    Part::Transparency(on) => {
                        app.window.setting(abi::display::TRANSPARENCY, u8::from(on));
                        let word = if on { "on" } else { "off" };
                        log!("asked: transparency {word}");
                        let kept = kept_value(gui::accent::SETTING);
                        (form, what) = appearance(app.bounds(), &kept, on);
                        let said = alloc::format!("Transparency: {word}");
                        if let Some(Widget::Label { text, .. }) = form.widgets.last_mut() {
                            text.clone_from(&said);
                        }
                        app.say(&said);
                    }
                    Part::Picture(_) | Part::Fit(_) => {
                        use gui::wallpaper::{DRAWN, FIT_SETTING, SAMPLES, SETTING};
                        let (setting, value, word) = match what[index] {
                            Part::Picture(Some(n)) => (SETTING, SAMPLES[n].1, SAMPLES[n].0),
                            Part::Picture(None) => (SETTING, DRAWN, intl::tr_noop!("drawn")),
                            Part::Fit(fit) => (FIT_SETTING, fit.word(), fit.word()),
                            _ => unreachable!(),
                        };
                        let kept = keep_setting(&alloc::format!("{setting}={value}"));
                        log!("asked: wallpaper {word} ({setting}={value}){}", if kept { "" } else { " - not taken by settingsd" });
                        if let (true, Ok(now)) = (kept, wall_now.as_mut()) {
                            match what[index] {
                                Part::Fit(fit) => now.fit = fit,
                                Part::Picture(None) => now.picture = None,
                                _ => now.picture = Some(String::from(value)),
                            }
                        }
                        if let Some(Widget::Label { text, .. }) = form.widgets.first_mut() {
                            *text = wallpaper_text(&wall_now);
                        }
                        let said = if kept { trf!("Wallpaper: {word}", word = tr(word)) } else { String::from(intl::tr!("Wallpaper: not kept (no settings service)")) };
                        if let Some(Widget::Label { text, .. }) = form.widgets.last_mut() {
                            text.clone_from(&said);
                        }
                        app.say(&said);
                    }
                    Part::Network => {
                        let page = network.insert(network::Page::open());
                        (form, what) = page.form(app.bounds());
                        app.say(&page.opening());
                    }
                    Part::Net(click) => {
                        if let Some(page) = network.as_mut() {
                            page.click(click, &mut app, &mut form, &mut what);
                        }
                    }
                    Part::Text => {}
                }
                app.draw(&form);
            }
            // The Network page's lists and fields (settings-net-1).
            FormEvent::Selected(index, at) | FormEvent::Activated(index, at) if matches!(what.get(index), Some(Part::Net(_))) => {
                let activated = matches!(event, FormEvent::Activated(..));
                if let (Some(page), Some(Part::Net(click))) = (network.as_mut(), what.get(index).copied()) {
                    page.selected(click, at, activated, &mut app, &mut form, &mut what);
                }
                app.draw(&form);
            }
            FormEvent::Submitted(index) if matches!(what.get(index), Some(Part::Net(_))) => {
                if let (Some(page), Some(Part::Net(click))) = (network.as_mut(), what.get(index).copied()) {
                    page.click(click, &mut app, &mut form, &mut what);
                }
                app.draw(&form);
            }
            // Enter in the custom colour's field (look-1): as "Use".
            FormEvent::Submitted(index) if matches!(what.get(index), Some(Part::Custom)) => {
                let said = use_custom(&form, &what);
                log!("{said}");
                show_accent(&mut form, &said);
                app.say(&said);
                app.draw(&form);
            }
            FormEvent::Nothing => {}
            _ => app.draw(&form),
        }
        app.read(&form);
    }
}
