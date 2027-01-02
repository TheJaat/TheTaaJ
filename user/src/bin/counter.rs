//! counter - a window with a count and two buttons: the first program
//! with a window of its own.
//!
//! `+1` (or the `+` key, typed while the window has the focus) adds one;
//! `quit`, or the close box, ends it. Every key it is given is logged,
//! so a test can tell that keys reach the window with the focus and
//! nowhere else.
//!
//! `counter windows N` opens N - 1 small windows more (K125,
//! k125-lock-1: past its limit the display refuses, and it says why);
//! `counter fullscreen` asks for its window to cover the screen, and
//! says the answer - refused, as its manifest does not say `fullscreen`.
//!
//! What it says goes to the kernel's log, not to standard output: its
//! standard output is the terminal - a window like this one, which the
//! test does not read.

#![no_std]
#![no_main]

extern crate alloc;

use core::fmt::Write;

use gfx::Rect;
use gui::protocol::Event;
use gui::toolkit::{Button, Label, Looks, Press, Theme};
use taaj::window::{Window, MESSAGE};
use taaj::{eprintln, Buffer};

taaj::program!(main);

const WIDTH: u32 = 240;
const HEIGHT: u32 = 110;

/// A line for the log.
macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<128>::new();
        let _ = write!(line, "[counter] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

struct Counter {
    window: Window,
    theme: Theme,
    /// What `theme` was made from (K127, K231).
    looks: Looks,
    count: u32,
    label: Label,
    add: Button,
    quit: Button,
    /// The screen reader is on (K127): the new count is said.
    reader: bool,
}

impl Counter {
    fn draw_label(&mut self) {
        let mut text = Buffer::<32>::new();
        let _ = write!(text, "clicks: {}", self.count);
        let label = self.label;
        let theme = self.theme;
        label.draw(&mut self.window.surface(), text.as_bytes(), &theme);
        self.window.damage(label.rect);
    }

    fn draw_button(&mut self, which: Which) {
        let button = match which {
            Which::Add => self.add,
            Which::Quit => self.quit,
        };
        let theme = self.theme;
        button.draw(&mut self.window.surface(), &theme);
        self.window.damage(button.rect);
    }

    /// Everything, at the window's size now - then shown in one damage:
    /// after a resize (K40) that damage hands the new pixels over, so
    /// they go whole.
    fn draw_all(&mut self) {
        let (width, height) = (self.window.width(), self.window.height());
        let theme = self.theme;
        let mut text = Buffer::<32>::new();
        let _ = write!(text, "clicks: {}", self.count);
        self.label.rect = Rect::new(16, 14, width.saturating_sub(32).max(1), 24);
        let mut surface = self.window.surface();
        surface.fill(Rect::new(0, 0, width, height), theme.panel);
        self.label.draw(&mut surface, text.as_bytes(), &theme);
        self.add.draw(&mut surface, &theme);
        self.quit.draw(&mut surface, &theme);
        self.window.damage(Rect::new(0, 0, width, height));
    }

    fn add_one(&mut self) {
        self.count += 1;
        log!("clicks: {}", self.count);
        self.draw_label();
        if self.reader {
            let mut said = Buffer::<32>::new();
            let _ = write!(said, "clicks: {}", self.count);
            self.window.say(said.as_bytes());
        }
    }
}

#[derive(Clone, Copy)]
enum Which {
    Add,
    Quit,
}

fn main() -> i64 {
    let window = match Window::open(b"counter", WIDTH, HEIGHT) {
        Ok(window) => window,
        Err(error) => {
            eprintln!("counter: no window: {}", error.describe());
            return 1;
        }
    };
    let theme = Theme::new(window.format());
    let mut counter = Counter {
        window,
        theme,
        looks: Looks::default(),
        count: 0,
        label: Label { rect: Rect::new(16, 14, WIDTH - 32, 24) },
        add: Button::new(Rect::new(16, 56, 96, 36), b"+1"),
        quit: Button::new(Rect::new(128, 56, 96, 36), b"quit"),
        reader: false,
    };
    counter.draw_all();
    log!("window {} open, {}x{}", counter.window.id(), WIDTH, HEIGHT);

    // Read once: `taaj::arguments` takes them off their channel, so a
    // second call has none (k125-lock-1's first boots: `windows 5` and
    // `fullscreen` were never seen).
    let arguments = taaj::arguments();
    // `counter attention SECONDS` (K126): after that long, the window asks
    // for the user's attention - without taking the focus.
    let mut attention_at = match arguments.as_slice() {
        [word, seconds] if word == "attention" => seconds.parse::<u64>().ok().map(|s| taaj::ticks() + s * 100),
        _ => None,
    };
    // More windows (k125-lock-1): kept open while it runs; the first one
    // refused ends the asking.
    let mut extra = alloc::vec::Vec::new();
    if let [word, count] = arguments.as_slice() {
        if word == "windows" {
            for n in 2..=count.parse::<u32>().unwrap_or(1) {
                match Window::open(b"counter more", 120, 40) {
                    Ok(window) => {
                        log!("extra window {n} open");
                        extra.push(window);
                    }
                    Err(error) => {
                        log!("extra window {n} refused: {}", error.describe());
                        break;
                    }
                }
            }
        }
    }
    if arguments.as_slice() == ["fullscreen"] {
        counter.window.fullscreen(true);
        log!("asked to cover the screen");
    }
    let mut buffer = [0u8; MESSAGE];
    loop {
        if let Some(at) = attention_at {
            if !counter.window.event_by(at) {
                counter.window.attention();
                log!("asked for attention");
                attention_at = None;
                continue;
            }
        }
        let event = match counter.window.event(&mut buffer) {
            Ok(event) => event,
            Err(_) => {
                log!("the window server is gone");
                return 2;
            }
        };
        match event {
            Event::Pointer { x, y, buttons } => {
                for which in [Which::Add, Which::Quit] {
                    let button = match which {
                        Which::Add => &mut counter.add,
                        Which::Quit => &mut counter.quit,
                    };
                    match button.pointer(x, y, buttons) {
                        Press::None => {}
                        Press::Changed => counter.draw_button(which),
                        Press::Clicked => {
                            counter.draw_button(which);
                            match which {
                                Which::Add => counter.add_one(),
                                Which::Quit => {
                                    log!("quit");
                                    return 0;
                                }
                            }
                        }
                    }
                }
            }
            Event::Key(bytes) => {
                for &byte in bytes {
                    if byte.is_ascii_graphic() {
                        log!("key {}", byte as char);
                    } else {
                        log!("key 0x{byte:02x}");
                    }
                    if byte == b'+' {
                        counter.add_one();
                    }
                }
            }
            Event::Focus(focused) => log!("{}", if focused { "has the focus" } else { "lost the focus" }),
            Event::Wheel { x, y, clicks } => log!("wheel {clicks} at ({x}, {y})"),
            Event::KeyCode { code, down, modifiers } => {
                log!("key code {code} {} (modifiers {modifiers})", if down { "down" } else { "up" });
            }
            Event::Close => {
                log!("closed by its close box");
                return 0;
            }
            // Copy (K120): what it shows - the whole label is "selected".
            // Cut (J49) copies too: a count is not taken out of a counter.
            Event::Copy | Event::Cut => {
                let mut text = Buffer::<32>::new();
                let _ = write!(text, "clicks: {}", counter.count);
                match counter.window.copy(text.as_bytes()) {
                    Ok(()) => log!("copied \"{}\"", core::str::from_utf8(text.as_bytes()).unwrap_or("?")),
                    Err(error) => log!("could not copy: {error:?}"),
                }
            }
            // Paste: a counter takes no text; it says what it was given.
            Event::Paste(length) => {
                let mut text = [0u8; 64];
                let text = counter.window.pasted(length, &mut text);
                log!("pasted {} bytes: \"{}\"", length, core::str::from_utf8(text).unwrap_or("?"));
            }
            // Its corner dragged (K40): that size, drawn again.
            Event::Resize { width, height } => match counter.window.resize(width, height) {
                Ok(()) => {
                    counter.draw_all();
                    log!("resized to {width}x{height}");
                }
                Err(error) => log!("could not resize: {}", error.describe()),
            },
            // (Launch is for the terminal alone, K119.)
            // High contrast (K127): its window drawn again in it.
            Event::Contrast(on) => {
                let format = counter.window.format();
                counter.looks.contrast = on;
                counter.theme = Theme::of(format, counter.looks);
                counter.draw_all();
                log!("high contrast {}", if on { "on" } else { "off" });
            }
            Event::Light(on) => {
                let format = counter.window.format();
                counter.looks.light = on;
                counter.theme = Theme::of(format, counter.looks);
                counter.draw_all();
                log!("light theme {}", if on { "on" } else { "off" });
            }
            Event::Reader(on) => {
                counter.reader = on;
                log!("screen reader {}", if on { "on" } else { "off" });
            }
            // A display started again (desktop-19): all of it drawn again.
            Event::Redraw => {
                counter.draw_all();
                log!("asked to draw again");
            }
            Event::Fullscreen(state) => match state {
                gui::protocol::FULL_ON => log!("covers the screen"),
                gui::protocol::FULL_REFUSED => log!("full screen refused"),
                _ => log!("no longer covers the screen"),
            },
            Event::Opened { .. } | Event::Refused(_) | Event::Launch(_) | Event::Speak(_) | Event::SpeakAfter(_) | Event::InputMethod(_) | Event::Chosen { .. } | Event::Subpixel(_) | Event::Shown { .. } | Event::Buffered(_) | Event::Scale(_) | Event::Dropped { .. } | Event::PopupDone(_) | Event::Placed { .. } | Event::Accent(_) | Event::ReduceMotion(_) => {}
        }
    }
}
