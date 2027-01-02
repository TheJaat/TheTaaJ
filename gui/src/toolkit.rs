//! A small toolkit: the colours, and the things a program puts in its
//! window - text and buttons. (The window server's own parts - frames,
//! the panel, the menu - are drawn by `gui::look`, in these colours.)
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
pub const VERSION: (u16, u16) = (3, 5);

use crate::desktop::{Window, LEFT};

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
    // The window server's own parts (ui-polish-1, `gui::look`): the
    // frames, the panel, the menu and the desktop's icons.
    /// The edge of the window with the keys (`border` is the others').
    pub frame_focused: u32,
    /// The title bars' gradients run from these at the top to
    /// `title_focused` and `title_unfocused` at the foot.
    pub title_focused_top: u32,
    pub title_unfocused_top: u32,
    /// A title on an unfocused bar (`title_text` is the focused one's).
    pub title_text_unfocused: u32,
    /// The minimise and maximise buttons' faces, on each bar.
    pub title_button: u32,
    pub title_button_unfocused: u32,
    /// The panel: its colour, the line along its foot, its text, text
    /// that matters less (a minimised window's title), a task button
    /// under the pointer and the focused window's, and the text on that.
    pub band: u32,
    pub band_line: u32,
    pub band_text: u32,
    pub band_muted: u32,
    pub band_hover: u32,
    pub band_active: u32,
    pub band_active_text: u32,
    /// The start button: its face, pressed (the menu open), its text.
    pub start: u32,
    pub start_pressed: u32,
    pub start_text: u32,
    /// The menu: its colour, the line between groups, its text, the
    /// digits and groups' names, the lit row and the text on it.
    pub menu: u32,
    pub menu_line: u32,
    pub menu_text: u32,
    pub menu_muted: u32,
    pub menu_lit: u32,
    pub menu_lit_text: u32,
    /// The desktop's icons: their labels, the labels' edge, and the
    /// chosen one's highlight.
    pub desk_text: u32,
    pub desk_text_shadow: u32,
    pub desk_chosen: u32,
    /// A selected row or cell of a list or grid without the focus, under
    /// `title_text` (look-1): `title_unfocused` in every theme, but an
    /// accent (`Theme::accented`) moves it - darker under white text,
    /// lighter under dark text - until that text stays readable on it.
    pub selection_unfocused: u32,
    /// Lines and marks in the accent (look-1): focus rings, the caret, a
    /// field's focused edge, the focused task's mark, the menu's lit-row
    /// mark - `title_focused` in every theme, but an accent is moved away
    /// from what they lie on (the window, a button, the panel, its
    /// focused task, the menu, its lit row) until it is at least 3:1
    /// against each (WCAG 1.4.11), as a ring must be seen.
    /// `Role::Focus` and `Role::Accent`.
    pub focus: u32,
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
            frame_focused: p(0xB0, 0x78, 0x20),
            title_focused_top: p(0xF4, 0xC0, 0x5A),
            title_unfocused_top: p(0x8C, 0x9C, 0xB2),
            title_text_unfocused: p(0x10, 0x18, 0x30),
            title_button: p(0xD2, 0x90, 0x26),
            title_button_unfocused: p(0x68, 0x78, 0x92),
            band: p(0x0E, 0x15, 0x28),
            band_line: p(0x2A, 0x36, 0x52),
            band_text: p(0xEC, 0xE6, 0xD8),
            band_muted: p(0x8A, 0x96, 0xAC),
            band_hover: p(0x1C, 0x27, 0x40),
            band_active: p(0x2A, 0x38, 0x5A),
            band_active_text: p(0xF8, 0xF0, 0xDC),
            start: p(0xE8, 0xA8, 0x38),
            start_pressed: p(0xCC, 0x8C, 0x24),
            start_text: p(0x10, 0x18, 0x30),
            menu: p(0x14, 0x1C, 0x30),
            menu_line: p(0x2C, 0x38, 0x54),
            menu_text: p(0xEC, 0xE6, 0xD8),
            menu_muted: p(0x86, 0x92, 0xAA),
            menu_lit: p(0x2C, 0x3C, 0x62),
            menu_lit_text: p(0xFA, 0xF0, 0xDC),
            desk_text: p(0xF4, 0xF0, 0xE6),
            desk_text_shadow: p(0x04, 0x08, 0x10),
            desk_chosen: p(0x3C, 0x64, 0xA8),
            selection_unfocused: p(0x78, 0x88, 0xA0),
            focus: p(0xE8, 0xA8, 0x38),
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
            frame_focused: p(0xC0, 0x84, 0x24),
            title_focused_top: p(0xF4, 0xC0, 0x5A),
            title_unfocused_top: p(0xDA, 0xE0, 0xE8),
            title_text_unfocused: p(0x40, 0x48, 0x5C),
            title_button: p(0xD2, 0x90, 0x26),
            title_button_unfocused: p(0xB0, 0xBA, 0xC8),
            band: p(0xF6, 0xF4, 0xEE),
            band_line: p(0xC8, 0xD0, 0xDC),
            band_text: p(0x18, 0x20, 0x34),
            band_muted: p(0x5C, 0x66, 0x7A),
            band_hover: p(0xE4, 0xE8, 0xF0),
            band_active: p(0xD6, 0xDE, 0xEC),
            band_active_text: p(0x10, 0x18, 0x30),
            start: p(0xE8, 0xA8, 0x38),
            start_pressed: p(0xCC, 0x8C, 0x24),
            start_text: p(0x10, 0x18, 0x30),
            menu: p(0xFA, 0xF8, 0xF4),
            menu_line: p(0xDC, 0xE0, 0xE8),
            menu_text: p(0x18, 0x20, 0x34),
            menu_muted: p(0x5C, 0x66, 0x7A),
            menu_lit: p(0xDC, 0xE6, 0xF4),
            menu_lit_text: p(0x10, 0x18, 0x30),
            desk_text: p(0x10, 0x18, 0x30),
            desk_text_shadow: p(0xFA, 0xFA, 0xF6),
            desk_chosen: p(0x9C, 0xC0, 0xEC),
            selection_unfocused: p(0xC8, 0xD0, 0xDC),
            focus: p(0xE8, 0xA8, 0x38),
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

    /// The theme for the user's choices with an accent colour (look-1,
    /// `gui::accent`): `chosen`, then `accented` - except in high
    /// contrast, whose yellow wins over any accent.
    pub fn chosen_accented(format: Format, contrast: bool, light: bool, accent: u32) -> Theme {
        let theme = Theme::chosen(format, contrast, light);
        if contrast {
            theme
        } else {
            theme.accented(format, accent)
        }
    }

    /// This theme with `accent` (0xRRGGBB) where it has the amber
    /// (look-1, docs/design/look.md §1): the focused title bar and its
    /// top, the focused frame's edge and buttons, the start button and
    /// the text on all of them (`gui::accent::shades`, every pair AA);
    /// and the selection without the focus darkened or lightened if the
    /// accent's text would not read on it; `focus`, the accent made 3:1
    /// against what its marks lie on (`accent::seen`). The amber itself gives the
    /// theme back as it is.
    pub fn accented(self, format: Format, accent: u32) -> Theme {
        if accent == crate::accent::DEFAULT {
            return self;
        }
        let shades = crate::accent::shades(accent);
        let p = |rgb: u32| format.pixel((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
        let rgb = |pixel: u32| {
            let (r, g, b) = crate::look::channels(&format, pixel);
            u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
        };
        let unfocused = rgb(self.selection_unfocused);
        // Every colour a mark of the accent's lies on: the window, a
        // button (its focus underline), the panel and its focused task,
        // the menu and its lit row.
        let backs = [rgb(self.panel), rgb(self.button), rgb(self.band), rgb(self.band_active), rgb(self.menu), rgb(self.menu_lit)];
        Theme {
            title_focused: p(shades.accent),
            title_focused_top: p(shades.top),
            frame_focused: p(shades.dark),
            title_button: p(shades.dark),
            title_text: p(shades.ink),
            start: p(shades.accent),
            start_pressed: p(shades.dark),
            start_text: p(shades.ink),
            selection_unfocused: p(crate::accent::under(shades.ink, unfocused)),
            focus: p(crate::accent::seen(accent, &backs)),
            ..self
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
            frame_focused: yellow,
            title_focused_top: yellow,
            title_unfocused_top: white,
            title_text_unfocused: black,
            title_button: p(0xC8, 0xC8, 0x00),
            title_button_unfocused: p(0xC0, 0xC0, 0xC0),
            // The band yellow, as it has always been in high contrast.
            band: yellow,
            band_line: black,
            band_text: black,
            band_muted: p(0x40, 0x40, 0x00),
            band_hover: p(0xFF, 0xFF, 0x90),
            band_active: black,
            band_active_text: yellow,
            start: black,
            start_pressed: p(0x40, 0x40, 0x40),
            start_text: yellow,
            menu: black,
            menu_line: white,
            menu_text: white,
            menu_muted: yellow,
            menu_lit: yellow,
            menu_lit_text: black,
            desk_text: white,
            desk_text_shadow: black,
            desk_chosen: p(0x00, 0x00, 0xA0),
            selection_unfocused: white,
            focus: yellow,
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
            Role::Accent => self.focus,
            Role::Button => self.button,
            Role::ButtonPressed => self.button_pressed,
            Role::ButtonText => self.button_text,
            Role::Edge => self.button_edge,
            Role::Focus => self.focus,
            Role::Selection => self.title_focused,
            Role::SelectionText => self.title_text,
            Role::SelectionUnfocused => self.selection_unfocused,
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

    /// Drawn as `draw` does, but a label with more than ASCII in it -
    /// a translation's "Zurück" (K307, i18n-1; toolkit 3.5, 3.3 on its branch) - drawn as a
    /// label's text is (`widgets::text_line`: the bitmap font for ASCII,
    /// DejaVu for the rest, a cell each), where `draw` would show the
    /// bytes of each letter as '?'. An ASCII label is drawn by `draw`,
    /// pixel for pixel as before. What does not fit is cut, as a label
    /// cuts it.
    pub fn draw_text(&self, surface: &mut Surface, theme: &Theme, glyphs: &mut Option<crate::glyphs::Glyphs>, format: &Format) {
        if self.label.is_ascii() {
            return self.draw(surface, theme);
        }
        let r = self.rect;
        surface.fill(r, theme.button_edge);
        let face = Rect::new(r.x + 1, r.y + 1, r.width.saturating_sub(2), r.height.saturating_sub(2));
        surface.fill(face, if self.pressed { theme.button_pressed } else { theme.button });
        let text = alloc::string::String::from_utf8_lossy(self.label);
        let cell = crate::widgets::CELL_WIDTH;
        let cells = (face.width / cell) as usize;
        let width = (text.chars().count().min(cells) as u32) * cell;
        let shift = i32::from(self.pressed);
        let x = r.x + (r.width.saturating_sub(width) / 2) as i32 + shift;
        let y = r.y + (r.height.saturating_sub(text_height()) / 2) as i32 + shift;
        let (mut inside, area) = surface.region(face);
        crate::widgets::text_line(&mut inside, x - area.x, y - area.y, &text, cells, theme.button_text, glyphs, format);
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
            t.button_edge, t.button_text, t.frame_focused, t.title_focused_top, t.title_unfocused_top, t.title_text_unfocused, t.title_button,
            t.title_button_unfocused, t.band, t.band_line, t.band_text, t.band_muted, t.band_hover, t.band_active, t.band_active_text, t.start,
            t.start_pressed, t.start_text, t.menu, t.menu_line, t.menu_text, t.menu_muted, t.menu_lit, t.menu_lit_text, t.desk_text,
            t.desk_text_shadow, t.desk_chosen,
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
    fn notices() {
        let mut pixels = vec![0u32; 400 * 100];
        let mut surface = Surface::new(&mut pixels, 400, 100, 400).unwrap();
        let t = theme();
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

    /// The three themes, and the dark and light ones with every palette
    /// accent and a few custom ones (look-1): the ones whose ink is
    /// navy, white and black, and a pale and a dark extreme.
    fn every_theme() -> Vec<(String, Theme)> {
        let f = Format::XRGB8888;
        let mut themes = Vec::from([(String::from("dark"), Theme::new(f)), (String::from("light"), Theme::light(f)), (String::from("high contrast"), Theme::high_contrast(f))]);
        let customs = [("pale", 0xFAFAF0), ("black", 0x000000), ("mid blue", 0x3484D8), ("grey", 0x777777), ("white", 0xFFFFFF)];
        for (accent, rgb) in crate::accent::PALETTE.iter().copied().chain(customs) {
            for light in [false, true] {
                themes.push((alloc::format!("{} with {accent}", if light { "light" } else { "dark" }), Theme::chosen_accented(f, false, light, rgb)));
            }
        }
        themes
    }

    #[test]
    fn an_accent_colours_the_focused_parts_and_high_contrast_wins() {
        let f = Format::XRGB8888;
        let blue = 0x2B6CB0;
        let t = Theme::chosen_accented(f, false, false, blue);
        let s = crate::accent::shades(blue);
        assert_eq!((t.title_focused, t.start, t.title_text, t.start_text), (blue, blue, 0xFFFFFF, 0xFFFFFF));
        assert_eq!((t.frame_focused, t.title_button, t.start_pressed), (s.dark, s.dark, s.dark));
        // A selection is the accent with its ink; the focus ring and
        // marks are the accent made seen on the dark window (`focus`).
        assert_eq!(t.role(Role::Selection), blue);
        assert_eq!(t.role(Role::Accent), t.focus);
        assert_eq!(t.role(Role::Focus), t.focus);
        // What the accent does not touch stays the theme's.
        let plain = Theme::new(f);
        assert_eq!((t.panel, t.text, t.band, t.menu, t.close, t.title_unfocused), (plain.panel, plain.text, plain.band, plain.menu, plain.close, plain.title_unfocused));
        // The amber is the theme as it was; high contrast ignores any.
        assert_eq!(Theme::chosen_accented(f, false, true, crate::accent::DEFAULT), Theme::light(f));
        assert_eq!(Theme::chosen_accented(f, true, false, blue), Theme::high_contrast(f));
        // White text darkens the selection without the focus, which
        // white text could not be read on.
        assert_ne!(t.selection_unfocused, plain.selection_unfocused);
        assert_eq!(plain.selection_unfocused, plain.title_unfocused);
        // In another pixel format, the same colours.
        let bgr = Format { red_shift: 0, blue_shift: 16, ..f };
        let other = Theme::chosen_accented(bgr, false, false, blue);
        assert_eq!(other.title_focused, bgr.pixel(0x2B, 0x6C, 0xB0));
        assert_eq!(other.selection_unfocused, bgr.pixel(((t.selection_unfocused >> 16) & 0xFF) as u8, ((t.selection_unfocused >> 8) & 0xFF) as u8, t.selection_unfocused as u8));
    }

    /// An accent's focus ring, caret and marks are seen (look-1, WCAG
    /// 1.4.11's 3:1) on the window, the panel and the menu - in every
    /// accented theme. (The amber itself is the theme as it was: on the
    /// light theme it is 1.8:1, a gap older than look-1, noted.)
    #[test]
    fn an_accent_s_focus_ring_is_seen() {
        for (name, t) in every_theme().into_iter().filter(|(name, _)| name.contains(" with ") && !name.ends_with(" amber")) {
            for (what, back) in [("window", t.panel), ("button", t.button), ("panel", t.band), ("focused task", t.band_active), ("menu", t.menu), ("lit menu row", t.menu_lit)] {
                let ratio = contrast_ratio(t.focus, back);
                assert!(ratio >= 300, "{name}: the focus ring on the {what} is {}.{:02}:1, under 3:1", ratio / 100, ratio % 100);
            }
        }
        // Where the accent is seen already, it is the accent itself.
        let f = Format::XRGB8888;
        assert_eq!(Theme::chosen_accented(f, false, true, 0x2B6CB0).focus, 0x2B6CB0, "blue on the light theme");
        assert_ne!(Theme::chosen_accented(f, false, false, 0x2B6CB0).focus, 0x2B6CB0, "blue lightened on the dark one");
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
        for (name, t) in every_theme() {
            for (what, fore, back) in [
                ("text on panel", t.text, t.panel),
                ("button text", t.button_text, t.button),
                ("title on focused bar", t.title_text, t.title_focused),
                ("title on unfocused bar", t.title_text_unfocused, t.title_unfocused),
                ("title on focused bar's top", t.title_text, t.title_focused_top),
                ("title on unfocused bar's top", t.title_text_unfocused, t.title_unfocused_top),
                ("panel text", t.band_text, t.band),
                ("panel text under the pointer", t.band_text, t.band_hover),
                ("muted panel text", t.band_muted, t.band),
                ("the focused task's title", t.band_active_text, t.band_active),
                ("the start button's name", t.start_text, t.start),
                ("the start button's name pressed", t.start_text, t.start_pressed),
                ("menu text", t.menu_text, t.menu),
                ("muted menu text", t.menu_muted, t.menu),
                ("the lit menu row", t.menu_lit_text, t.menu_lit),
                ("the power question's focused button", t.title_text, t.title_focused),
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
        for (name, t) in every_theme() {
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
