//! paint [FILE.png] [WIDTHxHEIGHT] - a drawing program (paint-1, K236).
//!
//! The picture is FILE, a PNG: read if it is there (the PNG decoder's own
//! limits, then the canvas's: at most 1920x1200 pixels, `gui::canvas`),
//! else a new white canvas, 640x400 or the size given. Saved back to it
//! as a PNG (`image::png::encode`) with Ctrl+S: written beside it first
//! (FILE.saving), then renamed over it in one step - the old picture or
//! the new one is there whatever happens. A FILE that is a symbolic link
//! is followed, so the link stays and its target changes; the old
//! file's mode and attributes are kept (`fileserver::save`).
//!
//! **Without FILE** (chooser-1, K279) - a new canvas, 640x400 or the
//! size given - it has no files at all: Ctrl+O asks
//! the file chooser for a picture to open, Ctrl+S for where to save, and
//! paint is given that one file, nothing else. The chooser writes the
//! save beside the old file and puts it in place when paint says it is
//! written (`App::saved`) - the same one-step replace as above.
//!
//! The left button paints with a round brush; the bar at the top holds
//! the colours, clicked to choose one. Keys: 1 to 8 a colour, `[` and `]`
//! a smaller or bigger brush, Ctrl+Z takes the last stroke back (64 of
//! them at most, 16 MiB of pixels: the oldest are let go), Delete makes
//! the canvas white (a step undo takes back), the arrows move round a
//! canvas bigger than the window. Escape or the close box with changes
//! not saved only warns the first time; again, it closes.
//!
//! The log, for tests: `[paint] FILE: WxH (new)` (or `(opened)`),
//! `saved FILE: N bytes`, `undone` / `nothing to undo`,
//! `closed: N strokes kept for undo`; through the chooser `asked for a
//! file to open|save`, `chose NAME: WxH`, `saved NAME: N bytes`, `the
//! chooser: cancelled|refused|failed`.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gfx::Rect;
use gui::canvas::{self, Area, Canvas, Pixel};
use gui::text::Key;
use image::{Limits, Picture};
use taaj::app::{App, AppEvent};
use gui::chooser::Status;
use fileserver::save;
use taaj::files::{File, Files, Kind};
use taaj::{eprintln, Buffer};

taaj::program!(main);

/// The biggest view of the canvas the window opens with.
const VIEW_MOST: (u32, u32) = (800, 520);
/// The bar of colours above the canvas.
const BAR: u32 = 28;
const SWATCH: u32 = 20;
/// A new canvas's size.
const NEW_SIZE: (u32, u32) = (640, 400);
/// The biggest file it reads (a PNG at the canvas's most is far less).
const FILE_MAX: u64 = 32 << 20;
const WHITE: Pixel = [255, 255, 255, 255];
const COLOURS: [Pixel; 8] = [
    [0, 0, 0, 255],
    [255, 255, 255, 255],
    [220, 40, 40, 255],
    [240, 150, 30, 255],
    [240, 220, 40, 255],
    [40, 170, 70, 255],
    [40, 90, 220, 255],
    [140, 60, 180, 255],
];
const RADII: [u32; 7] = [0, 1, 2, 4, 8, 16, 32];
/// How far an arrow moves the view.
const STEP: u32 = 64;

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<160>::new();
        let _ = write!(line, "[paint] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// The canvas from `bytes`, a PNG.
fn decode(bytes: &[u8]) -> Result<Canvas, String> {
    let picture = image::png::decode(bytes, Limits::default()).map_err(|e| String::from(e.describe()))?;
    Canvas::open(picture.width, picture.height, picture.pixels)
        .map_err(|_| format!("too big to paint ({}x{}; at most {} pixels)", picture.width, picture.height, canvas::PIXELS_MAX))
}

/// All of a file the chooser gave, at most FILE_MAX.
fn read_file(file: &File) -> Result<Vec<u8>, String> {
    let size = file.size().map_err(|e| String::from(e.describe()))?;
    if size > FILE_MAX {
        return Err("it is too big".into());
    }
    let mut bytes = alloc::vec![0u8; size as usize];
    let mut at = 0;
    while at < bytes.len() {
        match file.read_at(at as u64, &mut bytes[at..]) {
            Ok(0) => break,
            Ok(n) => at += n,
            Err(e) => return Err(e.describe().into()),
        }
    }
    bytes.truncate(at);
    Ok(bytes)
}

/// The canvas from FILE, or `None` when there is no such file.
fn read(files: &Files, name: &str) -> Result<Option<Canvas>, String> {
    match files.stat(name) {
        Ok((Kind::Directory, _)) => return Err("it is a directory".into()),
        Ok((_, size)) if size > FILE_MAX => return Err("it is too big".into()),
        Ok(_) => {}
        Err(_) => return Ok(None),
    }
    let mut bytes = Vec::new();
    files.read(name, |piece| bytes.extend_from_slice(piece)).map_err(|e| String::from(e.describe()))?;
    decode(&bytes).map(Some)
}

/// "WxH" as a size.
fn size(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

struct Paint {
    app: App,
    /// The file service and FILE, when started with one; without, every
    /// file comes from the chooser (K279).
    files: Option<Files>,
    name: String,
    /// What the chooser was asked for, until it answers: a save (true)
    /// or an open.
    asked: Option<bool>,
    canvas: Canvas,
    colour: usize,
    radius: usize,
    /// The canvas's pixel at the view's top left.
    left: u32,
    top: u32,
    painting: bool,
    /// Escape or close pressed with changes not saved: the next closes.
    warned: bool,
}

impl Paint {
    fn view(&self) -> (u32, u32) {
        let b = self.app.bounds();
        (b.width.min(self.canvas.width()), b.height.saturating_sub(BAR).min(self.canvas.height()))
    }

    fn draw_bar(&mut self) {
        let width = self.app.bounds().width;
        let (format, panel, text) = (self.app.format, self.app.theme.panel, self.app.theme.text);
        let mut surface = self.app.window.surface();
        surface.fill(Rect::new(0, 0, width, BAR), panel);
        for (i, [r, g, b, _]) in COLOURS.iter().enumerate() {
            let x = 4 + i as i32 * (SWATCH as i32 + 4);
            let edge = if i == self.colour { text } else { panel };
            surface.fill(Rect::new(x - 2, 2, SWATCH + 4, SWATCH + 4), edge);
            surface.fill(Rect::new(x, 4, SWATCH, SWATCH), format.pixel(*r, *g, *b));
        }
        // The brush: a square as wide as it paints (at most the bar's).
        let side = (2 * RADII[self.radius] + 1).min(SWATCH);
        let x = 4 + 8 * (SWATCH as i32 + 4) + 8;
        surface.fill(Rect::new(x, 4 + ((SWATCH - side) / 2) as i32, side, side), text);
        self.app.window.damage(Rect::new(0, 0, width, BAR));
    }

    /// Draws the part of the canvas in `area` (canvas coordinates) that
    /// is in view.
    fn draw_area(&mut self, area: Area) {
        let (vw, vh) = self.view();
        let (x0, y0) = (area.x.max(self.left), area.y.max(self.top));
        let (x1, y1) = ((area.x + area.width).min(self.left + vw), (area.y + area.height).min(self.top + vh));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let format = self.app.format;
        let panel = self.app.theme.panel;
        let mut surface = self.app.window.surface();
        for y in y0..y1 {
            for x in x0..x1 {
                let [r, g, b, a] = self.canvas.at(x, y);
                let pixel = format.mix(panel, format.pixel(r, g, b), a);
                surface.put((x - self.left) as i32, (y - self.top + BAR) as i32, pixel);
            }
        }
        self.app.window.damage(Rect::new((x0 - self.left) as i32, (y0 - self.top + BAR) as i32, x1 - x0, y1 - y0));
    }

    fn draw_all(&mut self) {
        let b = self.app.bounds();
        let panel = self.app.theme.panel;
        self.app.window.surface().fill(Rect::new(0, BAR as i32, b.width, b.height.saturating_sub(BAR)), panel);
        self.app.window.damage(b);
        self.draw_bar();
        let (w, h) = (self.canvas.width(), self.canvas.height());
        self.draw_area(Area { x: 0, y: 0, width: w, height: h });
    }

    fn encode(&self) -> Vec<u8> {
        let picture = Picture { width: self.canvas.width(), height: self.canvas.height(), pixels: self.canvas.pixels().to_vec() };
        image::png::encode(&picture)
    }

    /// Asks the chooser (K279) for a file to open, or where to save.
    fn ask(&mut self, save: bool) {
        if self.asked.is_some() {
            return; // one at a time: the chooser's window is open
        }
        let asked = if save { self.app.choose_save("Save the picture", &self.name) } else { self.app.choose_open("Open a picture") };
        if asked {
            self.asked = Some(save);
            log!("asked for a file to {}", if save { "save" } else { "open" });
        }
    }

    /// The chooser's answer.
    fn chosen(&mut self, status: Status, name: String, file: Option<File>) {
        let Some(save) = self.asked.take() else {
            // Nothing asked for: a save's file is given up all the same.
            drop(file);
            return;
        };
        let file = match (status, file) {
            (Status::Picked, Some(file)) => file,
            (status, _) => {
                let said = match status {
                    Status::Cancelled => "cancelled",
                    Status::Refused => "refused",
                    _ => "failed",
                };
                log!("the chooser: {said}");
                if status != Status::Cancelled {
                    self.app.say("no file");
                }
                return;
            }
        };
        if save {
            let bytes = self.encode();
            let written = file.write_at(0, &bytes);
            drop(file);
            // Only now does the chooser put it in place - or remove it.
            self.app.saved(written.is_ok());
            match written {
                Ok(_) => {
                    self.canvas.saved();
                    self.warned = false;
                    self.name = name;
                    log!("saved {}: {} bytes", self.name, bytes.len());
                    self.app.say("saved");
                }
                Err(error) => {
                    log!("not saved {name}: {}", error.describe());
                    self.app.say("not saved");
                }
            }
            return;
        }
        match read_file(&file).and_then(|bytes| decode(&bytes)) {
            Ok(canvas) => {
                log!("chose {name}: {}x{}", canvas.width(), canvas.height());
                self.canvas = canvas;
                self.name = name;
                (self.left, self.top) = (0, 0);
                self.warned = false;
                self.draw_all();
            }
            Err(why) => {
                log!("{name}: {why}");
                self.app.say("not opened");
            }
        }
    }

    fn save(&mut self) {
        let Some(files) = &self.files else { return self.ask(true) };
        let bytes = self.encode();
        // Beside it first, then renamed over it in one step: a crash at
        // any point leaves either the old picture or the new one under
        // FILE, never neither. That holds because (a) every write is
        // committed - the disk's cache flushed - before the file service
        // answers it (libc's fsync says so: there is nothing left to
        // flush), and (b) TaajFS's rename replaces a file by a file in one
        // commit (Volume::rename; tests `a_rename_replaces_what_unix_lets_it`
        // and the file server's `a_rename_replaces_a_file_on_a_disk`). FAT
        // and /tmp replace too, though FAT promises nothing across a
        // crash. Not remove, then rename: a crash between them lost the
        // picture.
        //
        // And beside the file FILE *is* (fileserver::save, chooser-1): a
        // symbolic link followed first - renaming over the link's name
        // would leave a plain file where the link was - and the old
        // file's mode and attributes put on the new one before the
        // rename. A failed step removes FILE.saving.
        let mut beside = files;
        let done = save::place(&mut beside, &self.name).and_then(|place| match files.write(&place.saving, &bytes) {
            Ok(_) => save::put_in_place(&mut beside, &place),
            Err(error) => {
                save::give_up(&mut beside, &place);
                Err(error)
            }
        });
        match done {
            Ok(()) => {
                self.canvas.saved();
                self.warned = false;
                log!("saved {}: {} bytes", self.name, bytes.len());
                self.app.say("saved");
            }
            Err(error) => {
                log!("not saved {}: {}", self.name, error.describe());
                self.app.say("not saved");
            }
        }
    }

    /// A pointer event, in window coordinates.
    fn pointer(&mut self, x: i32, y: i32, buttons: u8) {
        let down = buttons & 1 != 0;
        if !down {
            if self.painting {
                self.canvas.end();
                self.painting = false;
            }
            return;
        }
        if !self.painting && y < BAR as i32 {
            // A swatch.
            let i = (x - 4).max(0) / (SWATCH as i32 + 4);
            if (0..COLOURS.len() as i32).contains(&i) {
                self.colour = i as usize;
                self.draw_bar();
            }
            return;
        }
        let (cx, cy) = (x + self.left as i32, y - BAR as i32 + self.top as i32);
        let (radius, colour) = (RADII[self.radius], COLOURS[self.colour]);
        let changed = if self.painting {
            self.canvas.to(cx, cy, radius, colour)
        } else {
            self.painting = true;
            self.warned = false;
            self.canvas.begin(cx, cy, radius, colour)
        };
        if let Some(area) = changed {
            self.draw_area(area);
        }
    }

    /// Escape or the close box: true to close.
    fn close(&mut self) -> bool {
        if self.canvas.changed() && !self.warned {
            self.warned = true;
            log!("{}: not saved - Ctrl+S saves; again closes without saving", self.name);
            self.app.say("not saved: Control S saves, close again to leave it");
            return false;
        }
        // How many strokes undo still had: a test tells one closing
        // from the next by it.
        log!("closed: {} strokes kept for undo", self.canvas.undo_steps());
        true
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let (name, given) = match arguments.as_slice() {
        // No file: a new picture; files only through the chooser (K279).
        [] => return run(None, String::from("picture.png"), Canvas::new(NEW_SIZE.0, NEW_SIZE.1, WHITE).ok(), "new"),
        [s] if !s.ends_with(".png") && size(s).is_some() => {
            let (w, h) = size(s).unwrap_or(NEW_SIZE);
            let Ok(canvas) = Canvas::new(w, h, WHITE) else {
                eprintln!("paint: {w}x{h}: at most {} a side and {} pixels", canvas::SIDE_MAX, canvas::PIXELS_MAX);
                return 1;
            };
            return run(None, String::from("picture.png"), Some(canvas), "new");
        }
        [name] => (name, None),
        [name, s] => match size(s) {
            Some(s) => (name, Some(s)),
            None => {
                eprintln!("paint: {s}: a size is WIDTHxHEIGHT");
                return 1;
            }
        },
        _ => {
            eprintln!("usage: paint [FILE.png] [WIDTHxHEIGHT]");
            return 1;
        }
    };
    if !name.ends_with(".png") {
        eprintln!("paint: {name}: it saves PNG files, named .png");
        return 1;
    }
    let Some(files) = taaj::file_service() else {
        eprintln!("paint: there are no files for it");
        return 1;
    };
    let (canvas, how) = match read(&files, name) {
        Ok(Some(canvas)) => (canvas, "opened"),
        Ok(None) => {
            let (w, h) = given.unwrap_or(NEW_SIZE);
            match Canvas::new(w, h, WHITE) {
                Ok(canvas) => (canvas, "new"),
                Err(_) => {
                    eprintln!("paint: {w}x{h}: at most {} a side and {} pixels", canvas::SIDE_MAX, canvas::PIXELS_MAX);
                    return 1;
                }
            }
        }
        Err(why) => {
            eprintln!("paint: {name}: {why}");
            return 1;
        }
    };
    run(Some(files), name.clone(), Some(canvas), how)
}

fn run(files: Option<Files>, name: String, canvas: Option<Canvas>, how: &str) -> i64 {
    let Some(canvas) = canvas else { return 1 };
    let (vw, vh) = (canvas.width().min(VIEW_MOST.0), canvas.height().min(VIEW_MOST.1));
    let mut title = String::from("paint ");
    title.extend(name.chars().take(26));
    // At least wide enough for the bar.
    let app = match App::open(title.as_bytes(), vw.max(9 * (SWATCH + 4) + 40), vh + BAR) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("paint: no window: {}", error.describe());
            return 1;
        }
    };
    log!("{name}: {}x{} ({how})", canvas.width(), canvas.height());
    let mut paint = Paint { app, files, name, asked: None, canvas, colour: 0, radius: 2, left: 0, top: 0, painting: false, warned: false };
    paint.draw_all();
    loop {
        match paint.app.next() {
            AppEvent::Pointer { x, y, buttons } => paint.pointer(x, y, buttons),
            AppEvent::Key(Key::Char(c @ '1'..='8')) => {
                paint.colour = c as usize - '1' as usize;
                paint.draw_bar();
            }
            AppEvent::Key(Key::Char('[')) => {
                paint.radius = paint.radius.saturating_sub(1);
                paint.draw_bar();
            }
            AppEvent::Key(Key::Char(']')) => {
                paint.radius = (paint.radius + 1).min(RADII.len() - 1);
                paint.draw_bar();
            }
            AppEvent::Key(Key::Control(b'z')) => {
                paint.painting = false;
                match paint.canvas.undo() {
                    Some(area) => {
                        log!("undone");
                        paint.draw_area(area);
                    }
                    None => {
                        log!("nothing to undo");
                        paint.app.say("nothing to undo");
                    }
                }
            }
            AppEvent::Key(Key::Control(b's')) => paint.save(),
            // Another picture: only through the chooser, and only once
            // this one is saved or the warning was given.
            AppEvent::Key(Key::Control(b'o')) if paint.files.is_none() => {
                if paint.canvas.changed() && !paint.warned {
                    paint.warned = true;
                    log!("{}: not saved - Ctrl+S saves; Ctrl+O again opens another", paint.name);
                    paint.app.say("not saved: Control S saves, Control O again opens another");
                } else {
                    paint.ask(false);
                }
            }
            AppEvent::Chosen { status, name, file } => paint.chosen(status, name, file),
            AppEvent::Key(Key::Delete) => {
                let area = paint.canvas.clear(WHITE);
                paint.draw_area(area);
            }
            AppEvent::Key(key @ (Key::Left | Key::Right | Key::Up | Key::Down)) => {
                let (vw, vh) = paint.view();
                let (max_left, max_top) = (paint.canvas.width() - vw, paint.canvas.height() - vh);
                let before = (paint.left, paint.top);
                match key {
                    Key::Left => paint.left = paint.left.saturating_sub(STEP),
                    Key::Right => paint.left = (paint.left + STEP).min(max_left),
                    Key::Up => paint.top = paint.top.saturating_sub(STEP),
                    _ => paint.top = (paint.top + STEP).min(max_top),
                }
                if (paint.left, paint.top) != before {
                    paint.draw_all();
                }
            }
            AppEvent::Close | AppEvent::Escape => {
                if paint.close() {
                    return 0;
                }
            }
            AppEvent::Gone => return 2,
            AppEvent::Theme => paint.draw_all(),
            _ => {}
        }
    }
}
