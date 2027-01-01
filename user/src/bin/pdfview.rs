//! pdfview [FILE] - a PDF in a window (pdf-1, K298).
//!
//! pdfview never reads the PDF itself. It reads the file's bytes into a
//! memory object, seals it, and hands it to `pdfrender` - a process it
//! starts with nothing else: no names, no files, no log (see
//! pdfrender.rs and the pdf-1 journal entry). The renderer answers in
//! 64-byte messages `pdf::protocol` checks, and draws into canvases
//! pdfview makes; whatever it says or does, the worst is a wrong page or
//! a renderer stopped - pdfview then says so and starts a new one, up to
//! `view::DEATHS_MAX` times for one document.
//!
//! Without FILE it asks the file chooser for one (K279), as `view` does;
//! a PDF dropped on it opens too. The file manager and the terminal open
//! `.pdf` files with it (`gui::launcher::opener`).
//!
//! Keys: PageDown, Space and PageUp, Backspace move a screen (on to the
//! next page at a page's end); Home and End the first and last page;
//! the arrows and the wheel scroll; + and - zoom by steps, w fits the
//! width, f the page, 0 is 100%; Ctrl+G goes to a page; Ctrl+F finds
//! text, then Enter or n the next match and N the one before; r reads
//! the page's text to the screen reader; Ctrl+Shift+C copies the page's
//! text; o opens another file; q, Escape or the close box end it.
//!
//! Test options, each harmless (they change only what the renderer is
//! told, or what is logged): `--grid` logs each page drawn as a 16 x 16
//! map of colours; `--probe` has the renderer try its ways out and logs
//! how many worked; `--test-renderer MODE` starts the renderer in MODE
//! (crash, loop, lie, hog: pdfrender.rs).
//!
//! The log, for tests: `[pdfview] NAME: N pages`, `page N of M at WxH
//! (Z%)`, `grid ROW: ...`, `found N on page P`, `not found`, `the
//! renderer: WHY` (then `the renderer ended, started again` or `given
//! up`), `probe: E escapes in T tries`, `NAME: WHY`, `closed`.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gfx::Rect;
use gui::chooser::Status;
use gui::text::Key;
use gui::toolkit::Role;
use pdf::content::TextChar;
use pdf::font::FACES;
use pdf::protocol::{self, Answer, Request};
use pdf::view::{self, Cache, Key as PageKey, Moved, Place, Zoom};
use taaj::app::{App, AppEvent, Next};
use taaj::files::{Files, Kind};
use taaj::rights;
use taaj::start::Given;
use taaj::{eprintln, Buffer, Handle};

taaj::program!(main);

/// The window's size at first (its own pixels).
const WINDOW: (u32, u32) = (760, 640);
/// The biggest file it opens.
const FILE_MAX: u64 = 64 << 20;
/// Its own memory, at most (the kernel's limit; only lowered). The sum:
/// the file (64 MiB), the pages kept (`CACHE_BYTES`, 96), a page being
/// drawn (48), the window (at 4K, 32), the fonts (3), what a renderer
/// may hold of what it was lent (`LENT_MAX`, 192), the pages' text and
/// the heap's own (the rest, ~77).
const MEMORY: u64 = 512 << 20;
/// The pages kept drawn, at most.
const CACHE_PAGES: usize = 6;
const CACHE_BYTES: usize = 96 << 20;
/// The bytes one renderer is lent, canvases and text buffers, in all,
/// before a new one is started: a renderer that keeps what it is lent (it
/// can: it holds the handles) holds pdfview's memory, and this bounds how
/// much (pdf-1's review: text buffers were not counted, and 320 MiB with
/// the rest passed MEMORY).
const LENT_MAX: u64 = 192 << 20;
/// How long the renderer may take: to open the file, to draw a page, to
/// find a page's text (ticks, 100 a second).
const OPEN_TICKS: u64 = 20 * abi::TICKS_PER_SECOND;
const PAGE_TICKS: u64 = 30 * abi::TICKS_PER_SECOND;
const TEXT_TICKS: u64 = 20 * abi::TICKS_PER_SECOND;
/// With `--test-renderer`, each wait at most this: the boot test's
/// looping renderer is stopped in seconds, not half a minute.
const TEST_TICKS: u64 = 5 * abi::TICKS_PER_SECOND;
/// The renderer's share of the processor beside pdfview's (the default
/// is 100): a page that takes long does not slow the desktop.
const RENDER_WEIGHT: u64 = 25;
/// The scroll step, in the window's own pixels.
const STEP: u32 = 48;
/// After memory ran low and the cache was let go: not looked at again
/// for this long (it stays ready until there is room).
const PRESSURE_QUIET: u64 = 5 * abi::TICKS_PER_SECOND;
/// Pages' text kept, for the search.
const TEXTS_KEPT: usize = 64;
/// The pages `tried` holds at most.
const TRIED_MAX: usize = 256;
/// The match boxes drawn over a page, at most.
const BOXES_SHOWN: usize = 2048;
/// The longest a search goes on.
const SEARCH_TICKS: u64 = 120 * abi::TICKS_PER_SECOND;

/// The stand-in faces pdfview hands on (font::Face's order; Sans and
/// Mono is built into the renderer).
const FACE_FILES: [(usize, &str); 6] = [(0, "/fonts/sans/DejaVuSans.ttf"), (3, "/fonts/sans/DejaVuSans-BoldOblique.ttf"), (1, "/fonts/sans/DejaVuSans-Bold.ttf"), (2, "/fonts/sans/DejaVuSans-Oblique.ttf"), (4, "/fonts/serif/DejaVuSerif.ttf"), (5, "/fonts/serif/DejaVuSerif-Bold.ttf")];
const FONT_MAX: u64 = 4 << 20;

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<200>::new();
        let _ = write!(line, "[pdfview] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// How the renderer is run: normally, or in a test's way.
#[derive(Clone, Default)]
struct Options {
    grid: bool,
    probe: bool,
    mode: Option<String>,
}

/// A renderer running: the process, the channel to its standard input,
/// the channel it answers on. Stopped when let go.
struct Child {
    process: Handle,
    requests: Handle,
    answers: Handle,
    group: Handle,
    id: u32,
    pages: u32,
    /// Canvas bytes lent it so far.
    lent: u64,
    /// Started in a test's mode (`--test-renderer`): shorter waits.
    testing: bool,
}

impl Drop for Child {
    fn drop(&mut self) {
        let _ = taaj::kill(self.process);
        let _ = taaj::wait_any(&[self.process]);
        for h in [self.process, self.requests, self.answers, self.group] {
            let _ = taaj::close(h);
        }
    }
}

/// Why a request got no answer.
enum Failed {
    /// The renderer said no, for this reason (status).
    Said(u32),
    /// It broke the protocol, died or took too long: stopped.
    Stopped(&'static str),
}

impl Child {
    /// A renderer started for the document `doc` (`size` bytes), told the
    /// stand-in faces `fonts`. Its page count, or why not.
    fn start(doc: Handle, size: u64, fonts: &[(usize, Handle)], options: &Options) -> Result<Child, Failed> {
        let group = taaj::sched_group_create(None).map_err(|_| Failed::Stopped("no group for it"))?;
        let _ = taaj::sched_group_set_weight(group, RENDER_WEIGHT);
        let close = |hs: &[Handle]| {
            for &h in hs {
                let _ = taaj::close(h);
            }
        };
        let Ok((requests, theirs)) = taaj::channel_create() else {
            close(&[group]);
            return Err(Failed::Stopped("no channel"));
        };
        let Ok((answers, answer_end)) = taaj::channel_create() else {
            close(&[group, requests, theirs]);
            return Err(Failed::Stopped("no channel"));
        };
        let mode: Vec<&str> = options.mode.as_deref().into_iter().collect();
        // Its standard input, and nothing more: no names (services), no
        // output, no log.
        let given = Given { input: Some(theirs), services: false, no_log: true, group: Some(group), ..Given::default() };
        let process = match taaj::start::start("pdfrender", &mode, given) {
            Ok(process) => process,
            Err(why) => {
                log!("the renderer could not start: {why}");
                close(&[group, requests, answers, answer_end]);
                return Err(Failed::Stopped("it could not start"));
            }
        };
        let mut child = Child { process, requests, answers, group, id: 0, pages: 0, lent: 0, testing: options.mode.is_some() };
        // Its answer channel, to send on only; the file, to read only.
        let lent_answer = taaj::duplicate(answer_end, rights::SEND | rights::TRANSFER);
        let _ = taaj::close(answer_end);
        let lent_doc = taaj::duplicate(doc, rights::READ | rights::TRANSFER);
        let (Ok(a), Ok(d)) = (lent_answer, lent_doc) else {
            for h in [lent_answer, lent_doc].into_iter().flatten() {
                let _ = taaj::close(h);
            }
            return Err(Failed::Stopped("the handles could not be lent"));
        };
        let answer = child.ask(protocol::HELLO, 0, (0, 0), size, &[a, d], OPEN_TICKS)?;
        child.pages = answer.count;
        // The faces, in a second message (a message holds 8 handles).
        let mut mask = 0u64;
        let mut lent = Vec::new();
        for &(face, h) in fonts {
            if face < FACES {
                if let Ok(copy) = taaj::duplicate(h, rights::READ | rights::TRANSFER) {
                    mask |= 1 << face;
                    lent.push(copy);
                }
            }
        }
        if !lent.is_empty() {
            child.id += 1;
            let request = Request { op: protocol::FONTS, id: child.id, page: 0, width: 0, height: 0, size: mask };
            if taaj::send(child.requests, &request.encode(), &lent).is_err() {
                close(&lent);
            }
        }
        Ok(child)
    }

    /// Sends request `op` with `handles` (handed over) and waits `ticks`
    /// for its answer, checked. A wrong answer, none, or the renderer
    /// gone: Stopped (the caller lets it go, which kills it).
    fn ask(&mut self, op: u32, page: u32, (width, height): (u32, u32), size: u64, handles: &[Handle], ticks: u64) -> Result<Answer, Failed> {
        self.id = self.id.wrapping_add(1);
        let request = Request { op, id: self.id, page, width, height, size };
        if taaj::send(self.requests, &request.encode(), handles).is_err() {
            for &h in handles {
                let _ = taaj::close(h);
            }
            return Err(Failed::Stopped("it has ended"));
        }
        let deadline = taaj::ticks() + if self.testing { ticks.min(TEST_TICKS) } else { ticks };
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut got = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let (n, k) = match taaj::receive_until(self.answers, &mut message, &mut got, deadline) {
            Ok(received) => received,
            Err(taaj::Error::TimedOut) => return Err(Failed::Stopped("it took too long")),
            Err(_) => return Err(Failed::Stopped("it has ended")),
        };
        for &h in &got[..k] {
            let _ = taaj::close(h);
        }
        match Answer::decode(&message[..n], k, op, self.id) {
            Ok(answer) if answer.status == protocol::OK => Ok(answer),
            Ok(answer) => Err(Failed::Said(answer.status)),
            Err(why) => Err(Failed::Stopped(why)),
        }
    }
}

/// A page drawn: its pixels (RGBA), copied out of the canvas the
/// renderer drew on, and its size.
///
/// Copied, not read where it is mapped (pdf-1's review): the renderer
/// keeps the canvas's handle, and may go on writing to it while it is
/// read - shared memory an untrusted process writes is no `&[u8]`. The
/// kernel copies it (`memory_read`), and the copy is pdfview's alone.
struct Drawn {
    pixels: Vec<u8>,
    width: u32,
    height: u32,
}

impl Drawn {
    fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// The canvas `memory` (width x height x 4 bytes) copied out.
    fn copied(memory: Handle, width: u32, height: u32) -> Option<Drawn> {
        let bytes = width as usize * height as usize * 4;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(bytes).ok()?;
        pixels.resize(bytes, 0);
        let piece = abi::MEMORY_COPY_MAX as usize;
        for (i, chunk) in pixels.chunks_mut(piece).enumerate() {
            taaj::memory_read(memory, (i * piece) as u64, chunk).ok()?;
        }
        Some(Drawn { pixels, width, height })
    }
}

/// A memory object of pdfview's, closed when dropped.
struct Object(Handle);

impl Drop for Object {
    fn drop(&mut self) {
        let _ = taaj::close(self.0);
    }
}

/// The document open: its bytes' object and the renderer for it.
struct Open {
    name: String,
    /// The file's bytes, sealed; 0 when it could not be read.
    doc: Handle,
    size: u64,
    child: Option<Child>,
    deaths: u32,
    pages: u32,
    /// Page sizes in points, as asked.
    sizes: BTreeMap<u32, (f32, f32)>,
    texts: BTreeMap<u32, Vec<TextChar>>,
    /// Pages the renderer said it could not draw (damaged): not asked
    /// again. (A death is not this: the next renderer tries again.)
    failed: alloc::collections::BTreeSet<u32>,
    /// What went wrong last, shown on the status line.
    trouble: Option<String>,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.child = None;
        if self.doc != 0 {
            let _ = taaj::close(self.doc);
        }
    }
}

/// What the keyboard is typing into.
#[derive(PartialEq)]
enum Entry {
    None,
    Find(String),
    Page(String),
}

struct Viewer {
    app: App,
    options: Options,
    fonts: Vec<(usize, Handle)>,
    open: Option<Open>,
    place: Place,
    zoom: Zoom,
    cache: Cache<Drawn>,
    entry: Entry,
    query: String,
    /// The matches on the page shown: (first char, how many).
    found: Vec<(usize, usize)>,
    found_index: usize,
    asked: bool,
    /// The page last logged as a grid (`--grid`).
    grid_last: Option<PageKey>,
    /// A search going on, a page at a time.
    search: Option<Search>,
    /// Pages (at their sizes) read ahead that could not be drawn, not
    /// read ahead again until memory is let go or another file opened.
    tried: alloc::collections::BTreeSet<PageKey>,
    /// The neighbours read ahead since the page (or zoom) last changed.
    read_ahead: alloc::collections::BTreeSet<PageKey>,
}

/// A search going on: the next page to look at, how many are left, which
/// way, until when.
struct Search {
    page: u32,
    left: u32,
    back: bool,
    until: u64,
    /// This page's text asked for again after a death.
    retried: bool,
}



fn main() -> i64 {
    // First: pdfview's memory is bounded, whatever a file makes it do.
    taaj::memory_limit(MEMORY);
    let mut options = Options::default();
    let mut names = Vec::new();
    let arguments = taaj::arguments();
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--grid" => options.grid = true,
            "--probe" => options.probe = true,
            "--test-renderer" => options.mode = words.next().cloned(),
            _ if word.starts_with("--") => {
                eprintln!("usage: pdfview [--grid] [--probe] [--test-renderer MODE] [FILE]");
                return 1;
            }
            _ => names.push(word.clone()),
        }
    }
    if names.len() > 1 {
        eprintln!("usage: pdfview [FILE]");
        return 1;
    }
    let files = taaj::file_service();
    let mut app = match App::open(b"pdfview", WINDOW.0, WINDOW.1) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("pdfview: no window: {}", error.describe());
            return 1;
        }
    };
    app.scales();
    app.take_drops(Some("pdf"));
    let mut fonts = Vec::new();
    if let Some(files) = &files {
        app.glyphs = taaj::fonts::toolkit_glyphs(files, "pdfview");
        for (face, path) in FACE_FILES {
            if let Some(h) = read_sealed(files, path, FONT_MAX) {
                fonts.push((face, h));
            }
        }
    }
    let mut viewer = Viewer {
        app,
        options,
        fonts,
        open: None,
        place: Place::new(1),
        zoom: Zoom::FitWidth,
        cache: Cache::new(CACHE_PAGES, CACHE_BYTES),
        entry: Entry::None,
        query: String::new(),
        found: Vec::new(),
        found_index: 0,
        asked: false,
        grid_last: None,
        search: None,
        tried: Default::default(),
        read_ahead: Default::default(),
    };
    match (names.first(), &files) {
        (Some(name), Some(files)) => {
            let doc = read_sealed(files, name, FILE_MAX).ok_or("it could not be read (too big, or not a file)");
            viewer.open_doc(name.clone(), doc);
        }
        (Some(name), None) => {
            eprintln!("pdfview: {name}: there are no files for it");
            return 1;
        }
        (None, _) => {
            if viewer.app.choose_open_of("Open a PDF", "pdf") {
                viewer.asked = true;
                log!("asked for a PDF");
            } else {
                eprintln!("pdfview: the file chooser could not be asked");
                return 1;
            }
        }
    }
    viewer.draw();
    let code = viewer.run();
    log!("closed");
    code
}

/// The file `path`, in a sealed memory object of its own, if it is a
/// file no bigger than `most`.
fn read_sealed(files: &Files, path: &str, most: u64) -> Option<Handle> {
    match files.stat(path) {
        Ok((Kind::Directory, _)) => return None,
        Ok((_, size)) if size == 0 || size > most => return None,
        Ok(_) => {}
        Err(_) => return None,
    }
    let size = files.size(path).ok()?;
    let memory = taaj::memory_create(size).ok()?;
    match files.read_into(path, memory) {
        Ok(got) if got == size && taaj::memory_seal(memory).is_ok() => Some(memory),
        _ => {
            let _ = taaj::close(memory);
            None
        }
    }
}

/// A chosen or dropped file, the same way.
fn read_sealed_file(file: &taaj::files::File) -> Result<Handle, &'static str> {
    let size = file.size().map_err(|e| e.describe())?;
    if size == 0 || size > FILE_MAX {
        return Err("it is empty or too big");
    }
    let memory = taaj::memory_create(size).map_err(|_| "no memory for it")?;
    match file.read_into(memory) {
        Ok(got) if got == size && taaj::memory_seal(memory).is_ok() => Ok(memory),
        _ => {
            let _ = taaj::close(memory);
            Err("it could not be read")
        }
    }
}

impl Viewer {
    /// The monitor's pixels a window pixel.
    fn scale(&self) -> u32 {
        u32::from(self.app.window.scale()).max(1)
    }

    fn status_height(&self) -> u32 {
        (gui::toolkit::text_height() + 8) * self.scale()
    }

    /// The part of the window the page is shown in (device pixels).
    fn view_size(&self) -> (u32, u32) {
        let b = self.app.bounds();
        (b.width.max(1), b.height.saturating_sub(self.status_height()).max(1))
    }

    fn open_doc(&mut self, name: String, doc: Result<Handle, &'static str>) {
        self.open = None;
        self.cache.clear();
        self.tried.clear();
        self.read_ahead.clear();
        self.search = None;
        self.found.clear();
        self.entry = Entry::None;
        let doc = match doc {
            Ok(doc) => doc,
            Err(why) => {
                log!("{name}: {why}");
                self.app.say("the file could not be read");
                self.open = Some(Open { name, doc: 0, size: 0, child: None, deaths: view::DEATHS_MAX, pages: 0, sizes: BTreeMap::new(), texts: BTreeMap::new(), failed: Default::default(), trouble: Some(String::from(why)) });
                return;
            }
        };
        let size = taaj::memory_size(doc).unwrap_or(0);
        let mut title = String::from("pdfview ");
        title.extend(name.chars().filter(|&c| !protocol::is_unsafe(c)).take(40));
        self.app.window.set_title(title.as_bytes());
        self.open = Some(Open { name, doc, size, child: None, deaths: 0, pages: 0, sizes: BTreeMap::new(), texts: BTreeMap::new(), failed: Default::default(), trouble: None });
        if self.renderer().is_some() {
            let open = self.open.as_ref().expect("just opened");
            log!("{}: {} pages", open.name, open.pages);
            self.place = Place::new(open.pages);
            let said = format!("{} pages", open.pages);
            self.app.say(&said);
            self.page_changed();
            if self.options.probe {
                self.probe();
            }
        }
    }

    /// The renderer, started if it is not running - None when the
    /// document cannot be shown (it said why, or died too often).
    fn renderer(&mut self) -> Option<&mut Child> {
        let open = self.open.as_mut()?;
        if open.child.is_none() {
            if open.deaths >= view::DEATHS_MAX || open.doc == 0 {
                return None;
            }
            match Child::start(open.doc, open.size, &self.fonts, &self.options) {
                Ok(child) => {
                    open.pages = child.pages;
                    open.child = Some(child);
                }
                Err(Failed::Said(status)) => {
                    let why = protocol::status_words(status);
                    log!("{}: {why}", open.name);
                    open.trouble = Some(String::from(why));
                    // Said, not died: asking again says the same.
                    open.deaths = view::DEATHS_MAX;
                    return None;
                }
                Err(Failed::Stopped(why)) => {
                    self.stopped(why);
                    return None;
                }
            }
        }
        self.open.as_mut()?.child.as_mut()
    }

    /// The renderer misbehaved or died: stopped (killed, if it was not),
    /// counted; the next request starts another, up to DEATHS_MAX.
    fn stopped(&mut self, why: &str) {
        let Some(open) = self.open.as_mut() else { return };
        open.child = None;
        open.deaths += 1;
        log!("the renderer: {why}");
        if open.deaths >= view::DEATHS_MAX {
            log!("the renderer given up on for {}", open.name);
            open.trouble = Some(format!("this file stops the renderer ({why})"));
            self.app.say("the file could not be shown");
        } else {
            log!("the renderer ended, started again");
            open.trouble = Some(format!("the renderer stopped: {why}"));
        }
    }

    fn probe(&mut self) {
        let Some(child) = self.renderer() else { return };
        match child.ask(protocol::PROBE, 0, (0, 0), 0, &[], PAGE_TICKS) {
            Ok(answer) => log!("probe: {} escapes in {} tries", answer.count, answer.a as u32),
            Err(Failed::Said(s)) => log!("probe: refused ({s})"),
            Err(Failed::Stopped(why)) => {
                log!("probe: no answer");
                self.stopped(why);
            }
        }
    }

    /// Page `page`'s size in points.
    fn page_size(&mut self, page: u32) -> Option<(f32, f32)> {
        if let Some(&size) = self.open.as_ref()?.sizes.get(&page) {
            return Some(size);
        }
        let child = self.renderer()?;
        match child.ask(protocol::SIZE, page, (0, 0), 0, &[], PAGE_TICKS) {
            Ok(answer) => {
                let open = self.open.as_mut()?;
                if open.sizes.len() > 4096 {
                    open.sizes.clear();
                }
                open.sizes.insert(page, (answer.a, answer.b));
                Some((answer.a, answer.b))
            }
            Err(Failed::Said(status)) => {
                self.open.as_mut()?.trouble = Some(String::from(protocol::status_words(status)));
                None
            }
            Err(Failed::Stopped(why)) => {
                self.stopped(why);
                None
            }
        }
    }

    /// The canvas size page `page` is drawn at now.
    fn key_of(&mut self, page: u32) -> Option<PageKey> {
        let points = self.page_size(page)?;
        let (vw, vh) = self.view_size();
        let scale = self.scale();
        // canvas_size takes the view in window pixels.
        let (width, height) = view::canvas_size(points, self.zoom, (vw / scale, vh / scale), scale);
        Some(PageKey { page, width, height })
    }

    /// Page `key` drawn (from the cache, or by the renderer now).
    fn drawn(&mut self, key: PageKey) -> bool {
        if self.cache.contains(key) {
            return true;
        }
        // Given up on, or the page said to fail: no canvas made for it.
        if !self.can_render() || self.open.as_ref().is_some_and(|o| o.failed.contains(&key.page)) {
            return false;
        }
        let bytes = u64::from(key.width) * u64::from(key.height) * 4;
        let Ok(canvas) = taaj::memory_create(bytes).map(Object) else {
            log!("no memory for a page of {}x{}", key.width, key.height);
            return false;
        };
        self.lend(bytes);
        let Ok(lent) = taaj::duplicate(canvas.0, rights::READ | rights::WRITE | rights::TRANSFER) else { return false };
        let Some(child) = self.renderer() else {
            let _ = taaj::close(lent);
            return false;
        };
        child.lent += bytes;
        match child.ask(protocol::RENDER, key.page, (key.width, key.height), 0, &[lent], PAGE_TICKS) {
            Ok(_) => {}
            Err(Failed::Said(status)) => {
                let why = protocol::status_words(status);
                log!("page {}: {why}", key.page + 1);
                if let Some(open) = self.open.as_mut() {
                    open.trouble = Some(format!("page {}: {why}", key.page + 1));
                }
                // What was drawn before it stopped is shown; a page that
                // failed otherwise is not asked for again.
                if status != protocol::TOO_MUCH_WORK {
                    if let Some(open) = self.open.as_mut() {
                        if open.failed.len() < 4096 {
                            open.failed.insert(key.page);
                        }
                    }
                    return false;
                }
            }
            Err(Failed::Stopped(why)) => {
                self.stopped(why);
                return false;
            }
        }
        let Some(drawn) = Drawn::copied(canvas.0, key.width, key.height) else {
            log!("no memory for a page of {}x{}", key.width, key.height);
            return false;
        };
        drop(canvas);
        self.cache.put(key, drawn, bytes as usize);
        true
    }

    /// Page `page`'s text (asked once, kept).
    fn text(&mut self, page: u32) -> Option<&Vec<TextChar>> {
        if !self.open.as_ref()?.texts.contains_key(&page) {
            if !self.can_render() {
                return None;
            }
            self.lend(protocol::TEXT_BYTES as u64);
            let buffer = taaj::memory_create(protocol::TEXT_BYTES as u64).ok()?;
            let Ok(lent) = taaj::duplicate(buffer, rights::WRITE | rights::TRANSFER) else {
                let _ = taaj::close(buffer);
                return None;
            };
            let answer = match self.renderer() {
                Some(child) => {
                    child.lent += protocol::TEXT_BYTES as u64;
                    child.ask(protocol::TEXT, page, (0, 0), 0, &[lent], TEXT_TICKS)
                }
                None => {
                    let _ = taaj::close(lent);
                    let _ = taaj::close(buffer);
                    return None;
                }
            };
            let text = match answer {
                Ok(answer) => {
                    // Copied once, then read: the renderer may still
                    // write to the object it was lent.
                    let used = answer.count as usize * protocol::RECORD;
                    let mut bytes = alloc::vec![0u8; used];
                    let piece = abi::MEMORY_COPY_MAX as usize;
                    let ok = bytes.chunks_mut(piece).enumerate().all(|(i, chunk)| taaj::memory_read(buffer, (i * piece) as u64, chunk).is_ok());
                    if ok {
                        protocol::decode_text(&bytes, answer.count)
                    } else {
                        Vec::new()
                    }
                }
                Err(Failed::Said(_)) => Vec::new(),
                Err(Failed::Stopped(why)) => {
                    let _ = taaj::close(buffer);
                    self.stopped(why);
                    return None;
                }
            };
            let _ = taaj::close(buffer);
            let open = self.open.as_mut()?;
            if open.texts.len() >= TEXTS_KEPT {
                open.texts.clear();
            }
            open.texts.insert(page, text);
        }
        self.open.as_ref()?.texts.get(&page)
    }

    /// Whether a renderer may still be asked for this document.
    fn can_render(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.child.is_some() || (o.deaths < view::DEATHS_MAX && o.doc != 0))
    }

    /// `bytes` about to be lent: a renderer lent LENT_MAX already is let
    /// go (what it kept with it) and the next request starts another.
    fn lend(&mut self, bytes: u64) {
        if let Some(open) = self.open.as_mut() {
            if open.child.as_ref().is_some_and(|c| c.lent + bytes > LENT_MAX) {
                open.child = None;
            }
        }
    }

    fn pages(&self) -> u32 {
        self.open.as_ref().map_or(0, |o| o.pages)
    }

    /// The window drawn again: the page shown (drawn first if need be),
    /// the matches over it, the status line.
    fn draw(&mut self) {
        let (vw, vh) = self.view_size();
        let page = self.place.page;
        let key = if self.pages() > 0 { self.key_of(page) } else { None };
        let shown = key.filter(|&k| self.drawn(k));
        if let Some(k) = shown {
            self.place.clamp((k.width, k.height), (vw, vh));
        }
        let (theme, format, scale, place) = (self.app.theme, self.app.format, self.scale(), self.place);
        let status = self.status_text(shown);
        // The matches' boxes (fractions of the page), the current one marked.
        let current = self.found_index;
        let boxes: Vec<(TextChar, bool)> = match self.open.as_ref().and_then(|o| o.texts.get(&page)) {
            Some(text) => self.found.iter().enumerate().flat_map(|(i, &(at, n))| text.iter().skip(at).take(n).map(move |t| (*t, i == current))).collect(),
            None => Vec::new(),
        };
        let accent = theme.role(Role::Accent);
        let bounds = self.app.bounds();
        // Two fields of self: the cache read, the window drawn on.
        let drawn = shown.and_then(|k| self.cache.get(k));
        let mut surface = self.app.window.surface();
        surface.fill(bounds, theme.panel);
        if let Some(d) = drawn {
            let (w, h, pixels) = (d.width, d.height, d.pixels());
            let ox = vw.saturating_sub(w) / 2;
            let (cols, rows) = (w.saturating_sub(place.x).min(vw), h.saturating_sub(place.y).min(vh));
            for y in 0..rows {
                let row = ((place.y + y) as usize * w as usize + place.x as usize) * 4;
                for x in 0..cols as usize {
                    let p = &pixels[row + x * 4..row + x * 4 + 3];
                    surface.put((ox as usize + x) as i32, y as i32, format.pixel(p[0], p[1], p[2]));
                }
            }
            // The matches: the current one strongly, the others lightly -
            // each pixel blended once, whatever the boxes (pdf-1's review:
            // boxes a page wide, thousands of them, were each blended).
            // A row's spans are made from the boxes across it, then merged.
            let to = |fx: f32, fy: f32| ((fx * w as f32) as i32 - place.x as i32 + ox as i32, (fy * h as f32) as i32 - place.y as i32);
            let rects: Vec<(i32, i32, i32, i32, bool)> = boxes
                .iter()
                .map(|(t, current)| {
                    let ((ax, ay), (bx, by)) = (to(t.x0, t.y0), to(t.x1, t.y1));
                    (ax.max(ox as i32), ay.max(0), bx.min((ox + cols) as i32), by.min(rows as i32), *current)
                })
                .filter(|&(ax, ay, bx, by, _)| ax < bx && ay < by)
                // In view only, and at most BOXES_SHOWN (the current
                // match's first): the cost below is rows times boxes.
                .collect();
            let mut rects = rects;
            rects.sort_by_key(|r| !r.4);
            rects.truncate(BOXES_SHOWN);
            if !rects.is_empty() {
                let (mut current, mut others) = (Vec::new(), Vec::new());
                for y in 0..rows as i32 {
                    current.clear();
                    others.clear();
                    for r in rects.iter().filter(|r| r.1 <= y && y < r.3) {
                        if r.4 { current.push((r.0, r.2)) } else { others.push((r.0, r.2)) }
                    }
                    // Each a union of sorted spans; the others less the
                    // current's: every pixel blended once (pdf-1's review).
                    let current = view::union(&mut current);
                    let others = view::minus(&view::union(&mut others), &current);
                    for (spans, strength) in [(&current, 110), (&others, 50)] {
                        for &(a, b) in spans.iter() {
                            for px in a..b {
                                let under = surface.get(px, y).unwrap_or(0);
                                surface.put(px, y, format.mix(under, accent, strength));
                            }
                        }
                    }
                }
            }
        }
        // The status line, in the toolkit's bitmap font at the scale.
        let bar = Rect::new(0, vh as i32, bounds.width, bounds.height.saturating_sub(vh));
        surface.fill(bar, theme.role(Role::Button));
        let text: Vec<u8> = status.chars().map(|c| if c.is_ascii_graphic() || c == ' ' { c as u8 } else { b'?' }).collect();
        let cell = (gui::toolkit::GLYPH_WIDTH + 1) * gui::toolkit::TEXT_SCALE * scale;
        let fits = (bounds.width.saturating_sub(8 * scale) / cell) as usize;
        surface.text((4 * scale) as i32, (vh + 4 * scale) as i32, &text[..text.len().min(fits)], gui::toolkit::TEXT_SCALE * scale, theme.role(Role::ButtonText));
        self.app.window.damage(bounds);
        // Each page and size once (the boot test's pixel checks).
        if let (Some(k), true) = (shown, self.options.grid) {
            if self.grid_last != Some(k) {
                self.grid_last = Some(k);
                self.log_grid(k);
            }
        }
    }

    fn log_grid(&mut self, key: PageKey) {
        let Some(d) = self.cache.get(key) else { return };
        let rows = view::colour_map(d.pixels(), d.width, d.height, 16);
        for (i, row) in rows.iter().enumerate() {
            log!("grid {i:02}: {row}");
        }
    }

    fn status_text(&self, shown: Option<PageKey>) -> String {
        match &self.entry {
            Entry::Find(t) => return format!("Find: {t}_   (Enter finds, Escape cancels)"),
            Entry::Page(t) => return format!("Go to page (1-{}): {t}_", self.pages()),
            Entry::None => {}
        }
        if let Some(search) = &self.search {
            return format!("Searching page {} of {}...   (Escape stops)", search.page + 1, self.pages());
        }
        let Some(open) = &self.open else { return String::from("Opening...  (o opens a file)") };
        if let Some(why) = &open.trouble {
            if shown.is_none() || open.pages == 0 {
                return format!("{}: {why}", open.name);
            }
        }
        let percent = shown.and_then(|k| open.sizes.get(&k.page).map(|s| view::percent_of(k.width, s.0, self.scale()))).unwrap_or(100);
        let mut s = format!("Page {} of {}   {}%", self.place.page + 1, open.pages, percent);
        if !self.found.is_empty() {
            let _ = write!(s, "   match {} of {}", self.found_index + 1, self.found.len());
        }
        if let Some(why) = &open.trouble {
            let _ = write!(s, "   ({why})");
        }
        s
    }

    /// The page shown changed: said, logged.
    fn page_changed(&mut self) {
        self.found.clear();
        self.read_ahead.clear();
        let Some(key) = self.key_of(self.place.page) else { return };
        let said = format!("page {} of {}", self.place.page + 1, self.pages());
        self.app.say(&said);
        let percent = self.open.as_ref().and_then(|o| o.sizes.get(&key.page)).map_or(100, |s| view::percent_of(key.width, s.0, self.scale()));
        log!("page {} of {} at {}x{} ({percent}%)", self.place.page + 1, self.pages(), key.width, key.height);
    }

    /// Finds the query from page `from` on (wrapping round); `back` the
    /// other way. Shows the first match.
    fn find(&mut self, from: u32, back: bool) {
        let pages = self.pages();
        if pages == 0 || self.query.trim().is_empty() {
            return;
        }
        self.found.clear();
        self.search = Some(Search { page: from % pages, left: pages, back, until: taaj::ticks() + SEARCH_TICKS, retried: false });
    }

    /// One page of the search going on (pdf-1's review: the whole search
    /// in one go held the window for as long as every page's text took -
    /// hours, for a hostile file). Between pages the window's events are
    /// read; Escape ends it, and so does SEARCH_TICKS.
    fn search_step(&mut self) {
        let Some(mut search) = self.search.take() else { return };
        if search.left == 0 || taaj::ticks() > search.until {
            log!("not found");
            self.app.say(if search.left == 0 { "not found" } else { "the search took too long" });
            return;
        }
        let pages = self.pages().max(1);
        let page = search.page;
        let query = self.query.clone();
        let found = self.text(page).map(|text| view::find(text, &query));
        let found = match found {
            Some(found) => found,
            // No renderer any more: the search ends.
            None if !self.can_render() => {
                log!("not found");
                self.app.say("not found");
                return;
            }
            // Its renderer died on it: the page asked once more (by the
            // next renderer) before it is passed over.
            None if !search.retried => {
                search.retried = true;
                self.search = Some(search);
                return;
            }
            None => Vec::new(),
        };
        search.retried = false;
        if found.is_empty() {
            search.left -= 1;
            search.page = if search.back { (page + pages - 1) % pages } else { (page + 1) % pages };
            self.search = Some(search);
            return;
        }
        if page != self.place.page {
            self.place.go(page);
            self.page_changed();
        }
        self.found_index = if search.back { found.len() - 1 } else { 0 };
        self.found = found;
        self.show_match();
        log!("found {} on page {}", self.found.len(), page + 1);
        let said = format!("found on page {}", page + 1);
        self.app.say(&said);
    }

    /// Scrolls so the current match is in view.
    fn show_match(&mut self) {
        let page = self.place.page;
        let Some(&(at, _)) = self.found.get(self.found_index) else { return };
        let Some(key) = self.key_of(page) else { return };
        let Some(t) = self.open.as_ref().and_then(|o| o.texts.get(&page)).and_then(|t| t.get(at)).copied() else { return };
        let (vw, vh) = self.view_size();
        let y = (t.y0 * key.height as f32) as u32;
        let x = (t.x0 * key.width as f32) as u32;
        if y < self.place.y || y.saturating_add(20) > self.place.y.saturating_add(vh) {
            self.place.y = y.saturating_sub(vh / 3);
        }
        if x < self.place.x || x.saturating_add(20) > self.place.x.saturating_add(vw) {
            self.place.x = x.saturating_sub(vw / 3);
        }
    }

    /// The next (or previous) match: on this page, or the search goes on.
    fn next_match(&mut self, back: bool) {
        if self.found.is_empty() {
            let pages = self.pages().max(1);
            let from = if back { (self.place.page + pages - 1) % pages } else { (self.place.page + 1) % pages };
            self.find(from, back);
            return;
        }
        if !back && self.found_index + 1 < self.found.len() {
            self.found_index += 1;
        } else if back && self.found_index > 0 {
            self.found_index -= 1;
        } else {
            let pages = self.pages().max(1);
            let from = if back { (self.place.page + pages - 1) % pages } else { (self.place.page + 1) % pages };
            self.find(from, back);
            return;
        }
        self.show_match();
    }

    fn page_text(&mut self) -> String {
        let page = self.place.page;
        self.text(page).map(|t| view::plain(t)).unwrap_or_default()
    }

    fn zoom_to(&mut self, zoom: Zoom) {
        if self.zoom != zoom {
            self.zoom = zoom;
            self.place.x = 0;
            let said = match zoom {
                Zoom::FitWidth => String::from("fit width"),
                Zoom::FitPage => String::from("fit page"),
                Zoom::Percent(p) => format!("{p} percent"),
            };
            log!("zoom: {said}");
            self.app.say(&said);
            self.page_changed();
        }
    }

    /// The percent the page is shown at now.
    fn percent(&mut self) -> u32 {
        let page = self.place.page;
        match (self.key_of(page), self.open.as_ref().and_then(|o| o.sizes.get(&page)).copied()) {
            (Some(k), Some(s)) => view::percent_of(k.width, s.0, self.scale()),
            _ => 100,
        }
    }

    /// A page read ahead while nothing else is asked.
    /// A page read ahead (or tried again after its renderer died, so the
    /// deaths go on to be given up on without a key pressed): whether one
    /// was - the window is then drawn again.
    fn ahead(&mut self) -> bool {
        let pages = self.pages();
        let shown = self.place.page;
        for page in view::ahead(shown, pages) {
            if self.open.as_ref().is_some_and(|o| o.failed.contains(&page)) {
                continue;
            }
            let Some(key) = self.key_of(page) else { continue };
            if self.cache.contains(key) || self.tried.contains(&key) {
                continue;
            }
            // Each neighbour read ahead once a page change (pdf-1's review,
            // round 3: pages of different sizes that do not fit together
            // pushed each other out, drawn again and again while idle).
            if page != shown && self.read_ahead.contains(&key) {
                continue;
            }
            // A page other than the one shown only if the three fit in
            // the cache together (pdf-1's review: at 400 % three pages of
            // 48 MiB do not fit in 96, and each page drawn ahead pushed
            // the other out - drawn again and again, for ever, while idle).
            let bytes = u64::from(key.width) * u64::from(key.height) * 4;
            if page != shown && 3 * bytes > CACHE_BYTES as u64 {
                continue;
            }
            if !self.can_render() {
                return false;
            }
            let deaths = self.open.as_ref().map_or(0, |o| o.deaths);
            if page != shown {
                self.read_ahead.insert(key);
            }
            if self.drawn(key) {
                return true;
            }
            // A renderer died: tried again (so three deaths come without a
            // key). Otherwise (no memory for its canvas, the renderer said
            // no): this page at this size is not read ahead again until
            // memory is let go; and past TRIED_MAX, nothing more is.
            if self.open.as_ref().is_some_and(|o| o.deaths != deaths) {
                return true;
            }
            if self.tried.len() >= TRIED_MAX {
                return false;
            }
            self.tried.insert(key);
            return true;
        }
        false
    }

    fn run(&mut self) -> i64 {
        let pressure = taaj::memory_pressure().ok();
        let mut quiet_until = 0u64;
        loop {
            let now = taaj::ticks();
            let extra: Vec<Handle> = pressure.filter(|_| now >= quiet_until).into_iter().collect();
            // Nothing waiting: read a page ahead, then wait.
            let event = match self.app.next_or(&extra, Some(now)) {
                Next::Timeout => {
                    // A search going on: its next page.
                    if self.search.is_some() {
                        self.search_step();
                        self.draw();
                        continue;
                    }
                    if self.ahead() {
                        self.draw();
                        continue;
                    }
                    match self.app.next_or(&extra, None) {
                        Next::Event(e) => e,
                        Next::Ready(_) => {
                            self.dropped_cache();
                            quiet_until = taaj::ticks() + PRESSURE_QUIET;
                            continue;
                        }
                        Next::Timeout => continue,
                        Next::Failed(_) => self.app.next(),
                    }
                }
                Next::Event(e) => e,
                Next::Ready(_) => {
                    self.dropped_cache();
                    quiet_until = taaj::ticks() + PRESSURE_QUIET;
                    continue;
                }
                Next::Failed(_) => self.app.next(),
            };
            match self.event(event) {
                Some(code) => return code,
                None => self.draw(),
            }
        }
    }

    fn dropped_cache(&mut self) {
        log!("memory is low: {} pages let go", self.cache.len());
        self.cache.clear();
        self.tried.clear();
        self.read_ahead.clear();
        if let Some(open) = self.open.as_mut() {
            open.texts.clear();
        }
    }

    /// One event; Some(code) to end.
    fn event(&mut self, event: AppEvent) -> Option<i64> {
        // Typing into the status line.
        if self.entry != Entry::None {
            match event {
                AppEvent::Escape => self.entry = Entry::None,
                AppEvent::Key(Key::Enter) => {
                    let entry = core::mem::replace(&mut self.entry, Entry::None);
                    match entry {
                        Entry::Find(t) => {
                            self.query = t;
                            self.found.clear();
                            let from = self.place.page;
                            self.find(from, false);
                        }
                        Entry::Page(t) => match view::page_typed(&t, self.pages()) {
                            Some(page) => {
                                if self.place.go(page) == Moved::Page {
                                    self.page_changed();
                                }
                            }
                            None => self.app.say("no such page"),
                        },
                        Entry::None => {}
                    }
                }
                AppEvent::Key(Key::Backspace) => {
                    if let Entry::Find(t) | Entry::Page(t) = &mut self.entry {
                        t.pop();
                    }
                }
                AppEvent::Key(Key::Char(c)) if !c.is_control() => {
                    if let Entry::Find(t) | Entry::Page(t) = &mut self.entry {
                        if t.chars().count() < 80 {
                            t.push(c);
                        }
                    }
                }
                AppEvent::Paste(bytes) => {
                    if let (Entry::Find(t), Ok(s)) = (&mut self.entry, core::str::from_utf8(&bytes)) {
                        t.extend(s.chars().filter(|&c| !protocol::is_unsafe(c) && c != '\n').take(80usize.saturating_sub(t.chars().count())));
                    }
                }
                AppEvent::Close => return Some(0),
                AppEvent::Gone => return Some(2),
                _ => {}
            }
            return None;
        }
        if self.search.is_some() && matches!(event, AppEvent::Escape) {
            self.search = None;
            log!("search stopped");
            self.app.say("search stopped");
            return None;
        }
        let (vw, vh) = self.view_size();
        let scale = self.scale();
        let page = self.place.page;
        let canvas = self.key_of(page).map_or((vw, vh), |k| (k.width, k.height));
        let mut moved = Moved::No;
        match event {
            AppEvent::Close | AppEvent::Escape | AppEvent::Key(Key::Char('q')) => return Some(0),
            AppEvent::Gone => return Some(2),
            AppEvent::Key(Key::PageDown | Key::Char(' ')) => moved = self.place.down(vh.saturating_sub(STEP * scale).max(1), canvas, (vw, vh)),
            AppEvent::Key(Key::PageUp | Key::Backspace) => moved = self.place.up(vh.saturating_sub(STEP * scale).max(1)),
            AppEvent::Key(Key::Down) => moved = self.place.down(STEP * scale, canvas, (vw, vh)),
            AppEvent::Key(Key::Up) => moved = self.place.up(STEP * scale),
            AppEvent::Key(Key::Right) => moved = self.place.across((STEP * scale) as i32, canvas, (vw, vh)),
            AppEvent::Key(Key::Left) => moved = self.place.across(-((STEP * scale) as i32), canvas, (vw, vh)),
            AppEvent::Wheel { clicks, .. } => {
                let by = STEP * scale * u32::from(clicks.unsigned_abs());
                moved = if clicks < 0 { self.place.down(by, canvas, (vw, vh)) } else { self.place.up(by) };
            }
            AppEvent::Key(Key::Home) => moved = self.place.go(0),
            AppEvent::Key(Key::End) => {
                let last = self.pages().saturating_sub(1);
                moved = self.place.go(last);
            }
            AppEvent::Key(Key::Char('+' | '=')) => {
                let p = view::step(self.percent(), true);
                self.zoom_to(Zoom::Percent(p));
            }
            AppEvent::Key(Key::Char('-')) => {
                let p = view::step(self.percent(), false);
                self.zoom_to(Zoom::Percent(p));
            }
            AppEvent::Key(Key::Char('0')) => self.zoom_to(Zoom::Percent(100)),
            AppEvent::Key(Key::Char('w')) => self.zoom_to(Zoom::FitWidth),
            AppEvent::Key(Key::Char('f')) => self.zoom_to(Zoom::FitPage),
            AppEvent::Key(Key::Control(b'f')) if self.pages() > 0 => {
                self.entry = Entry::Find(String::new());
                self.app.say("find");
            }
            AppEvent::Key(Key::Control(b'g')) if self.pages() > 0 => {
                self.entry = Entry::Page(String::new());
                self.app.say("go to page");
            }
            AppEvent::Key(Key::Enter | Key::Char('n')) => self.next_match(false),
            AppEvent::Key(Key::Char('N')) => self.next_match(true),
            AppEvent::Key(Key::Char('r')) => {
                let text = self.page_text();
                let said: String = if text.trim().is_empty() { String::from("no text on this page") } else { text.chars().take(4000).collect() };
                self.app.say(&said);
            }
            AppEvent::Copy => {
                let text = self.page_text();
                if !text.is_empty() {
                    let bytes = text.as_bytes();
                    let n = bytes.len().min(gui::protocol::CLIPBOARD_MAX as usize);
                    // On a character's boundary.
                    let n = (0..=n).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0);
                    let _ = self.app.window.copy(&bytes[..n]);
                    log!("copied {} characters of page {}", text[..n].chars().count(), page + 1);
                }
            }
            AppEvent::Key(Key::Char('o')) if !self.asked => {
                if self.app.choose_open_of("Open a PDF", "pdf") {
                    self.asked = true;
                    log!("asked for a PDF");
                }
            }
            AppEvent::Chosen { status, name, file } if self.asked => {
                self.asked = false;
                match (status, file) {
                    (Status::Picked, Some(file)) => {
                        let doc = read_sealed_file(&file);
                        self.open_doc(name, doc);
                    }
                    _ => {
                        log!("the chooser: no file");
                        if self.open.is_none() {
                            return Some(0);
                        }
                    }
                }
            }
            AppEvent::Dropped { name, file, .. } => {
                let doc = read_sealed_file(&file);
                self.open_doc(name, doc);
            }
            _ => {}
        }
        if moved == Moved::Page {
            self.page_changed();
        }
        None
    }
}
