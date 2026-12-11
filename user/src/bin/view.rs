//! view FILE - a picture in a window (K121): a PNG or a JPEG (`image`,
//! K122), made as small as fits the screen, its proportions kept; `+`
//! shows it at its own size, the arrows move round it, `-` fits it again.
//! `w` makes it the desktop's picture (K231), made no bigger than
//! `WALL_MOST` first; `W` takes the desktop's picture away. Given the files to read, not to change.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gui::text::Key;
use image::{Limits, Picture};
use taaj::app::{App, AppEvent};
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
    let [name] = arguments.as_slice() else {
        eprintln!("usage: view FILE");
        return 1;
    };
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
    let fitted = picture.fitted(MOST.0, MOST.1);
    let (width, height) = (fitted.width.max(LEAST.0), fitted.height.max(LEAST.1));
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
    log!("{name}: {}x{}, shown at {}x{} in window {}", picture.width, picture.height, fitted.width, fitted.height, app.window.id());
    // Fitted, or at its own size from (left, top).
    let mut actual: Option<(u32, u32)> = None;
    draw(&mut app, &fitted, 0, 0);
    loop {
        let step = 64;
        let (max_left, max_top) = (picture.width.saturating_sub(width), picture.height.saturating_sub(height));
        let before = actual;
        let mut again = false;
        match app.next() {
            AppEvent::Key(Key::Char('+' | '=')) => actual = Some(actual.unwrap_or((max_left / 2, max_top / 2))),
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
            AppEvent::Key(Key::Char('w')) => {
                let wall = picture.fitted(WALL_MOST.0, WALL_MOST.1);
                let pixels = wallpaper_pixels(&wall, &app.format);
                match app.window.wallpaper(Some((wall.width, wall.height, &pixels))) {
                    Ok(()) => log!("{name}: the wallpaper, at {}x{}", wall.width, wall.height),
                    Err(error) => log!("{name}: not the wallpaper: {error:?}"),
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
            match actual {
                Some((left, top)) => {
                    if actual != before {
                        log!("at its own size, from ({left}, {top})");
                    }
                    draw(&mut app, &picture, left, top);
                }
                None => {
                    if actual != before {
                        log!("fitted again");
                    }
                    draw(&mut app, &fitted, 0, 0);
                }
            }
        }
    }
}
