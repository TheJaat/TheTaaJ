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
//! follows it; the wheel scrolls.
//!
//! The web (browse-3): `browse http://HOST[:PORT]/PATH` (or `https://`),
//! or a link to one from any page, is fetched over the network service's
//! TCP (`common/fetch.rs`, the `http` crate's client): one request at a
//! time, each server's connection kept for the next (K235), at most
//! PAGE_MAX bytes a page and PICTURE_MAX a picture, ten seconds an
//! exchange, up to five redirects; HTTPS by the `tls` crate, trusting
//! the certificates in /etc/tls. A fetched page's links, sheets and
//! pictures are joined with its address (`html::url`) and fetched the
//! same way. Cookies (K235, the `cookies` crate) are kept for the
//! session and sent as RFC 6265 says: a picture from another site
//! carries only that site's `SameSite=None` cookies.
//!
//! Forms (browse-3): text fields and buttons are in Tab's order with
//! the links. A text field chosen takes the letters typed (Backspace
//! takes one off); Enter in it, or on a button, or a click on a button,
//! sends its form: by GET, its fields as the action's query; by POST
//! (K235), as an `application/x-www-form-urlencoded` body. Back to a
//! page a POST gave fetches its address again by GET, not the POST.
//! The other kinds of field are for later (docs/browser.md).
//!
//! Style and pictures (browse-2): the page's linked style sheets (read
//! from the site, as its links are) and its own `<style>`s and `style`
//! attributes, in the `html` crate's CSS subset; its pictures, PNG and
//! JPEG, read and decoded here (the `image` crate), at most PICTURES_MAX
//! a page, each at most PICTURE_MAX bytes, set at their size and drawn
//! fitted to it. A picture that cannot be read shows its `alt` text.
//!
//! What a browser process may reach is what this one has: its window,
//! a read-only view of the files, and TCP connections out (browse-3). No scripts: NetSurf's engine,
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
use html::url::{form_query, Url};
use html::{resolve, Document, FieldKind, Item, Layout, Target};
use image::{Limits, Picture};
use taaj::eprintln;
use taaj::files::Files;
use taaj::window::{Window, MESSAGE};

taaj::program!(main);

#[path = "common/connect.rs"]
mod connect;
#[path = "common/fetch.rs"]
mod fetch;
use cookies::Context;
use fetch::{Ask, Fetcher};

/// Where a page, sheet or picture is: a file of this machine's, or an
/// address on the web.
enum Place {
    File(String),
    Web(Url),
}

impl Place {
    fn of(text: &str) -> Place {
        match Url::parse(text) {
            Some(url) => Place::Web(url),
            None => Place::File(String::from(text)),
        }
    }

    fn name(&self) -> String {
        match self {
            Place::File(path) => path.clone(),
            Place::Web(url) => alloc::format!("{url}"),
        }
    }
}

/// What was read: where it ended (after redirects), its HTTP status
/// (200 for a file), and its bytes.
struct Got {
    at: String,
    status: u16,
    bytes: Vec<u8>,
}

/// The longest text typed into a field.
const FIELD_MAX: usize = 256;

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
    fetcher: Fetcher,
    /// Each form field's value as typed, by its index in the layout.
    values: Vec<String>,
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

    /// Where `href` on this page goes: on a fetched page, joined with its
    /// address; on a page of the disk, an address of its own (fetched),
    /// or a file inside the site (`resolve`). None: a scheme it does not
    /// fetch, or nothing.
    fn locate(&self, href: &str) -> Option<Place> {
        if let Some(base) = Url::parse(&self.page) {
            return base.join(href).map(Place::Web);
        }
        if let Some(url) = Url::parse(href) {
            return Some(Place::Web(url));
        }
        resolve(&self.root, &self.page, href).map(Place::File)
    }

    /// How a request to `place` comes about, for its cookies (RFC 6265bis
    /// 5.2): from this page's own host, or asked by the user (a page
    /// typed, Back, Forward), it is the site's own; a link from another
    /// site's page is a cross-site navigation; anything else from another
    /// site - a picture, a POST - is cross-site. "Site" is the host here:
    /// without the list of public suffixes, a subdomain counts as
    /// another site, which only sends fewer cookies.
    fn context(&self, place: &Place, from_page: bool, navigation: bool) -> Context {
        let Place::Web(to) = place else { return Context::SameSite };
        match Url::parse(&self.page) {
            _ if !from_page => Context::SameSite,
            Some(page) if page.host == to.host => Context::SameSite,
            None => Context::SameSite,
            Some(_) if navigation => Context::CrossSiteNavigation,
            Some(_) => Context::CrossSite,
        }
    }

    /// A page, sheet or picture, at most `ask.most` bytes - or a form's
    /// POST's answer.
    fn get(&self, place: &Place, ask: Ask) -> Result<Got, String> {
        match place {
            Place::File(path) => {
                let bytes = Self::bytes(&self.files, path, ask.most).map_err(|why| String::from(if why == "too big" { "larger than this reader takes" } else { why }))?;
                Ok(Got { at: path.clone(), status: 200, bytes })
            }
            Place::Web(url) => {
                let start = taaj::monotonic_ns();
                let (at, answer) = self.fetcher.fetch(url.clone(), ask, &mut |line| log!("{line}"))?;
                log!("fetched {at}: {}, {} bytes{} in {} ms", answer.status, answer.body.len(), answer.media_type().map(|t| alloc::format!(" of {t}")).unwrap_or_default(), (taaj::monotonic_ns() - start) / 1_000_000);
                Ok(Got { at: alloc::format!("{at}"), status: answer.status, bytes: answer.body })
            }
        }
    }

    /// Bytes as text: UTF-8, or else each byte as Latin-1, as browsers
    /// read a page with no charset that is not.
    fn text(bytes: Vec<u8>) -> String {
        match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(error) => error.into_bytes().iter().map(|&b| b as char).collect(),
        }
    }

    /// A page read, laid out, shown from its top: asked by the user
    /// (typed, Back, Forward).
    fn open(&mut self, path: &str) -> bool {
        self.open_from(path, None, false)
    }

    /// The same, `post` its form's body if it is a POST's answer, and
    /// `from_page` if this page's link or form led there.
    fn open_from(&mut self, path: &str, post: Option<Vec<u8>>, from_page: bool) -> bool {
        let start = taaj::monotonic_ns();
        let place = Place::of(path);
        let context = self.context(&place, from_page, post.is_none());
        let ask = Ask { most: PAGE_MAX, post: post.map(|body| (http::form::URLENCODED, body)), context };
        // A page that answers with an error is still shown (its own
        // words say what went wrong), as browsers show it.
        let (path, text) = match self.get(&place, ask) {
            Ok(got) => {
                if got.status >= 400 {
                    log!("{}: the server answered {}", got.at, got.status);
                }
                (got.at, Self::text(got.bytes))
            }
            Err(why) => {
                log!("cannot read {path}: {why}");
                return false;
            }
        };
        let path = path.as_str();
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
        self.values = self.layout.fields.iter().map(|f| f.value.clone()).collect();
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
        let (opened, reused, cookies) = self.fetcher.counts();
        if opened > 0 {
            log!("connections so far: {opened} made, {reused} requests on a kept one; {cookies} cookies held");
        }
        true
    }

    /// The page's style sheets and pictures, read from the site as its
    /// links are (`resolve`): nothing off the machine, nothing above the
    /// site's root.
    fn style_and_pictures(&mut self) {
        self.sheet = Sheet::default();
        let mut linked = 0;
        for href in Sheet::linked(&self.document) {
            let Some(place) = self.locate(&href) else { continue };
            let ask = Ask { most: PAGE_MAX, post: None, context: self.context(&place, true, false) };
            match self.get(&place, ask) {
                Ok(got) if got.status < 300 => {
                    self.sheet.add(&Self::text(got.bytes));
                    linked += 1;
                }
                Ok(got) => log!("style sheet {}: the server answered {}", got.at, got.status),
                Err(why) => log!("style sheet {}: {why}", place.name()),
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
            let Some(place) = self.locate(&src) else { continue };
            let path = place.name();
            let limits = Limits { side: 4096, pixels: 4096 * 4096 };
            let ask = Ask { most: PICTURE_MAX, post: None, context: self.context(&place, true, false) };
            let got = self.get(&place, ask).and_then(|got| if got.status < 300 { Ok(got.bytes) } else { Err(alloc::format!("the server answered {}", got.status)) });
            match got.and_then(|bytes| image::decode(&bytes, limits).map_err(|_| String::from("not a picture it can read"))) {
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
        let chosen: Vec<(i32, i32, u32, u32)> = self.chosen.map(|n| self.boxes(n)).unwrap_or_default();
        // What shows: anything that reaches into the window.
        let items: Vec<(usize, Item, u32)> = self.layout.items.iter().enumerate().filter(|(_, item)| {
            let (top, tall) = match item {
                Item::Text { y, .. } | Item::Rule { y, .. } => (*y, 64),
                Item::Box { y, height, .. } | Item::Image { y, height, .. } | Item::Field { y, height, .. } => (*y, *height as i32),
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
                Item::Field { x, y, width, height, field } => {
                    // A text field: a sunken box and what is typed in it
                    // (stars for a password), its end if it is too long; a
                    // button: raised, its label.
                    let y = y - scroll;
                    let f = &self.layout.fields[field];
                    let scale = TEXT_SCALE.min(BODY);
                    let cell = (GLYPH_WIDTH + 1) * scale;
                    let fits = (width.saturating_sub(8) / cell.max(1)) as usize;
                    let (face, ink) = if f.kind == FieldKind::Submit { (format.pixel(0x50, 0x60, 0x78), self.theme.text) } else { (format.pixel(0x10, 0x14, 0x1c), self.theme.text) };
                    surface.fill(Rect::new(x, y, width, height), format.pixel(0x80, 0x88, 0x98));
                    surface.fill(Rect::new(x + 1, y + 1, width.saturating_sub(2), height.saturating_sub(2)), face);
                    let shown: String = match f.kind {
                        FieldKind::Password => self.values[field].chars().map(|_| '*').collect(),
                        _ => self.values[field].clone(),
                    };
                    let skip = shown.chars().count().saturating_sub(fits);
                    let shown: String = shown.chars().skip(skip).collect();
                    let left = if f.kind == FieldKind::Submit { x + (width as i32 - (shown.chars().count() as u32 * cell) as i32) / 2 } else { x + 4 };
                    let top = y + (height as i32 - (line_height(scale) as i32)) / 2 + scale as i32;
                    if shown.is_ascii() {
                        surface.text(left, top, shown.as_bytes(), scale, ink);
                    } else {
                        let cells = shown.chars().count();
                        gui::widgets::text_line(&mut surface, left, top, &shown, cells, ink, &mut glyphs, &format);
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

    /// Where Tab's choice `n` (in `Layout::order`) is drawn.
    fn boxes(&self, n: usize) -> Vec<(i32, i32, u32, u32)> {
        match self.layout.order.get(n) {
            Some(Target::Link(link)) => self.layout.links[*link].boxes.clone(),
            Some(Target::Field(field)) => self.layout.fields[*field].boxes.clone(),
            None => Vec::new(),
        }
    }

    /// The text field chosen, if one is: it takes the keys typed.
    fn editing(&self) -> Option<usize> {
        match self.chosen.and_then(|n| self.layout.order.get(n)) {
            Some(Target::Field(field)) if matches!(self.layout.fields[*field].kind, FieldKind::Text | FieldKind::Password) => Some(*field),
            _ => None,
        }
    }

    /// The next link or field chosen, scrolled to.
    fn next_link(&mut self) {
        if self.layout.order.is_empty() {
            return;
        }
        let n = self.chosen.map_or(0, |n| (n + 1) % self.layout.order.len());
        self.chosen = Some(n);
        if let Some(&(_, y, _, h)) = self.boxes(n).first() {
            let height = self.window.height() as i32;
            if y < self.scroll || y + h as i32 > self.scroll + height {
                self.scroll = (y - height / 3).max(0);
            }
        }
        match self.layout.order[n] {
            Target::Link(link) => log!("link {}: {}", link + 1, self.layout.links[link].href),
            Target::Field(field) => {
                let f = &self.layout.fields[field];
                log!("field {}: {:?} \"{}\"", field + 1, f.kind, f.name);
            }
        }
        self.draw();
    }

    /// Enter on Tab's choice: a link followed, a form sent.
    fn activate(&mut self) {
        match self.chosen.and_then(|n| self.layout.order.get(n)).copied() {
            Some(Target::Link(link)) => self.follow(link),
            Some(Target::Field(field)) => self.submit(field),
            None => {}
        }
    }

    /// A key into the chosen text field: true if it took it.
    fn type_key(&mut self, key: Key) -> bool {
        let Some(field) = self.editing() else { return false };
        match key {
            Key::Char(c) if !c.is_control() => {
                if self.values[field].chars().count() < FIELD_MAX {
                    self.values[field].push(c);
                }
            }
            Key::Backspace => {
                self.values[field].pop();
            }
            _ => return false,
        }
        self.draw();
        true
    }

    /// The form of field `field` sent (the HTML standard's form
    /// submission, its common cases): each named text, password and
    /// hidden field of the form, and the button pressed if it has a
    /// name - as the action's query (GET), or as an urlencoded body
    /// (POST, K235).
    fn submit(&mut self, field: usize) {
        let Some(form) = self.layout.fields[field].form else {
            log!("field {} is in no form: nothing to send", field + 1);
            return;
        };
        let post = self.layout.forms[form].post;
        let pairs: Vec<(&str, &str)> = self
            .layout
            .fields
            .iter()
            .enumerate()
            .filter(|(n, f)| f.form == Some(form) && !f.name.is_empty() && (f.kind != FieldKind::Submit || *n == field))
            .map(|(n, f)| (f.name.as_str(), self.values[n].as_str()))
            .collect();
        let action = self.layout.forms[form].action.clone();
        if post {
            let body = http::form::urlencoded(&pairs);
            let to = match self.locate(&action) {
                Some(Place::Web(url)) => alloc::format!("{url}"),
                Some(Place::File(_)) | None => {
                    log!("form {}: its action {action} is not an address it can POST to", form + 1);
                    return;
                }
            };
            log!("form {} sent by POST: {to}, {} bytes", form + 1, body.len());
            let from = self.page.clone();
            if self.open_from(&to, Some(body.into_bytes()), true) {
                self.back.push(from);
                self.forward.clear();
            }
            return;
        }
        let query = form_query(&pairs);
        let to = match self.locate(&action) {
            Some(Place::Web(url)) => alloc::format!("{}", url.with_query(&query)),
            // A file takes no query: the page is opened as it is.
            Some(Place::File(path)) => path,
            None => {
                log!("form {}: its action {action} is not one it can send to", form + 1);
                return;
            }
        };
        log!("form {} sent: {to}", form + 1);
        let from = self.page.clone();
        if self.open_from(&to, None, true) {
            self.back.push(from);
            self.forward.clear();
        }
    }

    fn follow(&mut self, n: usize) {
        let href = self.layout.links[n].href.clone();
        match self.locate(&href) {
            Some(place) => {
                let path = place.name();
                let from = self.page.clone();
                log!("following {href} to {path}");
                if self.open_from(&path, None, true) {
                    self.back.push(from);
                    self.forward.clear();
                }
            }
            None => log!("{href} is not a link it can follow (only http, https and the site's files)"),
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
        eprintln!("usage: browse FILE.html | http://HOST/PATH");
        return 1;
    };
    let (path, root) = if let Some(url) = Url::parse(first) {
        (alloc::format!("{url}"), String::new())
    } else {
        let path = files.resolve(first);
        let mut path = if path.starts_with('/') { path } else { alloc::format!("/{path}") };
        // A directory: its index.html, as a web server gives it.
        if matches!(files.stat(&path), Ok((taaj::files::Kind::Directory, _))) {
            path = alloc::format!("{}/index.html", path.trim_end_matches('/'));
        }
        let root = String::from(path.rsplit_once('/').map_or("", |(dir, _)| dir));
        (path, root)
    };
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
    let fetcher = Fetcher::new(&files);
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
        fetcher,
        values: Vec::new(),
    };
    if Url::parse(&path).is_some() {
        let (names, trusted, unread) = browser.fetcher.known();
        log!("window {} open, {}x{}; from the web: {names} name(s) in /etc/hosts, {trusted} certificate(s) trusted, {unread} left out", browser.window.id(), WIDTH, HEIGHT);
    } else {
        log!("window {} open, {}x{}; the site's root is {}", browser.window.id(), WIDTH, HEIGHT, if browser.root.is_empty() { "/" } else { &browser.root });
    }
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
                    let key = keys.feed(byte);
                    // A text field chosen takes letters, spaces and
                    // Backspace before anything else does.
                    if let Some(key) = key {
                        if browser.type_key(key) {
                            continue;
                        }
                    }
                    match key {
                        Some(Key::Down) => browser.scroll_by(line),
                        Some(Key::Up) => browser.scroll_by(-line),
                        Some(Key::PageDown | Key::Char(' ')) => browser.scroll_by(page),
                        Some(Key::PageUp) => browser.scroll_by(-page),
                        Some(Key::Home) => browser.scroll_by(-i32::MAX / 2),
                        Some(Key::End) => browser.scroll_by(i32::MAX / 2),
                        Some(Key::Tab) => browser.next_link(),
                        Some(Key::Enter) => browser.activate(),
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
                let inside = |boxes: &[(i32, i32, u32, u32)]| boxes.iter().any(|&(bx, by, w, h)| x >= bx && x < bx + w as i32 && at >= by && at < by + h as i32);
                let hit = (0..browser.layout.order.len()).find(|&n| inside(&browser.boxes(n)));
                if let Some(n) = hit {
                    // A link is followed, a button sends its form, a text
                    // field is chosen to type in.
                    browser.chosen = Some(n);
                    if browser.editing().is_some() {
                        browser.draw();
                    } else {
                        browser.activate();
                    }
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
            // A display started again (desktop-19): the page drawn again.
            Event::Redraw => {
                browser.draw();
                log!("asked to draw again");
            }
            _ => {}
        }
    }
}

