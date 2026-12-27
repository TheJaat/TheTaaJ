//! A small toolkit: the colours, the window frame the server draws, and
//! the things a program puts in its window - text and buttons.
//!
//! Everything draws on a `gfx::Surface` and reads a pointer's position
//! as plain numbers, so it runs on the host like the rest of the crate.
//! A widget keeps only what it needs to answer "what did that click
//! mean?"; the program owns the text it shows and asks for a redraw.

//!
//! **Its version (K275):** `VERSION`. What an application may rely on -
//! `gui::widgets`, this module but the window server's own drawing and
//! the theme's colours, `gui::text::Key`, `taaj::app` - is locked in
//! `gui/toolkit.lock`; `gui/tests/toolkit_api.rs` fails when it changes
//! without the version (docs/app-guide.md, "What is stable").

use gfx::{Format, Rect, Surface};

/// The toolkit's version (K275): (major, minor). The minor goes up when
/// something is added to the stable interface, the major when anything
/// in it is taken away or changed - an application built for one major
/// version builds against any later minor one of it.
pub const VERSION: (u16, u16) = (3, 1);

use crate::desktop::{Window, BORDER, LEFT, TITLE_HEIGHT};

/// The font's size at scale 1: 5 x 8, and a column of space after each
/// character.
pub const GLYPH_WIDTH: u32 = 5;
const GLYPH_HEIGHT: u32 = 8;
/// Text in windows is drawn at twice the font's size.
pub const TEXT_SCALE: u32 = 2;

/// How wide `text` is when drawn at TEXT_SCALE.
pub fn text_width(text: &[u8]) -> u32 {
    text.len() as u32 * (GLYPH_WIDTH + 1) * TEXT_SCALE
}

/// How tall a line of text is.
pub fn text_height() -> u32 {
    GLYPH_HEIGHT * TEXT_SCALE
}

/// The colours, as pixels of the screen's format.
///
/// None of them is pure white (the pointer's inside) or the terminal's
/// pale grey-blue text (0xE0E8F0): the boot tests find the arrow and
/// count the terminal's text by those colours, so nothing else may
/// look like them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Theme {
    pub border: u32,
    pub title_focused: u32,
    pub title_unfocused: u32,
    pub title_text: u32,
    pub close: u32,
    pub close_mark: u32,
    /// A program's window, behind what it draws.
    pub panel: u32,
    pub text: u32,
    pub button: u32,
    pub button_pressed: u32,
    pub button_edge: u32,
    pub button_text: u32,
}

impl Theme {
    pub fn new(format: Format) -> Theme {
        let p = |r, g, b| format.pixel(r, g, b);
        Theme {
            border: p(0x08, 0x0C, 0x18),
            // The amber of the band at the top of the screen: the window
            // with the keys looks like it belongs to the system's name.
            title_focused: p(0xE8, 0xA8, 0x38),
            // Was 0x708098: the title on it 4.38:1, under WCAG's 4.5:1
            // (desktop-4's readability test found it) - a shade lighter.
            title_unfocused: p(0x78, 0x88, 0xA0),
            title_text: p(0x10, 0x18, 0x30),
            close: p(0xC0, 0x40, 0x30),
            close_mark: p(0xF4, 0xEC, 0xE0),
            panel: p(0x28, 0x30, 0x44),
            text: p(0xF0, 0xD8, 0xA0),
            button: p(0x40, 0x58, 0x80),
            // Was 0x5878A8: the button's text on it 3.94:1, under WCAG's
            // 4.5:1 (k275-theme-1's role test found it) - a shade darker,
            // still lighter than the button.
            button_pressed: p(0x4C, 0x6C, 0x9C),
            button_edge: p(0x90, 0xA8, 0xC8),
            button_text: p(0xF4, 0xF0, 0xE0),
        }
    }

    /// The light theme (K231, desktop-4): dark text on pale panels, the
    /// amber title bar kept - the window with the keys still looks like
    /// it belongs to the band. Every text at least 4.5:1 against what it
    /// is drawn on (WCAG's AA; host-tested).
    pub fn light(format: Format) -> Theme {
        let p = |r, g, b| format.pixel(r, g, b);
        Theme {
            border: p(0x78, 0x84, 0x98),
            title_focused: p(0xE8, 0xA8, 0x38),
            title_unfocused: p(0xC8, 0xD0, 0xDC),
            title_text: p(0x10, 0x18, 0x30),
            close: p(0xC0, 0x40, 0x30),
            close_mark: p(0xFF, 0xFF, 0xFF),
            panel: p(0xF2, 0xF0, 0xEA),
            text: p(0x20, 0x24, 0x30),
            button: p(0xDC, 0xE4, 0xF0),
            button_pressed: p(0xB8, 0xC8, 0xE0),
            button_edge: p(0x70, 0x80, 0x98),
            button_text: p(0x10, 0x18, 0x30),
        }
    }

    /// The theme `looks` asks for.
    pub fn of(format: Format, looks: Looks) -> Theme {
        Theme::chosen(format, looks.contrast, looks.light)
    }

    /// The theme for the user's choices (K231): high contrast wins over
    /// light or dark, as it is for those who need it.
    pub fn chosen(format: Format, contrast: bool, light: bool) -> Theme {
        match (contrast, light) {
            (true, _) => Theme::high_contrast(format),
            (false, true) => Theme::light(format),
            (false, false) => Theme::new(format),
        }
    }

    /// High contrast (K127): black, white and yellow - every text at
    /// the most contrast a screen has, the window with the keys in
    /// yellow, as the band.
    pub fn high_contrast(format: Format) -> Theme {
        let p = |r, g, b| format.pixel(r, g, b);
        let (black, white, yellow) = (p(0, 0, 0), p(0xFF, 0xFF, 0xFF), p(0xFF, 0xFF, 0x00));
        Theme {
            border: white,
            title_focused: yellow,
            title_unfocused: white,
            title_text: black,
            close: p(0xFF, 0x30, 0x30),
            close_mark: white,
            panel: black,
            text: white,
            button: black,
            button_pressed: p(0x40, 0x40, 0x40),
            button_edge: white,
            button_text: white,
        }
    }

    /// A role's colour (toolkit 3.1, k275-theme-1), as a pixel of the
    /// theme's format: the stable way to ask the theme. The fields are
    /// the window server's own and may change; a role stays, and means
    /// what its documentation says, in every theme.
    pub fn role(&self, role: Role) -> u32 {
        match role {
            Role::Window => self.panel,
            Role::Text => self.text,
            Role::Accent => self.title_focused,
            Role::Button => self.button,
            Role::ButtonPressed => self.button_pressed,
            Role::ButtonText => self.button_text,
            Role::Edge => self.button_edge,
            Role::Focus => self.title_focused,
            Role::Selection => self.title_focused,
            Role::SelectionText => self.title_text,
            Role::SelectionUnfocused => self.title_unfocused,
            Role::TextSelection => self.button,
            Role::Border => self.border,
            Role::Alert => self.close,
        }
    }

    /// A size, in pixels at the window's own scale (toolkit 3.1). The
    /// same in every theme today; asked of the theme so that a theme with
    /// larger text can change it without changing the interface.
    pub fn metric(&self, metric: Metric) -> u32 {
        match metric {
            Metric::TextHeight => text_height(),
            Metric::CellWidth => crate::widgets::CELL_WIDTH,
            // libtaajui's text view's ROW_HEIGHT and widgets::List's
            // row_height: their tests hold them to these.
            Metric::LineHeight => text_height() + 2,
            Metric::ListRow => text_height() + 8,
            Metric::ScrollBar => crate::widgets::SCROLL_BAR,
        }
    }
}

/// What a colour of the theme is for (toolkit 3.1, k275-theme-1): the
/// stable interface to the theme. Ask `Theme::role`.
///
/// - Each variant's number is fixed for ever - libtaajui's
///   `TAAJ_UI_COLOR_*` are the same numbers - and never reused.
/// - New roles are added at the end (a minor version): the enum is
///   `#[non_exhaustive]`, so a program's `match` on it already has a
///   `_` arm.
/// - What colour a role is changes with the theme (dark, light, high
///   contrast) and may change between versions; what it is for does
///   not. In every theme these are at least 4.5:1 (WCAG AA, host
///   tested): `Text` on `Window` and on `TextSelection`, `ButtonText`
///   on `Button` and `ButtonPressed`, `SelectionText` on `Selection`
///   and `SelectionUnfocused`.
#[non_exhaustive]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// A window's background, behind what a program draws.
    Window = 0,
    /// Text on `Window`.
    Text = 1,
    /// The system's colour: a cursor, a mark, a highlight.
    Accent = 2,
    /// A button's face.
    Button = 3,
    /// A button's face while it is pressed.
    ButtonPressed = 4,
    /// Text on `Button` and `ButtonPressed`.
    ButtonText = 5,
    /// The edge of a field, a button, a check box without the focus.
    Edge = 6,
    /// The edge of what has the keyboard's focus.
    Focus = 7,
    /// A selected row of a list that has the focus.
    Selection = 8,
    /// Text on `Selection` and `SelectionUnfocused`.
    SelectionText = 9,
    /// A selected row of a list without the focus.
    SelectionUnfocused = 10,
    /// Behind selected text in a field or an editor; the text on it
    /// stays `Text`.
    TextSelection = 11,
    /// A line between parts; a scroll bar's track.
    Border = 12,
    /// Something wrong or dangerous: a close box, a mark asking for
    /// attention.
    Alert = 13,
}

impl Role {
    /// Every role, in number order.
    pub(crate) const ALL: [Role; 14] = [
        Role::Window,
        Role::Text,
        Role::Accent,
        Role::Button,
        Role::ButtonPressed,
        Role::ButtonText,
        Role::Edge,
        Role::Focus,
        Role::Selection,
        Role::SelectionText,
        Role::SelectionUnfocused,
        Role::TextSelection,
        Role::Border,
        Role::Alert,
    ];

    /// The role numbered `code`, or None for one this toolkit does not
    /// know (a later version's).
    pub fn from_code(code: u32) -> Option<Role> {
        Role::ALL.get(usize::try_from(code).ok()?).copied()
    }

    /// Its number (TAAJ_UI_COLOR_*).
    pub fn code(self) -> u32 {
        self as u32
    }
}

/// A size the theme says (toolkit 3.1, k275-theme-1): `Theme::metric`.
/// Numbered and added to as `Role` is (libtaajui's `TAAJ_UI_METRIC_*`).
#[non_exhaustive]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Metric {
    /// A line of text's height.
    TextHeight = 0,
    /// One character's advance: text is this wide a character.
    CellWidth = 1,
    /// A line of a multi-line editor (the text view), from one line's
    /// top to the next's.
    LineHeight = 2,
    /// A row of a list.
    ListRow = 3,
    /// A scroll bar's width.
    ScrollBar = 4,
}

impl Metric {
    /// Every metric, in number order.
    pub(crate) const ALL: [Metric; 5] = [Metric::TextHeight, Metric::CellWidth, Metric::LineHeight, Metric::ListRow, Metric::ScrollBar];

    /// The metric numbered `code`, or None for a later version's.
    pub fn from_code(code: u32) -> Option<Metric> {
        Metric::ALL.get(usize::try_from(code).ok()?).copied()
    }

    /// Its number (TAAJ_UI_METRIC_*).
    pub fn code(self) -> u32 {
        self as u32
    }
}

/// The user's choices of look (K127, K231), as a program was last told
/// (`Event::Contrast`, `Event::Light`): both kept, so that turning high
/// contrast off goes back to light or dark, whichever was chosen.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Looks {
    pub contrast: bool,
    pub light: bool,
}

/// Draws a window's frame - border, title bar, title, close box - with
/// the screen's (0, 0) at (`dx`, `dy`) of `surface`. Not its content:
/// that is the program's.
pub fn draw_frame(surface: &mut Surface, window: &Window, focused: bool, theme: &Theme, dx: i32, dy: i32) {
    let frame = window.frame().offset(dx, dy);
    let b = BORDER;
    // The border: four strips, not a filled rectangle - what is inside
    // is drawn by others, and filling it first would only flicker.
    surface.fill(Rect::new(frame.x, frame.y, frame.width, b), theme.border);
    surface.fill(Rect::new(frame.x, frame.y + (frame.height - b) as i32, frame.width, b), theme.border);
    surface.fill(Rect::new(frame.x, frame.y, b, frame.height), theme.border);
    surface.fill(Rect::new(frame.x + (frame.width - b) as i32, frame.y, b, frame.height), theme.border);
    let bar = window.title_bar().offset(dx, dy);
    surface.fill(bar, if focused { theme.title_focused } else { theme.title_unfocused });
    // The title, from the left, cut before the boxes.
    let room = match window.minimise_box().or(window.close_box()) {
        Some(first) => (first.x - window.title_bar().x) as u32,
        None => bar.width,
    };
    let fits = (room.saturating_sub(8) / ((GLYPH_WIDTH + 1) * TEXT_SCALE)) as usize;
    let title = &window.title()[..window.title().len().min(fits)];
    let text_y = bar.y + ((TITLE_HEIGHT - text_height()) / 2) as i32;
    surface.text(bar.x + 6, text_y, title, TEXT_SCALE, theme.title_text);
    // The maximise box (K119): a square's outline - two-pixel top, as a
    // window's title bar - or, maximised, two overlapping.
    if let Some(maximise) = window.maximise_box() {
        let m = maximise.offset(dx, dy);
        surface.fill(m, theme.button);
        let outline = |surface: &mut Surface, r: Rect| {
            surface.fill(Rect::new(r.x, r.y, r.width, 2), theme.close_mark);
            surface.fill(Rect::new(r.x, r.y + r.height as i32 - 1, r.width, 1), theme.close_mark);
            surface.fill(Rect::new(r.x, r.y, 1, r.height), theme.close_mark);
            surface.fill(Rect::new(r.x + r.width as i32 - 1, r.y, 1, r.height), theme.close_mark);
        };
        if window.maximised.is_some() {
            outline(surface, Rect::new(m.x + 5, m.y + 3, m.width - 8, m.height - 8));
            outline(surface, Rect::new(m.x + 3, m.y + 5, m.width - 8, m.height - 8));
        } else {
            outline(surface, Rect::new(m.x + 3, m.y + 3, m.width - 6, m.height - 6));
        }
    }
    // The minimise box (K40): a bar at its foot.
    if let Some(minimise) = window.minimise_box() {
        let minimise = minimise.offset(dx, dy);
        surface.fill(minimise, theme.button);
        surface.fill(Rect::new(minimise.x + 3, minimise.y + minimise.height as i32 - 5, minimise.width - 6, 2), theme.close_mark);
    }
    if let Some(close) = window.close_box() {
        let close = close.offset(dx, dy);
        surface.fill(close, theme.close);
        // An x: the two diagonals, inset by 3.
        for n in 3..close.width as i32 - 3 {
            surface.put(close.x + n, close.y + n, theme.close_mark);
            surface.put(close.x + close.width as i32 - 1 - n, close.y + n, theme.close_mark);
        }
    }
}

/// A window's grip (K40), over the content's bottom-right corner: three
/// short diagonals, light on dark, so they show on any content.
pub fn draw_grip(surface: &mut Surface, window: &Window, theme: &Theme, dx: i32, dy: i32) {
    let Some(grip) = window.grip() else { return };
    let grip = grip.offset(dx, dy);
    let size = grip.width as i32;
    for y in 0..size {
        for x in 0..size {
            if let Some(colour) = grip_colour(theme, size, x, y) {
                surface.put(grip.x + x, grip.y + y, colour);
            }
        }
    }
}

/// The colour of the grip's pixel (x, y) of a `size` square (K40), or
/// None where it draws nothing: three pairs of diagonal lines. Also how
/// the GPU draws it over a window composed there (k229-blend-1).
pub fn grip_colour(theme: &Theme, size: i32, x: i32, y: i32) -> Option<u32> {
    match x + y - size {
        9 | 5 | 1 => Some(theme.title_unfocused),
        8 | 4 | 0 => Some(theme.border),
        _ => None,
    }
}

/// A window's button on the task bar (K40), at `rect` moved by (dx, dy):
/// the window with the focus in the title bar's navy with amber text, as
/// the band it sits in is amber; the others in the unfocused title bar's
/// grey; a minimised one only outlined, on the band. Its title, cut to
/// fit.
///
/// A window asking for attention (K126), not having the focus: a red
/// stripe along the button's foot.
#[allow(clippy::too_many_arguments)]
pub fn draw_task(surface: &mut Surface, rect: Rect, title: &[u8], focused: bool, minimised: bool, attention: bool, theme: &Theme, dx: i32, dy: i32) {
    let rect = rect.offset(dx, dy);
    let (paper, ink) = match (focused, minimised) {
        (_, true) => (theme.title_focused, theme.title_text),
        (true, false) => (theme.title_text, theme.title_focused),
        (false, false) => (theme.title_unfocused, theme.title_text),
    };
    surface.fill(rect, paper);
    if minimised {
        surface.fill(Rect::new(rect.x, rect.y, rect.width, 1), ink);
        surface.fill(Rect::new(rect.x, rect.y + rect.height as i32 - 1, rect.width, 1), ink);
        surface.fill(Rect::new(rect.x, rect.y, 1, rect.height), ink);
        surface.fill(Rect::new(rect.x + rect.width as i32 - 1, rect.y, 1, rect.height), ink);
    }
    if attention && !focused {
        surface.fill(Rect::new(rect.x, rect.y + rect.height as i32 - 4, rect.width, 4), theme.close);
    }
    let fits = (rect.width.saturating_sub(12) / ((GLYPH_WIDTH + 1) * TEXT_SCALE)) as usize;
    let title = &title[..title.len().min(fits)];
    let y = rect.y + (rect.height.saturating_sub(text_height()) / 2) as i32;
    surface.text(rect.x + 6, y, title, TEXT_SCALE, ink);
}

/// One entry of the panel's menu (K119), at `rect` moved by (dx, dy):
/// its number - the key that chooses it - and the program's name, amber
/// on navy, as the window with the keys; a line between entries.
#[allow(clippy::too_many_arguments)]
pub fn draw_menu_entry(surface: &mut Surface, rect: Rect, number: usize, name: &[u8], theme: &Theme, dx: i32, dy: i32) {
    let rect = rect.offset(dx, dy);
    surface.fill(rect, theme.title_text);
    surface.fill(Rect::new(rect.x, rect.y + rect.height as i32 - 1, rect.width, 1), theme.title_unfocused);
    let y = rect.y + (rect.height.saturating_sub(text_height()) / 2) as i32;
    let digit = [b'1' + (number % 9) as u8];
    let x = rect.x + 8;
    let width = surface.text(x, y, &digit, TEXT_SCALE, theme.title_unfocused);
    let fits = (rect.width.saturating_sub(40) / ((GLYPH_WIDTH + 1) * TEXT_SCALE)) as usize;
    surface.text(x + width as i32 + 12, y, &name[..name.len().min(fits)], TEXT_SCALE, theme.title_focused);
}

/// A notification's box (K126), at `rect` moved by (dx, dy): navy with
/// an amber edge - its text is the caller's to draw in it (it may be
/// beyond ASCII: `glyphs`).
pub fn draw_notice_box(surface: &mut Surface, rect: Rect, theme: &Theme, dx: i32, dy: i32) {
    let rect = rect.offset(dx, dy);
    surface.fill(rect, theme.title_focused);
    surface.fill(Rect::new(rect.x + 2, rect.y + 2, rect.width.saturating_sub(4), rect.height.saturating_sub(4)), theme.title_text);
}

/// Text in a rectangle: drawn on the panel colour, cut to the rectangle.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Label {
    pub rect: Rect,
}

impl Label {
    pub fn draw(&self, surface: &mut Surface, text: &[u8], theme: &Theme) {
        let (mut area, _) = surface.region(self.rect);
        area.fill(Rect::new(0, 0, self.rect.width, self.rect.height), theme.panel);
        let y = (self.rect.height.saturating_sub(text_height()) / 2) as i32;
        area.text(0, y, text, TEXT_SCALE, theme.text);
    }

    /// Its text `scale` times the usual size (toolkit 1.2, desktop-9) -
    /// a clock's time, a result - centred in it; as much as fits.
    pub fn draw_large(&self, surface: &mut Surface, text: &[u8], scale: u32, theme: &Theme) {
        let scale = scale.max(1);
        let (mut area, _) = surface.region(self.rect);
        area.fill(Rect::new(0, 0, self.rect.width, self.rect.height), theme.panel);
        let cell = (GLYPH_WIDTH + 1) * scale;
        let fits = (self.rect.width / cell.max(1)) as usize;
        let text = &text[..text.len().min(fits)];
        let width = text.len() as u32 * cell;
        let height = text_height() / TEXT_SCALE * scale;
        let x = (self.rect.width.saturating_sub(width) / 2) as i32;
        let y = (self.rect.height.saturating_sub(height) / 2) as i32;
        area.text(x, y, text, scale, theme.text);
    }
}

/// What a pointer report did to a button.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Press {
    /// Nothing that shows.
    None,
    /// It looks different now (pressed, or no longer): draw it again.
    Changed,
    /// It was clicked: pressed, and let go over it. Draw it again too.
    Clicked,
}

/// A button: a rectangle with a word on it, clicked by pressing the
/// left button over it and letting go over it - moving off before
/// letting go takes the click back, as on every desktop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Button {
    pub rect: Rect,
    pub label: &'static [u8],
    /// The left button went down on it, and is still down.
    held: bool,
    /// ... and the pointer is over it: it is drawn pressed.
    pressed: bool,
    /// The left button was down at the last report - so a press is the
    /// report where it goes down, not every report while it is held.
    down: bool,
}

impl Button {
    pub const fn new(rect: Rect, label: &'static [u8]) -> Button {
        Button { rect, label, held: false, pressed: false, down: false }
    }

    pub fn pressed(&self) -> bool {
        self.pressed
    }

    /// The pointer at (x, y) - the window's coordinates - with `buttons`.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> Press {
        let over = self.rect.contains(x, y);
        let down = buttons & LEFT != 0;
        let was = self.pressed;
        if down && !self.down {
            // The left button just went down: a press of this button
            // only if it is over it.
            self.held = over;
        }
        self.down = down;
        if !down {
            let clicked = self.held && over;
            self.held = false;
            self.pressed = false;
            return if clicked { Press::Clicked } else if was { Press::Changed } else { Press::None };
        }
        self.pressed = self.held && over;
        if self.pressed != was { Press::Changed } else { Press::None }
    }

    pub fn draw(&self, surface: &mut Surface, theme: &Theme) {
        let r = self.rect;
        surface.fill(r, theme.button_edge);
        let face = Rect::new(r.x + 1, r.y + 1, r.width.saturating_sub(2), r.height.saturating_sub(2));
        surface.fill(face, if self.pressed { theme.button_pressed } else { theme.button });
        // The word in the middle; pressed, a pixel down and right, as if
        // pushed in.
        let shift = i32::from(self.pressed);
        let x = r.x + (r.width.saturating_sub(text_width(self.label)) / 2) as i32 + shift;
        let y = r.y + (r.height.saturating_sub(text_height()) / 2) as i32 + shift;
        let (mut inside, area) = surface.region(face);
        inside.text(x - area.x, y - area.y, self.label, TEXT_SCALE, theme.button_text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Desktop;

    fn theme() -> Theme {
        Theme::new(Format::XRGB8888)
    }

    #[test]
    fn no_colour_looks_like_the_pointer_or_the_terminals_text() {
        let t = theme();
        let all = [
            t.border, t.title_focused, t.title_unfocused, t.title_text, t.close, t.close_mark, t.panel, t.text, t.button, t.button_pressed,
            t.button_edge, t.button_text,
        ];
        for pixel in all {
            assert_ne!(pixel, 0xFF_FF_FF, "pure white is the pointer's");
            let (r, g, b) = ((pixel >> 16) & 0xFF, (pixel >> 8) & 0xFF, pixel & 0xFF);
            let near = |c: u32, want: u32| c.abs_diff(want) <= 8;
            assert!(!(near(r, 0xE0) && near(g, 0xE8) && near(b, 0xF0)), "{pixel:06x} looks like the terminal's text");
        }
    }

    #[test]
    fn a_labels_large_text_is_centred_and_cut_to_what_fits() {
        let t = theme();
        let scale = 2 * TEXT_SCALE;
        let cell = (GLYPH_WIDTH + 1) * scale;
        let (w, h) = (5 * cell, text_height() * 2 + 10);
        // Which columns have text's colour in them, for `text`.
        let columns = |text: &[u8]| -> Vec<u32> {
            let mut pixels = vec![0u32; (w * h) as usize];
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            Label { rect: Rect::new(0, 0, w, h) }.draw_large(&mut surface, text, scale, &t);
            assert_eq!(surface.get(0, 0), Some(t.panel), "on the panel's colour");
            (0..w).filter(|&x| (0..h).any(|y| surface.get(x as i32, y as i32) == Some(t.text))).collect()
        };
        // One letter: in the middle cell of the five, nowhere else.
        let one = columns(b"H");
        assert!(!one.is_empty() && one.iter().all(|&x| (2 * cell..3 * cell).contains(&x)), "{one:?}");
        // Nine: the five that fit.
        assert_eq!(columns(b"HHHHHHHHH"), columns(b"HHHHH"));
    }

    #[test]
    fn a_frame_is_drawn_round_the_content_and_not_on_it() {
        let mut d = Desktop::new(400, 300);
        let (id, _) = d.open(b"hi", 100, 50, true, Some((10, 20))).unwrap();
        let window = *d.window(id).unwrap();
        let mut pixels = vec![0u32; 400 * 300];
        let mut surface = Surface::new(&mut pixels, 400, 300, 400).unwrap();
        let t = theme();
        draw_frame(&mut surface, &window, true, &t, 0, 0);
        // Border corners, the title bar's colour, the close box.
        assert_eq!(surface.get(10, 20), Some(t.border));
        assert_eq!(surface.get(111, 93), Some(t.border));
        assert_eq!(surface.get(12, 22), Some(t.title_focused));
        let close = window.close_box().unwrap();
        assert_eq!(surface.get(close.x, close.y), Some(t.close));
        assert_eq!(surface.get(close.x + 3, close.y + 3), Some(t.close_mark));
        // Some of the title's pixels, in the title colour.
        let bar = window.title_bar();
        let title_pixels = (bar.y..bar.y + 22).flat_map(|y| (bar.x..bar.x + 30).map(move |x| (x, y)));
        assert!(title_pixels.filter(|&(x, y)| surface.get(x, y) == Some(t.title_text)).count() > 10);
        // Not one pixel of the content.
        let c = window.content;
        for y in c.y..c.y + c.height as i32 {
            for x in c.x..c.x + c.width as i32 {
                assert_eq!(surface.get(x, y), Some(0), "({x}, {y})");
            }
        }
        // Unfocused: the other colour. Moved by (dx, dy): drawn there.
        draw_frame(&mut surface, &window, false, &t, 100, 100);
        assert_eq!(surface.get(112, 122), Some(t.title_unfocused));
    }

    #[test]
    fn the_minimise_box_is_drawn_left_of_the_close_box() {
        let mut d = Desktop::new(400, 300);
        let (id, _) = d.open(b"hi", 200, 50, true, Some((10, 20))).unwrap();
        let window = *d.window(id).unwrap();
        let mut pixels = vec![0u32; 400 * 300];
        let mut surface = Surface::new(&mut pixels, 400, 300, 400).unwrap();
        let t = theme();
        draw_frame(&mut surface, &window, true, &t, 0, 0);
        let minimise = window.minimise_box().unwrap();
        assert!(minimise.x + (minimise.width as i32) < window.close_box().unwrap().x);
        assert_eq!(surface.get(minimise.x, minimise.y), Some(t.button));
        // Its mark, a bar at its foot.
        assert_eq!(surface.get(minimise.x + 4, minimise.y + minimise.height as i32 - 4), Some(t.close_mark));
    }

    #[test]
    fn the_grip_is_drawn_in_the_contents_corner() {
        let mut d = Desktop::new(400, 300);
        let (id, _) = d.open(b"hi", 100, 50, true, Some((10, 20))).unwrap();
        let window = *d.window(id).unwrap();
        let mut pixels = vec![0u32; 400 * 300];
        let mut surface = Surface::new(&mut pixels, 400, 300, 400).unwrap();
        let t = theme();
        draw_grip(&mut surface, &window, &t, 0, 0);
        let grip = window.grip().unwrap();
        // The corner itself, and a pixel off the diagonals: as they were.
        let (right, bottom) = (grip.x + grip.width as i32 - 1, grip.y + grip.height as i32 - 1);
        assert_eq!(surface.get(right, bottom), Some(0));
        assert_eq!(surface.get(grip.x, grip.y), Some(0));
        // On them: light and dark.
        assert_eq!(surface.get(right, bottom - 9), Some(t.title_unfocused));
        assert_eq!(surface.get(right, bottom - 10), Some(t.border));
        assert_eq!(surface.get(right, bottom - 5), Some(t.title_unfocused));
        // Too small for one: nothing.
        let (small, _) = d.open(b"", 10, 10, true, Some((200, 200))).unwrap();
        draw_grip(&mut surface, d.window(small).unwrap(), &t, 0, 0);
    }

    #[test]
    fn task_buttons_say_which_window_has_the_focus_and_which_is_away() {
        let mut pixels = vec![0u32; 400 * 100];
        let mut surface = Surface::new(&mut pixels, 400, 100, 400).unwrap();
        let t = theme();
        let rect = Rect::new(10, 10, 180, 32);
        // Focused: navy, its title in amber.
        draw_task(&mut surface, rect, b"terminal", true, false, false, &t, 0, 0);
        assert_eq!(surface.get(185, 12), Some(t.title_text));
        let ink = (10..190).flat_map(|x| (10..42).map(move |y| (x, y)));
        assert!(ink.filter(|&(x, y)| surface.get(x, y) == Some(t.title_focused)).count() > 10);
        // Not focused: grey.
        draw_task(&mut surface, rect, b"counter", false, false, false, &t, 0, 0);
        assert_eq!(surface.get(185, 12), Some(t.title_unfocused));
        // Away: the band's amber, outlined; moved by (dx, dy).
        draw_task(&mut surface, rect, b"counter", false, true, false, &t, 200, 40);
        assert_eq!(surface.get(210, 50), Some(t.title_text));
        assert_eq!(surface.get(385, 52), Some(t.title_focused));
        // A long title is cut to the button.
        draw_task(&mut surface, Rect::new(0, 60, 40, 32), b"a title far too long", false, false, false, &t, 0, 0);
        assert_eq!(surface.get(45, 70), Some(0));
    }

    #[test]
    fn a_long_title_stops_before_the_close_box() {
        let mut d = Desktop::new(400, 300);
        let (id, _) = d.open(b"a title far too long for this", 80, 40, true, Some((0, 0))).unwrap();
        let window = *d.window(id).unwrap();
        let mut pixels = vec![0u32; 400 * 300];
        let mut surface = Surface::new(&mut pixels, 400, 300, 400).unwrap();
        let t = theme();
        draw_frame(&mut surface, &window, true, &t, 0, 0);
        let close = window.close_box().unwrap();
        for y in close.y..close.y + close.height as i32 {
            for x in close.x - 2..close.x + close.width as i32 {
                assert_ne!(surface.get(x, y), Some(t.title_text), "title text at ({x}, {y})");
            }
        }
    }

    #[test]
    fn a_button_clicks_only_if_let_go_over_it() {
        let mut b = Button::new(Rect::new(10, 10, 50, 20), b"+1");
        // Press on it: drawn pressed.
        assert_eq!(b.pointer(20, 15, LEFT), Press::Changed);
        assert!(b.pressed());
        // Held, still over it: nothing new.
        assert_eq!(b.pointer(21, 15, LEFT), Press::None);
        // Let go over it: a click.
        assert_eq!(b.pointer(21, 15, 0), Press::Clicked);
        assert!(!b.pressed());
        // Press, move off (drawn up again), let go off it: no click.
        b.pointer(20, 15, LEFT);
        assert_eq!(b.pointer(100, 15, LEFT), Press::Changed);
        assert!(!b.pressed());
        assert_eq!(b.pointer(100, 15, 0), Press::None);
        // Press, off, back on (pressed again), let go: a click after all.
        b.pointer(20, 15, LEFT);
        b.pointer(100, 15, LEFT);
        assert_eq!(b.pointer(20, 15, LEFT), Press::Changed);
        assert_eq!(b.pointer(20, 15, 0), Press::Clicked);
        // A press that began elsewhere and comes over it: not its press.
        assert_eq!(b.pointer(100, 15, LEFT), Press::None);
        assert_eq!(b.pointer(20, 15, LEFT), Press::None);
        assert_eq!(b.pointer(20, 15, 0), Press::None);
        // The right button does nothing.
        assert_eq!(b.pointer(20, 15, 2), Press::None);
        assert_eq!(b.pointer(20, 15, 0), Press::None);
    }

    #[test]
    fn a_button_and_a_label_draw_inside_their_rectangles() {
        let t = theme();
        let mut pixels = vec![0u32; 100 * 60];
        let mut surface = Surface::new(&mut pixels, 100, 60, 100).unwrap();
        let mut b = Button::new(Rect::new(10, 10, 40, 24), b"quit");
        b.draw(&mut surface, &t);
        assert_eq!(surface.get(10, 10), Some(t.button_edge));
        assert_eq!(surface.get(12, 12), Some(t.button));
        let label_pixels = |s: &Surface, colour| (10..50).flat_map(|x| (10..34).map(move |y| (x, y))).filter(|&(x, y)| s.get(x, y) == Some(colour)).count();
        assert!(label_pixels(&surface, t.button_text) > 20);
        b.pointer(20, 20, LEFT);
        b.draw(&mut surface, &t);
        assert_eq!(surface.get(12, 12), Some(t.button_pressed));
        // A label far too long for its rectangle is cut at its edge.
        let label = Label { rect: Rect::new(0, 40, 30, 20) };
        label.draw(&mut surface, b"clicks: 1234567890", &t);
        assert_eq!(surface.get(0, 40), Some(t.panel));
        assert!((30..100).all(|x| (40..60).all(|y| surface.get(x, y) == Some(0))));
    }

    #[test]
    fn a_task_asking_for_attention_has_a_red_foot_until_it_has_the_focus() {
        let mut pixels = vec![0u32; 400 * 100];
        let mut surface = Surface::new(&mut pixels, 400, 100, 400).unwrap();
        let t = theme();
        let rect = Rect::new(10, 10, 180, 32);
        draw_task(&mut surface, rect, b"counter", false, false, true, &t, 0, 0);
        assert_eq!(surface.get(100, 40), Some(t.close));
        assert_eq!(surface.get(100, 38), Some(t.close), "four rows: 38 to 41");
        // Focused: asked and answered - no stripe.
        draw_task(&mut surface, rect, b"counter", true, false, true, &t, 0, 0);
        assert_eq!(surface.get(100, 40), Some(t.title_text));
    }

    #[test]
    fn the_maximise_box_is_a_square_and_two_when_maximised() {
        let mut d = Desktop::new(1024, 768);
        let (id, _) = d.open(b"counter", 240, 110, true, Some((200, 150))).unwrap();
        let mut pixels = vec![0u32; 1024 * 768];
        let mut surface = Surface::new(&mut pixels, 1024, 768, 1024).unwrap();
        let t = theme();
        draw_frame(&mut surface, d.window(id).unwrap(), true, &t, 0, 0);
        // The box at (405, 155): its outline's top-left corner 3 in.
        assert_eq!(surface.get(408, 158), Some(t.close_mark));
        assert_eq!(surface.get(411, 162), Some(t.button), "inside the square");
        d.toggle_maximise(id);
        let window = *d.window(id).unwrap();
        draw_frame(&mut surface, &window, true, &t, 0, 0);
        let m = window.maximise_box().unwrap();
        assert_eq!(surface.get(m.x + 5, m.y + 3), Some(t.close_mark), "the back square");
        assert_eq!(surface.get(m.x + 3, m.y + 5), Some(t.close_mark), "the front square");
        assert_eq!(surface.get(m.x + 3, m.y + 3), Some(t.button));
    }

    #[test]
    fn menu_entries_and_notices() {
        let mut pixels = vec![0u32; 400 * 100];
        let mut surface = Surface::new(&mut pixels, 400, 100, 400).unwrap();
        let t = theme();
        draw_menu_entry(&mut surface, Rect::new(10, 10, 200, 28), 1, b"counter", &t, 0, 0);
        assert_eq!(surface.get(12, 12), Some(t.title_text));
        assert_eq!(surface.get(100, 37), Some(t.title_unfocused), "the line under it");
        let lit = |surface: &Surface, colour: u32| (10..210).flat_map(|x| (10..38).map(move |y| (x, y))).filter(|&(x, y)| surface.get(x, y) == Some(colour)).count();
        assert!(lit(&surface, t.title_focused) > 20, "the name, in amber");
        draw_notice_box(&mut surface, Rect::new(220, 10, 170, 40), &t, 0, 0);
        assert_eq!(surface.get(220, 10), Some(t.title_focused));
        assert_eq!(surface.get(300, 30), Some(t.title_text));
    }

    #[test]
    fn high_contrast_is_black_white_and_yellow() {
        let t = Theme::high_contrast(Format::XRGB8888);
        assert_eq!((t.panel, t.text, t.title_focused), (0, 0xFFFFFF, 0xFFFF00));
        assert_ne!(t.text, t.panel);
    }

    /// WCAG's contrast ratio of two XRGB8888 pixels, times 100.
    fn contrast_ratio(a: u32, b: u32) -> u32 {
        fn luminance(pixel: u32) -> f64 {
            let channel = |shift: u32| {
                let c = f64::from((pixel >> shift) & 0xFF) / 255.0;
                if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        }
        let (la, lb) = (luminance(a), luminance(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        ((hi + 0.05) / (lo + 0.05) * 100.0) as u32
    }

    #[test]
    fn every_theme_s_text_is_readable() {
        let f = Format::XRGB8888;
        for (name, t) in [("dark", Theme::new(f)), ("light", Theme::light(f)), ("high contrast", Theme::high_contrast(f))] {
            for (what, fore, back) in [
                ("text on panel", t.text, t.panel),
                ("button text", t.button_text, t.button),
                ("title on focused bar", t.title_text, t.title_focused),
                ("title on unfocused bar", t.title_text, t.title_unfocused),
            ] {
                let ratio = contrast_ratio(fore, back);
                assert!(ratio >= 450, "{name}: {what} is {}.{:02}:1, under 4.5:1", ratio / 100, ratio % 100);
            }
        }
    }

    /// The pairs a role promises (k275-theme-1, `Role`'s documentation
    /// and taaj/ui.h's "The theme"), in every theme.
    #[test]
    fn every_theme_keeps_the_roles_contrast_promises() {
        let f = Format::XRGB8888;
        for (name, t) in [("dark", Theme::new(f)), ("light", Theme::light(f)), ("high contrast", Theme::high_contrast(f))] {
            for (fore, back) in [
                (Role::Text, Role::Window),
                (Role::Text, Role::TextSelection),
                (Role::ButtonText, Role::Button),
                (Role::ButtonText, Role::ButtonPressed),
                (Role::SelectionText, Role::Selection),
                (Role::SelectionText, Role::SelectionUnfocused),
            ] {
                let ratio = contrast_ratio(t.role(fore), t.role(back));
                assert!(ratio >= 450, "{name}: {fore:?} on {back:?} is {}.{:02}:1, under 4.5:1", ratio / 100, ratio % 100);
            }
        }
    }

    #[test]
    fn roles_and_metrics_keep_their_numbers() {
        for (n, role) in Role::ALL.iter().enumerate() {
            assert_eq!(role.code(), n as u32);
            assert_eq!(Role::from_code(n as u32), Some(*role));
        }
        assert_eq!(Role::from_code(Role::ALL.len() as u32), None);
        assert_eq!(Role::from_code(u32::MAX), None);
        assert_eq!((Role::Window.code(), Role::Text.code(), Role::Accent.code()), (0, 1, 2), "libtaajui 1.0's PANEL, TEXT, ACCENT");
        for (n, metric) in Metric::ALL.iter().enumerate() {
            assert_eq!(metric.code(), n as u32);
            assert_eq!(Metric::from_code(n as u32), Some(*metric));
        }
        assert_eq!(Metric::from_code(Metric::ALL.len() as u32), None);
    }

    /// The roles are what the widgets draw with: a focused field's edge
    /// is `Focus`, an unfocused one's `Edge`, its inside `Window`.
    #[test]
    fn the_widgets_draw_in_the_roles_colours() {
        use crate::widgets::{List, TextField};
        let f = Format::XRGB8888;
        let t = Theme::light(f);
        let mut pixels = vec![0u32; 200 * 40];
        let mut s = Surface::new(&mut pixels, 200, 40, 200).unwrap();
        let field = TextField::new(Rect::new(0, 0, 200, 40), 10);
        field.draw(&mut s, &t, true, &mut None, &f);
        assert_eq!(pixels[0], t.role(Role::Focus));
        assert_eq!(pixels[20 * 200 + 100], t.role(Role::Window));
        let mut s = Surface::new(&mut pixels, 200, 40, 200).unwrap();
        field.draw(&mut s, &t, false, &mut None, &f);
        assert_eq!(pixels[0], t.role(Role::Edge));
        // Selected text: TextSelection behind it (two rows above the
        // glyphs, inside the band), Window past it.
        let mut field = TextField::new(Rect::new(0, 0, 200, 40), 10);
        field.set_text("abc");
        field.key(crate::text::Key::Home, true);
        assert_eq!(field.selection(), Some((0, 3)));
        let mut s = Surface::new(&mut pixels, 200, 40, 200).unwrap();
        field.draw(&mut s, &t, false, &mut None, &f);
        assert_eq!(pixels[10 * 200 + 6], t.role(Role::TextSelection));
        assert_eq!(pixels[10 * 200 + 150], t.role(Role::Window));
        // A list's selected row: Selection with the focus, the other without.
        let mut list = List::new(Rect::new(0, 0, 200, 40));
        list.set_items(vec!["a".into()]);
        let mut s = Surface::new(&mut pixels, 200, 40, 200).unwrap();
        list.draw(&mut s, &t, true, &mut None, &f);
        let row = pixels[10 * 200 + 150];
        assert_eq!(row, t.role(Role::Selection));
        let mut s = Surface::new(&mut pixels, 200, 40, 200).unwrap();
        list.draw(&mut s, &t, false, &mut None, &f);
        assert_eq!(pixels[10 * 200 + 150], t.role(Role::SelectionUnfocused));
        assert_eq!(list.row_height, t.metric(Metric::ListRow));
        assert_eq!(t.metric(Metric::CellWidth), crate::widgets::CELL_WIDTH);
    }

    #[test]
    fn high_contrast_wins_over_light_and_dark() {
        let f = Format::XRGB8888;
        assert_eq!(Theme::chosen(f, true, true), Theme::high_contrast(f));
        assert_eq!(Theme::chosen(f, true, false), Theme::high_contrast(f));
        assert_eq!(Theme::chosen(f, false, true), Theme::light(f));
        assert_eq!(Theme::chosen(f, false, false), Theme::new(f));
        assert_ne!(Theme::light(f), Theme::new(f));
    }
}
