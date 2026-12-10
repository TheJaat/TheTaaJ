//! browse (K235's first step): a local web page in a window. `browse
//! FILE.html` (or `browse DIR`, its index.html) reads the page through the file service, builds its tree
//! and lays it out at the window's width (the `html` crate), and draws
//! it; the pages it links to are followed inside the site - the page's
//! directory is the site's root, so `/about/` from `/www/index.html` is
//! `/www/about/index.html`, and nothing above the root can be named.
//!
//! Keys: Up, Down, Page Up/Down, Home and End scroll; Tab moves to the
//! next link (Shift+Tab is not read yet: the toolkit's key reader has no
//! back-tab); Enter follows it; Backspace or Left goes back, Right
//! forward again (browse-2: Alt is not read either). A click on a link
//! follows it; the wheel scrolls. A link off the machine (`https:`)
//! is not followed: fetching waits for K228's HTTP from the network
//! service (`tlsget` fetches; a page's fetcher is that, behind a
//! channel the browser is handed - docs/browser.md).
//!
//! Style and pictures (browse-2): the page's linked style sheets (read
//! from the site, as its links are) and its own `<style>`s and `style`
//! attributes, in the `html` crate's CSS subset; its pictures, PNG and
//! JPEG, read and decoded here (the `image` crate), at most PICTURES_MAX
//! a page, each at most PICTURE_MAX bytes, set at their size and drawn
//! fitted to it. A picture that cannot be read shows its `alt` text.
//!
//! What a browser process may reach is what this one has: its window
//! and a read-only view of the files. No scripts: NetSurf's engine,
//! ported, is the step after this one.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gfx::Rect;
use gui::protocol::Event;
use gui::text::{Key, Keys};
use gui::toolkit::{Theme, GLYPH_WIDTH, TEXT_SCALE};
use alloc::collections::BTreeMap;
use html::css::Sheet;
use html::layout::{layout_with, line_height, Ink, BODY};
use html::{resolve, Document, Item, Layout};
use image::{Limits, Picture};
use taaj::eprintln;
use taaj::files::Files;
use taaj::window::{Window, MESSAGE};

taaj::program!(main);

const WIDTH: u32 = 640;
const HEIGHT: u32 = 480;
/// The largest page read.
const PAGE_MAX: usize = 1 << 20;
/// The most pictures read for one page, and the largest file of one.
const PICTURES_MAX: usize = 16;
const PICTURE_MAX: usize = 2 << 20;

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = String::new();
        let _ = write!(line, "[browse] ");
        let _ = write!(line, $($arg)*);
        line.push('\n');
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// The bitmap font's cells (`Surface::text`): ASCII at any scale; any
/// other character is drawn by the toolkit at the body's scale, a cell
/// wide (wide CJK characters overlap - K117's shaping is a step to
/// come for pages).
fn measure(text: &str, scale: u32) -> u32 {
    let scale = if text.is_ascii() { scale } else { TEXT_SCALE };
    text.chars().count() as u32 * (GLYPH_WIDTH + 1) * scale
}

struct Browser {
    window: Window,
    theme: Theme,
    files: Files,
    root: String,
    page: String,
    document: Document,
    layout: Layout,
    scroll: i32,
    /// The link chosen by Tab, if any.
    chosen: Option<usize>,
    back: Vec<String>,
    /// Pages gone back from, for Right (browse-2); emptied by a link
    /// followed, as a browser's is.
    forward: Vec<String>,
    glyphs: Option<gui::glyphs::Glyphs>,
    /// The page's style: its linked sheets, then its own.
    sheet: Sheet,
    /// Its pictures, by `src` as written, decoded.
    pictures: BTreeMap<String, Picture>,
    /// Each `Item::Image` of the layout fitted to its size, by the
    /// item's index.
    fitted: BTreeMap<usize, Picture>,
}

impl Browser {
    fn bytes(files: &Files, path: &str, most: usize) -> Result<Vec<u8>, &'static str> {
        let mut bytes = Vec::new();
        let mut big = false;
        files
            .read(path, |piece| {
                if bytes.len() + piece.len() > most {
                    big = true;
                } else {
                    bytes.extend_from_slice(piece);
                }
            })
            .map_err(|e| e.describe())?;
        if big {
            return Err("too big");
        }
        Ok(bytes)
    }

    fn read(files: &Files, path: &str) -> Result<String, &'static str> {
        let bytes = Self::bytes(files, path, PAGE_MAX).map_err(|why| if why == "too big" { "more than a megabyte" } else { why })?;
        // Not UTF-8: each byte as Latin-1, as browsers read a page with
        // no charset that is not.
        Ok(match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(error) => error.into_bytes().iter().map(|&b| b as char).collect(),
        })
    }

    /// A page read, laid out, shown from its top.
    fn open(&mut self, path: &str) -> bool {
        let start = taaj::monotonic_ns();
        let text = match Self::read(&self.files, path) {
            Ok(text) => text,
            Err(why) => {
                log!("cannot read {path}: {why}");
                return false;
            }
        };
        let read = taaj::monotonic_ns();
        self.document = Document::parse(&text);
        let parsed = taaj::monotonic_ns();
        self.page = String::from(path);
        self.style_and_pictures();
        let styled = taaj::monotonic_ns();
        self.relayout();
        let laid = taaj::monotonic_ns();
        self.scroll = 0;
        self.chosen = None;
        let title = self.layout.title.clone().unwrap_or_else(|| String::from(path));
        self.window.set_title(title.as_bytes());
        self.draw();
        log!(
            "{path}: \"{title}\", {} bytes, {} nodes, {} words, {} links, {} pixels tall at {}; read {} us, parsed {} us, styled {} us, laid out {} us, drawn {} us",
            text.len(),
            self.document.nodes.len(),
            self.layout.words,
            self.layout.links.len(),
            self.layout.height,
            self.window.width(),
            (read - start) / 1000,
            (parsed - read) / 1000,
            (styled - parsed) / 1000,
            (laid - styled) / 1000,
            (taaj::monotonic_ns() - laid) / 1000
        );
        true
    }

    /// The page's style sheets and pictures, read from the site as its
    /// links are (`resolve`): nothing off the machine, nothing above the
    /// site's root.
    fn style_and_pictures(&mut self) {
        self.sheet = Sheet::default();
        let mut linked = 0;
        for href in Sheet::linked(&self.document) {
            let Some(path) = resolve(&self.root, &self.page, &href) else { continue };
            match Self::read(&self.files, &path) {
                Ok(text) => {
                    self.sheet.add(&text);
                    linked += 1;
                }
                Err(why) => log!("style sheet {path}: {why}"),
            }
        }
        self.sheet.add_styles(&self.document);
        self.pictures.clear();
        let sources: Vec<String> = (0..self.document.nodes.len()).filter(|&id| self.document.name(id) == Some("img")).filter_map(|id| self.document.attribute(id, "src").map(String::from)).collect();
        for src in sources {
            if self.pictures.contains_key(&src) {
                continue;
            }
            if self.pictures.len() == PICTURES_MAX {
                log!("more than {PICTURES_MAX} pictures: the rest show their alt text");
                break;
            }
            let Some(path) = resolve(&self.root, &self.page, &src) else { continue };
            let limits = Limits { side: 4096, pixels: 4096 * 4096 };
            match Self::bytes(&self.files, &path, PICTURE_MAX).and_then(|bytes| image::decode(&bytes, limits).map_err(|_| "not a picture it can read")) {
                Ok(picture) => {
                    log!("picture {path}: {}x{}", picture.width, picture.height);
                    self.pictures.insert(src, picture);
                }
                Err(why) => log!("picture {path}: {why}"),
            }
        }
        log!("{}: {} style sheet(s) linked, {} CSS rules in all, {} picture(s)", self.page, linked, self.sheet.len(), self.pictures.len());
    }

    fn relayout(&mut self) {
        let pictures = &self.pictures;
        let size = |src: &str| pictures.get(src).map(|p| (p.width, p.height));
        self.layout = layout_with(&self.document, self.window.width(), &measure, &size, &self.sheet);
        // Each picture fitted to its place once, not at every draw.
        self.fitted.clear();
        for (n, item) in self.layout.items.iter().enumerate() {
            if let Item::Image { src, width, height, .. } = item {
                if let Some(picture) = self.pictures.get(src.as_str()) {
                    self.fitted.insert(n, picture.fitted(*width, *height));
                }
            }
        }
    }

    fn colour(&self, ink: Ink) -> u32 {
        let format = self.window.format();
        match ink {
            Ink::Text => self.theme.text,
            Ink::Heading | Ink::Marker => self.theme.title_focused,
            Ink::Link => format.pixel(0x80, 0xBC, 0xF8),
            Ink::Code => format.pixel(0xA0, 0xDC, 0xA0),
        }
    }

    fn draw(&mut self) {
        let (width, height) = (self.window.width(), self.window.height());
        let bounds = Rect::new(0, 0, width, height);
        let panel = self.theme.panel;
        let chosen_colour = self.window.format().pixel(0x30, 0x40, 0x60);
        let format = self.window.format();
        let scroll = self.scroll;
        // The chosen link's boxes, under its text.
        let chosen: Vec<(i32, i32, u32, u32)> = self.chosen.map(|n| self.layout.links[n].boxes.clone()).unwrap_or_default();
        // What shows: anything that reaches into the window.
        let items: Vec<(usize, Item, u32)> = self.layout.items.iter().enumerate().filter(|(_, item)| {
            let (top, tall) = match item {
                Item::Text { y, .. } | Item::Rule { y, .. } => (*y, 64),
                Item::Box { y, height, .. } | Item::Image { y, height, .. } => (*y, *height as i32),
            };
            top - scroll + tall > 0 && top - scroll < height as i32
        }).map(|(n, item)| {
            // The page's CSS colour over the ink's.
            let colour = match item {
                Item::Text { color: Some(rgb), .. } | Item::Box { color: rgb, .. } => format.pixel((rgb >> 16) as u8, (rgb >> 8) as u8, *rgb as u8),
                Item::Text { ink, .. } => self.colour(*ink),
                _ => self.colour(Ink::Link),
            };
            (n, item.clone(), colour)
        }).collect();
        let mut glyphs = self.glyphs.take();
        let mut surface = self.window.surface();
        surface.fill(bounds, panel);
        // Backgrounds first, then the chosen link's, then the rest.
        for (_, item, colour) in &items {
            if let Item::Box { x, y, width, height, .. } = item {
                surface.fill(Rect::new(*x, *y - scroll, *width, *height), *colour);
            }
        }
        for (x, y, w, h) in chosen {
            surface.fill(Rect::new(x - 2, y - scroll - 1, w + 4, h + 2), chosen_colour);
        }
        for (n, item, colour) in items {
            match item {
                Item::Text { x, y, text, scale, bold, .. } => {
                    // Bold: drawn again a pixel to the right.
                    for dx in 0..=i32::from(bold) {
                        if text.is_ascii() {
                            surface.text(x + dx, y - scroll + scale as i32, text.as_bytes(), scale, colour);
                        } else {
                            let cells = text.chars().count();
                            gui::widgets::text_line(&mut surface, x + dx, y - scroll + TEXT_SCALE as i32, &text, cells, colour, &mut glyphs, &format);
                        }
                    }
                }
                Item::Rule { x, y, width } => {
                    // A link's underline, or a rule: in the link's colour.
                    surface.fill(Rect::new(x, y - scroll, width, 1), colour);
                }
                Item::Image { x, y, .. } => {
                    if let Some(picture) = self.fitted.get(&n) {
                        taaj::app::draw_picture(&mut surface, &format, x, y - scroll, picture, panel);
                    }
                }
                Item::Box { .. } => {}
            }
        }
        self.glyphs = glyphs;
        self.window.damage(bounds);
    }

    fn scroll_by(&mut self, by: i32) {
        let most = (self.layout.height as i32 - self.window.height() as i32).max(0);
        let to = (self.scroll + by).clamp(0, most);
        if to != self.scroll {
            self.scroll = to;
            self.draw();
        }
    }

    /// The next link chosen, scrolled to.
    fn next_link(&mut self) {
        if self.layout.links.is_empty() {
            return;
        }
        let n = self.chosen.map_or(0, |n| (n + 1) % self.layout.links.len());
        self.chosen = Some(n);
        if let Some(&(_, y, _, h)) = self.layout.links[n].boxes.first() {
            let height = self.window.height() as i32;
            if y < self.scroll || y + h as i32 > self.scroll + height {
                self.scroll = (y - height / 3).max(0);
            }
        }
        log!("link {}: {}", n + 1, self.layout.links[n].href);
        self.draw();
    }

    fn follow(&mut self, n: usize) {
        let href = self.layout.links[n].href.clone();
        match resolve(&self.root, &self.page, &href) {
            Some(path) => {
                let from = self.page.clone();
                log!("following {href} to {path}");
                if self.open(&path) {
                    self.back.push(from);
                    self.forward.clear();
                }
            }
            None => log!("{href} is off this machine: fetching waits for the network service's HTTP (K228)"),
        }
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let Some(files) = taaj::file_service() else {
        eprintln!("browse: there are no files for it");
        return 1;
    };
    let Some(first) = arguments.first() else {
        eprintln!("usage: browse FILE.html");
        return 1;
    };
    let path = files.resolve(first);
    let mut path = if path.starts_with('/') { path } else { alloc::format!("/{path}") };
    // A directory: its index.html, as a web server gives it.
    if matches!(files.stat(&path), Ok((taaj::files::Kind::Directory, _))) {
        path = alloc::format!("{}/index.html", path.trim_end_matches('/'));
    }
    let root = String::from(path.rsplit_once('/').map_or("", |(dir, _)| dir));
    let window = match Window::open(b"browse", WIDTH, HEIGHT) {
        Ok(window) => window,
        Err(error) => {
            eprintln!("browse: no window: {}", error.describe());
            return 1;
        }
    };
    let theme = Theme::new(window.format());
    let glyphs = taaj::fonts::toolkit_glyphs(&files, "browse");
    let files = files.moved_to("/");
    let empty = Document::parse("");
    let layout = html::layout(&empty, WIDTH, &measure);
    let mut browser = Browser {
        window,
        theme,
        files,
        root,
        page: String::new(),
        document: empty,
        layout,
        scroll: 0,
        chosen: None,
        back: Vec::new(),
        forward: Vec::new(),
        glyphs,
        sheet: Sheet::default(),
        pictures: BTreeMap::new(),
        fitted: BTreeMap::new(),
    };
    log!("window {} open, {}x{}; the site's root is {}", browser.window.id(), WIDTH, HEIGHT, if browser.root.is_empty() { "/" } else { &browser.root });
    if !browser.open(&path) {
        return 1;
    }
    let mut keys = Keys::new();
    let mut buffer = [0u8; MESSAGE];
    let line = line_height(BODY) as i32;
    loop {
        let event = match browser.window.event(&mut buffer) {
            Ok(event) => event,
            Err(_) => {
                log!("the window server is gone");
                return 2;
            }
        };
        match event {
            Event::Key(bytes) => {
                let bytes: Vec<u8> = bytes.to_vec();
                for byte in bytes {
                    let page = browser.window.height() as i32 - line;
                    match keys.feed(byte) {
                        Some(Key::Down) => browser.scroll_by(line),
                        Some(Key::Up) => browser.scroll_by(-line),
                        Some(Key::PageDown | Key::Char(' ')) => browser.scroll_by(page),
                        Some(Key::PageUp) => browser.scroll_by(-page),
                        Some(Key::Home) => browser.scroll_by(-i32::MAX / 2),
                        Some(Key::End) => browser.scroll_by(i32::MAX / 2),
                        Some(Key::Tab) => browser.next_link(),
                        Some(Key::Enter) => {
                            if let Some(n) = browser.chosen {
                                browser.follow(n);
                            }
                        }
                        Some(Key::Backspace | Key::Left) => {
                            if let Some(back) = browser.back.pop() {
                                log!("back to {back}");
                                let from = browser.page.clone();
                                if browser.open(&back) {
                                    browser.forward.push(from);
                                }
                            }
                        }
                        Some(Key::Right) => {
                            if let Some(on) = browser.forward.pop() {
                                log!("forward to {on}");
                                let from = browser.page.clone();
                                if browser.open(&on) {
                                    browser.back.push(from);
                                }
                            }
                        }
                        Some(Key::Char('q')) => {
                            log!("quit");
                            return 0;
                        }
                        _ => {}
                    }
                }
            }
            Event::Pointer { x, y, buttons } if buttons & 1 != 0 => {
                let at = y + browser.scroll;
                let hit = browser.layout.links.iter().position(|link| link.boxes.iter().any(|&(bx, by, w, h)| x >= bx && x < bx + w as i32 && at >= by && at < by + h as i32));
                if let Some(n) = hit {
                    browser.chosen = Some(n);
                    browser.follow(n);
                }
            }
            Event::Wheel { clicks, .. } => browser.scroll_by(-i32::from(clicks) * 3 * line),
            Event::Resize { width, height } => match browser.window.resize(width, height) {
                Ok(()) => {
                    browser.relayout();
                    browser.scroll_by(0);
                    browser.draw();
                    log!("resized to {width}x{height}: {} pixels tall", browser.layout.height);
                }
                Err(error) => log!("could not resize: {}", error.describe()),
            },
            Event::Close => {
                log!("closed");
                return 0;
            }
            _ => {}
        }
    }
}

