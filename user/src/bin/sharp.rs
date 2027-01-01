//! sharp (desktop-k232-1, K232 and K233): a window that draws at its
//! monitor's scale, and takes files dropped on it. The example of both
//! for programs (docs/app-guide.md), and what monitors64-test drives.
//!
//! It tells the display it draws at any scale (`Window::scales`): on a
//! doubled monitor it is told `Scale 2` and asked for twice the pixels,
//! and draws its text twice as big in them - the same size on the
//! screen, but each letter's strokes one screen pixel wide, not two.
//! Beside the text, stripes one of its pixels wide: on the screen,
//! stripes one screen pixel wide where it is sharp, two where the display
//! enlarged it - what the boot test looks for in a screendump.
//!
//! It takes files dropped on it (`Window::drops`): a file dragged from
//! the file manager comes as the file itself (`Event::Dropped`), never a
//! path. It says the file's name, its size and how it starts, and tries
//! to write it - refused by the file service when the source gave it
//! read-only, which is what a drop gives unless the source says.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use core::fmt::Write;

use gfx::Rect;
use gui::protocol::Event;
use taaj::files::File;
use taaj::window::{Window, MESSAGE};

taaj::program!(main);

/// Its size in the desktop's pixels.
const WIDTH: u32 = 240;
const HEIGHT: u32 = 80;
/// Where the stripes are, in the desktop's pixels: the right part.
const STRIPES: Rect = Rect::new(168, 8, 64, 64);

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = String::new();
        let _ = write!(line, "[sharp] ");
        let _ = write!(line, $($arg)*);
        line.push('\n');
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// Everything drawn again, at the window's scale: a light background,
/// "sharp at Nx" in black at twice the font's size times the scale,
/// and stripes a pixel of its own wide.
fn draw(window: &mut Window) {
    let format = window.format();
    let s = u32::from(window.scale());
    let (white, black, blue) = (format.pixel(0xF4, 0xF4, 0xF0), format.pixel(0, 0, 0), format.pixel(0x20, 0x40, 0xA0));
    let (width, height) = (window.width(), window.height());
    let mut surface = window.surface();
    surface.fill(Rect::new(0, 0, width, height), white);
    let label = [b's', b'h', b'a', b'r', b'p', b' ', b'a', b't', b' ', b'0' + s as u8, b'x'];
    surface.text(8 * s as i32, 16 * s as i32, &label, 2 * s, black);
    // Columns of one of its pixels: at scale 2, one screen pixel each.
    let area = Rect::new(STRIPES.x * s as i32, STRIPES.y * s as i32, STRIPES.width * s, STRIPES.height * s);
    for column in (0..area.width).step_by(2) {
        surface.fill(Rect::new(area.x + column as i32, area.y, 1, area.height), blue);
    }
    drop(surface);
    window.damage(Rect::new(0, 0, width, height));
}

/// A file dropped on it (K233): read through the handle that came with
/// it - its size and first bytes - and written to, which a read-only
/// one refuses.
fn dropped(window: &Window, name: &str, writable: bool) {
    let Some(handle) = window.dropped() else {
        log!("dropped {name}, but no file came with it");
        return;
    };
    let file = match File::from_handle(handle) {
        Ok(file) => file,
        Err(error) => {
            log!("dropped {name}: not a file to read ({error:?})");
            return;
        }
    };
    let size = file.size().unwrap_or(0);
    let mut start = [0u8; 24];
    let n = file.read_at(0, &mut start).unwrap_or(0);
    let shown: String = start[..n].iter().map(|&b| if b.is_ascii_graphic() || b == b' ' { b as char } else { '.' }).collect();
    log!("dropped {name} ({}): {size} bytes, starting \"{shown}\"", if writable { "writable" } else { "read-only" });
    // Not something a reader does: the test of what the drop gave.
    match file.write_at(size, b"") {
        Ok(_) if !writable => log!("{name}: writing it was let through - the drop gave more than it said"),
        Ok(_) => log!("{name}: writable, as given"),
        Err(error) => log!("{name}: writing it refused ({error:?})"),
    }
}

fn main() -> i64 {
    let mut window = match Window::open(b"sharp", WIDTH, HEIGHT) {
        Ok(window) => window,
        Err(error) => {
            log!("no window: {}", error.describe());
            return 1;
        }
    };
    log!("window {} open, {WIDTH}x{HEIGHT}", window.id());
    window.scales();
    window.drops(true);
    draw(&mut window);
    let mut buffer = [0u8; MESSAGE];
    loop {
        let event = match window.event(&mut buffer) {
            Ok(event) => event,
            Err(_) => return 0,
        };
        match event {
            // A new scale: said back before the pixels at it come.
            Event::Scale(scale) => {
                let was = window.scale();
                window.scaled(scale);
                log!("scale {scale}");
                // The scale its pixels are already at (the answer to its
                // first `scales`): drawn again as they are. Another: a
                // Resize to the size at it follows, drawn then.
                if scale == was {
                    draw(&mut window);
                }
            }
            Event::Resize { width, height } => match window.resize(width, height) {
                Ok(()) => {
                    draw(&mut window);
                    log!("drawn at {}x{} (scale {})", window.width(), window.height(), window.scale());
                }
                Err(error) => log!("could not draw at {width}x{height}: {}", error.describe()),
            },
            Event::Dropped { writable, name } => {
                let name = String::from(name);
                dropped(&window, &name, writable);
            }
            Event::Redraw => draw(&mut window),
            Event::Close => return 0,
            _ => {}
        }
    }
}
