//! The terminal (K115): the text console, as a program of its own, in a
//! window like any other program's.
//!
//! Until K115 the window server (`display`) drew the console itself, so
//! a bug in the console's drawing took the whole screen down with it.
//! Now the console is here: a crash in it closes one window - the
//! screen, the desktop and the programs' windows stay - and init starts
//! a new terminal, which finds the text as it was (init keeps it).
//!
//! Startup handles, from init:
//!   1  the link to the window server (send). The terminal's window is
//!      opened on it: a window opened there is the terminal's, put where
//!      the terminal goes and with no close box. And what the shell asks
//!      of the display goes on along it (below).
//!   2  the shell's keys (send): the bytes the keys make while the
//!      terminal has the focus (`Event::Key`, made by the display from
//!      the keyboards' key codes in the layout chosen there, K116)
//!   3  the terminal's own channel (receive, K44): the shell's screen.
//!      INFO first - the screen's description, from init, sent to each
//!      new terminal - then the display messages (abi::display) of the
//!      shell and of every program it gives the screen to: TEXT, drawn
//!      here; SIZE, answered here; MODE and READ, the line discipline's;
//!      CRASH_TERMINAL, a test; and those for the display (STALL, BENCH,
//!      KEYS, LAYOUT), passed on to it along the link, in order.
//!   4  the file service, read-only (K117): the fonts in /fonts, read
//!      the first time a character needs one (`taaj::fonts`)
//!   5  its names (K127): "audio" only, for the screen reader's voice,
//!      which the terminal has - the display sends what to say
//!      (`Event::Speak`), and a thread here (`taaj::speaker`) says it
//!   6  memory init keeps for the text, if it had some
//!
//! The size of the window and of the cells comes from the screen's size
//! alone (`gui::terminal::place`), which the display works out the same
//! way to know where to put it.
//!
//! The line being typed is edited and shown here, not by the shell
//! (K?-line-discipline, `input::discipline`): the shell is sent whole
//! lines - or, when whoever has the screen asks for it (MODE), every key
//! as it comes, shown or not.
//!
//! More terminals (K?-more-terminals): the shell's `terminal` starts
//! another of these, with a shell of its own, as programs. Such a one is
//! told so by its handles - standard input, the text it shows, and
//! standard output, the keys it sends - and opens an ordinary window of
//! EXTRA_COLUMNS x EXTRA_ROWS on the registry's "windows": put where the
//! window server puts windows, with a close box, which ends it (and so
//! its shell, whose keys are gone). It has no link to the display (what
//! its shell asks of the display - `display stall` - is dropped) and no
//! kept text: a crash in it ends it, as any program.

#![no_std]
#![no_main]

extern crate alloc;

use abi::FramebufferInfo;
use alloc::vec::Vec;
use console::{font, Attr, Cell, Grid, MAX_COLUMNS, MAX_ROWS};
use gfx::{Format, Rect, Surface};
use gui::glyphs::Glyphs;
use gui::protocol::Event;
use input::discipline::{Discipline, PIECE_MAX};
use input::held::{Held, Sent};
use gui::spoken::Spoken;
use taaj::speaker::Speaker;
use gui::terminal::{Face, Link, Place};
use taaj::window::Window;
use taaj::{println, Error, Handle};

taaj::program!(main);

/// The grid when init gave no memory to keep it in. In static memory:
/// with its history (K270) it is over a megabyte, far more than the
/// 64 KiB stack. All zeros, so that it takes no room in the program's
/// file; `Grid::reset` makes it a grid.
static mut GRID: Grid = Grid::zeroed();

// The kept grid must fit in the memory init keeps for it.
const _: () = assert!(core::mem::size_of::<Grid>() as u64 <= abi::display::KEPT_SIZE);

/// What the window's pixels show now: the character drawn in each
/// cell (as its number), and where the cursor is drawn. 0 is "nothing
/// drawn yet", which no cell of the grid ever holds - so the first paint
/// draws everything.
struct Shown {
    cells: [[u32; MAX_COLUMNS]; MAX_ROWS],
    /// The look each cell is drawn with (K269): its `Attr`'s number.
    attrs: [[u32; MAX_COLUMNS]; MAX_ROWS],
    /// Whether each cell is drawn selected - inverted (K120).
    selected: [[bool; MAX_COLUMNS]; MAX_ROWS],
    cursor: (usize, usize),
    /// A row drawn whole, as text beyond ASCII is (K117): a fingerprint
    /// of what it showed - its characters and marks, its selection, the
    /// cursor on it; 0 for a row drawn a cell at a time.
    rows: [u64; MAX_ROWS],
}

/// All zeros, so that it takes no room in the program's file: `paint`
/// forgets it (the cursor nowhere) before anything is drawn.
static mut SHOWN: Shown = Shown { cells: [[0; MAX_COLUMNS]; MAX_ROWS], attrs: [[0; MAX_COLUMNS]; MAX_ROWS], selected: [[false; MAX_COLUMNS]; MAX_ROWS], cursor: (0, 0), rows: [0; MAX_ROWS] };

impl Shown {
    /// Row `row` as if never drawn: the next sync draws it whole (it had
    /// the search's bar over it, K274).
    fn forget_row(&mut self, row: usize) {
        if row < MAX_ROWS {
            self.cells[row] = [u32::MAX; MAX_COLUMNS];
            self.rows[row] = 0;
        }
    }

    /// Nothing drawn: the next sync draws every cell (a new window).
    fn forget(&mut self) {
        self.cells = [[0; MAX_COLUMNS]; MAX_ROWS];
        self.attrs = [[0; MAX_COLUMNS]; MAX_ROWS];
        self.selected = [[false; MAX_COLUMNS]; MAX_ROWS];
        self.cursor = (usize::MAX, usize::MAX);
        self.rows = [0; MAX_ROWS];
    }
}

/// The TrueType fonts, for the characters beyond ASCII (K43, K117):
/// made at the first such character, for the cells' scale.
static mut GLYPHS: Option<Glyphs> = None;

/// The file service the fonts on the disk are read through (K117): the
/// read-only one init gives the terminal, taken by the first `glyphs`.
static mut FONT_FILES: Option<taaj::files::Files> = None;

/// The terminal's names (K127), until the screen reader first speaks:
/// then they go to the voice's thread (`Speaker::start`). Like every
/// static here, the main thread's alone: the voice's thread is the only
/// other, and it is given what it needs.
static mut NAMES: Option<taaj::Handle> = None;

/// How long the terminal waits for the file service to answer for a
/// font, in ticks: not long - it must go on drawing if the service is
/// the thing that is stuck. A font not read is a box, and is asked for
/// again later.
const FONT_PATIENCE: u64 = 200;

/// The fonts, made the first time they are wanted - at the face and size
/// `place` draws in (K272).
fn glyphs(place: &Place) -> Option<&'static mut Glyphs> {
    let glyphs = fonts(place.scale)?;
    match place.face {
        Face::Bitmap => glyphs.set_scale(place.scale),
        Face::Vector(size) => glyphs.set_size(size, place.baseline as i32),
    }
    Some(glyphs)
}

/// The fonts, made the first time they are wanted.
fn fonts(scale: usize) -> Option<&'static mut Glyphs> {
    // SAFETY: the only references to GLYPHS and FONT_FILES are here, one
    // at a time; one thread.
    let glyphs = unsafe { &mut *(&raw mut GLYPHS) };
    if glyphs.is_none() {
        *glyphs = Glyphs::new(scale);
        match glyphs.as_mut() {
            Some(fonts) => {
                println!("[term] characters beyond ASCII: DejaVu Sans Mono, then DejaVu Sans, {} pixels per em", fonts.size());
                // SAFETY: FONT_FILES is set once in main, before any
                // drawing, and taken only here, once; one thread.
                if let Some(files) = unsafe { (*(&raw mut FONT_FILES)).take() } {
                    fonts.set_files(alloc::boxed::Box::new(taaj::fonts::DiskFonts::new(files, "term")));
                }
            }
            None => println!("[term] characters beyond ASCII: the fonts cannot be read"),
        }
    }
    glyphs.as_mut()
}

/// Text that came before the screen's description: the shell's, while
/// this terminal was being started (an earlier one crashed). Kept and
/// shown once the grid is there, rather than lost; more than this is.
static mut EARLY: [u8; 4096] = [0; 4096];

/// Most messages taken in before the window is brought up to date: a
/// program that never stops printing must not keep the window frozen.
const BATCH: usize = 64;

/// An extra terminal's size, in cells (K?-more-terminals): smaller than
/// the first, so that both can be seen.
const EXTRA_COLUMNS: usize = 64;
const EXTRA_ROWS: usize = 20;
/// Its cells' scale: the first terminal's on any screen 800 pixels wide
/// or more (`gui::terminal::place`) - an extra one is not told the
/// screen's size.
const EXTRA_SCALE: usize = 2;
/// How many times an extra terminal asks for its window before it gives
/// up: there may be no window server at all (a serial terminal).
const EXTRA_TRIES: u32 = 3;

/// How long to wait for the window server to answer an OPEN, in ticks.
/// Long: a display that was stopped is being replaced (init gives it
/// 2 s to answer pings, then starts a new one).
const OPEN_PATIENCE: u64 = 1000;

/// The terminal's own colours (red, green, blue): its text a pale
/// grey-blue - the colour the boot tests count the text by - on a dark
/// blue.
const TEXT: (u8, u8, u8) = (0xE0, 0xE8, 0xF0);
const BACKGROUND: (u8, u8, u8) = (0x10, 0x18, 0x30);

/// The colours, in the screen's format.
struct Colours {
    text: u32,
    background: u32,
    /// The window's pixels' format: a glyph's edges are mixed in it.
    format: Format,
    /// High contrast (K127, entry 240): the text and background above
    /// for every cell, whatever colours a program asked for (K269) -
    /// only inverse is kept, as it is how a program shows a selection or
    /// a status line.
    contrast: bool,
}

impl Colours {
    fn new(format: Format, contrast: bool) -> Colours {
        let background = if contrast { (0, 0, 0) } else { BACKGROUND };
        Colours { text: format.pixel(TEXT.0, TEXT.1, TEXT.2), background: format.pixel(background.0, background.1, background.2), format, contrast }
    }

    /// A cell's ink and paper (K269): its colours - or the terminal's own,
    /// for the default and in high contrast - swapped if it is inverse,
    /// and swapped again if it is selected.
    fn of(&self, attr: Attr, selected: bool) -> (u32, u32) {
        let (ink, paper) = if self.contrast {
            (self.text, self.background)
        } else {
            let pixel = |(r, g, b): (u8, u8, u8)| self.format.pixel(r, g, b);
            let ink = match attr.foreground() {
                console::Colour::Default => self.text,
                colour => pixel(colour.rgb(TEXT)),
            };
            let paper = match attr.background() {
                console::Colour::Default => self.background,
                colour => pixel(colour.rgb(BACKGROUND)),
            };
            (ink, paper)
        };
        if attr.inverse() != selected {
            (paper, ink)
        } else {
            (ink, paper)
        }
    }
}

/// The view (K270): how many lines up into the history the window is
/// scrolled - 0 the screen as programs write it.
#[derive(Clone, Copy, Default)]
struct View {
    back: usize,
}

/// Lines the wheel scrolls a click: three, as most desktops do.
const WHEEL_LINES: usize = 3;

/// Linux's key codes for Page Up and Page Down (`Event::KeyCode`).
const PAGE_UP: u16 = 104;
const PAGE_DOWN: u16 = 109;
/// And for zooming (K272): Ctrl and the keys marked 0, - and = (+ with
/// Shift), and the keypad's - and +.
const KEY_0: u16 = 11;
const KEY_MINUS: u16 = 12;
const KEY_EQUAL: u16 = 13;
const KEY_KP_MINUS: u16 = 74;
const KEY_KP_PLUS: u16 = 78;
/// Ctrl+Shift+F: find (K274).
const KEY_F: u16 = 33;

/// A search through the output and the history (K274): what is being
/// looked for, as typed after Ctrl+Shift+F, and where it was last found
/// (a line of `Grid::lines`, a column) - shown selected.
#[derive(Default)]
struct Search {
    query: Vec<char>,
    found: Option<(usize, usize)>,
    /// Looked for, and not there (any more, that way).
    missed: bool,
}

/// How much of the query fits on the search's bar.
const QUERY_MAX: usize = 64;

/// Text selected with the pointer (K120): from the cell the left button
/// went down on to the one it is over now (or came up on), in reading
/// order - the cells in between, row by row, as a terminal selects.
#[derive(Clone, Copy, Default)]
struct Selection {
    /// (column, row) where the button went down, and where it is.
    anchor: (usize, usize),
    end: (usize, usize),
    /// The button is still down: the end follows the pointer.
    dragging: bool,
    /// Anything selected at all (a click alone selects nothing).
    any: bool,
}

impl Selection {
    /// The first and last cell, in reading order.
    fn range(&self) -> ((usize, usize), (usize, usize)) {
        let key = |(column, row): (usize, usize)| (row, column);
        if key(self.anchor) <= key(self.end) {
            (self.anchor, self.end)
        } else {
            (self.end, self.anchor)
        }
    }

    fn contains(&self, column: usize, row: usize) -> bool {
        if !self.any {
            return false;
        }
        let ((c0, r0), (c1, r1)) = self.range();
        (r0..=r1).contains(&row) && (row != r0 || column >= c0) && (row != r1 || column <= c1)
    }

    /// The pointer, in the window's coordinates: where it is, and the
    /// buttons held (1 the left one).
    fn pointer(&mut self, at: (usize, usize), buttons: u8) {
        let left = buttons & 1 != 0;
        match (left, self.dragging) {
            (true, false) => {
                *self = Selection { anchor: at, end: at, dragging: true, any: false };
            }
            (true, true) => {
                self.end = at;
                self.any = self.end != self.anchor;
            }
            (false, true) => {
                self.end = at;
                self.dragging = false;
                self.any = self.end != self.anchor;
            }
            (false, false) => {}
        }
    }

    /// The selected text, from the grid: each row's part with the blanks
    /// at its end left out, rows joined by a line's end.
    fn text(&self, grid: &Grid, view: View, out: &mut [u8]) -> usize {
        let mut n = 0;
        if !self.any {
            return 0;
        }
        let ((c0, r0), (c1, r1)) = self.range();
        let (columns, _) = grid.size();
        for row in r0..=r1 {
            let from = if row == r0 { c0 } else { 0 };
            let to = if row == r1 { c1 } else { columns - 1 };
            // The row's part, the blanks at its end left out, as UTF-8.
            let last = (from..=to.min(columns - 1)).rev().find(|&column| grid.shown_at(view.back, column, row) != ' ');
            let mut put = |text: &[u8]| {
                // A character whole, or not at all.
                if n + text.len() <= out.len() {
                    out[n..n + text.len()].copy_from_slice(text);
                    n += text.len();
                }
            };
            if let Some(last) = last {
                for column in from..=last {
                    // A character and its marks; nothing for the second
                    // cell of a wide one (K117).
                    for c in grid.shown(view.back, column, row).0.chars() {
                        let mut utf8 = [0u8; 4];
                        put(c.encode_utf8(&mut utf8).as_bytes());
                    }
                }
            }
            if row < r1 {
                put(b"\n");
            }
        }
        n
    }
}

/// The cell under (x, y), in the window's coordinates - clamped to the
/// grid, as a drag past its edge selects to the edge.
fn cell_at(place: &Place, grid: &Grid, x: i32, y: i32) -> (usize, usize) {
    let (columns, rows) = grid.size();
    let along = |at: i32, size: usize, count: usize| ((at.max(0) as usize).saturating_sub(place.pad) / size).min(count - 1);
    (along(x, place.cell_width, columns), along(y, place.cell_height, rows))
}

/// Redraws one cell in its colours and style (K269), with the cursor's
/// underline if it is there - and inverted if it is `selected`.
#[allow(clippy::too_many_arguments)]
fn cell(surface: &mut Surface, place: &Place, colours: &Colours, column: usize, row: usize, c: char, attr: Attr, cursor: bool, selected: bool) {
    let (x0, y0) = (place.pad + column * place.cell_width, place.pad + row * place.cell_height);
    let (ink, paper) = colours.of(attr, selected);
    surface.fill(Rect::new(x0 as i32, y0 as i32, place.cell_width as u32, place.cell_height as u32), paper);
    // Beyond ASCII (K43) - and everything, in the TrueType face (K272):
    // a TrueType glyph, bold and italic made from it; the bitmap font's
    // loop below draws only the lines under it.
    let vector = matches!(place.face, Face::Vector(_));
    let ascii = if Glyphs::wanted(c) || (vector && c != ' ') {
        if let Some(glyphs) = glyphs(place) {
            glyphs.set_style(attr.bold(), attr.italic());
            glyphs.draw(surface, &colours.format, c, x0 as i32, y0 as i32, place.cell_width as u32, place.cell_height as u32, ink);
            glyphs.set_style(false, false);
        }
        b' '
    } else {
        c as u8
    };
    if vector {
        lines(surface, place, x0, y0, attr, cursor, ink);
    } else {
        bitmap(surface, place, x0, y0, ascii, attr, cursor, ink);
    }
}

/// The lines under a cell in the TrueType face (K272): its underline
/// (K269) just under the baseline, and the cursor's at the cell's
/// bottom - apart, so the two are told apart, as in the bitmap font.
/// Each a twelfth of the cell high, at least a pixel.
#[allow(clippy::too_many_arguments)]
fn lines(surface: &mut Surface, place: &Place, x0: usize, y0: usize, attr: Attr, cursor: bool, ink: u32) {
    let thick = (place.cell_height / 12).max(1);
    let line = |surface: &mut Surface, y: usize| surface.fill(Rect::new(x0 as i32, (y0 + y) as i32, place.cell_width as u32, thick as u32), ink);
    if attr.underline() {
        line(surface, (place.baseline + 1).min(place.cell_height - thick));
    }
    if cursor {
        line(surface, place.cell_height - thick);
    }
}

/// The bitmap font's glyph for `ascii` at (x0, y0), in `ink`, in the
/// style `attr` asks for (K269) - and under it the cursor's line, if it
/// is there.
///
/// The font has one weight and one slant, so the styles are made from
/// it: bold the glyph drawn again a pixel (of the scale) to the right, as
/// terminals with bitmap fonts do; italic its rows shifted right more the
/// higher they are; underlined its bottom row (font row 7, below every
/// letter but the descenders') filled - the cursor's line is the row
/// below that, so the two are told apart.
#[allow(clippy::too_many_arguments)]
fn bitmap(surface: &mut Surface, place: &Place, x0: usize, y0: usize, ascii: u8, attr: Attr, cursor: bool, ink: u32) {
    let glyph = font::glyph(ascii);
    let full = (1u32 << font::WIDTH) - 1;
    for dy in 0..place.cell_height {
        let font_row = dy / place.scale;
        // The glyph's rows, then one row of underline for the cursor.
        let mut bits = match font_row {
            r if r < font::HEIGHT => u32::from(glyph[r]),
            r if r == font::HEIGHT && cursor => full,
            _ => 0,
        };
        if font_row == font::HEIGHT - 1 && attr.underline() {
            bits = full;
        }
        if bits == 0 {
            continue;
        }
        // Italic: the top row a third of the glyph's width to the right,
        // the bottom one not moved.
        let slant = if attr.italic() && font_row < font::HEIGHT { (font::HEIGHT - 1 - font_row) * place.scale / 3 } else { 0 };
        let weight = if attr.bold() && font_row < font::HEIGHT - 1 { place.scale } else { 0 };
        for dx in 0..place.cell_width {
            let font_column = dx / place.scale;
            let set = |column: usize| column < font::WIDTH && bits & (1 << (font::WIDTH - 1 - column)) != 0;
            let mut on = set(font_column);
            if weight > 0 && dx >= weight {
                on |= set((dx - weight) / place.scale);
            }
            if on && dx + slant < place.cell_width {
                surface.put((x0 + dx + slant) as i32, (y0 + dy) as i32, ink);
            }
        }
    }
}

/// Brings the pixels in line with the grid as `view` shows it: draws the
/// cells that differ from what is shown, and moves the cursor. Returns
/// the rectangle (in the window's pixels) holding every cell drawn.
fn sync(surface: &mut Surface, place: &Place, colours: &Colours, grid: &Grid, view: View, shown: &mut Shown, selection: &Selection) -> Rect {
    let (columns, rows) = grid.size();
    // The cursor where the program left it - not drawn if it hid it, nor
    // while the view is up in the history (K270): there it is below.
    let cursor = if grid.cursor_shown() && view.back == 0 { grid.cursor() } else { (usize::MAX, usize::MAX) };
    let mut changed = Rect::default();
    for row in 0..rows {
        // Beyond ASCII (K117): the row drawn whole, if it is not as it
        // was - its clusters shaped, in the order they are shown.
        if !grid.shown_row_is_plain(view.back, row) {
            let print = fingerprint(grid, view, row, (cursor.1 == row).then_some(cursor.0), selection);
            if shown.rows[row] != print {
                draw_row(surface, place, colours, grid, view, row, (cursor.1 == row).then_some(cursor.0), selection);
                shown.rows[row] = print;
                // Not what a cell-at-a-time drawing would leave: when the
                // row is plain again, every cell of it is drawn.
                shown.cells[row] = [u32::MAX; MAX_COLUMNS];
                let y = place.pad + row * place.cell_height;
                changed = changed.union(&Rect::new(place.pad as i32, y as i32, (columns * place.cell_width) as u32, place.cell_height as u32));
            }
            continue;
        }
        shown.rows[row] = 0;
        for column in 0..columns {
            let (c, attr) = match grid.shown(view.back, column, row) {
                (Cell::Char { c, .. }, attr) => (c, attr),
                (Cell::WideTail, attr) => (' ', attr),
            };
            let here = (column, row);
            // A cell is stale if its character changed, or its look
            // (K269), or if the cursor arrived or left, or the selection
            // did (K120).
            let selected = selection.contains(column, row);
            if shown.cells[row][column] != c as u32 || shown.attrs[row][column] != attr.0 || (here == cursor) != (here == shown.cursor) || shown.selected[row][column] != selected {
                cell(surface, place, colours, column, row, c, attr, here == cursor, selected);
                shown.cells[row][column] = c as u32;
                shown.attrs[row][column] = attr.0;
                shown.selected[row][column] = selected;
                let (x, y) = (place.pad + column * place.cell_width, place.pad + row * place.cell_height);
                changed = changed.union(&Rect::new(x as i32, y as i32, place.cell_width as u32, place.cell_height as u32));
            }
        }
    }
    shown.cursor = cursor;
    changed
}

/// What a row beyond ASCII shows, as a number that changes when any of
/// it does (FNV-1a): never 0, which is "drawn a cell at a time".
fn fingerprint(grid: &Grid, view: View, row: usize, cursor: Option<usize>, selection: &Selection) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut add = |v: u64| {
        hash ^= v;
        hash = hash.wrapping_mul(0x100_0000_01b3);
    };
    let (columns, _) = grid.size();
    for column in 0..columns {
        let (cell, attr) = grid.shown(view.back, column, row);
        match cell {
            Cell::WideTail => add(0x7FFF_FFFF),
            cell => cell.chars().for_each(|c| add(c as u64)),
        }
        add(u64::from(attr.0) << 8 | 0x2_0000_0000_0000);
        add(u64::from(selection.contains(column, row)) << 40 | 0x1_0000_0000);
    }
    add(cursor.map_or(u64::MAX, |c| c as u64));
    hash | 1
}

/// A row with text beyond ASCII, drawn whole (K117): its characters and
/// their marks laid out by `gui::glyphs::line` - clusters shaped across
/// their cells, Hebrew and Arabic right to left - each cluster inverted
/// if any of its cells is selected, and the cursor's line under the
/// cluster it is on. Each cluster in the colours of its first cell
/// (K269); the styles are the bitmap font's alone.
#[allow(clippy::too_many_arguments)]
fn draw_row(whole: &mut Surface, place: &Place, colours: &Colours, grid: &Grid, view: View, row: usize, cursor: Option<usize>, selection: &Selection) {
    let (columns, _) = grid.size();
    // Drawn through the row's own part of the window: a glyph taller than
    // the cell (Arabic's lam and alef reach a pixel above it) is cut at
    // the row's edge, not left on the row above, which is not drawn again
    // (bug 9 of K117's entry). Coordinates from here are the row's.
    let (mut part, _) = whole.region(Rect::new(place.pad as i32, (place.pad + row * place.cell_height) as i32, (columns * place.cell_width) as u32, place.cell_height as u32));
    let surface = &mut part;
    let y0 = 0;
    let x_of = |cell: usize| cell * place.cell_width;
    surface.fill(Rect::new(0, 0, (columns * place.cell_width) as u32, place.cell_height as u32), colours.background);
    // The row's text up to its last cell that is not blank (the blanks
    // after it are left where they are, whatever the text's direction);
    // each character's cell.
    let end = (0..columns).rev().find(|&c| !matches!(grid.shown(view.back, c, row), (Cell::Char { c: ' ', count: 0, .. }, Attr(0)))).map_or(0, |c| c + 1);
    let mut chars: Vec<char> = Vec::with_capacity(end + 8);
    let mut cells: Vec<usize> = Vec::with_capacity(end + 8);
    for column in 0..end {
        if let (Cell::Char { c, marks, count }, _) = grid.shown(view.back, column, row) {
            // A mark with nothing to go on, in a cell of its own: shown on
            // a dotted circle, as fonts show one.
            if script::cells(c) == 0 && !c.is_control() {
                chars.push('\u{25CC}');
                cells.push(column);
            }
            chars.push(c);
            cells.push(column);
            for &m in &marks[..count] {
                chars.push(m);
                cells.push(column);
            }
        }
    }
    let line = gui::glyphs::line(&chars);
    let selected = |item: &gui::glyphs::Item| (0..item.cells).any(|k| selection.contains(cells[item.start] + k, row));
    // A cluster's look: its first cell's (K269).
    let look = |item: &gui::glyphs::Item| colours.of(grid.shown(view.back, cells[item.start], row).1, selected(item));
    for item in &line.items {
        let (_, paper) = look(item);
        if paper != colours.background {
            surface.fill(Rect::new(x_of(item.cell) as i32, y0 as i32, (item.cells * place.cell_width) as u32, place.cell_height as u32), paper);
        }
    }
    for column in line.cells..columns {
        let (_, paper) = colours.of(grid.shown(view.back, column, row).1, selection.contains(column, row));
        if paper != colours.background {
            surface.fill(Rect::new(x_of(column) as i32, y0 as i32, place.cell_width as u32, place.cell_height as u32), paper);
        }
    }
    let ink = |item: &gui::glyphs::Item| look(item).0;
    if let Some(glyphs) = glyphs(place) {
        glyphs.draw_line(
            surface,
            &colours.format,
            &line,
            (0, y0 as i32),
            (place.cell_width as u32, place.cell_height as u32),
            columns,
            &ink,
            &mut |surface: &mut Surface, x: i32, byte: u8, ink: u32| bitmap(surface, place, x as usize, y0, byte, Attr(0), false, ink),
        );
    }
    // The cursor: under the cluster of the character in its cell, or in
    // its own cell past the text.
    if let Some(column) = cursor {
        let at = match cells.iter().position(|&c| c == column) {
            Some(n) => line.item_of(n).map_or(column, |item| item.cell),
            None => column,
        };
        let on = (at < columns).then(|| line.items.iter().find(|i| i.cell == at)).flatten();
        let ink = match on {
            Some(item) => look(item).0,
            None => colours.of(grid.shown(view.back, at.min(columns - 1), row).1, selection.contains(at, row)).0,
        };
        match place.face {
            Face::Bitmap => bitmap(surface, place, x_of(at.min(columns - 1)), y0, b' ', Attr(0), true, ink),
            Face::Vector(_) => lines(surface, place, x_of(at.min(columns - 1)), y0, Attr(0), true, ink),
        }
    }
}

/// Opens the terminal's window on `link`, waiting as long as it takes:
/// with no window there is nothing to do but wait for one. Says so once
/// if it does not come at the first try.
///
/// An extra terminal (no link) opens an ordinary window on the
/// registry's "windows", and gives up after EXTRA_TRIES: None.
fn open(link: Option<Handle>, place: &Place) -> Option<Window> {
    let mut said = false;
    let mut tries = 0;
    loop {
        let opened = match link {
            Some(link) => Window::open_on(link, b"terminal", place.content_width, place.content_height, OPEN_PATIENCE),
            None => Window::open(b"terminal", place.content_width, place.content_height),
        };
        match opened {
            Ok(window) => return Some(window),
            Err(error) => {
                tries += 1;
                if link.is_none() && tries >= EXTRA_TRIES {
                    println!("[term] no window ({}): this terminal ends", error.describe());
                    return None;
                }
                if !said {
                    println!("[term] no window yet ({}): waiting for the window server", error.describe());
                    said = true;
                }
                // Refused rather than not answered: not at once again.
                taaj::sleep(100);
            }
        }
    }
}

/// A new window's pixels: the background everywhere (the pad round the
/// cells is never drawn by a cell), then every cell.
fn paint(window: &mut Window, place: &Place, colours: &Colours, grid: &Grid, view: View, shown: &mut Shown, selection: &Selection) {
    shown.forget();
    let (width, height) = (window.width(), window.height());
    let mut surface = window.surface();
    surface.fill(Rect::new(0, 0, width, height), colours.background);
    sync(&mut surface, place, colours, grid, view, shown, selection);
    window.damage(Rect::new(0, 0, width, height));
}

/// Pasted text (K120): read from the read-only `memory` the display
/// handed over (then closed), and typed in as if by the keyboard - the
/// line discipline's (`Discipline::paste`): lines sent whole, shown as
/// they go in. A shell whose queue is full is waited for, a second at
/// most for each piece, as a program waits for its screen: a long paste
/// is more than the held keys could keep.
fn paste(memory: Handle, length: u32, shell_keys: Handle, discipline: &mut Discipline, echo: &mut impl FnMut(&[u8])) {
    let size = taaj::memory_size(memory).unwrap_or(0);
    let length = (length as usize).min(size as usize);
    if let Ok(base) = taaj::memory_map(memory, false) {
        // SAFETY: a mapping of at least `length` bytes (its size, checked).
        let text = unsafe { core::slice::from_raw_parts(base.cast_const(), length) };
        discipline.paste(text, echo, &mut |piece: &[u8]| {
            let started = taaj::ticks();
            while let Err(Error::QueueFull) = taaj::send(shell_keys, piece, &[]) {
                if taaj::ticks() - started > 100 {
                    break;
                }
                taaj::yield_now();
            }
        });
        let _ = taaj::memory_unmap(base);
        println!("[term] pasted {length} bytes");
    }
    let _ = taaj::close(memory);
}

/// What the line discipline shows: drawn into the grid like the shell's
/// text, and - where the log is not the screen - written to the log too,
/// as the shell did with its echo (the boot tests read what was typed
/// there). Counts the printable characters, for `Request::Wrote`.
fn show(grid: &mut Grid, wrote: &mut u32, spoken: &mut Option<Spoken>, bytes: &[u8]) {
    grid.write_all(bytes, &mut |_| {});
    // For the screen reader, while it is on (K127): the keys echoed.
    if let Some(spoken) = spoken {
        spoken.shown(bytes, taaj::ticks());
    }
    *wrote = wrote.saturating_add(bytes.iter().filter(|&&b| (0x20..0x7F).contains(&b)).count() as u32);
    if !taaj::LOG_IS_SCREEN {
        let _ = taaj::write(bytes);
    }
}

// The discipline's mode bits are the ABI's.
const _: () = assert!(
    input::discipline::CANONICAL == abi::display::MODE_CANONICAL
        && input::discipline::ECHO == abi::display::MODE_ECHO
        && input::discipline::SIGNALS == abi::display::MODE_SIGNALS
        && input::discipline::DEFAULT == abi::display::MODE_DEFAULT
);

/// A send's result, as `Held` wants it.
fn sent(result: Result<(), Error>) -> Sent {
    match result {
        Ok(()) => Sent::Sent,
        Err(Error::QueueFull) => Sent::Full,
        Err(_) => Sent::Failed,
    }
}

fn main() -> i64 {
    // An extra terminal, started by a shell (K?-more-terminals): its
    // text comes on standard input, its keys go out on standard output.
    // Taken, so that what this program says goes to the log, not to the
    // shell as keys.
    if let (Some(text), Some(shell_keys)) = taaj::take_standard_streams() {
        let place = gui::terminal::window(EXTRA_COLUMNS, EXTRA_ROWS, font::WIDTH, font::HEIGHT, EXTRA_SCALE);
        // SAFETY: the only reference to GRID, taken once; one thread.
        let grid = unsafe { (&raw mut GRID).as_mut() }.expect("a static is never null");
        grid.reset(place.columns, place.rows);
        return run(None, shell_keys, text, place, grid, false);
    }
    let (Some(link), Some(shell_keys), Some(text)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[term] started without its handles");
        return 1;
    };
    let mut message = [0u8; abi::MESSAGE_MAX as usize];

    // INFO first. Text before it is kept for when there is a grid.
    // SAFETY: the only reference to EARLY, taken once; one thread.
    let early = unsafe { (&raw mut EARLY).as_mut() }.expect("a static is never null");
    let mut early_length = 0;
    let fb = loop {
        match receive(text, &mut message) {
            Ok(n) if n > 0 && message[0] == abi::display::INFO => match FramebufferInfo::from_bytes(&message[1..n]) {
                Some(fb) => break fb,
                None => return 2,
            },
            Ok(n) if n > 0 && message[0] == abi::display::TEXT => {
                let text = &message[1..n];
                let room = (early.len() - early_length).min(text.len());
                early[early_length..early_length + room].copy_from_slice(&text[..room]);
                early_length += room;
            }
            Ok(_) => continue,
            Err(_) => return 2,
        }
    };
    // The desktop's size, which the display lays the windows out in: on
    // a screen of many pixels, the screen's scaled down (K124).
    let (width, height) = gui::screen::desktop(fb.width, fb.height);
    let Some(place) = gui::terminal::place(width, height, font::WIDTH, font::HEIGHT, MAX_COLUMNS, MAX_ROWS) else {
        println!("[term] not one cell fits on a {width}x{height} desktop");
        return 3;
    };

    // Where the text lives. If init gave memory for it, there: that
    // memory is init's, and is still there when this process is not -
    // so a terminal that replaces one that crashed finds the text as it
    // was, and shows it again.
    // The file service, read-only, for the fonts on the disk (K117):
    // handle 4 in the list above (startup handles count from 0).
    if let Some(files) = taaj::startup_handle(3) {
        // SAFETY: the only reference to FONT_FILES before `glyphs` takes
        // it; one thread.
        unsafe { *(&raw mut FONT_FILES) = Some(taaj::files::Files::with_patience(files, FONT_PATIENCE)) };
    }
    // Its names (K127), for the voice: handle 5, a channel - not memory.
    // SAFETY: the only reference to NAMES before `run` takes it. Only
    // this, the terminal's main thread, touches NAMES (and the other
    // statics here): the voice's thread is given the handle, never them.
    unsafe { *(&raw mut NAMES) = taaj::startup_handle(4).filter(|&names| taaj::memory_size(names).is_err()) };
    // The text kept: handle 6, when init gives it - looked for by what
    // it is, memory as big as a grid.
    let kept = (4..6)
        .filter_map(taaj::startup_handle)
        .find(|&memory| taaj::memory_size(memory).is_ok_and(|size| size >= core::mem::size_of::<Grid>() as u64))
        .and_then(|memory| taaj::memory_map(memory, true).ok());
    // Init's memory is blank the first time; a terminal that ran in it
    // and crashed left its text there, even text `adopt` cannot carry
    // on with. That is what says this one is a restart, whose shell
    // asked the one before for keys and will not ask again.
    // SAFETY: `base` maps at least a Grid's bytes (checked above), read
    // as plain bytes before `grid` refers to it.
    let restarted = kept.is_some_and(|base| unsafe { core::slice::from_raw_parts(base.cast::<u8>().cast_const(), core::mem::size_of::<Grid>()) }.iter().any(|&b| b != 0));
    let grid: &mut Grid = match kept {
        // SAFETY: a mapping at least as big as a Grid, page-aligned,
        // this process's alone while it runs; and every field of Grid is
        // a plain integer, so whatever bytes are there are *a* Grid -
        // whether one to trust is `adopt`'s question, below.
        Some(base) => unsafe { &mut *base.cast::<Grid>() },
        // SAFETY: the only reference to GRID, taken once; one thread.
        None => unsafe { (&raw mut GRID).as_mut() }.expect("a static is never null"),
    };
    let found = kept.is_some() && grid.adopt(place.columns, place.rows);
    if !found {
        grid.reset(place.columns, place.rows);
    }
    let kept_lines = if found { grid.rows_used() } else { 0 };
    grid.write_all(&early[..early_length], &mut |_| {});
    if kept_lines > 0 {
        println!("[term] the text on the screen was kept: {kept_lines} lines shown again");
    }
    run(Some(link), shell_keys, text, place, grid, restarted)
}

/// The terminal at work: its window opened, and then the shell's text
/// drawn and the keys passed on, for as long as it runs. `link` is the
/// first terminal's to the display; an extra one has none.
fn run(link: Option<Handle>, shell_keys: Handle, text: Handle, mut place: Place, grid: &mut Grid, restarted: bool) -> i64 {
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let Some(mut window) = open(link, &place) else { return 3 };
    let format: Format = window.format();
    let mut colours = Colours::new(format, false);
    // SAFETY: the only reference to SHOWN, taken once; one thread.
    let shown = unsafe { (&raw mut SHOWN).as_mut() }.expect("a static is never null");
    // What the pointer has selected (K120): nothing at first.
    let mut selection = Selection::default();
    // The view (K270): at the bottom, and back there at any key typed or
    // any text shown (as the Linux console does).
    let mut view = View::default();
    // A key the terminal took for itself, by its code (Shift+Page Up,
    // Ctrl+plus, Ctrl+Shift+F, ...): its bytes, which come right after
    // the code, are not the program's - the next event, if it is bytes.
    let mut swallow = false;
    // The modifiers held, as the last key code said (K274: Ctrl+click).
    let mut modifiers = 0u8;
    // A Ctrl+click on a link: the pointer is the link's until the button
    // comes up - no selection is made by it.
    let mut on_link = false;
    // Ctrl+Shift+F's search (K274), while its bar is open.
    let mut search: Option<Search> = None;
    paint(&mut window, &place, &colours, grid, view, shown, &selection);
    let what = if link.is_some() { "console" } else { "another terminal" };
    // The cells' size and scale too: the languages test draws rows on the
    // host as they are drawn here (K117), and looks for them on the screen.
    println!("[term] {what} {}x{}, in window {}, cells {}x{}, scale {}", place.columns, place.rows, window.id(), place.cell_width, place.cell_height, place.scale);

    // What the shell is sent - lines, or keys in a raw mode - that found
    // its queue full (K?-lost-key): fewer than the display's 64 keys, as
    // a line is many keys.
    let mut keys = Held::<32, PIECE_MAX>::new();
    // The line being typed, and the mode (K?-line-discipline). A new
    // terminal starts in the default mode, whatever the one it replaces
    // was in: a program that wanted raw keys asks again.
    // A first terminal waits for its shell to ask before showing keys:
    // the shell's greeting comes first (term-first-keys' bug 1).
    let mut discipline = if restarted { Discipline::new() } else { Discipline::not_asked() };
    // What is shown, gathered for the screen reader while it is on
    // (K127, `Event::Reader`): said when the output pauses.
    let mut spoken: Option<Spoken> = None;
    // The voice (K127): started the first time the display has something
    // to say. None before, and for good if it could not be started.
    let mut speaker: Option<Speaker> = None;
    loop {
        // Keys the shell had no room for, again first (K?-lost-key); while
        // any are held, the next tick is looked at too.
        keys.flush(|message| sent(taaj::send(shell_keys, message, &[])));
        let deadline = if keys.is_empty() { u64::MAX } else { taaj::ticks() + 1 };
        // Or when the screen reader's text is due.
        let deadline = deadline.min(spoken.as_ref().and_then(Spoken::due).unwrap_or(u64::MAX));
        if taaj::object_wait_until(&[text, window.handle()], deadline).is_err() {
            return 5;
        }
        // Everything already waiting, up to BATCH, before any drawing.
        let mut taken = 0;
        let mut lost = false;
        // Printable characters taken in this batch: told to the display
        // before the damage that draws them (`Request::Wrote`).
        let mut wrote = 0u32;
        while taken < BATCH {
            let Ok(Some(ready)) = taaj::poll(&[text, window.handle()]) else { break };
            taken += 1;
            if ready == 0 {
                let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                let (n, given) = match taaj::receive(text, &mut message, &mut handles) {
                    Ok(received) => received,
                    // An extra terminal's shell has ended, and every
                    // program it gave the screen to: nothing will be
                    // shown here any more. (The first terminal's text
                    // channel is init's, and is never closed.)
                    Err(Error::PeerClosed) if link.is_none() => {
                        println!("[term] window {}: its shell has ended - closing", window.id());
                        return 0;
                    }
                    Err(_) => return 5,
                };
                let (handles, message) = (&handles[..given], &message[..n]);
                match message {
                    [abi::display::TEXT, bytes @ ..] => {
                        // New text moves what is on the screen: a
                        // selection would no longer be what was chosen.
                        if selection.any && !selection.dragging {
                            selection = Selection::default();
                        }
                        if view.back > 0 {
                            view = View::default();
                            selection = Selection::default();
                        }
                        grid.write_all(bytes, &mut |_| {});
                        wrote = wrote.saturating_add(bytes.iter().filter(|&&b| (0x20..0x7F).contains(&b)).count() as u32);
                        if let Some(spoken) = spoken.as_mut() {
                            spoken.shown(bytes, taaj::ticks());
                        }
                    }
                    // How the keys are to be treated (K?-line-discipline).
                    // Half a line typed is sent if the new mode is raw.
                    [abi::display::MODE, mode] => {
                        discipline.set_mode(*mode, &mut |piece: &[u8]| keys.send(piece, |message| sent(taaj::send(shell_keys, message, &[]))));
                    }
                    // The shell waits for the next piece: the keys kept
                    // meanwhile are taken, and shown, now.
                    [abi::display::READ] => {
                        discipline.read(&mut |shown: &[u8]| show(grid, &mut wrote, &mut spoken, shown), &mut |piece: &[u8]| {
                            keys.send(piece, |message| sent(taaj::send(shell_keys, message, &[])))
                        });
                    }
                    // How big this terminal is (K44): to the channel that
                    // came with the question.
                    [abi::display::SIZE] => {
                        if let [answer_to] = *handles {
                            let answer = abi::display::size_answer(place.columns as u16, place.rows as u16);
                            let _ = taaj::send(answer_to, &answer, &[]);
                            // Said for the record: a test reads it there
                            // (K40: the size after a resize), where the
                            // shell's own answer is only on this screen.
                            println!("[term] window {}: told its size, {}x{}", window.id(), place.columns, place.rows);
                        }
                    }
                    // The test of a terminal that crashes (K115): a
                    // panic, as a bug would end it.
                    [abi::display::CRASH_TERMINAL] => {
                        println!("[term] asked to crash");
                        panic!("the terminal was asked to crash (a test)");
                    }
                    // INFO again: a screen does not change size while
                    // running; nothing to do.
                    [abi::display::INFO, ..] | [] => {}
                    // The rest is the display's - the shell asks it
                    // through its screen, which is this terminal now
                    // (K44): on, along the link. A display that is not
                    // taking them loses them; they are tests and
                    // measurements, not text.
                    _ => {
                        if let Some(link) = link {
                            let _ = taaj::send(link, message, &[]);
                        }
                    }
                }
                for &handle in handles {
                    let _ = taaj::close(handle);
                }
            } else {
                let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                match taaj::receive(window.handle(), &mut message, &mut handles) {
                    Ok((n, given)) => {
                        let mut handles = &handles[..given];
                        let event = Event::decode(&message[..n]);
                        // Bytes right after a code the terminal took are
                        // that key's: dropped. Anything else ends that.
                        let swallowed = core::mem::take(&mut swallow) && matches!(event, Some(Event::Key(_)));
                        if let Some(Event::KeyCode { modifiers: held, .. }) = event {
                            modifiers = held;
                        }
                        if let Some(Event::Focus(_)) = event {
                            modifiers = 0;
                        }
                        match event {
                            _ if swallowed => {}
                            // Zoom (K272): Ctrl+plus, Ctrl+minus, Ctrl+0.
                            Some(Event::KeyCode { code: code @ (KEY_EQUAL | KEY_MINUS | KEY_0 | KEY_KP_PLUS | KEY_KP_MINUS), down: true, modifiers: held })
                                if held & (gui::protocol::CONTROL | gui::protocol::ALT) == gui::protocol::CONTROL =>
                            {
                                let step = match code {
                                    KEY_EQUAL | KEY_KP_PLUS => 1,
                                    KEY_MINUS | KEY_KP_MINUS => -1,
                                    _ => 0,
                                };
                                let face = gui::terminal::zoom(place.face, place.scale, step);
                                if face != place.face {
                                    place = gui::terminal::zoomed(&place, face, (font::WIDTH, font::HEIGHT), MAX_COLUMNS, MAX_ROWS);
                                    grid.resize(place.columns, place.rows);
                                    selection = Selection::default();
                                    view = View::default();
                                    paint(&mut window, &place, &colours, grid, view, shown, &selection);
                                    match face {
                                        Face::Bitmap => println!("[term] window {}: zoom: the bitmap font, cells {}x{}, now {}x{}", window.id(), place.cell_width, place.cell_height, place.columns, place.rows),
                                        Face::Vector(size) => println!("[term] window {}: zoom: DejaVu Sans Mono {size} pixels per em, cells {}x{}, now {}x{}", window.id(), place.cell_width, place.cell_height, place.columns, place.rows),
                                    }
                                }
                                swallow = true;
                            }
                            // Find (K274): the search's bar opened, or the
                            // next match further back if it is open.
                            Some(Event::KeyCode { code: KEY_F, down: true, modifiers: held }) if held & (gui::protocol::CONTROL | gui::protocol::SHIFT) == gui::protocol::CONTROL | gui::protocol::SHIFT => {
                                match search.as_mut() {
                                    Some(open) => find(open, grid, &mut view, &mut selection, true),
                                    None => {
                                        search = Some(Search::default());
                                        println!("[term] window {}: find", window.id());
                                    }
                                }
                                swallow = true;
                            }
                            // The search's keys, while its bar is open: the
                            // query typed, Enter or Up the next match back,
                            // Down the next forward, Escape closes it (what
                            // was found stays selected, to be copied).
                            Some(Event::Key(bytes)) if search.is_some() => {
                                let open = search.as_mut().expect("is some");
                                match bytes {
                                    b"\x1b" => {
                                        search = None;
                                        shown.forget_row(place.rows - 1);
                                    }
                                    b"\r" | b"\x1b[A" => find(open, grid, &mut view, &mut selection, true),
                                    b"\x1b[B" => find(open, grid, &mut view, &mut selection, false),
                                    [0x7F] | [0x08] => {
                                        open.query.pop();
                                        open.found = None;
                                        find(open, grid, &mut view, &mut selection, true);
                                    }
                                    _ => {
                                        let text = core::str::from_utf8(bytes).unwrap_or("");
                                        if !text.is_empty() && !text.chars().any(char::is_control) {
                                            open.query.extend(text.chars().take(QUERY_MAX.saturating_sub(open.query.len())));
                                            open.found = None;
                                            find(open, grid, &mut view, &mut selection, true);
                                        }
                                    }
                                }
                            }
                            // Through the line discipline: shown here, and
                            // to the shell when it is a whole line (or at
                            // once, in a raw mode) - held if the shell
                            // lags, not lost (K?-lost-key).
                            Some(Event::Key(bytes)) => {
                                if selection.any && !selection.dragging {
                                    selection = Selection::default();
                                }
                                if view.back > 0 {
                                    view = View::default();
                                    selection = Selection::default();
                                }
                                discipline.key(bytes, &mut |shown: &[u8]| show(grid, &mut wrote, &mut spoken, shown), &mut |piece: &[u8]| {
                                    keys.send(piece, |message| sent(taaj::send(shell_keys, message, &[])))
                                });
                            }
                            // Shift+Page Up and Down (K270): the view a page up
                            // or down the history - a page less a line, so
                            // that one line stays in sight.
                            Some(Event::KeyCode { code: code @ (PAGE_UP | PAGE_DOWN), down: true, modifiers }) if modifiers & gui::protocol::SHIFT != 0 => {
                                let page = place.rows.saturating_sub(1).max(1);
                                let back = if code == PAGE_UP { view.back + page } else { view.back.saturating_sub(page) };
                                scroll(&mut view, &mut selection, grid, back);
                                swallow = true;
                            }
                            // The wheel (K270): WHEEL_LINES a click, up the
                            // history when turned away from the user.
                            Some(Event::Wheel { clicks, .. }) => {
                                let lines = usize::from(clicks.unsigned_abs()) * WHEEL_LINES;
                                let back = if clicks > 0 { view.back + lines } else { view.back.saturating_sub(lines) };
                                scroll(&mut view, &mut selection, grid, back);
                            }
                            // Ctrl+click on a link (K274): an address or a
                            // path - opened, not selected.
                            Some(Event::Pointer { x, y, buttons }) if buttons & 1 != 0 && !selection.dragging && (on_link || modifiers & gui::protocol::CONTROL != 0) => {
                                if !on_link {
                                    let (column, row) = cell_at(&place, grid, x, y);
                                    let line: Vec<char> = (0..place.columns).map(|c| grid.shown_at(view.back, c, row)).collect();
                                    if let Some((start, end, kind)) = gui::terminal::link_at(&line, column) {
                                        let text: alloc::string::String = line[start..end].iter().collect();
                                        keys.flush(|message| sent(taaj::send(shell_keys, message, &[])));
                                        follow(&window, shell_keys, &text, kind);
                                        on_link = true;
                                    } else {
                                        selection.pointer((column, row), buttons);
                                    }
                                }
                            }
                            Some(Event::Pointer { buttons, .. }) if on_link => on_link = buttons & 1 != 0,
                            // Selecting with the pointer (K120).
                            Some(Event::Pointer { x, y, buttons }) => selection.pointer(cell_at(&place, grid, x, y), buttons),
                            // Ctrl+Shift+C: the selection, to the clipboard.
                            // Ctrl+Shift+X (J49) the same: what a terminal
                            // has shown can't be taken back out of it.
                            Some(Event::Copy | Event::Cut) => {
                                // Up to four bytes a character (K43): on the
                                // heap, as it would not fit on the stack;
                                // no more than the clipboard takes.
                                let mut copied = alloc::vec![0u8; (MAX_COLUMNS * MAX_ROWS * 4 + MAX_ROWS).min(gui::protocol::CLIPBOARD_MAX as usize)];
                                let n = selection.text(grid, view, &mut copied);
                                if n == 0 {
                                    println!("[term] copy: nothing is selected");
                                } else if window.copy(&copied[..n]).is_ok() {
                                    println!("[term] copied {n} bytes");
                                }
                            }
                            // Ctrl+Shift+V: the clipboard's text, typed to
                            // the shell.
                            Some(Event::Paste(length)) => {
                                if let [memory, rest @ ..] = handles {
                                    // The keys typed before it go first.
                                    keys.flush(|message| sent(taaj::send(shell_keys, message, &[])));
                                    paste(*memory, length, shell_keys, &mut discipline, &mut |shown: &[u8]| show(grid, &mut wrote, &mut spoken, shown));
                                    handles = rest;
                                }
                            }
                            // An extra terminal's close box (the first has
                            // none): it ends, and its shell with it - the
                            // shell's keys are gone.
                            // Its corner dragged (K40): as many whole cells
                            // as fit in the size asked - the window made
                            // exactly that - the text kept, and all of it
                            // drawn again. `stty size` says the new size.
                            Some(Event::Resize { width, height }) => {
                                let fit = |room: u32, cell: usize, most: usize| ((room as usize).saturating_sub(2 * place.pad) / cell).clamp(1, most);
                                let (columns, rows) = (fit(width, place.cell_width, MAX_COLUMNS), fit(height, place.cell_height, MAX_ROWS));
                                let (width, height) = ((columns * place.cell_width + 2 * place.pad) as u32, (rows * place.cell_height + 2 * place.pad) as u32);
                                match window.resize(width, height) {
                                    Ok(()) => {
                                        (place.columns, place.rows, place.content_width, place.content_height) = (columns, rows, width, height);
                                        grid.resize(columns, rows);
                                        selection = Selection::default();
                                        view = View::default();
                                        paint(&mut window, &place, &colours, grid, view, shown, &selection);
                                        println!("[term] window {}: now {columns}x{rows}", window.id());
                                    }
                                    Err(error) => println!("[term] window {}: cannot resize: {}", window.id(), error.describe()),
                                }
                            }
                            Some(Event::Close) => {
                                println!("[term] window {} closed: this terminal ends", window.id());
                                return 0;
                            }
                            // The panel's menu (K119): a program to start,
                            // which the shell may do - passed on, after the
                            // keys typed before it.
                            Some(Event::Launch(name)) => {
                                keys.flush(|message| sent(taaj::send(shell_keys, message, &[])));
                                let mut message = [0u8; 64];
                                let length = abi::stream::LAUNCH.len() + name.len();
                                if length <= message.len() {
                                    message[..abi::stream::LAUNCH.len()].copy_from_slice(abi::stream::LAUNCH);
                                    message[abi::stream::LAUNCH.len()..length].copy_from_slice(name);
                                    let _ = taaj::send(shell_keys, &message[..length], &[]);
                                    println!("[term] asked to start {}: passed to the shell", core::str::from_utf8(name).unwrap_or("?"));
                                }
                            }
                            // High contrast (K127): the background black.
                            // The text stays its pale grey-blue, 0xE0E8F0 -
                            // next to black as strong as white is, and the
                            // colour the boot tests count the text by - and
                            // so does every cell's, whatever colours it was
                            // written in (K269, `Colours::of`).
                            Some(Event::Contrast(on)) => {
                                colours = Colours::new(format, on);
                                paint(&mut window, &place, &colours, grid, view, shown, &selection);
                                println!("[term] window {}: high contrast {}", window.id(), if on { "on" } else { "off" });
                            }
                            // The screen reader (K127): from now, what is
                            // shown is said.
                            Some(Event::Reader(on)) => {
                                spoken = on.then(Spoken::new);
                                println!("[term] window {}: screen reader {}", window.id(), if on { "on" } else { "off" });
                            }
                            // What the screen reader says (K127), from the
                            // display: said by the voice's thread, which
                            // never makes this loop wait. Empty: stop.
                            Some(Event::Speak(text)) => {
                                if speaker.is_none() {
                                    // SAFETY: as in `main`: the main thread's
                                    // alone, and no reference to it is kept.
                                    speaker = unsafe { (*(&raw mut NAMES)).take() }.and_then(|names| Speaker::start(taaj::services::Services::new(names)));
                                    if speaker.is_none() {
                                        println!("[term] the screen reader has no voice: no names, or no thread");
                                    }
                                }
                                if let Some(speaker) = &speaker {
                                    match core::str::from_utf8(text) {
                                        Ok(text) if !text.is_empty() => speaker.say(text),
                                        _ => speaker.hush(),
                                    }
                                }
                            }
                            // Focus, the other key codes: nothing for a
                            // terminal yet.
                            _ => {}
                        }
                        for &handle in handles {
                            let _ = taaj::close(handle);
                        }
                    }
                    Err(Error::PeerClosed) => {
                        lost = true;
                        break;
                    }
                    Err(_) => return 5,
                }
            }
        }
        if lost {
            // The window server ended - it crashed, or init stopped it
            // for not answering - and the window with it. The text is
            // here: a window on the new one shows it all again.
            drop(window);
            window = match open(link, &place) {
                Some(window) => window,
                None => return 3,
            };
            // A new display starts with high contrast off; it says so if
            // it is turned on again.
            colours = Colours::new(format, false);
            // And with the screen reader off, as high contrast.
            spoken = None;
            paint(&mut window, &place, &colours, grid, view, shown, &selection);
            println!("[term] the display was replaced: {} lines shown again in window {}", grid.rows_used(), window.id());
            continue;
        }
        // Keys typed while the shell read nothing, past what is kept for
        // it (`input::discipline::KEPT_MAX`): said, not lost silently.
        let dropped = discipline.take_dropped();
        if dropped > 0 {
            println!("[term] {dropped} keys dropped: typed while nothing read them, more than are kept");
        }
        // What was shown, said once the output has paused (K127).
        if let Some(text) = spoken.as_mut().and_then(|spoken| spoken.take(taaj::ticks())) {
            window.say(text.as_bytes());
        }
        let mut changed = sync(&mut window.surface(), &place, &colours, grid, view, shown, &selection);
        // The search's bar (K274), over the bottom row - drawn again each
        // time, as the row under it is.
        if let Some(open) = &search {
            changed = changed.union(&bar(&mut window.surface(), &place, &colours, open));
            shown.forget_row(place.rows - 1);
        }
        if !changed.is_empty() {
            if wrote > 0 {
                window.wrote(wrote);
            }
            window.damage(changed);
        }
    }
}

/// The next match of the search (K274) - further back (`older`) or
/// forward from the last one, or from the end if there was none - shown:
/// the view moved to it, and it selected. Said in the log, for the
/// tests and for whoever reads it.
fn find(search: &mut Search, grid: &Grid, view: &mut View, selection: &mut Selection, older: bool) {
    if search.query.is_empty() {
        search.missed = false;
        return;
    }
    let from = search.found.unwrap_or((usize::MAX, 0));
    let from = if search.found.is_none() && !older { (0, usize::MAX) } else { from };
    match grid.find(&search.query, from, older) {
        Some((line, column)) => {
            let (back, row) = grid.view_of(line);
            *view = View { back };
            let end = (column + search.query.len() - 1).min(grid.size().0 - 1);
            *selection = Selection { anchor: (column, row), end: (end, row), dragging: false, any: true };
            search.found = Some((line, column));
            search.missed = false;
            println!("[term] found \"{}\": line {line} of {}, column {column}", search.query.iter().collect::<alloc::string::String>(), grid.lines());
        }
        None => {
            search.missed = true;
            println!("[term] \"{}\" not found {}", search.query.iter().collect::<alloc::string::String>(), if older { "further back" } else { "further on" });
        }
    }
}

/// The search's bar (K274), over the bottom row: what is looked for,
/// inverted, and "not found" if it is not. Returns where it is.
fn bar(surface: &mut Surface, place: &Place, colours: &Colours, search: &Search) -> Rect {
    let row = place.rows - 1;
    let mut text: Vec<char> = "find: ".chars().chain(search.query.iter().copied()).collect();
    if search.missed {
        text.extend("  (not found)".chars());
    }
    for column in 0..place.columns {
        let c = text.get(column).copied().unwrap_or(' ');
        // The cursor at the query's end.
        cell(surface, place, colours, column, row, c, Attr(console::INVERSE), column == 6 + search.query.len(), false);
    }
    Rect::new(place.pad as i32, (place.pad + row * place.cell_height) as i32, (place.columns * place.cell_width) as u32, place.cell_height as u32)
}

/// A link Ctrl+clicked (K274): a path opened by the shell, which chooses
/// the program (`abi::stream::OPEN`); an address copied to the
/// clipboard - TheTaaJ has no browser yet (K235) to open it in.
fn follow(window: &Window, shell_keys: Handle, text: &str, kind: Link) {
    match kind {
        Link::Path => {
            let mut message = [0u8; abi::stream::OPEN.len() + abi::stream::OPEN_PATH_MAX];
            let length = abi::stream::OPEN.len() + text.len();
            if text.len() <= abi::stream::OPEN_PATH_MAX && abi::stream::opened(&[abi::stream::OPEN, text.as_bytes()].concat()).is_some() {
                message[..abi::stream::OPEN.len()].copy_from_slice(abi::stream::OPEN);
                message[abi::stream::OPEN.len()..length].copy_from_slice(text.as_bytes());
                let _ = taaj::send(shell_keys, &message[..length], &[]);
                println!("[term] link {text}: asked the shell to open it");
            } else {
                println!("[term] link {text}: not a path the shell is asked to open");
            }
        }
        Link::Url => match window.copy(text.as_bytes()) {
            Ok(()) => println!("[term] link {text}: copied to the clipboard (there is no browser yet)"),
            Err(error) => println!("[term] link {text}: no browser yet, and not copied: {error:?}"),
        },
    }
}

/// The view moved to `back` lines up the history (K270), no further than
/// there is: what is selected was chosen on what the window showed, so
/// it goes.
fn scroll(view: &mut View, selection: &mut Selection, grid: &Grid, back: usize) {
    let back = back.min(grid.history_len());
    if back != view.back {
        *view = View { back };
        *selection = Selection::default();
    }
}

/// The next message's length. Handles are not part of these messages,
/// but a message may bring some - and one that did not fit would stay
/// at the head of the queue, refused again forever. So they are taken,
/// and closed.
fn receive(channel: Handle, message: &mut [u8]) -> Result<usize, Error> {
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let (n, count) = taaj::receive(channel, message, &mut handles)?;
    for &handle in &handles[..count] {
        let _ = taaj::close(handle);
    }
    Ok(n)
}
