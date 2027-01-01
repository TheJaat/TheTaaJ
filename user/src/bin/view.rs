//! view FILE - a picture in a window (K121): a PNG or a JPEG (`image`,
//! K122), made as small as fits the screen, its proportions kept; `+`
//! shows it at its own size, the arrows move round it, `-` fits it again.
//! `w` makes it the desktop's picture (K231), made no bigger than
//! `WALL_MOST` first; `W` takes the desktop's picture away. Given the files to read, not to change.
//!
//! **Without FILE** (chooser-view-1, K279) it has no files at all: it
//! opens its window and asks the file chooser for a picture at once -
//! the user picks it in the chooser's own window, and `view` is given
//! that one file, open only to read. `o` asks for another, with FILE or
//! without. Cancelled before any picture was shown, it ends.
//!
//! The log, for tests: `[view] NAME: WxH, shown at WxH in window N`,
//! `asked for a picture`, `chose NAME: WxH`, `the chooser: cancelled|
//! refused|failed`, `closed`.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gui::text::Key;
use image::{Limits, Picture};
use taaj::app::{App, AppEvent};
use gui::chooser::Status;
use taaj::files::{Files, Kind};
use taaj::{eprintln, Buffer};

taaj::program!(main);

/// The biggest window it opens, and the smallest.
const MOST: (u32, u32) = (800, 560);
const LEAST: (u32, u32) = (200, 120);
/// The biggest wallpaper it gives: a screen's worth, so that a camera's
/// 24-megapixel picture costs a 9 MB memory object, not 96 MB. The
/// display stretches it to cover a bigger desk.
const WALL_MOST: (u32, u32) = (1920, 1200);
/// The biggest file it reads.
const FILE_MAX: u64 = 16 << 20;

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<160>::new();
        let _ = write!(line, "[view] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// The picture's bytes, read whole.
fn read(files: &Files, name: &str) -> Result<Vec<u8>, &'static str> {
    match files.stat(name) {
        Ok((Kind::Directory, _)) => return Err("it is a directory"),
        Ok((_, size)) if size > FILE_MAX => return Err("it is too big"),
        Ok(_) => {}
        Err(error) => return Err(error.describe()),
    }
    let mut bytes = Vec::new();
    files.read(name, |piece| bytes.extend_from_slice(piece)).map_err(|e| e.describe())?;
    Ok(bytes)
}

/// A picture shown: its name, as it is, and as fitted to the window.
struct Shown {
    name: String,
    picture: Picture,
    fitted: Picture,
}

impl Shown {
    fn new(name: String, picture: Picture) -> Shown {
        let fitted = picture.fitted(MOST.0, MOST.1);
        Shown { name, picture, fitted }
    }
}

/// The window with nothing in it yet: the chooser is being asked.
/// The kinds of picture `view` opens through the chooser (K279's
/// extension rules, small-power-1): what `image::decode` reads.
const PICTURES: &str = "png,jpg,jpeg";

fn draw_empty(app: &mut App) {
    let bounds = app.bounds();
    let panel = app.theme.panel;
    app.window.surface().fill(bounds, panel);
    app.window.damage(bounds);
}

/// Draws `picture` on the window - from (`left`, `top`) of it, its
/// transparent parts over the window's colour - in the middle when it is
/// smaller than the window.
fn draw(app: &mut App, picture: &Picture, left: u32, top: u32) {
    let bounds = app.bounds();
    let (panel, format) = (app.theme.panel, app.format);
    let mut surface = app.window.surface();
    surface.fill(bounds, panel);
    let (w, h) = (picture.width.saturating_sub(left).min(bounds.width), picture.height.saturating_sub(top).min(bounds.height));
    let (ox, oy) = ((bounds.width - w) / 2, (bounds.height - h) / 2);
    for y in 0..h {
        for x in 0..w {
            let [r, g, b, a] = picture.pixels[((top + y) * picture.width + left + x) as usize];
            let pixel = format.mix(panel, format.pixel(r, g, b), a);
            surface.put((ox + x) as i32, (oy + y) as i32, pixel);
        }
    }
    app.window.damage(bounds);
}

/// `picture` in the screen's pixels, its transparent parts over black:
/// the wallpaper's, which has nothing under it.
fn wallpaper_pixels(picture: &Picture, format: &gfx::Format) -> Vec<u32> {
    let black = format.pixel(0, 0, 0);
    picture.pixels.iter().map(|&[r, g, b, a]| format.mix(black, format.pixel(r, g, b), a)).collect()
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    match arguments.as_slice() {
        // No file: no files either - the picture comes from the chooser
        // (K279).
        [] => {
            let mut app = match App::open(b"view", MOST.0, MOST.1) {
                Ok(app) => app,
                Err(error) => {
                    eprintln!("view: no window: {}", error.describe());
                    return 1;
                }
            };
            draw_empty(&mut app);
            if !app.choose_open_of("Open a picture", PICTURES) {
                eprintln!("view: the file chooser could not be asked");
                return 1;
            }
            log!("asked for a picture");
            run(app, None, true)
        }
        [name] => {
            let Some(files) = taaj::file_service() else {
                eprintln!("view: there are no files for it");
                return 1;
            };
            let picture = match read(&files, name).and_then(|bytes| image::decode(&bytes, Limits::default()).map_err(|e| e.describe())) {
                Ok(picture) => picture,
                Err(why) => {
                    eprintln!("view: {name}: {why}");
                    return 1;
                }
            };
            let shown = Shown::new(name.clone(), picture);
            let (width, height) = (shown.fitted.width.max(LEAST.0), shown.fitted.height.max(LEAST.1));
            let mut title = String::from("view ");
            title.extend(name.chars().take(26));
            let mut app = match App::open(title.as_bytes(), width, height) {
                Ok(app) => app,
                Err(error) => {
                    eprintln!("view: no window: {}", error.describe());
                    return 1;
                }
            };
            app.glyphs = taaj::fonts::toolkit_glyphs(&files, "view");
            log!("{name}: {}x{}, shown at {}x{} in window {}", shown.picture.width, shown.picture.height, shown.fitted.width, shown.fitted.height, app.window.id());
            draw(&mut app, &shown.fitted, 0, 0);
            run(app, Some(shown), false)
        }
        _ => {
            eprintln!("usage: view [FILE]");
            1
        }
    }
}

/// The window's events, until it closes. `asked`: the chooser has been
/// asked for a picture and not yet answered.
fn run(mut app: App, mut shown: Option<Shown>, mut asked: bool) -> i64 {
    // Fitted, or at its own size from (left, top).
    let mut actual: Option<(u32, u32)> = None;
    // A picture dropped on the window (K233's drops) opens as one chosen
    // does: the same one-file grant (K279, small-power-1), pictures only.
    app.take_drops(Some(PICTURES));
    loop {
        let step = 64;
        let bounds = app.bounds();
        let (width, height) = (bounds.width, bounds.height);
        let (max_left, max_top) = match &shown {
            Some(s) => (s.picture.width.saturating_sub(width), s.picture.height.saturating_sub(height)),
            None => (0, 0),
        };
        let before = actual;
        let mut again = false;
        match app.next() {
            AppEvent::Key(Key::Char('+' | '=')) if shown.is_some() => actual = Some(actual.unwrap_or((max_left / 2, max_top / 2))),
            AppEvent::Key(Key::Char('-')) => actual = None,
            AppEvent::Key(key @ (Key::Left | Key::Right | Key::Up | Key::Down)) => {
                if let Some((left, top)) = actual.as_mut() {
                    match key {
                        Key::Left => *left = left.saturating_sub(step),
                        Key::Right => *left = (*left + step).min(max_left),
                        Key::Up => *top = top.saturating_sub(step),
                        _ => *top = (*top + step).min(max_top),
                    }
                }
            }
            // Another picture, from the chooser (K279).
            AppEvent::Key(Key::Char('o')) if !asked => {
                if app.choose_open_of("Open a picture", PICTURES) {
                    asked = true;
                    log!("asked for a picture");
                }
            }
            AppEvent::Chosen { status, name, file } if asked => {
                asked = false;
                match (status, file) {
                    (Status::Picked, Some(file)) => match taaj::chosen::read_whole(&file, FILE_MAX).map_err(|e| e.describe()).and_then(|bytes| image::decode(&bytes, Limits::default()).map_err(|e| e.describe())) {
                        Ok(picture) => {
                            let s = Shown::new(name, picture);
                            log!("chose {}: {}x{}, shown at {}x{} in window {}", s.name, s.picture.width, s.picture.height, s.fitted.width, s.fitted.height, app.window.id());
                            let mut title = String::from("view ");
                            title.extend(s.name.chars().take(26));
                            app.window.set_title(title.as_bytes());
                            shown = Some(s);
                            actual = None;
                            again = true;
                        }
                        Err(why) => {
                            log!("{name}: {why}");
                            app.say("not a picture");
                        }
                    },
                    (status, _) => {
                        let said = match status {
                            Status::Cancelled => "cancelled",
                            Status::Refused => "refused",
                            _ => "failed",
                        };
                        log!("the chooser: {said}");
                    }
                }
                // Nothing to show, and nothing more asked: done.
                if shown.is_none() {
                    log!("closed");
                    return 0;
                }
            }
            AppEvent::Dropped { name, file, .. } => match taaj::chosen::read_whole(&file, FILE_MAX).map_err(|e| e.describe()).and_then(|bytes| image::decode(&bytes, Limits::default()).map_err(|e| e.describe())) {
                Ok(picture) => {
                    let s = Shown::new(name, picture);
                    log!("dropped {}: {}x{}, shown at {}x{} in window {}", s.name, s.picture.width, s.picture.height, s.fitted.width, s.fitted.height, app.window.id());
                    let mut title = String::from("view ");
                    title.extend(s.name.chars().take(26));
                    app.window.set_title(title.as_bytes());
                    shown = Some(s);
                    actual = None;
                    again = true;
                }
                Err(why) => {
                    log!("{name} (dropped): {why}");
                    app.say("not a picture");
                }
            },
            AppEvent::Key(Key::Char('w')) if shown.is_some() => {
                let Some(s) = &shown else { continue };
                let wall = s.picture.fitted(WALL_MOST.0, WALL_MOST.1);
                let pixels = wallpaper_pixels(&wall, &app.format);
                match app.window.wallpaper(Some((wall.width, wall.height, &pixels))) {
                    Ok(()) => log!("{}: the wallpaper, at {}x{}", s.name, wall.width, wall.height),
                    Err(error) => log!("{}: not the wallpaper: {error:?}", s.name),
                }
                app.say("the wallpaper");
            }
            AppEvent::Key(Key::Char('W')) => {
                match app.window.wallpaper(None) {
                    Ok(()) => log!("the wallpaper taken away"),
                    Err(error) => log!("the wallpaper not taken away: {error:?}"),
                }
                app.say("no wallpaper");
            }
            AppEvent::Close | AppEvent::Escape | AppEvent::Key(Key::Char('q')) => {
                log!("closed");
                return 0;
            }
            AppEvent::Gone => return 2,
            // High contrast (K127): drawn again round the picture in the
            // new colours.
            AppEvent::Theme => again = true,
            _ => {}
        }
        if actual != before || again {
            let Some(s) = &shown else {
                draw_empty(&mut app);
                continue;
            };
            match actual {
                Some((left, top)) => {
                    if actual != before {
                        log!("at its own size, from ({left}, {top})");
                    }
                    draw(&mut app, &s.picture, left, top);
                }
                None => {
                    if actual != before {
                        log!("fitted again");
                    }
                    draw(&mut app, &s.fitted, 0, 0);
                }
            }
        }
    }
}
