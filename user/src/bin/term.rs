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
//!      here; SIZE, answered here; CRASH_TERMINAL, a test; and those for
//!      the display (STALL, BENCH, KEYS, LAYOUT), passed on to it along
//!      the link, in order.
//!   4  memory init keeps for the text, if it had some
//!
//! The size of the window and of the cells comes from the screen's size
//! alone (`gui::terminal::place`), which the display works out the same
//! way to know where to put it.
//!
//! What is not here yet: the line being typed is the shell's to edit
//! and echo, not the terminal's, so a program cannot ask for raw keys
//! (K?-line-discipline, for termios); and there is one terminal, for the
//! one shell init started (K?-more-terminals).

#![no_std]
#![no_main]

use abi::FramebufferInfo;
use console::{font, Grid, MAX_COLUMNS, MAX_ROWS};
use gfx::{Format, Rect, Surface};
use gui::protocol::Event;
use input::held::{Held, Sent};
use gui::terminal::Place;
use taaj::window::Window;
use taaj::{println, Error, Handle};

taaj::program!(main);

/// The grid when init gave no memory to keep it in. In static memory:
/// at 38 KiB it would crowd the 64 KiB stack.
static mut GRID: Grid = Grid::new(MAX_COLUMNS, MAX_ROWS);

// The kept grid must fit in the memory init keeps for it.
const _: () = assert!(core::mem::size_of::<Grid>() as u64 <= abi::display::KEPT_SIZE);

/// What the window's pixels show now: the character drawn in each
/// cell, and where the cursor is drawn. 0 is "nothing drawn yet", which
/// no cell of the grid ever holds - so the first paint draws everything.
struct Shown {
    cells: [[u8; MAX_COLUMNS]; MAX_ROWS],
    cursor: (usize, usize),
}

static mut SHOWN: Shown = Shown { cells: [[0; MAX_COLUMNS]; MAX_ROWS], cursor: (usize::MAX, usize::MAX) };

impl Shown {
    /// Nothing drawn: the next sync draws every cell (a new window).
    fn forget(&mut self) {
        self.cells = [[0; MAX_COLUMNS]; MAX_ROWS];
        self.cursor = (usize::MAX, usize::MAX);
    }
}

/// Text that came before the screen's description: the shell's, while
/// this terminal was being started (an earlier one crashed). Kept and
/// shown once the grid is there, rather than lost; more than this is.
static mut EARLY: [u8; 4096] = [0; 4096];

/// Most messages taken in before the window is brought up to date: a
/// program that never stops printing must not keep the window frozen.
const BATCH: usize = 64;

/// How long to wait for the window server to answer an OPEN, in ticks.
/// Long: a display that was stopped is being replaced (init gives it
/// 2 s to answer pings, then starts a new one).
const OPEN_PATIENCE: u64 = 1000;

/// The colours, in the screen's format.
struct Colours {
    text: u32,
    background: u32,
}

/// Redraws one cell, with the cursor's underline if it is there.
fn cell(surface: &mut Surface, place: &Place, colours: &Colours, column: usize, row: usize, c: u8, cursor: bool) {
    let (x0, y0) = (place.pad + column * place.cell_width, place.pad + row * place.cell_height);
    surface.fill(Rect::new(x0 as i32, y0 as i32, place.cell_width as u32, place.cell_height as u32), colours.background);
    let glyph = font::glyph(c);
    for dy in 0..place.cell_height {
        let font_row = dy / place.scale;
        // The glyph's rows, then one row of underline for the cursor.
        let bits = match font_row {
            r if r < font::HEIGHT => glyph[r],
            r if r == font::HEIGHT && cursor => 0xFF,
            _ => 0,
        };
        if bits == 0 {
            continue;
        }
        for dx in 0..place.cell_width {
            let font_column = dx / place.scale;
            if font_column < font::WIDTH && bits & (1 << (font::WIDTH - 1 - font_column)) != 0 {
                surface.put((x0 + dx) as i32, (y0 + dy) as i32, colours.text);
            }
        }
    }
}

/// Brings the pixels in line with the grid: draws the cells that differ
/// from what is shown, and moves the cursor. Returns the rectangle (in
/// the window's pixels) holding every cell drawn.
fn sync(surface: &mut Surface, place: &Place, colours: &Colours, grid: &Grid, shown: &mut Shown) -> Rect {
    let (columns, rows) = grid.size();
    let cursor = grid.cursor();
    let mut changed = Rect::default();
    for row in 0..rows {
        for column in 0..columns {
            let c = grid.at(column, row);
            let here = (column, row);
            // A cell is stale if its character changed, or if the
            // cursor arrived or left.
            if shown.cells[row][column] != c || (here == cursor) != (here == shown.cursor) {
                cell(surface, place, colours, column, row, c, here == cursor);
                shown.cells[row][column] = c;
                let (x, y) = (place.pad + column * place.cell_width, place.pad + row * place.cell_height);
                changed = changed.union(&Rect::new(x as i32, y as i32, place.cell_width as u32, place.cell_height as u32));
            }
        }
    }
    shown.cursor = cursor;
    changed
}

/// Opens the terminal's window on `link`, waiting as long as it takes:
/// with no window there is nothing to do but wait for one. Says so once
/// if it does not come at the first try.
fn open(link: Handle, place: &Place) -> Window {
    let mut said = false;
    loop {
        match Window::open_on(link, b"terminal", place.content_width, place.content_height, OPEN_PATIENCE) {
            Ok(window) => return window,
            Err(error) => {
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
fn paint(window: &mut Window, place: &Place, colours: &Colours, grid: &Grid, shown: &mut Shown) {
    shown.forget();
    let (width, height) = (window.width(), window.height());
    let mut surface = window.surface();
    surface.fill(Rect::new(0, 0, width, height), colours.background);
    sync(&mut surface, place, colours, grid, shown);
    window.damage(Rect::new(0, 0, width, height));
}

/// A send's result, as `Held` wants it.
fn sent(result: Result<(), Error>) -> Sent {
    match result {
        Ok(()) => Sent::Sent,
        Err(Error::QueueFull) => Sent::Full,
        Err(_) => Sent::Failed,
    }
}

fn main() -> i64 {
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
    let Some(place) = gui::terminal::place(fb.width, fb.height, font::WIDTH, font::HEIGHT, MAX_COLUMNS, MAX_ROWS) else {
        println!("[term] not one cell fits on a {}x{} screen", fb.width, fb.height);
        return 3;
    };

    // Where the text lives. If init gave memory for it, there: that
    // memory is init's, and is still there when this process is not -
    // so a terminal that replaces one that crashed finds the text as it
    // was, and shows it again.
    let kept = taaj::startup_handle(3)
        .filter(|&memory| taaj::memory_size(memory).is_ok_and(|size| size >= core::mem::size_of::<Grid>() as u64))
        .and_then(|memory| taaj::memory_map(memory, true).ok());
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
        *grid = Grid::new(place.columns, place.rows);
    }
    let kept_lines = if found { grid.rows_used() } else { 0 };
    grid.write_all(&early[..early_length], &mut |_| {});

    let mut window = open(link, &place);
    let format: Format = window.format();
    let colours = Colours { text: format.pixel(0xE0, 0xE8, 0xF0), background: format.pixel(0x10, 0x18, 0x30) };
    // SAFETY: the only reference to SHOWN, taken once; one thread.
    let shown = unsafe { (&raw mut SHOWN).as_mut() }.expect("a static is never null");
    paint(&mut window, &place, &colours, grid, shown);
    println!("[term] console {}x{}, in window {}", place.columns, place.rows, window.id());
    if kept_lines > 0 {
        println!("[term] the text on the screen was kept: {kept_lines} lines shown again");
    }

    // Keys for the shell that found its queue full (K?-lost-key).
    let mut keys = Held::<64, 24>::new();
    loop {
        // Keys the shell had no room for, again first (K?-lost-key); while
        // any are held, the next tick is looked at too.
        keys.flush(|message| sent(taaj::send(shell_keys, message, &[])));
        let deadline = if keys.is_empty() { u64::MAX } else { taaj::ticks() + 1 };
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
                    Err(_) => return 5,
                };
                let (handles, message) = (&handles[..given], &message[..n]);
                match message {
                    [abi::display::TEXT, bytes @ ..] => {
                        grid.write_all(bytes, &mut |_| {});
                        wrote = wrote.saturating_add(bytes.iter().filter(|&&b| (0x20..0x7F).contains(&b)).count() as u32);
                    }
                    // How big this terminal is (K44): to the channel that
                    // came with the question.
                    [abi::display::SIZE] => {
                        if let [answer_to] = *handles {
                            let answer = abi::display::size_answer(place.columns as u16, place.rows as u16);
                            let _ = taaj::send(answer_to, &answer, &[]);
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
                        let _ = taaj::send(link, message, &[]);
                    }
                }
                for &handle in handles {
                    let _ = taaj::close(handle);
                }
            } else {
                match receive(window.handle(), &mut message) {
                    Ok(n) => {
                        if let Some(Event::Key(bytes)) = Event::decode(&message[..n]) {
                            // To the shell - held if it lags, not lost
                            // (K?-lost-key).
                            keys.send(bytes, |message| sent(taaj::send(shell_keys, message, &[])));
                        }
                        // Pointer, focus, key codes: nothing for a
                        // terminal yet. Close: it has no close box.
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
            window = open(link, &place);
            paint(&mut window, &place, &colours, grid, shown);
            println!("[term] the display was replaced: {} lines shown again in window {}", grid.rows_used(), window.id());
            continue;
        }
        let changed = sync(&mut window.surface(), &place, &colours, grid, shown);
        if !changed.is_empty() {
            if wrote > 0 {
                window.wrote(wrote);
            }
            window.damage(changed);
        }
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
