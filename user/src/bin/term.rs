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
//!   5  its names (K127): "audio", for the screen reader's voice,
//!      which the terminal has - the display sends what to say
//!      (`Event::Speak`), and a thread here (`taaj::speaker`) says it;
//!      and "settings.change" (term-13), where the zoom is kept
//!   6  memory init keeps for the text, if it had some
//!   7  its crash record (K148), a page - only for `Hold::find`
//!   8  its hold (K146, k271-crash-1): each other pane's shell's screen
//!      and keys, left with init, taken back by the next terminal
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
use alloc::string::String;
use alloc::vec::Vec;
use console::{font, Attr, Cell, CursorShape, Grid, Report, MAX_COLUMNS, MAX_ROWS};
use gfx::{Format, Rect, Surface};
use gui::glyphs::Glyphs;
use gui::protocol::Event;
use input::discipline::{Discipline, PIECE_MAX};
use input::held::{Held, Sent};
use gui::spoken::Spoken;
use taaj::speaker::Speaker;
use gui::terminal::{Face, Link, Node, Place};
use gui::toolkit::Looks;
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
    /// How each cell is drawn marked (`Mark`'s number): selected -
    /// inverted (K120) - or a match of the search (term-10).
    selected: [[u8; MAX_COLUMNS]; MAX_ROWS],
    cursor: (usize, usize),
    /// A row drawn whole, as text beyond ASCII is (K117): a fingerprint
    /// of what it showed - its characters and marks, its selection, the
    /// cursor on it; 0 for a row drawn a cell at a time.
    rows: [u64; MAX_ROWS],
    /// The grid's `colours_generation` when this was drawn (term-7): a
    /// look naming a 24-bit colour's slot may since name another.
    generation: u32,
    /// The grid's `scrolls` when this was drawn (term-scroll-1): the
    /// next sync moves the drawn rows up by the difference first.
    scrolls: u32,
    /// The cursor's shape as drawn (DECSCUSR, term-27): another asked
    /// for, the cursor's cell is drawn again.
    shape: CursorShape,
}

/// All zeros, so that it takes no room in the program's file: `paint`
/// forgets it (the cursor nowhere) before anything is drawn.
static mut SHOWN: Shown = Shown { cells: [[0; MAX_COLUMNS]; MAX_ROWS], attrs: [[0; MAX_COLUMNS]; MAX_ROWS], selected: [[0; MAX_COLUMNS]; MAX_ROWS], cursor: (0, 0), rows: [0; MAX_ROWS], generation: 0, scrolls: 0, shape: CursorShape::Default };

impl Shown {
    /// Row `row` as if never drawn: the next sync draws it whole (it had
    /// the search's bar over it, K274).
    fn forget_row(&mut self, row: usize) {
        if row < MAX_ROWS {
            self.cells[row] = [u32::MAX; MAX_COLUMNS];
            self.rows[row] = 0;
        }
    }

    /// What was drawn of rows `by..rows` is now drawn `by` rows higher
    /// (its pixels moved: `sync`); the bottom `by` rows as if never
    /// drawn, and the cursor as drawn moved with its row.
    fn shift_up(&mut self, by: usize, rows: usize) {
        let rows = rows.min(MAX_ROWS);
        if by >= rows {
            return;
        }
        self.cells.copy_within(by..rows, 0);
        self.attrs.copy_within(by..rows, 0);
        self.selected.copy_within(by..rows, 0);
        self.rows.copy_within(by..rows, 0);
        for row in rows - by..rows {
            self.forget_row(row);
        }
        self.cursor = match self.cursor {
            (column, row) if row != usize::MAX && row >= by => (column, row - by),
            _ => (usize::MAX, usize::MAX),
        };
    }

    /// Nothing drawn: the next sync draws every cell (a new window).
    fn forget(&mut self) {
        self.cells = [[0; MAX_COLUMNS]; MAX_ROWS];
        self.attrs = [[0; MAX_COLUMNS]; MAX_ROWS];
        self.selected = [[0; MAX_COLUMNS]; MAX_ROWS];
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

/// The machine's settings, changeable (term-13: "settings.change", from
/// the terminal's names), where the zoom is kept; None if it is not
/// there. Only the main thread touches it.
static mut SETTINGS: Option<taaj::Handle> = None;

/// How long the terminal waits for the settings service's first answer,
/// as it starts: 5 s. The service is started near the terminal and must
/// wait for the file service and read its file first; under load that
/// took more than the quarter second this once was, and the terminal
/// opened with one pane and the bitmap font for the whole session
/// (term-wait-1, J95 round 18). Its channel is there before it is, so
/// the request waits in it. Past 5 s the terminal starts as it would
/// have without, and says so.
const SETTING_FIRST_WAIT: u64 = 5 * abi::TICKS_PER_SECOND;

/// Once the service has answered: how long each later ask may take.
const SETTING_WAIT: u64 = abi::TICKS_PER_SECOND;

/// The settings service at this start: 0 not asked yet, 1 it answered, 2
/// it did not answer in SETTING_FIRST_WAIT - then nothing more is asked,
/// so that the waits do not add up (a layout's every pane asks). Only
/// the main thread touches it.
static mut SETTINGS_ANSWERED: u8 = 0;

/// A setting, from the settings service (term-13, 15): Ok(None) if none
/// is kept, Err if the service did not answer (SETTING_FIRST_WAIT the
/// first time, SETTING_WAIT after).
fn setting(settings: Handle, name: &str) -> Result<Option<alloc::string::String>, &'static str> {
    // SAFETY: SETTINGS_ANSWERED is touched by the main thread only.
    let answered = unsafe { *(&raw const SETTINGS_ANSWERED) };
    if answered == 2 {
        return Err("no answer from the settings service");
    }
    let wait = if answered == 1 { SETTING_WAIT } else { SETTING_FIRST_WAIT };
    let (answer, theirs) = taaj::channel_create().map_err(|_| "no channel")?;
    let mut request = alloc::vec![abi::settings::GET];
    request.extend_from_slice(name.as_bytes());
    if taaj::send(settings, &request, &[theirs]).is_err() {
        let _ = taaj::close(theirs);
        let _ = taaj::close(answer);
        return Err("the settings service did not take the request");
    }
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    let started = taaj::ticks();
    let got = taaj::receive_until(answer, &mut reply, &mut [], started + wait);
    let _ = taaj::close(answer);
    let state = if got.is_ok() { 1 } else { 2 };
    if answered == 0 {
        let took = (taaj::ticks() - started) * 1000 / abi::TICKS_PER_SECOND;
        // Said when it was slow, so a late service shows in the log.
        if state == 1 && took >= 250 {
            println!("[term] the settings service answered after {took} ms");
        }
    }
    // SAFETY: as above.
    unsafe { *(&raw mut SETTINGS_ANSWERED) = state };
    match got {
        // Not UTF-8 is as good as nothing: the readers refuse it.
        Ok((n, _)) if n >= 1 && reply[0] == abi::settings::OK => Ok(Some(alloc::string::String::from(core::str::from_utf8(&reply[1..n]).unwrap_or("\u{fffd}")))),
        Ok((n, _)) if n >= 1 && reply[0] == abi::settings::NO_SUCH => Ok(None),
        _ => Err("no answer from the settings service"),
    }
}

/// A setting changed (term-13, 15): told to the settings service, which
/// writes it - whole or not at all - and the terminal not kept waiting
/// for its answer.
fn set_setting(name: &str, value: &str) {
    // SAFETY: SETTINGS is touched by the main thread only.
    let Some(settings) = (unsafe { *(&raw const SETTINGS) }) else { return };
    let Ok((answer, theirs)) = taaj::channel_create() else { return };
    let mut request = alloc::vec![abi::settings::SET];
    request.extend_from_slice(alloc::format!("{name}={value}").as_bytes());
    if taaj::send(settings, &request, &[theirs]).is_err() {
        let _ = taaj::close(theirs);
    }
    // Its answer not waited for: closed, so the service's send fails and
    // costs it nothing.
    let _ = taaj::close(answer);
}

/// The zoom kept (term-13), from the settings service: the face to start
/// in, and what was read, logged - a value missing, refused or clamped
/// gives the bitmap font or the nearer end, never a crash.
fn kept_zoom(settings: Handle) -> Face {
    let text = match setting(settings, gui::terminal::ZOOM_SETTING) {
        Ok(Some(text)) => text,
        // None kept: the default, quietly.
        Ok(None) => return Face::Bitmap,
        Err(why) => {
            println!("[term] zoom: {why}: the bitmap font");
            return Face::Bitmap;
        }
    };
    let text = text.as_str();
    match gui::terminal::read_zoom(text) {
        gui::terminal::ZoomRead::Kept(face) => face,
        gui::terminal::ZoomRead::Clamped(face) => {
            println!("[term] zoom: {}={} is past the sizes there are: {}", gui::terminal::ZOOM_SETTING, text.trim(), gui::terminal::zoom_setting(face));
            face
        }
        gui::terminal::ZoomRead::Refused(why) => {
            // Shown escaped: the value is the file's, not ours.
            println!("[term] zoom: {}={:?} refused ({why}): the bitmap font", gui::terminal::ZOOM_SETTING, text);
            Face::Bitmap
        }
    }
}

/// The panes' layout kept (term-15), for a terminal started on purpose:
/// None for one pane, nothing kept, or a value refused (logged, never a
/// crash) - the terminal then opens with one pane, as before.
fn kept_layout(settings: Handle) -> Option<(Vec<Node>, usize)> {
    let text = match setting(settings, gui::terminal::LAYOUT_SETTING) {
        Ok(Some(text)) => text,
        Ok(None) => return None,
        Err(why) => {
            println!("[term] layout: {why}: one pane");
            return None;
        }
    };
    match gui::terminal::read_layout(&text, PANES_MAX) {
        Ok((tabs, current)) if tabs.iter().map(|tab| tab.panes().len()).sum::<usize>() > 1 => Some((tabs, current)),
        Ok(_) => None,
        Err(why) => {
            println!("[term] layout: {}={:?} refused ({why}): one pane", gui::terminal::LAYOUT_SETTING, text);
            None
        }
    }
}

/// Each pane's directory kept (term-18), panes 0 to `count`-1: None for
/// one not kept, or one `directory_of` refuses (logged by its pane's
/// number only - a directory may be private, and the log is everyone's).
fn kept_directories(settings: Handle, count: usize) -> Vec<Option<String>> {
    (0..count)
        .map(|pane| match setting(settings, &gui::terminal::directory_setting(pane)) {
            Ok(Some(text)) if text.is_empty() => None,
            Ok(Some(text)) => {
                let kept = abi::stream::directory_of(text.as_bytes()).map(String::from);
                if kept.is_none() {
                    println!("[term] layout: pane {pane}'s directory kept is not one a shell is told: refused");
                }
                kept
            }
            _ => None,
        })
        .collect()
}

/// The zoom kept for the next start (term-13).
fn keep_zoom(face: Face) {
    set_setting(gui::terminal::ZOOM_SETTING, &gui::terminal::zoom_setting(face));
}

/// How long the terminal waits for the file service to answer for a
/// font, in ticks: not long - it must go on drawing if the service is
/// the thing that is stuck. A font not read is a box, and is asked for
/// again later.
const FONT_PATIENCE: u64 = 200;

/// How long nothing must come before the style faces are loaded
/// (term-14): a tenth of a second - between a burst of output or keys and
/// the next, so loading them never delays what is being drawn.
const STYLE_IDLE: u64 = abi::TICKS_PER_SECOND / 10;

/// Whether text was drawn in a style whose face is still to be loaded.
fn styles_wanted() -> bool {
    // SAFETY: GLYPHS, main thread only; a shared look, no other
    // reference held.
    unsafe { (*(&raw const GLYPHS)).as_ref() }.is_some_and(Glyphs::styles_wanted)
}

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


/// The colours, in the screen's format.
struct Colours {
    text: u32,
    background: u32,
    /// The palette's own colours (`gui::terminal::palette`, term-4): what
    /// a program's colours are worked out against.
    palette: gui::terminal::Palette,
    /// The window's pixels' format: a glyph's edges are mixed in it.
    format: Format,
    /// High contrast (K127, entry 240): the text and background above
    /// for every cell, whatever colours a program asked for (K269) -
    /// only inverse is kept, as it is how a program shows a selection or
    /// a status line.
    contrast: bool,
    /// A match of the search that is not the one found (term-10): dark
    /// ink on yellow, as browsers and editors show them.
    found_ink: u32,
    found_paper: u32,
}

/// How a cell is marked when it is drawn (term-10).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mark {
    None = 0,
    /// Selected (K120), or the match the search found: inverted.
    Selected = 1,
    /// Another match of the search in sight (K274): highlighted.
    Match = 2,
}

/// The search's matches in sight (term-10): each a row, its cells
/// `start..end`, and whether it is the rest of a match begun on a row
/// above (a match across a wrapped line, K274: drawn on each row,
/// counted once). Empty with no search open.
#[derive(Default)]
struct Matches {
    cells: Vec<(usize, usize, usize, bool)>,
}

impl Matches {
    /// Every match of `search`'s query on the rows `view` shows.
    fn of(grid: &Grid, view: View, search: Option<&Search>) -> Matches {
        let mut cells = Vec::new();
        let Some(search) = search.filter(|search| !search.query.is_empty()) else { return Matches { cells } };
        let (_, rows) = grid.size();
        // Row r of view `back` shows line history - back + r.
        let first = grid.history_len() - view.back.min(grid.history_len());
        for row in 0..rows {
            grid.matches_on(&search.query, first + row, |start, end, above| cells.push((row, start, end, above)));
        }
        Matches { cells }
    }

    fn contains(&self, column: usize, row: usize) -> bool {
        self.cells.iter().any(|&(r, start, end, _)| r == row && (start..end).contains(&column))
    }

    /// How many matches are in sight: one across a wrap counted once - or
    /// not at all if only its rest is in sight, its start above the top.
    fn count(&self) -> usize {
        self.cells.iter().filter(|&&(_, _, _, above)| !above).count()
    }
}

/// What marks the cells: the selection, and the search's matches.
struct Marks<'a> {
    selection: &'a Selection,
    matches: &'a Matches,
    /// The link under the pointer (term-8): row, cells `start..end`.
    link: Option<(usize, usize, usize)>,
    /// A blinking cursor in its hidden half (k269-reports-1).
    cursor_off: bool,
}

impl Marks<'_> {
    /// Whether the cell is in the link under the pointer (term-8): drawn
    /// underlined.
    fn on_link(&self, column: usize, row: usize) -> bool {
        self.link.is_some_and(|(r, start, end)| r == row && (start..end).contains(&column))
    }

    fn at(&self, column: usize, row: usize) -> Mark {
        if self.selection.contains(column, row) {
            Mark::Selected
        } else if self.matches.contains(column, row) {
            Mark::Match
        } else {
            Mark::None
        }
    }
}

impl Colours {
    /// The colours for the user's looks (K127 high contrast, K231 the
    /// light theme): high contrast, when on, wins (`gui::terminal::palette`).
    fn new(format: Format, looks: Looks) -> Colours {
        let palette = gui::terminal::palette(looks.contrast, looks.light);
        let (t, b) = (palette.text, palette.background);
        let (found_ink, found_paper) = (format.pixel(0, 0, 0), format.pixel(255, 230, 80));
        Colours { text: format.pixel(t.0, t.1, t.2), background: format.pixel(b.0, b.1, b.2), palette, format, contrast: looks.contrast, found_ink, found_paper }
    }

    /// A cell's ink and paper (K269): its colours - or the terminal's own,
    /// for the default and in high contrast - swapped if it is inverse,
    /// and swapped again if it is selected.
    /// `grid` reads a 24-bit colour from its slot (term-7); with none,
    /// the terminal's own colours.
    /// A match of the search (term-10) is dark on yellow - in high
    /// contrast, inverted as a selection is: no colours there.
    fn of(&self, grid: Option<&Grid>, attr: Attr, mark: Mark) -> (u32, u32) {
        if mark == Mark::Match && !self.contrast {
            return (self.found_ink, self.found_paper);
        }
        let selected = mark != Mark::None;
        let (ink, paper) = if self.contrast {
            (self.text, self.background)
        } else {
            let pixel = |(r, g, b): (u8, u8, u8)| self.format.pixel(r, g, b);
            let ink = match grid.map_or(console::Colour::Default, |grid| grid.foreground(attr)) {
                console::Colour::Default => self.text,
                colour => pixel(colour.rgb(self.palette.text)),
            };
            let paper = match grid.map_or(console::Colour::Default, |grid| grid.background(attr)) {
                console::Colour::Default => self.background,
                colour => pixel(colour.rgb(self.palette.background)),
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
/// The arrows' codes (Linux's): with Ctrl+Shift, the keys to another
/// pane (term-9).
const KEY_UP: u16 = 103;
const KEY_LEFT: u16 = 105;
const KEY_RIGHT: u16 = 106;
const KEY_DOWN: u16 = 108;
/// The keypad in the application's form (DECKPAM, term-6): each key's
/// code and the letter after `ESC O` that xterm sends for it. The
/// keypad's Enter (96) and `/` (98) have codes of their own (the input
/// crate's `evdev::from_scancode`, after set 1's 0xE0): sent as `ESC O M`
/// and `ESC O o` since term-12 (term-6 had thought they came as the main
/// keys' codes).
const KEYPAD_APPLICATION: [(u16, u8); 16] = [
    (82, b'p'), (79, b'q'), (80, b'r'), (81, b's'), (75, b't'), (76, b'u'), (77, b'v'),
    (71, b'w'), (72, b'x'), (73, b'y'), (83, b'n'), (KEY_KP_PLUS, b'k'), (KEY_KP_MINUS, b'm'), (55, b'j'),
    (96, b'M'), (98, b'o'),
];
/// Ctrl+Shift+F: find (K274).
const KEY_F: u16 = 33;
/// Ctrl+Shift+T a new tab, Ctrl+Shift+D a pane beside, Ctrl+Shift+W the
/// pane closed (K271).
const KEY_T: u16 = 20;
const KEY_D: u16 = 32;
const KEY_W: u16 = 17;
/// Ctrl+Shift+E: the pane with the keys split, the new one below (term-4).
const KEY_E: u16 = 18;

/// A search through the output and the history (K274): what is being
/// looked for, as typed after Ctrl+Shift+F, and where it was last found
/// (a line of `Grid::lines`, a column) - shown selected.
#[derive(Default)]
struct Search {
    query: Vec<char>,
    found: Option<(usize, usize)>,
    /// Looked for, and not there (any more, that way).
    missed: bool,
    /// How many matches there are, and which the found one is
    /// (term-find-count-1): counted again after each find - a key typed,
    /// Enter, Up or Down - for the bar's "3 of 12". None before anything
    /// is looked for. Output that arrives while the bar is open is
    /// counted again RECOUNT_WAIT after it (k274-fold-1; at the next key
    /// before).
    count: Option<console::Count>,
    /// When the count is next to be counted again, if output came since
    /// (k274-fold-1).
    recount_due: Option<u64>,
}

/// How long after output arrives the find bar's count is counted again
/// (k274-fold-1): a tenth of a second, so that a flood of output while
/// the bar is open costs a count ten times a second, not one a piece -
/// and the last of it is counted all the same, at the terminal's wait's
/// deadline.
const RECOUNT_WAIT: u64 = abi::TICKS_PER_SECOND / 10;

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

/// Redraws one cell in its colours and style (K269), with the cursor in
/// the shape the program asked for if it is there (term-27) - and
/// inverted if it is `selected`.
#[allow(clippy::too_many_arguments)]
fn cell(surface: &mut Surface, place: &Place, colours: &Colours, grid: Option<&Grid>, column: usize, row: usize, c: char, attr: Attr, cursor: Option<CursorShape>, mark: Mark) {
    let (x0, y0) = (place.pad + column * place.cell_width, place.pad + row * place.cell_height);
    let (ink, paper) = colours.of(grid, attr, mark);
    // A block cursor (DECSCUSR 1, 2): the cell inverted - its character
    // in the paper's colour on the ink's.
    let (ink, paper) = if cursor == Some(CursorShape::Block) { (paper, ink) } else { (ink, paper) };
    // The line under the glyph is the terminal's own cursor only; the
    // other shapes are drawn over the cell below.
    let line = cursor == Some(CursorShape::Default);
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
        lines(surface, place, x0, y0, attr, line, ink);
    } else {
        bitmap(surface, place, x0, y0, ascii, attr, line, ink);
    }
    if let Some(shape @ (CursorShape::Underline | CursorShape::Bar)) = cursor {
        cursor_line(surface, place, x0, y0, shape == CursorShape::Bar, ink);
    }
}

/// An underline or a bar cursor (DECSCUSR 3-6, term-27) over the cell at
/// (x0, y0), in `ink`: where `gui::terminal::cursor_line` says. Drawn
/// steady - the terminal has no timer to blink it with (the blinking
/// numbers are kept by the grid all the same, `Grid::cursor_style`).
fn cursor_line(surface: &mut Surface, place: &Place, x0: usize, y0: usize, bar: bool, ink: u32) {
    let (x, y, width, height) = gui::terminal::cursor_line(bar, place.cell_width, place.cell_height, place.scale);
    surface.fill(Rect::new((x0 + x) as i32, (y0 + y) as i32, width as u32, height as u32), ink);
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
fn sync(surface: &mut Surface, place: &Place, colours: &Colours, grid: &Grid, view: View, shown: &mut Shown, marks: &Marks) -> Rect {
    let (columns, rows) = grid.size();
    // The cursor where the program left it - not drawn if it hid it, nor
    // while the view is up in the history (K270): there it is below.
    // Nor in a blinking cursor's hidden half (k269-reports-1).
    let cursor = if grid.cursor_shown() && view.back == 0 && !marks.cursor_off { grid.cursor() } else { (usize::MAX, usize::MAX) };
    // Its shape (DECSCUSR, term-27): when it changes, the cells it was
    // drawn in and is to be drawn in are forgotten, so the comparison
    // below draws both again - the cursor may have moved in the same
    // write. (A row beyond ASCII has the shape in its fingerprint.)
    let shape = grid.cursor_style().0;
    if shown.shape != shape {
        shown.shape = shape;
        for (column, row) in [shown.cursor, cursor] {
            if column < MAX_COLUMNS && row < MAX_ROWS {
                shown.cells[row][column] = u32::MAX;
            }
        }
    }
    // 24-bit colours' slots freed and maybe taken again (term-7): a look
    // that is the same number may be another colour - all drawn again.
    if shown.generation != grid.colours_generation() {
        shown.forget();
        shown.generation = grid.colours_generation();
    }
    let mut changed = Rect::default();
    // A scroll since the last sync (term-scroll-1): what is drawn moved
    // up as the rows did, and the record of it with it - then only the
    // new rows differ, not every cell whose row's text changed. 300
    // lines of differing text cost the terminal 55 ms drawn cell by
    // cell, 8 ms when each line was the last one again. Never wrong: the
    // record still says what each drawn row shows, and the comparison
    // below draws whatever else changed. Not while the view is up in the
    // history (K270), which a scroll does not move.
    // And only where it saves drawing: when more rows would match the
    // record moved than left as they are. Output of the same line again
    // and again matches as it is; moving it then cost the terminal more
    // and made the display compose the whole pane (term-scroll-1's
    // measurements). Characters and looks are compared, not marks: a
    // choice of the cheaper way, which is right either way.
    let moved = grid.scrolls().wrapping_sub(shown.scrolls) as usize;
    shown.scrolls = grid.scrolls();
    let matches = |grid_row: usize, shown_row: usize| {
        (0..columns).all(|column| {
            let (cell, attr) = grid.shown(0, column, grid_row);
            let c = match cell {
                Cell::Char { c, .. } => c as u32,
                Cell::WideTail => ' ' as u32,
            };
            shown.cells[shown_row][column] == c && shown.attrs[shown_row][column] == attr.0
        })
    };
    let worth_it = || (0..rows - moved).filter(|&row| matches(row, row + moved)).count() > (0..rows).filter(|&row| matches(row, row)).count();
    if view.back == 0 && moved > 0 && moved < rows && worth_it() {
        let area = Rect::new(place.pad as i32, place.pad as i32, (columns * place.cell_width) as u32, (rows * place.cell_height) as u32);
        surface.move_up(area, (moved * place.cell_height) as u32);
        shown.shift_up(moved, rows);
        changed = area;
    }
    for row in 0..rows {
        // Beyond ASCII (K117): the row drawn whole, if it is not as it
        // was - its clusters shaped, in the order they are shown.
        if !grid.shown_row_is_plain(view.back, row) {
            let print = fingerprint(grid, view, row, (cursor.1 == row).then_some((cursor.0, shape)), marks);
            if shown.rows[row] != print {
                draw_row(surface, place, colours, grid, view, row, (cursor.1 == row).then_some((cursor.0, shape)), marks);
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
            // The link under the pointer, with Ctrl held (term-8):
            // underlined - a look that differs, so drawn again.
            let attr = if marks.on_link(column, row) { Attr(attr.0 | console::UNDERLINE) } else { attr };
            let here = (column, row);
            // A cell is stale if its character changed, or its look
            // (K269), or if the cursor arrived or left, or the selection
            // did (K120).
            let mark = marks.at(column, row);
            if shown.cells[row][column] != c as u32 || shown.attrs[row][column] != attr.0 || (here == cursor) != (here == shown.cursor) || shown.selected[row][column] != mark as u8 {
                cell(surface, place, colours, Some(grid), column, row, c, attr, (here == cursor).then_some(shape), mark);
                shown.cells[row][column] = c as u32;
                shown.attrs[row][column] = attr.0;
                shown.selected[row][column] = mark as u8;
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
fn fingerprint(grid: &Grid, view: View, row: usize, cursor: Option<(usize, CursorShape)>, marks: &Marks) -> u64 {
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
        add((marks.at(column, row) as u64) << 40 | 0x1_0000_0000);
    }
    add(cursor.map_or(u64::MAX, |(c, shape)| c as u64 | (shape as u64) << 48));
    hash | 1
}

/// A row with text beyond ASCII, drawn whole (K117): its characters and
/// their marks laid out by `gui::glyphs::line` - clusters shaped across
/// their cells, Hebrew and Arabic right to left - each cluster inverted
/// if any of its cells is selected, and the cursor's line under the
/// cluster it is on. Each cluster in the colours and the style of its
/// first cell (K269). (Drawn plain until night-b8: term-14's faces were
/// never asked for, as a row with `é` in it comes here, not to `cell`.)
#[allow(clippy::too_many_arguments)]
fn draw_row(whole: &mut Surface, place: &Place, colours: &Colours, grid: &Grid, view: View, row: usize, cursor: Option<(usize, CursorShape)>, marks: &Marks) {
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
    // A cluster selected if any of its cells is; else a match if any is.
    let selected = |item: &gui::glyphs::Item| (0..item.cells).map(|k| marks.at(cells[item.start] + k, row)).min_by_key(|&mark| match mark {
        Mark::Selected => 0,
        Mark::Match => 1,
        Mark::None => 2,
    }).unwrap_or(Mark::None);
    // A cluster's look: its first cell's (K269).
    let look = |item: &gui::glyphs::Item| colours.of(Some(grid), grid.shown(view.back, cells[item.start], row).1, selected(item));
    for item in &line.items {
        let (_, paper) = look(item);
        if paper != colours.background {
            surface.fill(Rect::new(x_of(item.cell) as i32, y0 as i32, (item.cells * place.cell_width) as u32, place.cell_height as u32), paper);
        }
    }
    for column in line.cells..columns {
        let (_, paper) = colours.of(Some(grid), grid.shown(view.back, column, row).1, marks.at(column, row));
        if paper != colours.background {
            surface.fill(Rect::new(x_of(column) as i32, y0 as i32, place.cell_width as u32, place.cell_height as u32), paper);
        }
    }
    let ink = |item: &gui::glyphs::Item| look(item).0;
    let attr = |item: &gui::glyphs::Item| grid.shown(view.back, cells[item.start], row).1;
    // Each item's, by the cell it is drawn at: what the ASCII ones' own
    // drawing is told is where, not which.
    let mut attrs: Vec<Attr> = alloc::vec![Attr(0); columns];
    for item in line.items.iter().filter(|item| item.cell < columns) {
        attrs[item.cell] = attr(item);
    }
    if let Some(glyphs) = glyphs(place) {
        glyphs.draw_line_styled(
            surface,
            &colours.format,
            &line,
            (0, y0 as i32),
            (place.cell_width as u32, place.cell_height as u32),
            columns,
            &ink,
            &|item| (attr(item).bold(), attr(item).italic()),
            &mut |surface: &mut Surface, x: i32, byte: u8, ink: u32| bitmap(surface, place, x as usize, y0, byte, attrs[x as usize / place.cell_width], false, ink),
        );
    }
    // The underlines, under every cell of a cluster, as `cell` draws them.
    for item in line.items.iter().filter(|item| attr(item).underline()) {
        for column in item.cell..(item.cell + item.cells).min(columns) {
            match place.face {
                Face::Bitmap => bitmap(surface, place, x_of(column), y0, b' ', Attr(console::UNDERLINE), false, ink(item)),
                Face::Vector(_) => lines(surface, place, x_of(column), y0, Attr(console::UNDERLINE), false, ink(item)),
            }
        }
    }
    // The cursor: under the cluster of the character in its cell, or in
    // its own cell past the text - in the shape asked for (term-27).
    if let Some((column, shape)) = cursor {
        let at = match cells.iter().position(|&c| c == column) {
            Some(n) => line.item_of(n).map_or(column, |item| item.cell),
            None => column,
        };
        let on = (at < columns).then(|| line.items.iter().find(|i| i.cell == at)).flatten();
        let (ink, paper) = match on {
            Some(item) => look(item),
            None => colours.of(Some(grid), grid.shown(view.back, at.min(columns - 1), row).1, marks.at(at, row)),
        };
        let x = x_of(at.min(columns - 1));
        match shape {
            CursorShape::Default => match place.face {
                Face::Bitmap => bitmap(surface, place, x, y0, b' ', Attr(0), true, ink),
                Face::Vector(_) => lines(surface, place, x, y0, Attr(0), true, ink),
            },
            CursorShape::Underline | CursorShape::Bar => cursor_line(surface, place, x, y0, shape == CursorShape::Bar, ink),
            // A block over a cluster already shaped and drawn: its cells'
            // pixels inverted - the paper made the ink and the rest the
            // paper - over the whole cluster (a wide character's two
            // cells), as `cell` draws a block in one. A glyph's smoothed
            // edge comes out solid: one cell, briefly, is worth no more.
            CursorShape::Block => {
                let cells_wide = on.map_or(1, |item| item.cells.max(1)).min(columns - at.min(columns - 1));
                for dy in 0..place.cell_height {
                    for dx in 0..cells_wide * place.cell_width {
                        let (px, py) = ((x + dx) as i32, (y0 + dy) as i32);
                        if let Some(pixel) = surface.get(px, py) {
                            surface.put(px, py, if pixel == paper { ink } else { paper });
                        }
                    }
                }
            }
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

/// The whole window drawn again: the background everywhere (the pads
/// round the cells are never drawn by a cell), the tabs' bar when there
/// is more than one tab (K271), the line between panes, then every cell
/// of the tab shown.
fn paint(window: &mut Window, place: &Place, colours: &Colours, panes: &mut [Pane], tabs: &[Node], current: usize, focus: usize) {
    let (width, height) = (window.width(), window.height());
    let mut surface = window.surface();
    surface.fill(Rect::new(0, 0, width, height), colours.background);
    let arranged = gui::terminal::arrange(place, tabs.len(), &tabs[current]);
    // What the tab shown wrote has now been seen (term-tabs-1): cleared
    // here, where every switch of tab (keys, a click on the bar, a tab
    // closed) ends up, so no way to a tab can leave its mark on.
    for p in tabs[current].panes() {
        panes[p].unseen = false;
    }
    if arranged.bar.is_some() {
        // Each tab's number and how many shells it holds; the one shown
        // inverted, the pane with the keys' tab underlined, one with
        // output not yet seen marked (term-tabs-1).
        for (n, tab) in tabs.iter().enumerate() {
            // Named by the title of its pane with the keys, or its first
            // (term-17); else what it holds.
            let held = tab.panes();
            let named = if held.contains(&focus) { focus } else { held[0] };
            let unseen = held.iter().any(|&p| panes[p].unseen);
            let name = gui::terminal::tab_label(n + 1, panes[named].title.as_deref(), held.len() > 1, unseen, TAB_CELLS);
            let look = if n == current { console::INVERSE } else { 0 } | if tab.contains(focus) { console::UNDERLINE } else { 0 };
            for (k, c) in name.chars().take(TAB_CELLS).enumerate() {
                let column = n * TAB_CELLS + k;
                if column < place.columns {
                    cell(&mut surface, place, colours, None, column, 0, c, Attr(look), None, Mark::None);
                }
            }
        }
    }
    // A line between panes, in the middle of the two pads' gap: down
    // between panes side by side, across between one above another.
    let thick = place.scale.max(1) as u32;
    for line in &arranged.lines {
        let across = line.height == 1;
        let line = if across { Rect::new(line.x, line.y - thick as i32 / 2, line.width, thick) } else { Rect::new(line.x - thick as i32 / 2, line.y, thick, line.height) };
        surface.fill(line, colours.text);
    }
    for p in tabs[current].panes() {
        panes[p].shown.forget();
        sync_pane(&mut surface, colours, &mut panes[p]);
    }
    drop(surface);
    window.damage(Rect::new(0, 0, width, height));
}

/// Pasted text (K120): read from the read-only `memory` the display
/// handed over (then closed), and typed in as if by the keyboard - the
/// line discipline's (`Discipline::paste`): lines sent whole, shown as
/// they go in. A shell whose queue is full is waited for, a second at
/// most for each piece, as a program waits for its screen: a long paste
/// is more than the held keys could keep.
///
/// `bracketed` (term-16): between ESC [ 200 ~ and ESC [ 201 ~, sent as
/// keys through the discipline (`Discipline::paste_bracketed`).
fn paste(memory: Handle, length: u32, shell_keys: Handle, discipline: &mut Discipline, bracketed: bool, echo: &mut impl FnMut(&[u8])) {
    let size = taaj::memory_size(memory).unwrap_or(0);
    let length = (length as usize).min(size as usize).min(gui::protocol::CLIPBOARD_MAX as usize);
    // Copied, not mapped (memrw-2, K281): a paste is at most
    // CLIPBOARD_MAX bytes, one MEMORY_READ; a mapping's unmap flushed
    // its pages for each paste.
    let mut text = alloc::vec![0u8; length];
    if taaj::memory_read_or_map(memory, 0, &mut text).is_ok() {
        let text = &text[..];
        let mut send = |piece: &[u8]| {
            let started = taaj::ticks();
            while let Err(Error::QueueFull) = taaj::send(shell_keys, piece, &[]) {
                if taaj::ticks() - started > abi::TICKS_PER_SECOND {
                    break;
                }
                taaj::yield_now();
            }
        };
        if bracketed {
            discipline.paste_bracketed(text, echo, &mut send);
        } else {
            discipline.paste(text, echo, &mut send);
        }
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
        return run(None, shell_keys, text, place, grid, false, None, None, Vec::new(), None);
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
    // The settings, for the zoom kept (term-13): looked up in the same
    // names, which stay the voice's.
    // SAFETY: NAMES and SETTINGS, main thread only, before `run`.
    let settings = unsafe { *(&raw const NAMES) }.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
    // SAFETY: as above: main thread only, before `run`.
    // SAFETY: as above.
    unsafe { *(&raw mut SETTINGS) = settings };
    // A kept size too big for this window starts at the largest that
    // leaves a usable grid (K272, `fitting`); the setting itself stays,
    // for the next start on a bigger screen.
    let place = match settings.map(kept_zoom).map(|kept| (kept, gui::terminal::fitting(&place, kept, (font::WIDTH, font::HEIGHT), MAX_COLUMNS, MAX_ROWS))) {
        Some((kept, face)) if face != place.face => {
            if face != kept {
                println!("[term] zoom kept: {} leaves too little of this window: {}", gui::terminal::zoom_setting(kept), gui::terminal::zoom_setting(face));
            }
            let zoomed = gui::terminal::zoomed(&place, face, (font::WIDTH, font::HEIGHT), MAX_COLUMNS, MAX_ROWS);
            match face {
                Face::Bitmap => {}
                Face::Vector(size) => println!("[term] zoom kept: DejaVu Sans Mono {size} pixels per em, cells {}x{}, {}x{}", zoomed.cell_width, zoomed.cell_height, zoomed.columns, zoomed.rows),
            }
            zoomed
        }
        _ => place,
    };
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
    let grid: &'static mut Grid = match kept {
        // SAFETY: a mapping at least as big as a Grid, page-aligned,
        // this process's alone while it runs; and every field of Grid is
        // a plain integer, so whatever bytes are there are *a* Grid -
        // whether one to trust is `adopt`'s question, below.
        Some(base) => unsafe { &mut *base.cast::<Grid>() },
        // SAFETY: the only reference to GRID, taken once; one thread.
        None => unsafe { (&raw mut GRID).as_mut() }.expect("a static is never null"),
    };
    // Taken over at the size it was kept at, which `adopt` checks is a
    // sound one - the terminal may have been zoomed (K272) or split into
    // panes (K271), its first grid then smaller than the window - and
    // then made the window's, as a resize keeps text.
    let (kept_columns, kept_rows) = grid.size();
    // Written by a terminal that laid a grid out otherwise (term-7: the
    // layout word, first in the grid): not read as this one's - a blank
    // screen, said - and the panes' text after it, whose place depends
    // on the grid's size, not read either.
    let foreign = restarted && grid.layout() != console::LAYOUT;
    if foreign {
        println!("[term] the kept text is in a layout this terminal does not know ({:#x}, not {:#x}): starting with a blank screen", grid.layout(), console::LAYOUT);
    }
    let found = kept.is_some() && !foreign && grid.adopt(kept_columns, kept_rows);
    if found {
        grid.resize(place.columns, place.rows);
    } else {
        grid.reset(place.columns, place.rows);
    }
    let kept_lines = if found { grid.rows_used() } else { 0 };
    grid.write_all(&early[..early_length], &mut |_| {});
    if kept_lines > 0 {
        println!("[term] the text on the screen was kept: {kept_lines} lines shown again");
    }
    // The rest of init's memory, after the first pane's grid: the other
    // panes' text, kept through a crash (term-4, `Kept`).
    // SAFETY: the mapping is KEPT_SIZE bytes (it held a Grid, checked to
    // fit, and init made it KEPT_SIZE); this slice is past the grid's
    // bytes, so it and `grid` never overlap; this thread's alone.
    let store = kept.map(|base| unsafe { core::slice::from_raw_parts_mut(base.cast::<u8>().add(KEPT_GRID), abi::display::KEPT_SIZE as usize - KEPT_GRID) });
    let store = store.map(|store| {
        if foreign {
            store[..KEPT_MAGIC.len()].fill(0);
        }
        store
    });
    // The panes' layout kept in the settings (term-15): for a terminal
    // started on purpose only - one restarted after a crash has its own,
    // with the text, in init's memory (term-4).
    let layout = if restarted { None } else { settings.and_then(kept_layout) };
    // The scrollback past init's memory (k270-more-1), for every pane;
    // and its changes, watched (k270-more-2): taken at once.
    if let Some(settings) = settings {
        SCROLLBACK.store(kept_scrollback(settings), core::sync::atomic::Ordering::Relaxed);
        // SAFETY: main thread only, before `run`.
        unsafe { *(&raw mut SCROLLBACK_WATCH) = watch_scrollback(settings) };
    }
    // And each pane's directory (term-18), for the new shells asked.
    let directories = match (&layout, settings) {
        (Some((tabs, _)), Some(settings)) => kept_directories(settings, tabs.iter().map(|tab| tab.panes().len()).sum()),
        _ => Vec::new(),
    };
    // Its hold (k271-crash-1): the other panes' shells, left with init
    // by the terminal before this one, and where this one leaves them.
    // Asked what is held only when a terminal ran before this one: at
    // the first start (init's memory blank) nothing can be, and init,
    // still starting the other services, would answer late. With no
    // memory kept, whether one ran is not known: asked.
    let shells = Shells::find(restarted || kept.is_none());
    run(Some(link), shell_keys, text, place, grid, restarted, store.map(|store| Kept { store, histories: [const { None }; KEPT_SLOTS] }), layout, directories, shells)
}

/// Where the other panes' text starts in init's kept memory: after the
/// first pane's grid, on a 64-byte boundary.
const KEPT_GRID: usize = (core::mem::size_of::<Grid>() + 63) & !63;
/// What is kept besides the first grid: a header (the tabs' shapes,
/// which tab was shown, how many panes) and a slot of text for each
/// other pane. Room enough for each to keep a screen and a good part of
/// its history (about 200 KiB each).
const KEPT_HEADER: usize = 256;
const KEPT_SLOTS: usize = PANES_MAX - 1;
/// After the header, each pane's line discipline - the first pane's
/// too (m8-small-1): its mode and its half-typed line
/// (`gui::terminal::write_typed`), on a 64-byte boundary. The slots
/// follow.
const KEPT_TYPED_EACH: usize = gui::terminal::typed_size(input::discipline::LINE_MAX);
const KEPT_TYPED: usize = (PANES_MAX * KEPT_TYPED_EACH + 63) & !63;
const _: () = assert!(abi::display::KEPT_SIZE as usize - KEPT_GRID >= KEPT_HEADER + KEPT_TYPED + KEPT_SLOTS * 64 * 1024);
/// Room left over in init's kept memory (term-24): at least this much
/// must stay free after the first grid, the header and the slots, so that
/// a grid that grows past it fails the build, here, and not a boot -
/// with time to decide (a bigger KEPT_SIZE, smaller slots) before the
/// room is gone. With term-24 (a grid of 1,543,680 bytes, 3 slots of
/// 64 KiB) about 348 KiB was free; k270-budget-1 gave 251 KiB of it to
/// the history (a grid of 1,816,312 bytes), so 82 KiB is free now, and
/// 64 KiB must stay.
const KEPT_MARGIN: usize = 64 * 1024;
const _: () = assert!(abi::display::KEPT_SIZE as usize >= KEPT_GRID + KEPT_HEADER + KEPT_TYPED + KEPT_SLOTS * 64 * 1024 + KEPT_MARGIN, "the kept terminal layout leaves less than KEPT_MARGIN of init's kept memory free");
/// Says the header and the slots are whole (and, "2", written after
/// term-7's bigger grid: before, they began 16 KiB nearer; "3",
/// k271-crash-1: the header's end holds each pane's name in the hold;
/// "4", m8-small-1: each pane's line discipline after the header, the
/// slots after that; "5", small-term-1: each slot's text after
/// `console::Grid::kept_slot`'s header, its first line's number):
/// cleared while they are written, so a crash in the middle leaves
/// nothing to trust, not half.
const KEPT_MAGIC: &[u8; 4] = b"TPN5";
/// The header's last bytes (k271-crash-1): for each kept pane, in
/// order, the number its shell is left with init under (`Shells`), four
/// bytes little-endian; 0 for none.
const KEPT_IDS: usize = 4 * KEPT_SLOTS;
/// How often, at most, the other panes' text is written there: their
/// lines are copied out whole, so not after every piece of output - a
/// crash loses at most this much of their newest text (the first
/// pane's grid is the kept memory itself, and loses nothing).
const KEPT_EVERY: u64 = 50;

/// The other panes through a crash (term-4). The first pane's grid lives
/// in init's kept memory (K115) and is the same grid after a restart;
/// the others are on the heap, so their text is copied - as lines of
/// UTF-8 with their colours and styles as SGR (term-28,
/// `console::Grid::kept_text`; text alone before it) - into the rest of
/// that memory, with the tabs' shapes. A restarted terminal puts the
/// text back in each pane's grid (through the grid's own parser), and
/// the tabs as they were. Each pane's shell is taken back from init
/// (`Shells`, k271-crash-1), and goes on; one that is not there (no
/// hold, or one the crashed terminal had not left yet) is a new shell
/// asked of the first, as before. And each pane's line discipline
/// (m8-small-1): its mode and its half-typed line, put back with it.
struct Kept {
    store: &'static mut [u8],
    /// Each other pane's history past its slot (small-term-1, K270):
    /// memory of the terminal's own, left with init in its hold
    /// (`gui::terminal::history_name`), so it outlives a crash as the
    /// pane's shell does. None without a hold (the slot alone, as
    /// before), or until the pane first needs one.
    histories: [Option<History>; KEPT_SLOTS],
}

/// How much of a pane's history is kept with init besides its slot:
/// `console::Grid::kept_rows` - the rows gone into the history, never
/// the screen's, numbered, with their colours and styles as SGR - about
/// the grid's whole history of plain text (its 960 KiB, a byte a
/// character) and many of its coloured rows. 3 MiB for the three panes,
/// made only as each pane is first written down.
const HISTORY_SIZE: usize = 1024 * 1024;

/// One pane's history room (`Kept::histories`), mapped writable.
struct History {
    room: &'static mut [u8],
    /// The memory object, kept open: left with init again at the next
    /// save if init's queue was full (`kept` false).
    memory: Handle,
    /// Whether init holds it.
    kept: bool,
    /// The pane (`Pane::kept_id`) whose text the room holds; None for a
    /// room just made or come back from a crash. A room is written again
    /// when its pane is another, or its pane's text changed since
    /// (`gui::terminal::history_stale`).
    for_pane: Option<u64>,
    /// Its pane's text changed since it was written: written again when
    /// HISTORY_EVERY has passed (`written`).
    dirty: bool,
    written: u64,
}

/// How often at most a history room is written again for new output
/// (small-term-1): writing down 1 MiB of history takes about 60-70 ms
/// (`console`'s measure `what_writing_a_full_history_down_costs`, host,
/// release), too much for every half second of a pane's flood. The slot
/// is still written every KEPT_EVERY; a crash between puts the slot's
/// lines after the room's rows numbered below the slot's first
/// (`console::join_kept`).
const HISTORY_EVERY: u64 = 2 * abi::TICKS_PER_SECOND;

impl History {
    /// A room of HISTORY_SIZE bytes, made and left with init under
    /// `pane`'s name.
    fn make(hold: &taaj::hold::Hold, pane: usize) -> Option<History> {
        let memory = taaj::memory_create(HISTORY_SIZE as u64).ok()?;
        let Some(mut history) = History::map(memory) else {
            let _ = taaj::close(memory);
            return None;
        };
        history.kept = hold.keep_checked(&gui::terminal::history_name(pane), &[], &[memory]);
        Some(history)
    }

    /// Left with init again if it was not (`kept`): tried at each save.
    fn keep_again(&mut self, hold: &taaj::hold::Hold, pane: usize) {
        if !self.kept {
            self.kept = hold.keep_checked(&gui::terminal::history_name(pane), &[], &[self.memory]);
        }
    }

    /// Let go of (small-term-1): its pane is gone. init's copy forgotten,
    /// the room's mark cleared first (so nothing reads it even if the
    /// forget is lost), unmapped and closed here.
    fn let_go(self, hold: Option<&taaj::hold::Hold>, pane: usize) {
        self.room[..4].fill(0);
        if let Some(hold) = hold {
            hold.forget(&gui::terminal::history_name(pane));
        }
        let _ = taaj::memory_unmap(self.room.as_mut_ptr());
        let _ = taaj::close(self.memory);
    }

    /// The room left with init under `pane`'s name by the terminal before
    /// this one, if any: one memory object, at least HISTORY_SIZE bytes
    /// (its own as made; anything else is let go of, and a new one made
    /// when needed).
    fn take(hold: &taaj::hold::Hold, pane: usize) -> Option<History> {
        let (_, handles) = hold.take(&gui::terminal::history_name(pane))?;
        let history = match handles[..] {
            [memory] => History::map(memory).map(|history| History { kept: true, ..history }),
            _ => None,
        };
        if history.is_none() {
            for handle in handles {
                let _ = taaj::close(handle);
            }
            hold.forget(&gui::terminal::history_name(pane));
        }
        history
    }

    fn map(memory: Handle) -> Option<History> {
        if taaj::memory_size(memory).ok()? < HISTORY_SIZE as u64 {
            return None;
        }
        let base = taaj::memory_map(memory, true).ok()?;
        // SAFETY: a mapping of at least HISTORY_SIZE bytes (checked
        // above), writable, never unmapped: this room's only reference.
        let room = unsafe { core::slice::from_raw_parts_mut(base, HISTORY_SIZE) };
        Some(History { room, memory, kept: false, for_pane: None, dirty: false, written: 0 })
    }
}

impl Kept {
    /// Every other pane's slot zeroed (login-screen-1, FORGET), not only
    /// no longer counted.
    fn wipe_slots(&mut self) {
        // The mark first: a crash in the middle leaves nothing to trust.
        self.store[..4].fill(0);
        core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
        self.store[KEPT_HEADER + KEPT_TYPED..].fill(0);
    }

    fn slot_size(&self) -> usize {
        (self.store.len() - KEPT_HEADER - KEPT_TYPED) / KEPT_SLOTS
    }

    /// Pane `pane`'s line discipline as written down (0 the first; any
    /// pane, kept or not, may have none): its mode and half-typed line,
    /// read untrusted (`gui::terminal::read_typed`).
    fn typed(&self, pane: usize) -> Option<(u8, &str)> {
        if &self.store[..4] != KEPT_MAGIC || pane >= PANES_MAX {
            return None;
        }
        let at = KEPT_HEADER + pane * KEPT_TYPED_EACH;
        let modes = input::discipline::DEFAULT | input::discipline::PASTE;
        gui::terminal::read_typed(&self.store[at..at + KEPT_TYPED_EACH], input::discipline::LINE_MAX, modes, input::discipline::CANONICAL)
    }

    /// How many panes besides the first are kept; 0 if nothing to trust.
    fn count(&self) -> usize {
        if &self.store[..4] != KEPT_MAGIC {
            return 0;
        }
        (self.store[4] as usize).min(KEPT_SLOTS)
    }

    fn current(&self) -> usize {
        self.store[5] as usize
    }

    /// The kept tabs' shapes with the panes numbered below `present`,
    /// those come back so far; each pane in one tab only, or - kept
    /// shapes that do not say that - each pane a tab of its own.
    fn tabs(&self, present: usize) -> Vec<Node> {
        let mut tabs = Vec::new();
        let (count, mut at) = (self.store[6] as usize, 7);
        for _ in 0..count {
            let Some(&length) = self.store.get(at) else { break };
            let Some(bytes) = self.store.get(at + 1..at + 1 + length as usize) else { break };
            if let Some(tab) = Node::decode(bytes).and_then(|tab| tab.only_below(present)) {
                tabs.push(tab);
            }
            at += 1 + length as usize;
        }
        let mut all: Vec<usize> = tabs.iter().flat_map(Node::panes).collect();
        all.sort_unstable();
        if all != (0..present).collect::<Vec<_>>() {
            return (0..present).map(Node::Pane).collect();
        }
        tabs
    }

    /// The number pane `pane`'s shell (1 to KEPT_SLOTS) was left with
    /// init under (`Shells`), if any.
    fn shell(&self, pane: usize) -> Option<u32> {
        if pane == 0 || pane > self.count() {
            return None;
        }
        gui::terminal::read_shell(&self.store[KEPT_HEADER - KEPT_IDS..KEPT_HEADER], pane - 1)
    }

    /// The other panes' history rooms left with init by the terminal
    /// before this one (small-term-1), each for the shell its pane had.
    fn histories_back(&mut self, hold: &taaj::hold::Hold) {
        for pane in 1..=KEPT_SLOTS {
            self.histories[pane - 1] = History::take(hold, pane);
        }
    }

    /// Pane `pane`'s kept text (1 to KEPT_SLOTS): its history room
    /// (small-term-1; empty without one) and its slot - as
    /// `console::Grid::kept_rows` and `kept_slot` wrote them, read
    /// untrusted by `console::join_kept`, which puts them together.
    fn text(&self, pane: usize) -> (&[u8], &[u8]) {
        if pane == 0 || pane > self.count() {
            return (&[], &[]);
        }
        let start = KEPT_HEADER + KEPT_TYPED + (pane - 1) * self.slot_size();
        let length = u32::from_le_bytes(self.store[start..start + 4].try_into().unwrap_or([0; 4])) as usize;
        let slot = &self.store[start + 4..start + 4 + length.min(self.slot_size() - 4)];
        let room = self.histories.get(pane - 1).and_then(Option::as_ref).map_or(&[][..], |history| &history.room[..]);
        (room, slot)
    }

    /// Every pane but the first's text, every pane's line discipline
    /// (m8-small-1), and the tabs, written down.
    /// False if nothing could be written (the tabs' shapes too big for
    /// the header): nothing to trust then.
    fn save(&mut self, panes: &[Pane], tabs: &[Node], current: usize, hold: Option<&taaj::hold::Hold>) -> bool {
        self.store[..4].fill(0);
        // Cleared before anything else is written, set after all of it:
        // never reordered or merged by the compiler (small-term-1).
        core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
        let mut header = Vec::new();
        header.push((panes.len() - 1).min(KEPT_SLOTS) as u8);
        header.push(current as u8);
        header.push(tabs.len() as u8);
        for tab in tabs {
            let mut bytes = Vec::new();
            tab.encode(&mut bytes);
            header.push(bytes.len() as u8);
            header.extend_from_slice(&bytes);
        }
        if 4 + header.len() > KEPT_HEADER - KEPT_IDS {
            return false;
        }
        self.store[4..4 + header.len()].copy_from_slice(&header);
        let ids: Vec<Option<u32>> = panes.iter().skip(1).map(|pane| pane.held).collect();
        gui::terminal::write_shells(&mut self.store[KEPT_HEADER - KEPT_IDS..KEPT_HEADER], &ids);
        for (k, room) in self.store[KEPT_HEADER..KEPT_HEADER + PANES_MAX * KEPT_TYPED_EACH].chunks_mut(KEPT_TYPED_EACH).enumerate() {
            match panes.get(k) {
                Some(pane) => {
                    gui::terminal::write_typed(room, pane.discipline.mode(), pane.discipline.line());
                }
                None => room.fill(0),
            }
        }
        let size = self.slot_size();
        for (k, pane) in panes.iter().skip(1).take(KEPT_SLOTS).enumerate() {
            let start = KEPT_HEADER + KEPT_TYPED + k * size;
            let slot = &mut self.store[start..start + size];
            let length = pane.grid.kept_slot(&mut slot[4..]);
            slot[..4].copy_from_slice(&(length as u32).to_le_bytes());
            // Its history past the slot (small-term-1): written again
            // only when its text changed or the room is another pane's
            // (the slot, small, every time).
            let room = &mut self.histories[k];
            if room.is_none() {
                *room = hold.and_then(|hold| History::make(hold, k + 1));
            }
            if let Some(history) = room.as_mut() {
                if let Some(hold) = hold {
                    history.keep_again(hold, k + 1);
                }
                // Another pane's room (or none's): written at once, so a
                // room never holds one pane's text under another. New
                // output: at most every HISTORY_EVERY.
                history.dirty |= pane.kept_changed;
                let now = taaj::ticks();
                let other = history.for_pane != Some(pane.kept_id);
                // Not in the alternate screen, whose history is not shown
                // (`kept_rows` leaves the room as it was): the main
                // screen's rows are numbered alike after it, so the room
                // still goes before the slot; written when it is left.
                if other && pane.grid.alternate() {
                    history.room[..4].fill(0);
                    (history.for_pane, history.dirty) = (Some(pane.kept_id), true);
                } else if !pane.grid.alternate() && gui::terminal::history_stale(history.dirty, history.for_pane, pane.kept_id) && (other || now >= history.written + HISTORY_EVERY) {
                    pane.grid.kept_rows(history.room);
                    (history.for_pane, history.dirty, history.written) = (Some(pane.kept_id), false, now);
                }
            }
        }
        // The rooms of panes no longer there (closed, or their count come
        // down): let go of, so their text is not left with init.
        for k in gui::terminal::histories_gone(panes.len() - 1, KEPT_SLOTS) {
            if let Some(history) = self.histories[k].take() {
                history.let_go(hold, k + 1);
            }
        }
        core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
        self.store[..4].copy_from_slice(KEPT_MAGIC);
        true
    }
}

/// Pane `pane`'s line discipline after a crash of the terminal (K271,
/// m8-small-1): as it was written down - its mode, and the line typed
/// so far, put back unseen (the kept text shows it already) - else the
/// default mode with no line, as before.
fn discipline_back(kept: Option<&Kept>, pane: usize) -> Discipline {
    let mut discipline = Discipline::new();
    if let Some((mode, line)) = kept.and_then(|kept| kept.typed(pane)) {
        discipline.set_mode(mode, &mut |_: &[u8]| {});
        if !line.is_empty() {
            discipline.key(line.as_bytes(), &mut |_: &[u8]| {}, &mut |_: &[u8]| {});
        }
    }
    discipline
}

/// The other panes' shells through a crash (k271-crash-1, K271). The
/// first pane's shell writes to the terminal's own channel, whose ends
/// init holds (K44): a new terminal reads on where the crashed one
/// stopped. The others' screens and keys came to the terminal alone
/// (`abi::display::PANE`), and ended with it - their shells, and what
/// ran in them, saw the screen gone and ended too. Now a copy of each
/// pane's two ends is left with init, in the terminal's hold (K146, as
/// the display leaves its windows): "pane.N", N a number the terminal
/// gives, written in the kept header beside the pane's text (`Kept`).
/// A restarted terminal takes them back and reads on; what the shell
/// wrote meanwhile waits in the channel. A pane closed on purpose
/// (Ctrl+Shift+W), or whose shell ended, is forgotten there - init's
/// copy closed too - or its shell would never hear the hang-up.
struct Shells {
    hold: taaj::hold::Hold,
    /// The number the next pane's shell is left under.
    next: u32,
}

impl Shells {
    /// The terminal's hold, if init gave it one, and the numbers of the
    /// shells left there by the terminal before this one - if `ask`ed.
    fn find(ask: bool) -> Option<(Shells, Vec<u32>)> {
        let hold = taaj::hold::Hold::find()?;
        let held: Vec<u32> = if ask { hold.list("pane.").iter().filter_map(|name| gui::terminal::shell_id(name)).collect() } else { Vec::new() };
        let next = gui::terminal::next_shell(&held);
        Some((Shells { hold, next }, held))
    }

    /// A pane's shell's screen and keys left with init: the number they
    /// are under.
    fn keep(&mut self, text: Handle, keys: Handle) -> u32 {
        let id = self.next;
        self.next = gui::terminal::next_shell(&[id]);
        self.hold.keep(&gui::terminal::shell_name(id), &[], &[text, keys]);
        id
    }

    /// The shell left under `id`: copies of its screen and keys. What is
    /// there and is not those two ends is let go of.
    fn take(&self, id: u32) -> Option<(Handle, Handle)> {
        let (_, handles) = self.hold.take(&gui::terminal::shell_name(id))?;
        if let [text, keys] = handles[..] {
            return Some((text, keys));
        }
        for handle in handles {
            let _ = taaj::close(handle);
        }
        self.forget(id);
        None
    }

    fn forget(&self, id: u32) {
        self.hold.forget(&gui::terminal::shell_name(id));
    }
}

/// Pane `p`'s shell let go of (its pane closed, or its shell ended): its
/// screen and keys closed here, and init's copies forgotten - so the
/// shell, if it still runs, sees its keys gone and ends (a hang-up).
/// Before k271-crash-1 a pane whose shell had ended was taken away
/// with its two handles still open.
fn let_go(pane: &Pane, shells: Option<&Shells>) {
    if let (Some(shells), Some(id)) = (shells, pane.held) {
        shells.forget(id);
    }
    let _ = taaj::close(pane.shell_keys);
    let _ = taaj::close(pane.text);
}

/// A new pane's own number (`Pane::kept_id`, small-term-1).
fn next_pane_id() -> u64 {
    static NEXT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, core::sync::atomic::Ordering::Relaxed)
}

/// Memory that is the terminal's own (a pane's grid, what it shows): a
/// static, or init's kept memory, for the first pane; the heap for the
/// panes opened later (K271).
enum Owned<T: 'static> {
    Static(&'static mut T),
    Heap(alloc::boxed::Box<T>),
}

impl<T> core::ops::Deref for Owned<T> {
    type Target = T;
    fn deref(&self) -> &T {
        match self {
            Owned::Static(t) => t,
            Owned::Heap(t) => t,
        }
    }
}

impl<T> core::ops::DerefMut for Owned<T> {
    fn deref_mut(&mut self) -> &mut T {
        match self {
            Owned::Static(t) => t,
            Owned::Heap(t) => t,
        }
    }
}

/// A `T` of all zeros, on the heap: a grid or a `Shown` is too big for
/// the stack, and all zeros is a value of each (every field a plain
/// number, `Grid::zeroed`).
fn zeroed<T>() -> alloc::boxed::Box<T> {
    // SAFETY: called only for Grid and Shown, whose fields are all plain
    // integers and booleans: all zeros is one of their values.
    unsafe { alloc::boxed::Box::<T>::new_zeroed().assume_init() }
}

/// The most shells one terminal window holds, in all its tabs and panes
/// together (K271): each pane's grid, with its history, is 1.7 MiB
/// (k270-budget-1; 1.5 MiB before) and what it shows 0.3 MiB more -
/// four is 8 MiB of the terminal's memory,
/// and more than four side by side are too narrow to read.
const PANES_MAX: usize = 4;

/// One shell's screen in the window (K271): its grid and what of it is
/// drawn, its channels, the line being typed, its view, its selection
/// and its search. The first is the terminal's own shell's (init's, or
/// the shell that started an extra terminal), whose grid is the one
/// init keeps through a crash; the others are opened by Ctrl+Shift+T and
/// Ctrl+Shift+D, each with a shell of its own, kept through a crash of
/// the terminal: their text in init's memory (term-4), their shells
/// with init (k271-crash-1).
struct Pane {
    grid: Owned<Grid>,
    shown: Owned<Shown>,
    /// Its shell's screen (receive) and keys (send).
    text: Handle,
    shell_keys: Handle,
    /// What its shell had no room for (K?-lost-key).
    keys: Held<32, PIECE_MAX>,
    discipline: Discipline,
    view: View,
    selection: Selection,
    search: Option<Search>,
    /// The link under the pointer while Ctrl is held (term-8, K274): its
    /// row in the view and its cells `start..end`, drawn underlined.
    link: Option<(usize, usize, usize)>,
    /// A program's link's whole address (term-24, OSC 8), shown over its
    /// bottom rows after a Ctrl+click on it, until the next key or click.
    /// The terminal's own notice uses it too (k271-notice-1: a refused
    /// split).
    link_bar: Option<Vec<char>>,
    /// Its cursor, blinking (DECSCUSR's odd shapes, k269-reports-1), in
    /// its hidden half: only the pane with the keys, while the window
    /// has them, blinks.
    cursor_off: bool,
    /// Its cells, and where it is in the window (its pixels).
    place: Place,
    rect: Rect,
    /// The title its program set (term-17, OSC 0 or 2: cleaned by the
    /// console), shown as its tab's name.
    title: Option<alloc::string::String>,
    /// Its shell's directory, as the shell last told it (term-18,
    /// display::DIRECTORY): kept for the next start's layout.
    directory: Option<String>,
    /// What its shell is left with init under (k271-crash-1, `Shells`):
    /// none for the first pane (init's own), or with no hold.
    held: Option<u32>,
    /// Its program wrote while its tab was not shown (term-tabs-1): its
    /// tab's name is marked in the bar ("+3:make") until the tab is
    /// shown again (`paint` clears it). Set once - output flooding in a
    /// tab not shown asks for one repaint of the bar, not one a message.
    unseen: bool,
    /// Its text changed since it was last written down for a crash
    /// (small-term-1): output, a new size (wrapped again), a shorter
    /// scrollback. Its history room is written again.
    kept_changed: bool,
    /// Its own number, never reused (small-term-1): which pane a history
    /// room was written for.
    kept_id: u64,
    /// Its history past what init keeps (k270-more-1): lent to `grid`
    /// (`Grid::attach`, in `attach_deep`), lost with the terminal in a
    /// crash. In a box: its place never moves while the grid holds it.
    deep: alloc::boxed::Box<console::Deep>,
}

impl Drop for Pane {
    /// The grid forgets the history before it goes (the first pane's
    /// grid is in init's memory, and outlives the pane).
    fn drop(&mut self) {
        self.grid.detach();
    }
}

/// The scrollback each pane may keep past init's memory, in bytes
/// (k270-more-1): SCROLLBACK_SETTING's, read as the terminal starts.
/// Set once, before the first pane; an atomic so no `unsafe` is needed.
static SCROLLBACK: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(console::DEEP_BUDGET);

/// A pane's history past what init keeps, made and lent to its grid
/// (k270-more-1), with the guard that keeps it under the terminal's
/// memory limit.
fn attach_deep(pane: &mut Pane) {
    pane.deep.set_budget(SCROLLBACK.load(core::sync::atomic::Ordering::Relaxed));
    pane.deep.set_guard(room_for);
    // SAFETY: the Deep is in the pane's box, which lives as long as the
    // pane; the pane's Drop detaches it first; nothing else reaches it.
    unsafe { pane.grid.attach(&mut *pane.deep) };
}

/// Whether the terminal may take `bytes` more for a history (k270-more-1,
/// `Deep::set_guard`): only while a sixteenth of its memory limit, and
/// 4 MiB at least, stays free after - a page is counted when touched, and
/// a program past its limit is ended then, not refused (the allocator's
/// note). No limit: yes.
fn room_for(bytes: usize) -> bool {
    let limit = taaj::memory_limit(0);
    if limit == 0 || limit == u64::MAX {
        return true;
    }
    let spare = (limit / 16).max(4 << 20);
    taaj::memory_used().saturating_add(bytes as u64).saturating_add(spare) <= limit
}

/// Where the settings service tells each change of SCROLLBACK_SETTING
/// (k270-more-2: taken while the terminal runs, as the voice's settings
/// are - before, only at the next start). None if it would not, or did
/// not answer; then a change waits for the next start, as before. Only
/// the main thread touches it.
static mut SCROLLBACK_WATCH: Option<Handle> = None;

/// SCROLLBACK_SETTING watched (k270-more-2, `abi::settings::WATCH`): the
/// channel its changes come on. Asked only of a service that has
/// answered, and waited for SETTING_WAIT at most.
fn watch_scrollback(settings: Handle) -> Option<Handle> {
    // SAFETY: SETTINGS_ANSWERED is touched by the main thread only.
    if unsafe { *(&raw const SETTINGS_ANSWERED) } != 1 {
        return None;
    }
    let (answer, theirs) = taaj::channel_create().ok()?;
    let Ok((events, given)) = taaj::channel_create() else {
        let _ = (taaj::close(answer), taaj::close(theirs));
        return None;
    };
    let mut request = alloc::vec![abi::settings::WATCH];
    request.extend_from_slice(gui::terminal::SCROLLBACK_SETTING.as_bytes());
    if taaj::send(settings, &request, &[theirs, given]).is_err() {
        let _ = (taaj::close(theirs), taaj::close(given), taaj::close(answer), taaj::close(events));
        return None;
    }
    let mut reply = [0u8; 64];
    let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + SETTING_WAIT);
    let _ = taaj::close(answer);
    match got {
        Ok((n, _)) if n >= 1 && reply[0] == abi::settings::OK => Some(events),
        _ => {
            println!("[term] scrollback: the settings service would not tell its changes: a change is taken at the next start");
            let _ = taaj::close(events);
            None
        }
    }
}

/// The changes of SCROLLBACK_SETTING told since the last look
/// (k270-more-2): the newest value's budget, if any came - each logged.
/// The watch dropped if its channel is gone (the settings service ended),
/// so that a closed channel never wakes the terminal again and again.
fn scrollback_changes(watch: &mut Option<Handle>) -> Option<usize> {
    let handle = (*watch)?;
    let mut event = [0u8; 1 + abi::settings::NAME_MAX + 1 + abi::settings::VALUE_MAX];
    let mut newest = None;
    while let Ok(Some(_)) = taaj::poll(&[handle]) {
        match taaj::receive(handle, &mut event, &mut []) {
            Ok((n, _)) if n > 1 && event[0] == abi::settings::CHANGED => {
                let text = core::str::from_utf8(&event[1..n]).unwrap_or("");
                // The prefix watched matches longer names too.
                let Some(value) = text.strip_prefix(gui::terminal::SCROLLBACK_SETTING).and_then(|rest| rest.strip_prefix('=')) else { continue };
                let (bytes, why) = gui::terminal::read_scrollback(value);
                match why {
                    // Shown escaped: the value is the file's, not ours.
                    Some(why) => println!("[term] scrollback: {}={:?}: {why} ({} MiB), now", gui::terminal::SCROLLBACK_SETTING, value, bytes >> 20),
                    None => println!("[term] scrollback: {} MiB a pane, now", bytes >> 20),
                }
                newest = Some(bytes);
            }
            Ok(_) => {}
            Err(_) => {
                println!("[term] scrollback: the settings service's channel closed: a change is taken at the next start");
                let _ = taaj::close(handle);
                *watch = None;
                break;
            }
        }
    }
    newest
}

/// SCROLLBACK_SETTING read (k270-more-1): the budget, logged if the value
/// was not taken as written; the default when none is kept.
fn kept_scrollback(settings: Handle) -> usize {
    match setting(settings, gui::terminal::SCROLLBACK_SETTING) {
        Ok(Some(text)) => {
            let (bytes, why) = gui::terminal::read_scrollback(&text);
            if let Some(why) = why {
                // Shown escaped: the value is the file's, not ours.
                println!("[term] scrollback: {}={:?}: {why} ({} MiB)", gui::terminal::SCROLLBACK_SETTING, text, bytes >> 20);
            }
            bytes
        }
        Ok(None) => console::DEEP_BUDGET,
        Err(why) => {
            println!("[term] scrollback: {why}: the default");
            console::DEEP_BUDGET
        }
    }
}

impl Pane {
    /// Whether its cursor blinks now (k269-reports-1): its program asked
    /// for a blinking shape, shows the cursor, and the window has the
    /// keys (`window_has_keys`). Only the pane with the keys is asked.
    fn blinks(&self, window_has_keys: bool) -> bool {
        window_has_keys && self.grid.cursor_shown() && self.grid.cursor_style().1
    }

    fn send_keys(keys: &mut Held<32, PIECE_MAX>, shell_keys: Handle, piece: &[u8]) {
        keys.send(piece, |message| sent(taaj::send(shell_keys, message, &[])));
    }

    /// The selection, and the view, back to nothing and the bottom: the
    /// text moved under them.
    /// Its grid made its place's size (term-19): the text wrapped again
    /// by the grid, and a selection kept on the same characters - its
    /// ends taken as `Spot`s before and found again after - with the
    /// view moved to show its start. With none, the view back at the
    /// bottom, as before.
    fn resize_keeping_selection(&mut self) {
        let (columns, rows) = (self.place.columns, self.place.rows);
        let top = |grid: &Grid, back: usize| grid.history_len().saturating_sub(back);
        let kept = self.selection.any.then(|| {
            let first = top(&self.grid, self.view.back);
            let (anchor, end) = (self.selection.anchor, self.selection.end);
            (self.grid.spot(first + anchor.1, anchor.0), self.grid.spot(first + end.1, end.0))
        });
        self.grid.resize(columns, rows);
        let Some((anchor, end)) = kept else {
            self.forget_view();
            return;
        };
        let ((anchor_line, anchor_column), (end_line, end_column)) = (self.grid.place(anchor), self.grid.place(end));
        let history = self.grid.history_len();
        let first = anchor_line.min(end_line);
        let back = history.saturating_sub(first);
        let first_shown = history - back;
        // An end that is now below the rows shown: at the last one's end.
        let shown = |line: usize, column: usize| {
            let row = line - first_shown;
            if row < rows { (column, row) } else { (columns - 1, rows - 1) }
        };
        self.view = View { back };
        self.selection = Selection { anchor: shown(anchor_line, anchor_column), end: shown(end_line, end_column), dragging: false, any: true };
    }

    fn forget_view(&mut self) {
        self.selection = Selection::default();
        self.view = View::default();
    }
}

/// What a new pane, when its shell's channels come, is for (K271).
#[derive(Clone, Copy)]
enum Want {
    /// A tab of its own (Ctrl+Shift+T).
    Tab,
    /// Pane N split: the new one beside it (Ctrl+Shift+D) or below it
    /// (Ctrl+Shift+E, term-4).
    Split { pane: usize, below: bool },
    /// A pane that was there before the terminal crashed (term-4): its
    /// text kept (`Kept`), its tab's shape put back when it comes. With
    /// its shell's screen and keys, and their number in the hold, when
    /// they were taken back from init (k271-crash-1): then it comes
    /// without asking, as soon as the panes before it have.
    Restore(Option<(Handle, Handle, u32)>),
    /// A pane of the layout kept in the settings (term-15), for a
    /// terminal started again on purpose: a tab of its own until all have
    /// come, then the kept shapes.
    Layout,
}

/// How many cells wide each tab's name is on the tabs' bar.
const TAB_CELLS: usize = 8;

/// The pointer's state across its reports (K273): which pane a press
/// went to - the rest of the drag is that pane's - the buttons held at
/// the last report, the cell it was over, and the last click's time and
/// cell, for a double click.
#[derive(Default)]
struct Pointer {
    pane: Option<usize>,
    buttons: u8,
    cell: (usize, usize),
    last_click: Option<(u64, (usize, usize))>,
    /// A double click selected a word: the rest of this press selects
    /// nothing more.
    word: bool,
    /// The press is the program's (mouse reports, K273), not a selection.
    reported: bool,
    /// The press took a split's line (term-11): the drag moves it.
    divider: Option<gui::terminal::Divider>,
}

/// Two clicks this close in time (ticks, 10 ms each) on one cell are a
/// double click: half a second, as most desktops' default.
const DOUBLE_CLICK: u64 = 50;

/// The terminal at work: its window opened, and then the shells' text
/// drawn and the keys passed on, for as long as it runs. `link` is the
/// first terminal's to the display; an extra one has none.
#[allow(clippy::too_many_arguments)]
fn run(link: Option<Handle>, shell_keys: Handle, text: Handle, mut place: Place, grid: &'static mut Grid, restarted: bool, mut kept: Option<Kept>, layout: Option<(Vec<Node>, usize)>, directories: Vec<Option<String>>, shells: Option<(Shells, Vec<u32>)>) -> i64 {
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let Some(mut window) = open(link, &place) else { return 3 };
    let format: Format = window.format();
    // The user's looks, as the display last said (high contrast, the
    // light theme): both kept, so that one turned off goes back to the
    // other (`gui::toolkit::Looks`).
    let mut looks = Looks::default();
    let mut colours = Colours::new(format, looks);
    grid.set_default_colours(colours.palette.text, colours.palette.background);
    // SAFETY: the only reference to SHOWN, taken once; one thread.
    let shown = unsafe { (&raw mut SHOWN).as_mut() }.expect("a static is never null");
    // The first pane: the terminal's own shell. The line being typed,
    // and the mode (K?-line-discipline): a new terminal takes up the
    // one it replaces wrote down (m8-small-1: a half-typed line still
    // there, a raw mode still raw; before, the default mode - a program
    // that wanted raw keys had to ask again). A first terminal waits for
    // its shell to ask before showing keys: the shell's greeting comes
    // first (term-first-keys' bug 1).
    let discipline = if restarted { discipline_back(kept.as_ref(), 0) } else { Discipline::not_asked() };
    if restarted && kept.as_ref().is_some_and(|kept| kept.typed(0).is_some()) {
        println!("[term] the first pane's line discipline was kept: mode {:#x}, {} bytes typed", discipline.mode(), discipline.line().len());
    }
    let mut panes: Vec<Pane> = Vec::new();
    panes.push(Pane {
        grid: Owned::Static(grid),
        shown: Owned::Static(shown),
        text,
        shell_keys,
        keys: Held::new(),
        discipline,
        view: View::default(),
        selection: Selection::default(),
        search: None,
        link: None,
        link_bar: None,
        cursor_off: false,
        place,
        rect: Rect::new(0, 0, place.content_width, place.content_height),
        title: None,
        directory: None,
        unseen: false,
        kept_changed: false,
        kept_id: next_pane_id(),
        held: None,
        deep: alloc::boxed::Box::new(console::Deep::new(console::DEEP_BUDGET)),
    });
    attach_deep(&mut panes[0]);
    // The tabs (K271), each the panes in it, left to right; the one
    // shown, and the pane with the keys.
    let mut tabs: Vec<Node> = Vec::from([Node::Pane(0)]);
    let mut current = 0;
    let mut focus = 0;
    // Panes asked of the shells, not yet come.
    let mut wanted: alloc::collections::VecDeque<Want> = alloc::collections::VecDeque::new();
    // The other panes a crashed terminal had (term-4): a new shell asked
    // of the first for each, their text and tabs put back as they come.
    // Nothing is written to the kept memory until they have all come
    // (`restoring`), or their text would be written over.
    let mut restoring = 0;
    let kept_panes = if restarted { kept.as_ref().filter(|kept| kept.count() > 0).map(|kept| kept.count()) } else { None };
    // The shells the terminal before this one left with init
    // (k271-crash-1): each kept pane's taken back; the ones no kept pane
    // names (it crashed before writing them down) are `orphans`, given a
    // tab each once the kept panes are back.
    let (mut shells, held) = match shells {
        Some((shells, held)) => (Some(shells), held),
        None => (None, Vec::new()),
    };
    // The other panes' histories past their slots (small-term-1), left
    // with init by the terminal before this one.
    if let (true, Some(kept), Some(shells)) = (restarted, kept.as_mut(), shells.as_ref()) {
        kept.histories_back(&shells.hold);
    }
    let named: Vec<Option<u32>> = (1..=kept_panes.unwrap_or(0)).map(|pane| kept.as_ref().and_then(|kept| kept.shell(pane))).collect();
    let (back, mut orphans) = gui::terminal::shells_back(&named, &held);
    if let Some(count) = kept_panes {
        let mut taken = 0;
        for id in back {
            match id.and_then(|id| Some((shells.as_ref()?.take(id)?, id))) {
                Some(((text, keys), id)) => {
                    wanted.push_back(Want::Restore(Some((text, keys, id))));
                    restoring += 1;
                    taken += 1;
                }
                None => {
                    // Held, but not taken (init did not answer in time):
                    // let go of, so that the shell ends rather than run
                    // on with no pane.
                    if let (Some(shells), Some(id)) = (&shells, id) {
                        shells.forget(id);
                    }
                    if taaj::send(shell_keys, abi::stream::PANE, &[]).is_ok() {
                        wanted.push_back(Want::Restore(None));
                        restoring += 1;
                    }
                }
            }
        }
        println!("[term] {count} more panes were kept through the crash: {taken} with their shells, a new shell asked for {}", count - taken);
    }
    // Or the layout kept in the settings (term-15): a new shell asked for
    // each pane past the first; the kept shapes taken when all have come.
    let mut laying = 0;
    let mut layout = if kept_panes.is_none() && orphans.is_empty() { layout } else { None };
    if let Some((tabs, _)) = &layout {
        let count: usize = tabs.iter().map(|tab| tab.panes().len()).sum();
        // The first pane's directory (term-20): its shell was started
        // before the settings were read, so it is told now - first, so
        // that a pane asked for below with no directory of its own
        // starts there too. The shell goes there only if it has run no
        // line yet.
        if let Some(Some(directory)) = directories.first() {
            let mut told = Vec::from(abi::stream::START_IN);
            told.extend_from_slice(directory.as_bytes());
            if taaj::send(shell_keys, &told, &[]).is_ok() {
                println!("[term] the first pane's shell told its kept directory");
            }
        }
        for pane in 1..count {
            // Its directory after the mark (term-18), if one was kept.
            let mut asked = Vec::from(abi::stream::PANE);
            if let Some(Some(directory)) = directories.get(pane) {
                asked.extend_from_slice(directory.as_bytes());
            }
            if taaj::send(shell_keys, &asked, &[]).is_ok() {
                wanted.push_back(Want::Layout);
                laying += 1;
            }
        }
        let placed = directories.iter().skip(1).filter(|directory| directory.is_some()).count();
        println!("[term] the layout kept in the settings has {count} panes in {} tabs: a new shell asked for each, {placed} in the directory kept", tabs.len());
    }
    // The layout last told to the settings: told again only when it
    // changes, and not while the kept one is still being put back.
    // With none kept, one pane is what is kept: a terminal that is never
    // split writes nothing to the settings.
    // Each pane's directory last told to the settings (term-18), by its
    // number: those read at the start, so they are not written again.
    let mut directories_kept = directories;
    let mut layout_kept = match &layout {
        Some((tabs, current)) => gui::terminal::layout_setting(tabs, *current, abi::settings::VALUE_MAX),
        None => gui::terminal::layout_setting(&[Node::Pane(0)], 0, abi::settings::VALUE_MAX),
    };
    // Held aside while restoring, so nothing writes over it; `kept`
    // itself only when there is something to restore - `if`, not
    // `Option::and`, whose argument (a `take`) is evaluated either way
    // and left a terminal that never crashed with nothing to save into.
    let mut kept_panes = if kept_panes.is_some() { kept.take() } else { None };
    let mut kept_dirty = false;
    let mut kept_saved = 0u64;
    // The shape last written down: one pane, one tab, at the start.
    let mut kept_shape: (usize, usize, Vec<Node>) = (1, 0, Vec::from([Node::Pane(0)]));
    // A key the terminal took for itself, by its code (Shift+Page Up,
    // Ctrl+plus, Ctrl+Shift+F, ...): its bytes, which come right after
    // the code, are not the program's - the next event, if it is bytes.
    let mut swallow = false;
    // The modifiers held, as the last key code said (K274: Ctrl+click).
    let mut modifiers = 0u8;
    // A blinking cursor (k269-reports-1): whether the window has the keys
    // (it opens with them), and since when the cursor is shown - the
    // last key, output in the pane with the keys, or the window getting
    // them, each showing it again at once.
    let mut window_has_keys = true;
    let mut blink_since = taaj::ticks();
    // A Ctrl+click on a link: the pointer is the link's until the button
    // comes up - no selection is made by it.
    let mut on_link = false;
    // The link (OSC 8, term-24) whose address the last Ctrl+click showed,
    // and when: the next Ctrl+click on it opens it (`link_click`).
    let mut link_shown: Option<(String, u64)> = None;
    let mut pointer = Pointer::default();
    // Whether the window was asked for every move of the pointer
    // (term-8, desktop-11's `Window::motion`): while a pane's program
    // asked for any-motion reports (1003), or Ctrl is held - links are
    // underlined under the pointer then. Not otherwise: a move a frame
    // is work for the display and the terminal that nothing else needs.
    let mut motion = false;
    paint(&mut window, &place, &colours, &mut panes, &tabs, current, focus);
    let what = if link.is_some() { "console" } else { "another terminal" };
    // The cells' size and scale too: the languages test draws rows on the
    // host as they are drawn here (K117), and looks for them on the screen.
    println!("[term] {what} {}x{}, in window {}, cells {}x{}, scale {}", place.columns, place.rows, window.id(), place.cell_width, place.cell_height, place.scale);

    // What is shown, gathered for the screen reader while it is on
    // (K127, `Event::Reader`): said when the output pauses. The pane with
    // the keys' text only.
    let mut spoken: Option<Spoken> = None;
    // The voice (K127): started the first time the display has something
    // to say. None before, and for good if it could not be started.
    let mut speaker: Option<Speaker> = None;
    let mut waiting: Vec<Handle> = Vec::new();
    // `terminal.scrollback`'s changes (k270-more-2), if watched.
    // SAFETY: SCROLLBACK_WATCH, main thread only; read once, here.
    let mut scrollback_watch = unsafe { *(&raw const SCROLLBACK_WATCH) };
    // Panes put back before the wait below (k271-crash-1): the window is
    // drawn again at once, not when something next comes.
    let mut repaint_now = false;
    // A FORGET asked on the first pane (login-screen-1): its answer's
    // channel, done once that pane's message is handled.
    let mut forget_to: Option<Handle> = None;
    loop {
        // Kept panes whose shells were taken back from init
        // (k271-crash-1): put back in their order, each once the panes
        // before it have come - a new shell asked for one of them comes
        // as a message, below.
        let back = kept_shells_back(&mut wanted, &mut panes, &mut tabs, &mut current, kept_panes.as_ref(), &place, window.id());
        if back > 0 {
            restoring -= back;
            if restoring == 0 {
                kept = kept_panes.take();
            }
            focus = tabs[current].first();
            relayout(&place, &mut panes, &tabs);
            kept_dirty = true;
            repaint_now = true;
        }
        // Shells left with init that no kept pane names: a tab each, once
        // the kept panes and their tabs are back - or let go of, past
        // PANES_MAX (they end, as a pane closed).
        if restoring == 0 && !orphans.is_empty() {
            for id in core::mem::take(&mut orphans) {
                let Some(shells_now) = shells.as_ref() else { break };
                let Some((text, keys)) = shells_now.take(id) else { continue };
                if panes.len() >= PANES_MAX {
                    shells_now.forget(id);
                    let _ = taaj::close(text);
                    let _ = taaj::close(keys);
                    println!("[term] window {}: a shell left with init has no room ({PANES_MAX} panes at most): let go", window.id());
                    continue;
                }
                let at = add_pane(&mut panes, &mut tabs, Want::Tab, text, keys, &place);
                panes[at].held = Some(id);
                panes[at].discipline = Discipline::new();
                println!("[term] window {}: pane {at} opened for a shell left with init, in tab {}", window.id(), tabs.len());
            }
            relayout(&place, &mut panes, &tabs);
            kept_dirty = true;
            repaint_now = true;
        }
        // Keys the shells had no room for, again first (K?-lost-key);
        // while any are held, the next tick is looked at too.
        let mut held = false;
        for pane in panes.iter_mut() {
            let shell_keys = pane.shell_keys;
            pane.keys.flush(|message| sent(taaj::send(shell_keys, message, &[])));
            held |= !pane.keys.is_empty();
        }
        let deadline = if held { taaj::ticks() + 1 } else { u64::MAX };
        // And the keeps and forgets init had no room for (keeper-leak-1).
        let hold = shells.as_ref().map(|shells| &shells.hold);
        if let Some(hold) = hold.filter(|hold| hold.owed_deadline().is_some_and(|when| taaj::ticks() >= when)) {
            hold.flush_owed();
        }
        let deadline = deadline.min(hold.and_then(taaj::hold::Hold::owed_deadline).unwrap_or(u64::MAX));
        // Or when the screen reader's text is due.
        let deadline = deadline.min(spoken.as_ref().and_then(Spoken::due).unwrap_or(u64::MAX));
        // The other panes' text written down (term-4), when it is due -
        // and the shape (panes, tabs, the tab shown) whenever it changed
        // since the last time: a key that splits, closes or switches makes
        // no output, so `taken` below never hears of it.
        // The layout for the next start (term-15), when it changed: not
        // while the kept one is still coming back, nor if it is too long
        // to be a setting (then the last one stays).
        // The console's only: another terminal's window (`run` without a
        // link) keeps nothing, or it would write over the console's.
        if link.is_some() && laying == 0 && restoring == 0 {
            if let Some(now) = gui::terminal::layout_setting(&tabs, current, abi::settings::VALUE_MAX) {
                if layout_kept.as_deref() != Some(now.as_str()) {
                    set_setting(gui::terminal::LAYOUT_SETTING, &now);
                    layout_kept = Some(now);
                }
            }
            // Each pane's directory (term-18), when its shell told a new
            // one: empty for none, and for a pane closed since.
            for pane in 0..panes.len().max(directories_kept.len()) {
                let now = panes.get(pane).and_then(|pane| pane.directory.clone());
                if directories_kept.get(pane).cloned().flatten() != now {
                    set_setting(&gui::terminal::directory_setting(pane), now.as_deref().unwrap_or(""));
                    if pane >= directories_kept.len() {
                        directories_kept.resize(pane + 1, None);
                    }
                    directories_kept[pane] = now;
                }
            }
        }
        if kept.is_some() && (panes.len(), current, &tabs) != (kept_shape.0, kept_shape.1, &kept_shape.2) {
            kept_dirty = true;
        }
        if kept_dirty && restoring == 0 {
            if let Some(kept) = kept.as_mut().filter(|_| taaj::ticks() >= kept_saved + KEPT_EVERY) {
                if kept.save(&panes, &tabs, current, shells.as_ref().map(|shells| &shells.hold)) {
                    panes.iter_mut().for_each(|pane| pane.kept_changed = false);
                }
                kept_shape = (panes.len(), current, tabs.clone());
                kept_saved = taaj::ticks();
                kept_dirty = false;
            }
        }
        let deadline = if kept_dirty && kept.is_some() { deadline.min(kept_saved + KEPT_EVERY) } else { deadline };
        // A find bar's count to be counted again (k274-fold-1).
        let deadline = panes.iter().filter_map(|pane| pane.search.as_ref()?.recount_due).fold(deadline, u64::min);
        // A blinking cursor's next change (k269-reports-1).
        let deadline = if panes.get(focus).is_some_and(|pane| pane.blinks(window_has_keys)) { deadline.min(gui::terminal::blink_next(blink_since, taaj::ticks())) } else { deadline };
        waiting.clear();
        waiting.push(window.handle());
        waiting.extend(panes.iter().map(|pane| pane.text));
        // The scrollback's changes (k270-more-2): last, so the panes keep
        // their places in the list; read below, whatever woke it.
        waiting.extend(scrollback_watch);
        // Bold or italic text drawn in made-up styles (term-14): their
        // faces loaded from the disk once nothing has come for a moment -
        // never while a key's echo waits to be drawn.
        let styles_due = styles_wanted().then(|| taaj::ticks() + STYLE_IDLE);
        let deadline = deadline.min(styles_due.unwrap_or(u64::MAX));
        let deadline = if repaint_now { taaj::ticks() } else { deadline };
        let Ok(woke) = taaj::object_wait_until(&waiting, deadline) else {
            return 5;
        };
        // `terminal.scrollback` changed (k270-more-2): every pane's history
        // past init's memory takes the new budget now - a smaller one drops
        // its oldest lines at once - and so does each pane made after.
        if let Some(bytes) = scrollback_changes(&mut scrollback_watch) {
            SCROLLBACK.store(bytes, core::sync::atomic::Ordering::Relaxed);
            for pane in panes.iter_mut() {
                let before = pane.grid.history_len();
                pane.grid.set_scrollback(bytes);
                pane.kept_changed |= pane.grid.history_len() != before;
                // Lines gone from under a view: shown from the bottom,
                // as when new text comes.
                if pane.grid.history_len() != before {
                    pane.view = View::default();
                    pane.selection = Selection::default();
                    if let Some(open) = pane.search.as_mut() {
                        open.recount_due.get_or_insert(taaj::ticks() + RECOUNT_WAIT);
                    }
                }
            }
            repaint_now = true;
        }
        // Everything already waiting, up to BATCH, before any drawing.
        let mut taken = 0;
        let mut lost = false;
        // Printable characters taken in this batch: told to the display
        // before the damage that draws them (`Request::Wrote`).
        let mut wrote = 0u32;
        // The whole window to be drawn again (a pane came or went).
        let mut repaint = core::mem::take(&mut repaint_now);
        // The last size the window was dragged to in this batch (term-19).
        let mut resize_asked: Option<(u32, u32)> = None;
        if woke.is_none() && styles_due.is_some_and(|due| taaj::ticks() >= due) {
            let started = taaj::ticks();
            // SAFETY: GLYPHS, main thread only; no other reference held.
            if unsafe { (*(&raw mut GLYPHS)).as_mut() }.is_some_and(Glyphs::load_styles) {
                // How long it took, for the record: the measure asked for
                // (a style's first use waits for nothing; this is the
                // idle moment's cost).
                println!("[term] window {}: bold and italic faces loaded in {} ms", window.id(), (taaj::ticks() - started) * 1000 / abi::TICKS_PER_SECOND);
                panes.iter_mut().for_each(Pane::forget_view);
                repaint = true;
            }
        }
        while taken < BATCH {
            waiting.clear();
            waiting.push(window.handle());
            waiting.extend(panes.iter().map(|pane| pane.text));
            let Ok(Some(ready)) = taaj::poll(&waiting) else { break };
            taken += 1;
            if ready > 0 {
                let p = ready - 1;
                let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                let (n, given) = match taaj::receive(panes[p].text, &mut message, &mut handles) {
                    Ok(received) => received,
                    // A pane's shell has ended (`exit`), and every
                    // program it gave the screen to (K271): the pane
                    // goes. The first pane's of an extra terminal: the
                    // terminal ends. (The first terminal's own text
                    // channel is init's, and is never closed.)
                    Err(Error::PeerClosed) if p > 0 => {
                        println!("[term] window {}: pane {p}'s shell has ended - its pane closes", window.id());
                        let_go(&panes[p], shells.as_ref());
                        close_pane(&mut panes, &mut tabs, &mut current, &mut focus, p);
                        relayout(&place, &mut panes, &tabs);
                        repaint = true;
                        continue;
                    }
                    Err(Error::PeerClosed) if link.is_none() => {
                        println!("[term] window {}: its shell has ended - closing", window.id());
                        return 0;
                    }
                    Err(_) => return 5,
                };
                let (handles, message) = (&handles[..given], &message[..n]);
                let mut taken_handles = false;
                // Whether this pane's tab is shown (term-tabs-1): if not,
                // what it writes marks the tab in the bar.
                let hidden = !tabs[current].contains(p);
                let Pane { grid, keys, discipline, shell_keys, view, selection, search, place: pane_place, title, directory, unseen, kept_changed, .. } = &mut panes[p];
                let shell_keys = *shell_keys;
                // The screen reader hears the pane with the keys.
                let mut no_voice = None;
                let voice = if p == focus { &mut spoken } else { &mut no_voice };
                match message {
                    [abi::display::TEXT, bytes @ ..] => {
                        // New text moves what is on the screen: a
                        // selection would no longer be what was chosen.
                        if selection.any && !selection.dragging {
                            *selection = Selection::default();
                        }
                        if view.back > 0 {
                            *view = View::default();
                            *selection = Selection::default();
                        }
                        let before = (grid.scrolls(), grid.history_len(), grid.alternate());
                        grid.write_all(bytes, &mut |_| {});
                        *kept_changed = true;
                        if p == focus {
                            blink_since = taaj::ticks();
                        }
                        // The find bar open (k274-fold-1): its match kept
                        // on its text as a full history drops its oldest
                        // lines, and its count counted again soon.
                        if let Some(open) = search.as_mut().filter(|open| open.count.is_some()) {
                            let moved = gui::terminal::TextMoved {
                                scrolls: (before.0, grid.scrolls()),
                                history: (before.1, grid.history_len()),
                                alternate: (before.2, grid.alternate()),
                            };
                            open.found = gui::terminal::found_after_output(open.found, moved);
                            open.recount_due.get_or_insert(taaj::ticks() + RECOUNT_WAIT);
                        }
                        // Written in a tab not shown (term-tabs-1): the
                        // tab marked - one repaint when it first writes,
                        // none for the rest of a flood.
                        if hidden && !bytes.is_empty() && !*unseen {
                            *unseen = true;
                            repaint = true;
                        }
                        // What the program asked of the terminal (term-6:
                        // CSI 6 n, CSI c): the answers, typed back to it -
                        // as the mouse's reports are, past the line
                        // discipline, as a program asking reads raw keys.
                        let mut replies = [0u8; console::REPLIES_MAX];
                        let n = grid.take_replies(&mut replies);
                        if n > 0 {
                            Pane::send_keys(keys, shell_keys, &replies[..n]);
                            println!("[term] window {}: pane {p} answered a report ({n} bytes)", window.id());
                        }
                        // A title its program set (term-17): its tab's
                        // name, drawn when there is a tabs' bar.
                        if let Some(set) = grid.take_title() {
                            println!("[term] window {}: pane {p}'s title: {set:?}", window.id());
                            *title = (!set.is_empty()).then(|| alloc::string::String::from(set));
                            repaint |= tabs.len() > 1;
                        }
                        // Where its program said it is (term-23, OSC 7):
                        // recorded as the pane's directory - kept for the
                        // next start's layout, as the shell's own is
                        // (term-18) - if `directory_of` takes it. Never
                        // logged: a path may be private.
                        if let Some(said) = grid.take_directory() {
                            match abi::stream::directory_of(said) {
                                Some(path) => {
                                    *directory = Some(String::from(path));
                                    println!("[term] window {}: pane {p}'s program said its directory ({} bytes)", window.id(), path.len());
                                }
                                None => println!("[term] window {}: pane {p}'s program said a directory that is not one: not kept", window.id()),
                            }
                        }
                        // The clipboard, if its program asked (OSC 52).
                        if let Some(request) = grid.take_clipboard() {
                            clipboard_request(&window, p, request);
                        }
                        wrote = wrote.saturating_add(bytes.iter().filter(|&&b| (0x20..0x7F).contains(&b)).count() as u32);
                        if let Some(spoken) = voice.as_mut() {
                            spoken.shown(bytes, taaj::ticks());
                        }
                    }
                    // How the keys are to be treated (K?-line-discipline),
                    // and since k45-tty-1 which keys do what (the long
                    // form, a C program's tcsetattr). Half a line typed is
                    // sent if the new mode is raw.
                    [abi::display::MODE, ..] if abi::display::mode_of_message(message).is_some() => {
                        discipline.mode_message(message, &mut |piece: &[u8]| Pane::send_keys(keys, shell_keys, piece));
                    }
                    // The shell waits for the next piece: the keys kept
                    // meanwhile are taken, and shown, now.
                    [abi::display::READ] => {
                        discipline.read(&mut |shown: &[u8]| show(grid, &mut wrote, voice, shown), &mut |piece: &[u8]| Pane::send_keys(keys, shell_keys, piece));
                    }
                    // How big this pane is (K44, K271): to the channel
                    // that came with the question.
                    [abi::display::SIZE] => {
                        if let [answer_to] = *handles {
                            let answer = abi::display::size_answer(pane_place.columns as u16, pane_place.rows as u16);
                            let _ = taaj::send(answer_to, &answer, &[]);
                            // Said for the record: a test reads it there
                            // (K40: the size after a resize), where the
                            // shell's own answer is only on this screen.
                            println!("[term] window {}: told its size, {}x{}", window.id(), pane_place.columns, pane_place.rows);
                        }
                    }
                    // A new pane's shell (K271): its screen and its keys,
                    // from the shell asked for it (`abi::stream::PANE`).
                    [abi::display::PANE] => {
                        if let [screen, its_keys] = *handles {
                            taken_handles = true;
                            // Kept panes before this one in the queue
                            // whose shells came back from init
                            // (k271-crash-1), first: several panes may
                            // come in one batch, and are numbered as they
                            // come. Counted in PANES_MAX below.
                            let back = kept_shells_back(&mut wanted, &mut panes, &mut tabs, &mut current, kept_panes.as_ref(), &place, window.id());
                            if back > 0 {
                                restoring -= back;
                                if restoring == 0 {
                                    kept = kept_panes.take();
                                }
                                relayout(&place, &mut panes, &tabs);
                                kept_dirty = true;
                                repaint = true;
                            }
                            if panes.len() >= PANES_MAX {
                                println!("[term] window {}: no room for another pane ({PANES_MAX} at most)", window.id());
                                let _ = taaj::close(screen);
                                let _ = taaj::close(its_keys);
                            } else {
                                let want = wanted.pop_front().unwrap_or(Want::Tab);
                                let at = add_pane(&mut panes, &mut tabs, want, screen, its_keys, &place);
                                // Left with init (k271-crash-1), so that
                                // it outlives a crash of this terminal.
                                panes[at].held = shells.as_mut().map(|shells| shells.keep(screen, its_keys));
                                if let Want::Restore(_) = want {
                                    restoring -= 1;
                                    put_back(&mut panes, &mut tabs, &mut current, kept_panes.as_ref(), at, false, window.id());
                                    if restoring == 0 {
                                        kept = kept_panes.take();
                                    }
                                }
                                if let Want::Layout = want {
                                    laying -= 1;
                                    if laying == 0 {
                                        if let Some((kept_tabs, kept_current)) = layout.take() {
                                            tabs = kept_tabs;
                                            current = kept_current.min(tabs.len() - 1);
                                            println!("[term] window {}: the kept layout put back: {} panes in {} tabs", window.id(), panes.len(), tabs.len());
                                        }
                                    }
                                }
                                if matches!(want, Want::Restore(_)) || (matches!(want, Want::Layout) && laying == 0) {
                                    // The keys stay where they were: the
                                    // first pane's, of the tab shown.
                                    focus = tabs[current].first();
                                } else {
                                    (current, focus) = (tabs.iter().position(|tab| tab.contains(at)).unwrap_or(current), at);
                                }
                                relayout(&place, &mut panes, &tabs);
                                kept_dirty = true;
                                repaint = true;
                                let pane = &panes[at];
                                println!(
                                    "[term] window {}: pane {at} opened, {}x{}, in tab {} of {}",
                                    window.id(),
                                    pane.place.columns,
                                    pane.place.rows,
                                    current + 1,
                                    tabs.len()
                                );
                            }
                        }
                    }
                    // The test of a terminal that crashes (K115): a
                    // panic, as a bug would end it.
                    // Its shell's directory (term-18): kept, or forgotten
                    // if it is none `directory_of` takes. Never logged.
                    [abi::display::DIRECTORY, path @ ..] => {
                        *directory = abi::stream::directory_of(path).map(String::from);
                    }
                    // A log off (login-screen-1, abi::display::FORGET):
                    // the first pane's only - the log-in's. Done below,
                    // with every pane at hand.
                    [abi::display::FORGET] => {
                        if let [answer_to] = *handles {
                            if p == 0 && forget_to.is_none() {
                                taken_handles = true;
                                forget_to = Some(answer_to);
                            } else {
                                println!("[term] window {}: pane {p} asked to forget the session: refused (the first pane's only)", window.id());
                                let _ = taaj::send(answer_to, &abi::display::forget_answer(false), &[]);
                            }
                        }
                    }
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
                if !taken_handles {
                    for &handle in handles {
                        let _ = taaj::close(handle);
                    }
                }
                // The session ended (login-screen-1): nothing of it left
                // for a terminal started after a crash to put back. Every
                // other pane closed (their shells are the session's, and
                // ended with it); the first pane's screen and history
                // cleared again (the log-in's reset came first, on this
                // channel), its half-typed line and its directory
                // dropped; shells left with init that no pane names let
                // go of; and the kept memory written at once - its header
                // then names no other pane, and each other pane's room is
                // marked empty (`History::let_go`). That memory is init's
                // own object: written is kept. Not while a crash's panes
                // or the kept layout are still coming back: not done, and
                // the log-in asks again.
                if let Some(answer_to) = forget_to.take() {
                    // What is still coming is the ended session's too (a
                    // crash's panes being put back, the kept layout's
                    // panes asked of a first shell that is the log-in's,
                    // a split asked): given up, never waited for - the
                    // log-in would wait for ever (review of FORGET, H2).
                    for want in core::mem::take(&mut wanted) {
                        if let Want::Restore(Some((text, keys, id))) = want {
                            let _ = taaj::close(text);
                            let _ = taaj::close(keys);
                            if let Some(shells_now) = shells.as_ref() {
                                shells_now.forget(id);
                            }
                        }
                    }
                    (restoring, laying, layout) = (0, 0, None);
                    if kept.is_none() {
                        kept = kept_panes.take();
                    }
                    for closing in (1..panes.len()).rev() {
                        let_go(&panes[closing], shells.as_ref());
                        close_pane(&mut panes, &mut tabs, &mut current, &mut focus, closing);
                    }
                    if let Some(shells_now) = shells.as_ref() {
                        for id in core::mem::take(&mut orphans) {
                            if let Some((text, keys)) = shells_now.take(id) {
                                let _ = taaj::close(text);
                                let _ = taaj::close(keys);
                            }
                            shells_now.forget(id);
                        }
                    }
                    let first = &mut panes[0];
                    first.grid.write_all(b"\x1bc\x1b[3J\x1b[2J\x1b[H", &mut |_| {});
                    first.view = View::default();
                    first.selection = Selection::default();
                    first.search = None;
                    first.title = None;
                    first.directory = None;
                    first.link = None;
                    set_link_bar(&mut first.link_bar, &mut first.shown, &first.place, None);
                    // Its line discipline new: no half line, no keys kept
                    // for a read, the default special characters - only
                    // its mode stays (the log-in's). And keys held for the
                    // log-in's queue, dropped: the session typed them.
                    let mode = first.discipline.mode();
                    first.discipline = Discipline::new();
                    first.discipline.set_mode(mode, &mut |_| {});
                    first.keys = Held::new();
                    first.kept_changed = true;
                    link_shown = None;
                    // The screen reader stays on (its being Some is "on"):
                    // only the text it had not said yet is dropped.
                    if spoken.is_some() {
                        spoken = Some(Spoken::new());
                    }
                    // A press held in a pane now closed points nowhere.
                    pointer = Pointer::default();
                    on_link = false;
                    relayout(&place, &mut panes, &tabs);
                    repaint = true;
                    // The machine-wide settings the console keeps for its
                    // next start: one pane, no directory - told before the
                    // answer (review of FORGET, M1).
                    if link.is_some() {
                        if let Some(one) = gui::terminal::layout_setting(&[Node::Pane(0)], 0, abi::settings::VALUE_MAX) {
                            set_setting(gui::terminal::LAYOUT_SETTING, &one);
                            layout_kept = Some(one);
                        }
                        for pane in 0..PANES_MAX.max(directories_kept.len()) {
                            set_setting(&gui::terminal::directory_setting(pane), "");
                        }
                        directories_kept = alloc::vec![None; panes.len()];
                    }
                    let done = match kept.as_mut() {
                        Some(kept) => {
                            // The other panes' slots wiped, not only no
                            // longer counted (defence in depth).
                            kept.wipe_slots();
                            let written = kept.save(&panes, &tabs, current, shells.as_ref().map(|shells| &shells.hold));
                            if written {
                                panes.iter_mut().for_each(|pane| pane.kept_changed = false);
                                kept_shape = (panes.len(), current, tabs.clone());
                                kept_saved = taaj::ticks();
                                kept_dirty = false;
                            }
                            written
                        }
                        // Nothing kept for a crash (no kept memory):
                        // nothing to forget there.
                        None => true,
                    };
                    println!("[term] window {}: the session's text forgotten: {}", window.id(), if done { "written down" } else { "not written - asked again" });
                    let _ = taaj::send(answer_to, &abi::display::forget_answer(done), &[]);
                    let _ = taaj::close(answer_to);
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
                        // A key: a link's address shown (term-24), or a
                        // notice (k271-notice-1), goes - not for the bytes
                        // of a key the terminal took itself, which come
                        // right after the notice it may have shown.
                        if matches!(event, Some(Event::Key(_))) && !swallowed {
                            for pane in panes.iter_mut().filter(|pane| pane.link_bar.is_some()) {
                                set_link_bar(&mut pane.link_bar, &mut pane.shown, &pane.place, None);
                                repaint = true;
                            }
                        }
                        if let Some(Event::KeyCode { modifiers: held, .. }) = event {
                            // Ctrl let go (term-8): no link is underlined.
                            if held & gui::protocol::CONTROL == 0 && modifiers & gui::protocol::CONTROL != 0 {
                                for pane in panes.iter_mut().filter(|pane| pane.link.is_some()) {
                                    pane.link = None;
                                    repaint = true;
                                }
                            }
                            modifiers = held;
                        }
                        if matches!(event, Some(Event::Key(_) | Event::KeyCode { down: true, .. })) {
                            blink_since = taaj::ticks();
                        }
                        if let Some(Event::Focus(focused)) = event {
                            modifiers = 0;
                            (window_has_keys, blink_since) = (focused, taaj::ticks());
                            // To the program in the pane with the keys, if
                            // it asked (1004, term-6).
                            let Pane { grid, keys, shell_keys, .. } = &mut panes[focus];
                            if grid.focus_reports() {
                                Pane::send_keys(keys, *shell_keys, if focused { b"\x1b[I" } else { b"\x1b[O" });
                                println!("[term] window {}: a focus report for the program ({})", window.id(), if focused { "in" } else { "out" });
                            }
                        }
                        let ctrl_shift = gui::protocol::CONTROL | gui::protocol::SHIFT;
                        let alt_shift = gui::protocol::ALT | gui::protocol::SHIFT;
                        let only = |held: u8, bits: u8| held & (gui::protocol::CONTROL | gui::protocol::SHIFT | gui::protocol::ALT) == bits;
                        match event {
                            _ if swallowed => {}
                            // Zoom (K272): Ctrl+plus, Ctrl+minus, Ctrl+0 -
                            // the whole window, every pane.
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
                                    relayout(&place, &mut panes, &tabs);
                                    panes.iter_mut().for_each(Pane::forget_view);
                                    repaint = true;
                                    keep_zoom(face);
                                    let now = &panes[focus].place;
                                    match face {
                                        Face::Bitmap => println!("[term] window {}: zoom: the bitmap font, cells {}x{}, now {}x{}", window.id(), place.cell_width, place.cell_height, now.columns, now.rows),
                                        Face::Vector(size) => println!("[term] window {}: zoom: DejaVu Sans Mono {size} pixels per em, cells {}x{}, now {}x{}", window.id(), place.cell_width, place.cell_height, now.columns, now.rows),
                                    }
                                }
                                swallow = true;
                            }
                            // A new tab, or the tab split (K271): its shell
                            // asked of the shell with the keys, which may
                            // start programs; the pane opens when its
                            // channels come back (`abi::display::PANE`).
                            Some(Event::KeyCode { code: code @ (KEY_T | KEY_D | KEY_E), down: true, modifiers: held }) if only(held, ctrl_shift) => {
                                if panes.len() + wanted.len() >= PANES_MAX {
                                    println!("[term] window {}: no room for another pane ({PANES_MAX} at most)", window.id());
                                } else if code != KEY_T && !gui::terminal::split_fits(&place, tabs.len(), &tabs[current], focus, code == KEY_E) {
                                    // term-28: refused before a shell is
                                    // asked for, rather than a pane made
                                    // too small to read. Checked on the
                                    // window as it is now; a split asked
                                    // for earlier and not yet come is
                                    // not counted (it lands as it would).
                                    let way = if code == KEY_E { "below" } else { "beside" };
                                    println!(
                                        "[term] window {}: no room to split pane {focus} {way}: each pane keeps {} columns and {} rows",
                                        window.id(),
                                        gui::terminal::PANE_COLUMNS_MIN,
                                        gui::terminal::PANE_ROWS_MIN
                                    );
                                    // Shown in the pane too (k271-notice-1):
                                    // the keys did something.
                                    let notice = gui::terminal::split_refused_notice(code == KEY_E).chars().collect();
                                    let Pane { link_bar, shown, place: pane_place, .. } = &mut panes[focus];
                                    set_link_bar(link_bar, shown, pane_place, Some(notice));
                                    repaint = true;
                                } else {
                                    let pane = &mut panes[focus];
                                    let shell_keys = pane.shell_keys;
                                    pane.keys.flush(|message| sent(taaj::send(shell_keys, message, &[])));
                                    if taaj::send(shell_keys, abi::stream::PANE, &[]).is_ok() {
                                        wanted.push_back(if code == KEY_T { Want::Tab } else { Want::Split { pane: focus, below: code == KEY_E } });
                                        let what = match code {
                                            KEY_T => "tab",
                                            KEY_D => "pane beside this one",
                                            _ => "pane below this one",
                                        };
                                        println!("[term] window {}: asked for a {what}", window.id());
                                    }
                                }
                                swallow = true;
                            }
                            // Ctrl+Shift+W: the pane with the keys closed -
                            // its shell's keys and screen let go of, so it
                            // ends. Not the first: its shell is the
                            // terminal's own.
                            Some(Event::KeyCode { code: KEY_W, down: true, modifiers: held }) if only(held, ctrl_shift) => {
                                if focus > 0 {
                                    let_go(&panes[focus], shells.as_ref());
                                    println!("[term] window {}: pane {focus} closed", window.id());
                                    let closing = focus;
                                    close_pane(&mut panes, &mut tabs, &mut current, &mut focus, closing);
                                    relayout(&place, &mut panes, &tabs);
                                    repaint = true;
                                }
                                swallow = true;
                            }
                            // Ctrl+Shift and an arrow (term-9, K271): the
                            // keys to the pane that way in the tab shown;
                            // at its edge, they stay.
                            Some(Event::KeyCode { code: code @ (KEY_LEFT | KEY_RIGHT | KEY_UP | KEY_DOWN), down: true, modifiers: held }) if only(held, ctrl_shift) => {
                                use gui::terminal::Direction;
                                let direction = match code {
                                    KEY_LEFT => Direction::Left,
                                    KEY_RIGHT => Direction::Right,
                                    KEY_UP => Direction::Up,
                                    _ => Direction::Down,
                                };
                                let shown = gui::terminal::arrange(&place, tabs.len(), &tabs[current]).panes;
                                if let Some(p) = gui::terminal::neighbour(&shown, focus, direction) {
                                    focus = p;
                                    repaint = true;
                                    println!("[term] window {}: pane {p} has the keys ({direction:?})", window.id());
                                }
                                swallow = true;
                            }
                            // Alt+Shift and an arrow (term-11, K271): the
                            // line nearest the pane with the keys that way
                            // moved a twentieth of its part (a cell at
                            // least), as Windows Terminal's keys do. Not
                            // Ctrl+Alt+Shift: the display's, carrying a
                            // window to the next desk (display.rs).
                            Some(Event::KeyCode { code: code @ (KEY_LEFT | KEY_RIGHT | KEY_UP | KEY_DOWN), down: true, modifiers: held }) if only(held, alt_shift) => {
                                let below = matches!(code, KEY_UP | KEY_DOWN);
                                let arranged = gui::terminal::arrange(&place, tabs.len(), &tabs[current]);
                                let line = tabs[current].split_of(focus, below).and_then(|split| arranged.splits.iter().find(|d| d.split == split).copied());
                                if let Some(d) = line {
                                    let (length, cell) = if below { (d.area.height, place.cell_height) } else { (d.area.width, place.cell_width) };
                                    let step = (i64::from(length) / 20).max(cell as i64);
                                    let to = i64::from(d.size()) + if matches!(code, KEY_RIGHT | KEY_DOWN) { step } else { -step };
                                    match d.share_for(to).filter(|&(_, size)| size != d.size()) {
                                        Some((share, size)) => {
                                            tabs[current].set_share(d.split, share);
                                            relayout(&place, &mut panes, &tabs);
                                            repaint = true;
                                            println!("[term] window {}: split {} moved to {size} of {length} pixels ({share}%)", window.id(), d.split);
                                        }
                                        None => println!("[term] window {}: split {} at its end: each pane keeps {} columns and {} rows", window.id(), d.split, gui::terminal::PANE_COLUMNS_MIN, gui::terminal::PANE_ROWS_MIN),
                                    }
                                }
                                swallow = true;
                            }
                            // Ctrl+Page Up and Down: the tab before, or the
                            // next (K271), round at the ends.
                            Some(Event::KeyCode { code: code @ (PAGE_UP | PAGE_DOWN), down: true, modifiers: held }) if only(held, gui::protocol::CONTROL) => {
                                if tabs.len() > 1 {
                                    current = if code == PAGE_UP { (current + tabs.len() - 1) % tabs.len() } else { (current + 1) % tabs.len() };
                                    focus = tabs[current].first();
                                    repaint = true;
                                    println!("[term] window {}: tab {} of {}", window.id(), current + 1, tabs.len());
                                }
                                swallow = true;
                            }
                            // Find (K274): the search's bar opened, or the
                            // next match further back if it is open.
                            Some(Event::KeyCode { code: KEY_F, down: true, modifiers: held }) if held & ctrl_shift == ctrl_shift => {
                                let Pane { grid, view, selection, search, .. } = &mut panes[focus];
                                match search.as_mut() {
                                    Some(open) => find(open, grid, view, selection, true),
                                    None => {
                                        *search = Some(Search::default());
                                        println!("[term] window {}: find", window.id());
                                    }
                                }
                                swallow = true;
                            }
                            // The search's keys, while its bar is open: the
                            // query typed, Enter or Up the next match back,
                            // Down the next forward, Escape closes it (what
                            // was found stays selected, to be copied).
                            Some(Event::Key(bytes)) if panes[focus].search.is_some() => {
                                let Pane { grid, view, selection, search, shown, place: pane_place, .. } = &mut panes[focus];
                                let open = search.as_mut().expect("is some");
                                match bytes {
                                    b"\x1b" => {
                                        *search = None;
                                        shown.forget_row(pane_place.rows - 1);
                                    }
                                    b"\r" | b"\x1b[A" => find(open, grid, view, selection, true),
                                    b"\x1b[B" => find(open, grid, view, selection, false),
                                    [0x7F] | [0x08] => {
                                        open.query.pop();
                                        open.found = None;
                                        find(open, grid, view, selection, true);
                                    }
                                    _ => {
                                        let text = core::str::from_utf8(bytes).unwrap_or("");
                                        if !text.is_empty() && !text.chars().any(char::is_control) {
                                            open.query.extend(text.chars().take(QUERY_MAX.saturating_sub(open.query.len())));
                                            open.found = None;
                                            find(open, grid, view, selection, true);
                                        }
                                    }
                                }
                            }
                            // Through the line discipline: shown here, and
                            // to the shell when it is a whole line (or at
                            // once, in a raw mode) - held if the shell
                            // lags, not lost (K?-lost-key).
                            Some(Event::Key(bytes)) => {
                                let Pane { grid, keys, discipline, shell_keys, view, selection, .. } = &mut panes[focus];
                                let shell_keys = *shell_keys;
                                if selection.any && !selection.dragging {
                                    *selection = Selection::default();
                                }
                                if view.back > 0 {
                                    *view = View::default();
                                    *selection = Selection::default();
                                }
                                // The cursor keys in the application's form
                                // when the program asked (DECCKM, term-6):
                                // `ESC O A`, as vi and less expect after
                                // `ESC [ ? 1 h`.
                                let mut cursor_key = [0x1b, b'O', 0];
                                let bytes = match bytes {
                                    [0x1b, b'[', last @ (b'A' | b'B' | b'C' | b'D' | b'H' | b'F')] if grid.cursor_keys_application() => {
                                        cursor_key[2] = *last;
                                        &cursor_key[..]
                                    }
                                    _ => bytes,
                                };
                                discipline.key(bytes, &mut |shown: &[u8]| show(grid, &mut wrote, &mut spoken, shown), &mut |piece: &[u8]| Pane::send_keys(keys, shell_keys, piece));
                            }
                            // Shift+Page Up and Down (K270): the view a page up
                            // or down the history - a page less a line, so
                            // that one line stays in sight.
                            // The keypad in the application's form, when
                            // the program asked (`ESC =`, term-6): `ESC O`
                            // and a letter, whatever Num Lock says; the
                            // key's own bytes, which follow, dropped.
                            Some(Event::KeyCode { code, down: true, modifiers: held })
                                if only(held, 0)
                                    && panes[focus].search.is_none()
                                    && panes[focus].grid.keypad_application()
                                    && KEYPAD_APPLICATION.iter().any(|&(key, _)| key == code) =>
                            {
                                let letter = KEYPAD_APPLICATION.iter().find(|&&(key, _)| key == code).map_or(b'p', |&(_, letter)| letter);
                                let Pane { keys, shell_keys, .. } = &mut panes[focus];
                                Pane::send_keys(keys, *shell_keys, &[0x1b, b'O', letter]);
                                swallow = true;
                            }
                            Some(Event::KeyCode { code: code @ (PAGE_UP | PAGE_DOWN), down: true, modifiers }) if modifiers & gui::protocol::SHIFT != 0 => {
                                let Pane { grid, view, selection, place: pane_place, .. } = &mut panes[focus];
                                let page = pane_place.rows.saturating_sub(1).max(1);
                                let back = if code == PAGE_UP { view.back + page } else { view.back.saturating_sub(page) };
                                scroll(view, selection, grid, back);
                                swallow = true;
                            }
                            // The wheel (K270): WHEEL_LINES a click, up the
                            // history when turned away from the user - or,
                            // to a program that asked for the mouse (K273),
                            // a report of it.
                            Some(Event::Wheel { x, y, clicks }) => {
                                if let Some(p) = pane_at(&panes, &tabs[current], x, y) {
                                    let Pane { grid, view, selection, place: pane_place, rect, keys, shell_keys, .. } = &mut panes[p];
                                    let at = cell_at(pane_place, grid, x - rect.x, y - rect.y);
                                    match grid.mouse().filter(|_| modifiers & gui::protocol::SHIFT == 0) {
                                        Some(mouse) => {
                                            for _ in 0..clicks.unsigned_abs() {
                                                report(mouse, Report::Wheel { up: clicks > 0 }, at, keys, *shell_keys);
                                            }
                                        }
                                        None => {
                                            let lines = usize::from(clicks.unsigned_abs()) * WHEEL_LINES;
                                            let back = if clicks > 0 { view.back + lines } else { view.back.saturating_sub(lines) };
                                            scroll(view, selection, grid, back);
                                        }
                                    }
                                }
                            }
                            // The pointer (K120, K271, K273, K274).
                            Some(Event::Pointer { x, y, buttons }) => {
                                let pressed = buttons & !pointer.buttons;
                                // A press: on the tabs' bar, a tab chosen;
                                // in a pane, the pane given the keys and
                                // the rest of the drag.
                                // A press on the line between two panes
                                // (term-11): the drag moves it. Within a
                                // pad of it, where no cell is.
                                let arranged = gui::terminal::arrange(&place, tabs.len(), &tabs[current]);
                                if pointer.buttons == 0 && buttons & 1 != 0 {
                                    pointer.divider = arranged.splits.iter().rev().find(|d| d.near(x, y, place.pad.max(1) as i32)).copied();
                                }
                                if let Some(divider) = pointer.divider {
                                    // Kept to every pane's least
                                    // (`Divider::share_for`); laid out again
                                    // only when the line moves a pixel.
                                    let size = i64::from(if divider.below { y - divider.area.y } else { x - divider.area.x });
                                    let now = arranged.splits.iter().find(|d| d.split == divider.split).map(|d| d.size());
                                    if let Some((share, _)) = divider.share_for(size).filter(|&(_, moved)| Some(moved) != now) {
                                        tabs[current].set_share(divider.split, share);
                                        relayout(&place, &mut panes, &tabs);
                                        repaint = true;
                                    }
                                    if buttons == 0 {
                                        if let Some(d) = gui::terminal::arrange(&place, tabs.len(), &tabs[current]).splits.iter().find(|d| d.split == divider.split) {
                                            let length = if d.below { d.area.height } else { d.area.width };
                                            println!("[term] window {}: split {} dragged to {} of {length} pixels", window.id(), d.split, d.size());
                                        }
                                        pointer.divider = None;
                                    }
                                } else if pointer.buttons == 0 && buttons != 0 {
                                    let bar = arranged.bar;
                                    if let Some(bar) = bar.filter(|bar| bar.contains(x, y)) {
                                        let tab = ((x - bar.x).max(0) as usize).saturating_sub(place.pad) / (TAB_CELLS * place.cell_width);
                                        if tab < tabs.len() && tab != current {
                                            (current, focus) = (tab, tabs[tab].first());
                                            repaint = true;
                                            println!("[term] window {}: tab {} of {}", window.id(), current + 1, tabs.len());
                                        }
                                        pointer.pane = None;
                                    } else {
                                        pointer.pane = pane_at(&panes, &tabs[current], x, y);
                                        if let Some(p) = pointer.pane.filter(|&p| p != focus) {
                                            focus = p;
                                            println!("[term] window {}: pane {p} has the keys", window.id());
                                        }
                                    }
                                }
                                if let Some(p) = pointer.pane {
                                    let Pane { grid, view, selection, place: pane_place, rect, keys, shell_keys, link_bar, shown, .. } = &mut panes[p];
                                    let shell_keys = *shell_keys;
                                    let at = cell_at(pane_place, grid, x - rect.x, y - rect.y);
                                    let mouse = grid.mouse().filter(|_| modifiers & gui::protocol::SHIFT == 0);
                                    if pointer.buttons == 0 && buttons != 0 {
                                        pointer.reported = mouse.is_some();
                                        pointer.word = false;
                                        // A click: a link's address shown
                                        // (term-24) goes - shown again if
                                        // this is a link's.
                                        if link_bar.is_some() {
                                            set_link_bar(link_bar, shown, pane_place, None);
                                            repaint = true;
                                        }
                                    }
                                    if let (true, Some(mouse)) = (pointer.reported, mouse) {
                                        // To the program that asked (K273):
                                        // each button that went down or
                                        // came up, or the drag.
                                        for b in 0..3u8 {
                                            let bit = [1u8, 4, 2][usize::from(b)];
                                            if pressed & bit != 0 {
                                                report(mouse, Report::Press(b), at, keys, shell_keys);
                                            } else if pointer.buttons & bit != 0 && buttons & bit == 0 {
                                                report(mouse, Report::Release(b), at, keys, shell_keys);
                                            }
                                        }
                                        if pressed == 0 && buttons != 0 && buttons == pointer.buttons && at != pointer.cell {
                                            let b = if buttons & 1 != 0 { 0 } else if buttons & 4 != 0 { 1 } else { 2 };
                                            report(mouse, Report::Drag(b), at, keys, shell_keys);
                                        }
                                    } else if pressed & 1 != 0 && (on_link || modifiers & gui::protocol::CONTROL != 0) {
                                        // Ctrl+click on a link (K274): an
                                        // address or a path - opened, not
                                        // selected.
                                        let line: Vec<char> = (0..pane_place.columns).map(|c| grid.shown_at(view.back, c, at.1)).collect();
                                        if let Some(target) = grid.shown_link(view.back, at.0, at.1) {
                                            // A program's link (OSC 8,
                                            // term-24): its address shown
                                            // first; opened, if a path, by
                                            // the next Ctrl+click.
                                            let (address, whole) = (String::from(target.address), target.whole);
                                            keys.flush(|message| sent(taaj::send(shell_keys, message, &[])));
                                            let bar = hyperlink(&window, shell_keys, p, &address, whole, &mut link_shown);
                                            set_link_bar(link_bar, shown, pane_place, bar);
                                            repaint = true;
                                            on_link = true;
                                        } else if let Some((start, end, kind)) = gui::terminal::link_at(&line, at.0) {
                                            let text: alloc::string::String = line[start..end].iter().collect();
                                            keys.flush(|message| sent(taaj::send(shell_keys, message, &[])));
                                            follow(&window, shell_keys, &text, kind);
                                            on_link = true;
                                        } else {
                                            selection.pointer(at, buttons);
                                        }
                                    } else if on_link {
                                        on_link = buttons & 1 != 0;
                                    } else if pressed & 1 != 0 && pointer.last_click.is_some_and(|(tick, cell)| cell == at && taaj::ticks() - tick < DOUBLE_CLICK) {
                                        // A double click (K273): the word
                                        // under it, selected and copied -
                                        // across the rows a wrapped line
                                        // takes (k273-wrap-word-1), as far
                                        // as the view shows them.
                                        let top = grid.history_len().saturating_sub(view.back);
                                        let (columns, rows) = (pane_place.columns, pane_place.rows);
                                        let text = |line: usize| ((0..columns).map(|c| grid.line_at(line, c)).collect(), grid.goes_on(line));
                                        if let Some((start, end)) = gui::terminal::word_across(top + at.1, at.0, grid.lines(), text) {
                                            let in_view = |(line, column): (usize, usize), first: bool| match line.checked_sub(top) {
                                                Some(row) if row < rows => (column, row),
                                                Some(_) => (columns - 1, rows - 1),
                                                None if first => (0, 0),
                                                None => (columns - 1, rows - 1),
                                            };
                                            *selection = Selection { anchor: in_view(start, true), end: in_view(end, false), dragging: false, any: true };
                                            copy_selection(&window, grid, *view, selection, "double click");
                                        }
                                        pointer.word = true;
                                        pointer.last_click = None;
                                    } else if !pointer.word {
                                        // Selecting with the pointer
                                        // (K120): copied when the button
                                        // comes up (K273).
                                        let was = selection.dragging;
                                        selection.pointer(at, buttons);
                                        if was && !selection.dragging && selection.any {
                                            copy_selection(&window, grid, *view, selection, "selection");
                                        }
                                    }
                                    if pressed & 1 != 0 && !pointer.word {
                                        pointer.last_click = Some((taaj::ticks(), at));
                                    }
                                    pointer.cell = at;
                                }
                                // With Ctrl held and no button (term-8, K274):
                                // the link under the pointer underlined, as
                                // Ctrl+click would open it.
                                if buttons == 0 && pointer.buttons == 0 && modifiers & gui::protocol::CONTROL != 0 {
                                    let under = pane_at(&panes, &tabs[current], x, y);
                                    for (p, pane) in panes.iter_mut().enumerate() {
                                        let link = if Some(p) == under {
                                            let at = cell_at(&pane.place, &pane.grid, x - pane.rect.x, y - pane.rect.y);
                                            let line: Vec<char> = (0..pane.place.columns).map(|c| pane.grid.shown_at(pane.view.back, c, at.1)).collect();
                                            gui::terminal::link_at(&line, at.0).map(|(start, end, _)| (at.1, start, end))
                                        } else {
                                            None
                                        };
                                        if pane.link != link {
                                            if let Some((row, start, end)) = link {
                                                println!("[term] window {}: pane {p}: a link under the pointer, row {row}, columns {start} to {end}", window.id());
                                            }
                                            pane.link = link;
                                            repaint = true;
                                        }
                                    }
                                }
                                // Any motion (1003, term-6): a move with no
                                // button held, over a pane whose program
                                // asked - one report a cell.
                                if buttons == 0 && pointer.buttons == 0 {
                                    if let Some(p) = pane_at(&panes, &tabs[current], x, y) {
                                        let Pane { grid, place: pane_place, rect, keys, shell_keys, .. } = &mut panes[p];
                                        let at = cell_at(pane_place, grid, x - rect.x, y - rect.y);
                                        if let Some(mouse) = grid.mouse().filter(|mouse| mouse.motion && modifiers & gui::protocol::SHIFT == 0) {
                                            if at != pointer.cell {
                                                report(mouse, Report::Motion, at, keys, *shell_keys);
                                                pointer.cell = at;
                                            }
                                        }
                                    }
                                }
                                if buttons == 0 {
                                    pointer.pane = None;
                                    pointer.word = false;
                                    pointer.reported = false;
                                }
                                pointer.buttons = buttons;
                            }
                            // Ctrl+Shift+C: the selection, to the clipboard.
                            // Ctrl+Shift+X (J49) the same: what a terminal
                            // has shown can't be taken back out of it.
                            Some(Event::Copy | Event::Cut) => {
                                let Pane { grid, view, selection, .. } = &panes[focus];
                                if !copy_selection(&window, grid, *view, selection, "Ctrl+Shift+C") {
                                    println!("[term] copy: nothing is selected");
                                }
                            }
                            // Ctrl+Shift+V: the clipboard's text, typed to
                            // the shell with the keys.
                            Some(Event::Paste(length)) => {
                                if let [memory, rest @ ..] = handles {
                                    let Pane { grid, keys, discipline, shell_keys, .. } = &mut panes[focus];
                                    let shell_keys = *shell_keys;
                                    // The keys typed before it go first.
                                    keys.flush(|message| sent(taaj::send(shell_keys, message, &[])));
                                    // Bracketed (2004, term-6) if the program
                                    // asked: it then knows typed from pasted.
                                    // Asked by DECSET 2004 on the screen, or
                                    // by MODE_PASTE (term-16: the shell's
                                    // line editor, which writes no escape a
                                    // serial console would show). A paste
                                    // cannot end its own brackets: the
                                    // discipline drops its ESCs.
                                    let canonical = discipline.mode() & input::discipline::CANONICAL != 0;
                                    let bracketed = grid.bracketed_paste() || discipline.pastes_bracketed();
                                    // Read line by line here: the marks go
                                    // round the discipline, as term-6 sent
                                    // them. Read key by key: through it
                                    // (`paste_bracketed`), so the end mark
                                    // never overtakes keys kept for the
                                    // reader's next READ (term-16).
                                    if bracketed && canonical {
                                        sent(taaj::send(shell_keys, input::discipline::PASTE_START, &[]));
                                    }
                                    paste(*memory, length, shell_keys, discipline, bracketed && !canonical, &mut |shown: &[u8]| show(grid, &mut wrote, &mut spoken, shown));
                                    if bracketed && canonical {
                                        sent(taaj::send(shell_keys, input::discipline::PASTE_END, &[]));
                                    }
                                    if bracketed {
                                        println!("[term] window {}: the paste bracketed", window.id());
                                    }
                                    handles = rest;
                                }
                            }
                            // Its corner dragged (K40): as many whole cells
                            // as fit in the size asked - the window made
                            // exactly that - the text kept, and all of it
                            // drawn again. `stty size` says the new size.
                            // Its corner dragged (K40): the size asked, kept
                            // until this batch's events are all taken - a
                            // drag sends many, and each would wrap every
                            // pane's text again (term-19): once a frame.
                            Some(Event::Resize { width, height }) => resize_asked = Some((width, height)),
                            // An extra terminal's close box (the first has
                            // none): it ends, and its shells with it - their
                            // keys are gone.
                            Some(Event::Close) => {
                                println!("[term] window {} closed: this terminal ends", window.id());
                                return 0;
                            }
                            // The panel's menu (K119): a program to start,
                            // which the shell may do - passed on to the
                            // first pane's shell (the terminal's own),
                            // after the keys typed before it.
                            Some(Event::Launch(name)) => {
                                let Pane { keys, shell_keys, .. } = &mut panes[0];
                                let shell_keys = *shell_keys;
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
                                looks.contrast = on;
                                colours = Colours::new(format, looks);
                                repaint = true;
                                println!("[term] window {}: high contrast {}", window.id(), if on { "on" } else { "off" });
                            }
                            // The light theme (K231, term-4): dark text on a
                            // pale background - high contrast, if on, still
                            // wins. Every pane drawn again in it.
                            Some(Event::Light(on)) => {
                                looks.light = on;
                                colours = Colours::new(format, looks);
                                repaint = true;
                                println!("[term] window {}: light theme {}", window.id(), if on { "on" } else { "off" });
                            }
                            // Subpixel text (K231, m8-small-1): the fonts
                            // drawn the new way (made now if not yet: they
                            // would be at the first character), every pane
                            // drawn again. The cells' built-in bitmap
                            // letters have no edges to colour.
                            Some(Event::Subpixel(way)) => {
                                if let Some(glyphs) = fonts(place.scale) {
                                    glyphs.set_render(way.render(glyphs.render()));
                                }
                                repaint = true;
                                println!("[term] window {}: subpixel text {}", window.id(), way.value());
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
                            // What the display says (`Speak`), and a
                            // window's own text (`SpeakAfter`, K127,
                            // reader-queue-1): said once the display's
                            // words are said, never over them
                            // (`taaj::speaker::say_after`). Before this arm,
                            // `SpeakAfter` fell to `_` and windows' text
                            // went unsaid.
                            Some(event @ (Event::Speak(_) | Event::SpeakAfter(_))) => {
                                if speaker.is_none() {
                                    // SAFETY: as in `main`: the main thread's
                                    // alone, and no reference to it is kept.
                                    speaker = unsafe { (*(&raw mut NAMES)).take() }.and_then(|names| Speaker::start(taaj::services::Services::new(names)));
                                    if speaker.is_none() {
                                        println!("[term] the screen reader has no voice: no names, or no thread");
                                    }
                                }
                                if let Some(speaker) = &speaker {
                                    match gui::spoken::Voice::of(&event) {
                                        Some(gui::spoken::Voice::Say(text)) => speaker.say(text),
                                        Some(gui::spoken::Voice::After(text)) => speaker.say_after(text),
                                        Some(gui::spoken::Voice::Hush) => speaker.hush(),
                                        None => {}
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
        // Every pane but the first is copied out for a crash (`Kept`):
        // after anything came, when there are others (or were: the
        // count kept must come down to what is left).
        // And every pane's line discipline (m8-small-1): the first
        // pane's too, alone - a key typed or a mode asked for is
        // something taken.
        if taken > 0 {
            kept_dirty |= panes.len() > 1 || kept.is_some();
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
            // A new display starts with high contrast and the light theme
            // off; it says so if either is turned on again.
            looks = Looks::default();
            colours = Colours::new(format, looks);
            // And with the screen reader off, as high contrast - and not
            // sending every move of the pointer (term-8): asked again below.
            spoken = None;
            motion = false;
            paint(&mut window, &place, &colours, &mut panes, &tabs, current, focus);
            println!("[term] the display was replaced: {} lines shown again in window {}", panes[0].grid.rows_used(), window.id());
            continue;
        }
        // Keys typed while a shell read nothing, past what is kept for it
        // (`input::discipline::KEPT_MAX`): said, not lost silently.
        for pane in panes.iter_mut() {
            let dropped = pane.discipline.take_dropped();
            if dropped > 0 {
                println!("[term] {dropped} keys dropped: typed while nothing read them, more than are kept");
            }
        }
        // Every move of the pointer (term-8): asked for while a pane's
        // program has any-motion reports on (1003) or Ctrl is held, and
        // given back when neither - checked after each event and piece of
        // output, which is when either changes.
        let want = modifiers & gui::protocol::CONTROL != 0 || panes.iter().any(|pane| pane.grid.mouse().is_some_and(|mouse| mouse.motion));
        if want != motion {
            window.motion(want);
            motion = want;
            println!("[term] window {}: every move of the pointer {}", window.id(), if want { "asked for" } else { "no longer asked for" });
        }
        // What was shown, said once the output has paused (K127).
        // Its corner dragged (K40): as many whole cells as fit in the
        // size last asked - the window made exactly that - the text
        // wrapped again (term-19), and all of it drawn again. `stty size`
        // says the new size.
        // Every pane's grid told the terminal's own colours (term-22), for
        // programs that ask (OSC 10, 11): as they are now - the theme and
        // high contrast change them - and for panes made since.
        for pane in panes.iter_mut() {
            pane.grid.set_default_colours(colours.palette.text, colours.palette.background);
        }
        if let Some((width, height)) = resize_asked {
            let fit = |room: u32, cell: usize, most: usize| ((room as usize).saturating_sub(2 * place.pad) / cell).clamp(1, most);
            let (columns, rows) = (fit(width, place.cell_width, MAX_COLUMNS), fit(height, place.cell_height, MAX_ROWS));
            let (width, height) = ((columns * place.cell_width + 2 * place.pad) as u32, (rows * place.cell_height + 2 * place.pad) as u32);
            match window.resize(width, height) {
                Ok(()) => {
                    (place.columns, place.rows, place.content_width, place.content_height) = (columns, rows, width, height);
                    relayout(&place, &mut panes, &tabs);
                    repaint = true;
                    let now = &panes[focus];
                    println!("[term] window {}: now {}x{}, its text wrapped again ({} lines of history)", window.id(), now.place.columns, now.place.rows, now.grid.history_len());
                }
                Err(error) => println!("[term] window {}: cannot resize: {}", window.id(), error.describe()),
            }
        }
        if let Some(text) = spoken.as_mut().and_then(|spoken| spoken.take(taaj::ticks())) {
            window.say(text.as_bytes());
        }
        // The find bars whose count is due (k274-fold-1): counted again,
        // drawn with the pane below. Not logged: output may come ten
        // times a second.
        let now = taaj::ticks();
        // The cursor's blink (k269-reports-1): the pane with the keys
        // only; the others' cursors are steady.
        for (p, pane) in panes.iter_mut().enumerate() {
            pane.cursor_off = p == focus && pane.blinks(window_has_keys) && !gui::terminal::blink_shown(blink_since, now);
        }
        for pane in panes.iter_mut() {
            let Pane { grid, search, .. } = pane;
            if let Some(open) = search.as_mut().filter(|open| open.recount_due.is_some_and(|due| now >= due)) {
                open.recount_due = None;
                open.count = Some(grid.count(&open.query, open.found, gui::terminal::FIND_COUNT_MAX));
            }
        }
        if repaint {
            paint(&mut window, &place, &colours, &mut panes, &tabs, current, focus);
            if wrote > 0 {
                window.wrote(wrote);
            }
            continue;
        }
        let mut changed = Rect::default();
        let mut surface = window.surface();
        for p in tabs[current].panes() {
            changed = changed.union(&sync_pane(&mut surface, &colours, &mut panes[p]));
        }
        drop(surface);
        if !changed.is_empty() {
            if wrote > 0 {
                window.wrote(wrote);
            }
            window.damage(changed);
        }
    }
}

/// The pane of `tab` under (x, y), in the window's pixels.
fn pane_at(panes: &[Pane], tab: &Node, x: i32, y: i32) -> Option<usize> {
    tab.panes().into_iter().find(|&p| panes[p].rect.contains(x, y))
}

/// A mouse report (K273) to the program reading the pane's keys - as it
/// comes, not through the line discipline: a program that asks for the
/// mouse reads raw keys.
fn report(mouse: console::Mouse, what: Report, (column, row): (usize, usize), keys: &mut Held<32, PIECE_MAX>, shell_keys: Handle) {
    let mut bytes = [0u8; 32];
    let n = mouse.encode(what, column, row, &mut bytes);
    if n > 0 {
        Pane::send_keys(keys, shell_keys, &bytes[..n]);
        // Presses and releases said (not drags or the wheel, which come
        // many at a time): what the program was sent goes to its screen,
        // not to the log, and the boot test reads the log.
        if let Report::Press(button) | Report::Release(button) = what {
            let how = if matches!(what, Report::Press(_)) { "press" } else { "release" };
            println!("[term] a mouse report for the program: {how} of button {button} at column {column}, row {row}, {} form", if mouse.sgr { "SGR's" } else { "xterm's" });
        }
    }
}

/// What a pane's program asked of the clipboard (term-17, OSC 52). Set
/// only if the machine's settings say `terminal.clipboard-write=allow`
/// (asked each time: rare, and a change is heard at once) - else any
/// output, a file from the web among it, could put a command there for
/// the user to paste. When it is set, the user is told by a notice on
/// the screen, not only the log: the tabs' bar is not there with one
/// tab, so the desktop's notification. What it holds is never told.
fn clipboard_request(window: &Window, p: usize, request: console::ClipboardRequest) {
    use console::ClipboardRequest;
    let id = window.id();
    match request {
        ClipboardRequest::Set(bytes) => {
            // SAFETY: SETTINGS is touched by the main thread only.
            let settings = unsafe { *(&raw const SETTINGS) };
            let value = settings.and_then(|settings| setting(settings, gui::terminal::CLIPBOARD_SETTING).ok().flatten());
            if !gui::terminal::clipboard_write_allowed(value.as_deref()) {
                println!("[term] window {id}: pane {p}'s program asked to set the clipboard ({} bytes): refused - {}=allow lets programs", bytes.len(), gui::terminal::CLIPBOARD_SETTING);
                return;
            }
            match window.copy(bytes) {
                Ok(()) => {
                    println!("[term] window {id}: pane {p}'s program set the clipboard: {} bytes", bytes.len());
                    let _ = taaj::window::notify(&alloc::format!("A program in the terminal set the clipboard ({} bytes)", bytes.len()));
                }
                Err(error) => println!("[term] window {id}: the clipboard was not set: {error:?}"),
            }
        }
        ClipboardRequest::Query => println!("[term] window {id}: pane {p}'s program asked what the clipboard holds: never answered"),
        ClipboardRequest::TooLong => println!("[term] window {id}: pane {p}'s program asked to set the clipboard with more than {} bytes: refused", console::OSC_CLIPBOARD_MAX),
        ClipboardRequest::Bad => println!("[term] window {id}: pane {p}'s program asked to set the clipboard with what is not base64: refused"),
    }
}

/// The selection's text to the clipboard (K120; on its own when a drag or
/// a double click ends, K273). False if nothing is selected.
fn copy_selection(window: &Window, grid: &Grid, view: View, selection: &Selection, how: &str) -> bool {
    // Up to four bytes a character (K43): on the heap, as it would not
    // fit on the stack; no more than the clipboard takes.
    let mut copied = alloc::vec![0u8; (MAX_COLUMNS * MAX_ROWS * 4 + MAX_ROWS).min(gui::protocol::CLIPBOARD_MAX as usize)];
    let n = selection.text(grid, view, &mut copied);
    if n == 0 {
        return false;
    }
    if window.copy(&copied[..n]).is_ok() {
        println!("[term] copied {n} bytes ({how})");
    }
    true
}

/// A new pane for a shell whose screen and keys came (K271): in a tab of
/// its own, or beside the tab's panes. Its index.
/// The kept panes at the front of `wanted` whose shells were taken back
/// from init (k271-crash-1), put back in their order: how many. Each is
/// put back once every pane before it has come - a new shell asked for
/// one of those comes as a message, and the panes are numbered as they
/// come, which must be their kept order.
#[allow(clippy::too_many_arguments)]
fn kept_shells_back(wanted: &mut alloc::collections::VecDeque<Want>, panes: &mut Vec<Pane>, tabs: &mut Vec<Node>, current: &mut usize, kept: Option<&Kept>, place: &Place, window: u32) -> usize {
    let mut back = 0;
    while let Some(&Want::Restore(Some((text, keys, id)))) = wanted.front() {
        wanted.pop_front();
        let at = add_pane(panes, tabs, Want::Restore(None), text, keys, place);
        let pane = &mut panes[at];
        pane.held = Some(id);
        // The shell is not new: it may be waiting for a line, or a
        // program in it for raw keys - the mode and the half-typed line
        // as written down (m8-small-1), as the first pane's.
        pane.discipline = discipline_back(kept, at);
        if kept.is_some_and(|kept| kept.typed(at).is_some()) {
            println!("[term] window {window}: pane {at}'s line discipline was kept: mode {:#x}, {} bytes typed", pane.discipline.mode(), pane.discipline.line().len());
        }
        put_back(panes, tabs, current, kept, at, true, window);
        back += 1;
    }
    back
}

/// Pane `at`, one that was there before the terminal crashed (term-4),
/// come back: its text as it was, and - the panes come back in their
/// order - the tabs' shapes with every pane come so far. `shell_kept`:
/// its shell is the one it had (k271-crash-1), which goes on where it
/// was; otherwise a new shell's, said in the pane under its old text.
fn put_back(panes: &mut [Pane], tabs: &mut Vec<Node>, current: &mut usize, kept: Option<&Kept>, at: usize, shell_kept: bool, window: u32) {
    let mut kept_bytes = 0;
    if let Some(kept) = kept {
        let (room, slot) = kept.text(at);
        let grid = &mut panes[at].grid;
        let (bytes, rows) = console::join_kept(room, slot, |piece| grid.write_all(piece, &mut |_| {}));
        kept_bytes = bytes;
        if rows > 0 {
            let slot_text = slot.len().saturating_sub(console::KEPT_SLOT_HEADER);
            println!("[term] window {window}: pane {at}'s history came back from init: {kept_bytes} bytes (its slot holds {slot_text}; {rows} older rows from its room)");
        }
        if !shell_kept {
            panes[at].grid.write_all(b"\r\n[the terminal was restarted: a new shell]\r\n", &mut |_| {});
        }
        *tabs = kept.tabs(panes.len());
        *current = kept.current().min(tabs.len() - 1);
    }
    let shell = if shell_kept { "its shell kept" } else { "a new shell" };
    println!("[term] window {window}: pane {at} put back, its text kept ({kept_bytes} bytes), {shell}");
}

fn add_pane(panes: &mut Vec<Pane>, tabs: &mut Vec<Node>, want: Want, text: Handle, shell_keys: Handle, place: &Place) -> usize {
    let mut grid: alloc::boxed::Box<Grid> = zeroed();
    grid.reset(place.columns, place.rows);
    let mut shown: alloc::boxed::Box<Shown> = zeroed();
    shown.forget();
    let at = panes.len();
    panes.push(Pane {
        grid: Owned::Heap(grid),
        shown: Owned::Heap(shown),
        text,
        shell_keys,
        keys: Held::new(),
        // A new shell asks for keys when it is ready, as the first.
        discipline: Discipline::not_asked(),
        view: View::default(),
        selection: Selection::default(),
        search: None,
        link: None,
        link_bar: None,
        cursor_off: false,
        place: *place,
        rect: Rect::default(),
        title: None,
        directory: None,
        unseen: false,
        kept_changed: false,
        kept_id: next_pane_id(),
        held: None,
        deep: alloc::boxed::Box::new(console::Deep::new(console::DEEP_BUDGET)),
    });
    attach_deep(&mut panes[at]);
    match want {
        Want::Split { pane, below } if tabs.iter_mut().any(|tab| tab.split(pane, at, below)) => {}
        // Put in its tab by the kept shapes, when they are read again.
        Want::Restore(_) => {}
        _ => tabs.push(Node::Pane(at)),
    }
    at
}

/// Pane `p` taken away (its shell ended, or Ctrl+Shift+W): out of its
/// tab - and the tab with it, if it was the last there - the indices
/// after it one less; the keys to the first pane of the tab shown.
fn close_pane(panes: &mut Vec<Pane>, tabs: &mut Vec<Node>, current: &mut usize, focus: &mut usize, p: usize) {
    if p == 0 || p >= panes.len() {
        return;
    }
    panes.remove(p);
    let shown_tab = *current;
    let mut kept = Vec::new();
    for (k, tab) in core::mem::take(tabs).into_iter().enumerate() {
        // Its half's place to the other half (`Node::without`); a tab
        // whose only pane it was, gone.
        match tab.without(p) {
            Some(tab) => kept.push(tab),
            None if k < shown_tab => *current -= 1,
            None => {}
        }
    }
    *tabs = kept;
    *current = (*current).min(tabs.len() - 1);
    *focus = tabs[*current].first();
}

/// Every pane's place in the window (K271), its tab's layout, and its
/// grid the size of its place.
fn relayout(place: &Place, panes: &mut [Pane], tabs: &[Node]) {
    for tab in tabs {
        for (p, rect) in gui::terminal::arrange(place, tabs.len(), tab).panes {
            let pane = &mut panes[p];
            pane.rect = rect;
            pane.place = gui::terminal::pane(place, rect.width, rect.height, MAX_COLUMNS, MAX_ROWS);
            if pane.grid.size() != (pane.place.columns, pane.place.rows) {
                pane.resize_keeping_selection();
                // Wrapped again: its kept text differs (small-term-1).
                pane.kept_changed = true;
                // Its shell told (winch-1): it sends SIGWINCH to what
                // runs, which asks SIZE and gets the grid's new size.
                // After the keys typed before it, as LAUNCH goes; held
                // with them if the shell's queue is full. Every change
                // of a pane's cells comes here: the window resized, a
                // split, a pane closed, a line moved, zoom.
                let (columns, rows) = pane.grid.size();
                let told = abi::stream::resized_message(columns as u16, rows as u16);
                Pane::send_keys(&mut pane.keys, pane.shell_keys, &told);
            }
        }
    }
}

/// A pane brought in line with its grid, in its part of the window, and
/// its search's bar over its bottom row (K274). Returns what was drawn,
/// in the window's pixels.
fn sync_pane(surface: &mut Surface, colours: &Colours, pane: &mut Pane) -> Rect {
    let rect = pane.rect;
    let (mut part, _) = surface.region(rect);
    // Every match of the search in sight (term-10), highlighted; the one
    // found is the selection, inverted.
    let matches = Matches::of(&pane.grid, pane.view, pane.search.as_ref());
    let marks = Marks { selection: &pane.selection, matches: &matches, link: pane.link, cursor_off: pane.cursor_off };
    let mut changed = sync(&mut part, &pane.place, colours, &pane.grid, pane.view, &mut pane.shown, &marks);
    if let Some(open) = &pane.search {
        changed = changed.union(&bar(&mut part, &pane.place, colours, open));
        pane.shown.forget_row(pane.place.rows - 1);
    }
    if let Some(text) = &pane.link_bar {
        changed = changed.union(&link_bar(&mut part, &pane.place, colours, text));
        for row in pane.place.rows - link_bar_rows(&pane.place, text)..pane.place.rows {
            pane.shown.forget_row(row);
        }
    }
    if changed.is_empty() {
        changed
    } else {
        Rect::new(changed.x + rect.x, changed.y + rect.y, changed.width, changed.height)
    }
}

/// The next match of the search (K274) - further back (`older`) or
/// forward from the last one, or from the end if there was none - shown:
/// the view moved to it, and it selected. Said in the log, for the
/// tests and for whoever reads it.
fn find(search: &mut Search, grid: &Grid, view: &mut View, selection: &mut Selection, older: bool) {
    // Counted here, whatever output came before the key (k274-fold-1).
    search.recount_due = None;
    if search.query.is_empty() {
        search.missed = false;
        search.count = None;
        return;
    }
    let from = search.found.unwrap_or((usize::MAX, 0));
    let from = if search.found.is_none() && !older { (0, usize::MAX) } else { from };
    match grid.find(&search.query, from, older) {
        Some((line, column)) => {
            let (back, row) = grid.view_of(line);
            *view = View { back };
            // Selected whole: a match across a wrapped line (K274) ends on
            // a later row, which the view shows - it is at most the text's
            // last line, and the view goes down to it.
            // In cells, not characters: a wide character covers two
            // (term-26).
            let (end_line, end) = grid.match_end(line, column, grid.match_cells(&search.query, line, column));
            let end_row = (row + (end_line - line)).min(grid.size().1 - 1);
            *selection = Selection { anchor: (column, row), end: (end, end_row), dragging: false, any: true };
            search.found = Some((line, column));
            search.missed = false;
            let count = grid.count(&search.query, search.found, gui::terminal::FIND_COUNT_MAX);
            search.count = Some(count);
            // How many are highlighted with it (term-10), for the tests;
            // and its place of how many (term-find-count-1), after it, so
            // the boot tests' patterns for the line still match.
            let in_sight = Matches::of(grid, *view, Some(search)).count();
            println!(
                "[term] found \"{}\": line {line} of {}, column {column}, {in_sight} in sight, match {}",
                search.query.iter().collect::<alloc::string::String>(),
                grid.lines(),
                gui::terminal::find_status(count.place, count.total, count.more, false)
            );
        }
        None => {
            search.missed = true;
            // The place of the last one found stays (it is still
            // selected): "12 of 12, no more".
            search.count = Some(grid.count(&search.query, search.found, gui::terminal::FIND_COUNT_MAX));
            println!("[term] \"{}\" not found {}", search.query.iter().collect::<alloc::string::String>(), if older { "further back" } else { "further on" });
        }
    }
}

/// The search's bar (K274), over the bottom row: what is looked for,
/// inverted, then which match of how many (term-find-count-1: "3 of
/// 12", "(not found)"). Returns where it is.
fn bar(surface: &mut Surface, place: &Place, colours: &Colours, search: &Search) -> Rect {
    let row = place.rows - 1;
    let mut text: Vec<char> = "find: ".chars().chain(search.query.iter().copied()).collect();
    if let Some(count) = search.count.filter(|_| !search.query.is_empty()) {
        text.extend("  ".chars().chain(gui::terminal::find_status(count.place, count.total, count.more, search.missed).chars()));
    }
    for column in 0..place.columns {
        let c = text.get(column).copied().unwrap_or(' ');
        // The cursor at the query's end.
        cell(surface, place, colours, None, column, row, c, Attr(console::INVERSE), (column == 6 + search.query.len()).then_some(CursorShape::Default), Mark::None);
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

/// A Ctrl+click on a program's link (term-24, OSC 8): its whole address
/// in the desktop's notification - its text on the screen is the
/// program's to choose, and need not say where it goes - and, if this
/// is the second Ctrl+click on it and its address is a path, the path
/// opened as a path Ctrl+clicked in the text is (`follow`: the shell's
/// OPEN, the path its own argument). No other address opens anything:
/// there is no browser yet. The log says what was done, not the address.
fn hyperlink(window: &Window, shell_keys: Handle, p: usize, address: &str, whole: bool, shown: &mut Option<(String, u64)>) -> Option<Vec<char>> {
    use gui::terminal::LinkClick;
    let id = window.id();
    let (log, bar) = match gui::terminal::link_click(shown, address, whole, taaj::ticks()) {
        LinkClick::Open(path) => {
            follow(window, shell_keys, &path, Link::Path);
            return None;
        }
        LinkClick::Shown => ("shown; Ctrl+click again to open", alloc::format!("link: {address}   (Ctrl+click it again to open it)")),
        LinkClick::NotAPath => ("shown; not a path, not opened", alloc::format!("link: {address}   (not opened: only a file's path opens - there is no browser yet)")),
        LinkClick::Altered => ("shown; changed, not opened", alloc::format!("link, never opened - characters were taken out of it, or it was too long: {address}")),
    };
    println!("[term] window {id}: pane {p}: a link Ctrl+clicked ({} bytes): {log}", address.len());
    Some(bar.chars().collect())
}

/// The rows a link's address takes over a pane's bottom (term-24): as
/// many as it needs, the whole pane at most.
fn link_bar_rows(place: &Place, text: &[char]) -> usize {
    text.len().div_ceil(place.columns.max(1)).clamp(1, place.rows.max(1))
}

/// A pane's link bar (term-24) set, or taken away: the rows it covered
/// drawn again from the grid.
fn set_link_bar(bar: &mut Option<Vec<char>>, shown: &mut Shown, place: &Place, new: Option<Vec<char>>) {
    if let Some(old) = bar.take() {
        for row in place.rows - link_bar_rows(place, &old)..place.rows {
            shown.forget_row(row);
        }
    }
    *bar = new;
}

/// A link's address (term-24) over the pane's bottom rows, inverted as
/// the search's bar is - all of it: what a link's text says is the
/// program's, and the address is where it goes. Returns where it is.
fn link_bar(surface: &mut Surface, place: &Place, colours: &Colours, text: &[char]) -> Rect {
    let rows = link_bar_rows(place, text);
    let top = place.rows - rows;
    for row in top..place.rows {
        for column in 0..place.columns {
            let c = text.get((row - top) * place.columns + column).copied().unwrap_or(' ');
            cell(surface, place, colours, None, column, row, c, Attr(console::INVERSE), None, Mark::None);
        }
    }
    Rect::new(place.pad as i32, (place.pad + top * place.cell_height) as i32, (place.columns * place.cell_width) as u32, (rows * place.cell_height) as u32)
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
