//! video - films in a window (K236's video player, video-1): `video FILE`
//! plays an AVI of Motion JPEG frames, with its PCM sound if it has some.
//!
//! The film is never read whole: the AVI reader (`image::avi`) takes the
//! headers, then one chunk at a time - a frame's JPEG or a piece of sound
//! - from the file service, into one buffer used again and again. So a
//! film of any length plays in the memory of its biggest frame (at most
//! 4K's, `image::avi::PIXELS_MAX`), and everything the file says is
//! checked before it is believed (`image::avi`'s rules).
//!
//! **The time is the clock's.** Frame n is due n frame-times after the
//! film started (pauses taken out). A frame that comes early waits for
//! its time, looking at the window's events meanwhile; one already a
//! frame-time late is passed over, not decoded - a slow machine shows
//! fewer frames, never a film that drifts behind its sound. The sound
//! goes to the card as it comes in the file, which takes it at the
//! card's own pace.
//!
//! Keys: space pauses and plays, Escape stops (back to the start), Left
//! and Right go back or on ten seconds (by the file's index; a film
//! without one says so). The window is the film's size, made smaller to
//! fit (`MOST`), its proportions kept.
//!
//! **`video` alone** (chooser-media-1, K279) has no files of its own: a
//! small window opens to ask the file chooser for the film, and `video`
//! is given that one file, open only to read. Its handle reads at any
//! offset (`File::read_at` sends the offset with each read; nothing on
//! the handle keeps a place), so the reader's jumps - the index at the
//! end, then each chunk, and Left and Right - work as on a file it opened
//! itself. The film then plays in a window of its own size, as with
//! FILE; the asking window closes. Cancelled, `video` ends (`the
//! chooser: cancelled`).
//!
//! For the tests, to the kernel's log: `[video] FILE: 160x120, 10.0
//! frames a second, sound 22050 Hz 1 channel(s)`, `... playing`, and at
//! the end `... played to the end: N frames shown, M passed over`.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gui::text::Key;
use image::avi::{self, Avi, Chunks, Source, What};
use image::{Limits, Picture};
use taaj::app::{draw_picture, App, AppEvent, Next};
use taaj::audio::{Audio, SAMPLES_MAX};
use taaj::files::{open, File};
use taaj::{eprintln, Buffer};

taaj::program!(main);

/// The biggest window it opens, and the smallest.
const MOST: (u32, u32) = (800, 560);
const LEAST: (u32, u32) = (160, 90);
/// How far Left and Right go.
const STEP_NS: u64 = 10_000_000_000;
const TICK_NS: u64 = 1_000_000_000 / abi::TICKS_PER_SECOND;

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<200>::new();
        let _ = write!(line, "[video] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// The file service's file, as the AVI reader reads it.
struct FileSource {
    file: File,
    length: u64,
}

impl Source for FileSource {
    fn length(&self) -> u64 {
        self.length
    }

    fn read_at(&mut self, offset: u64, out: &mut [u8]) -> Result<usize, ()> {
        self.file.read_at(offset, out).map_err(|_| ())
    }
}

struct Player {
    app: App,
    name: String,
    source: FileSource,
    avi: Avi,
    chunks: Chunks,
    /// The chunk being read: one buffer for the whole film.
    bytes: Vec<u8>,
    /// The sound card, if the film has sound and there is a card.
    card: Option<Audio>,
    started: bool,
    playing: bool,
    /// The next frame's number, and when frame 0 was (or would have been)
    /// shown - the clock's time, pauses taken out.
    frame: u64,
    origin: u64,
    /// Where it was when paused (ns into the film).
    paused_at: u64,
    shown: u64,
    passed: u64,
    /// The last frame shown, as fitted to the window: drawn again when the
    /// display asks (`AppEvent::Theme`: a display started again after a
    /// crash, desktop-19's `Redraw`, or a change of colours). Without it a
    /// paused film's window stayed blank. At most the window's size.
    last: Option<Picture>,
}

impl Player {
    fn due(&self, frame: u64) -> u64 {
        self.origin + frame * self.avi.video.frame_ns
    }

    fn play_or_pause(&mut self) {
        let now = taaj::monotonic_ns();
        if self.playing {
            self.playing = false;
            self.paused_at = now.saturating_sub(self.origin);
            self.stop_card();
            log!("{}: paused at {} ms", self.name, self.paused_at / 1_000_000);
            self.app.say("paused");
        } else {
            self.playing = true;
            self.origin = now - self.paused_at.min(now);
            log!("{}: playing from {} ms", self.name, self.paused_at / 1_000_000);
            self.app.say("playing");
        }
    }

    /// Back to the start, stopped.
    fn stop(&mut self, why: &str) {
        self.playing = false;
        self.stop_card();
        self.chunks = Chunks::new(&self.avi);
        (self.frame, self.paused_at) = (0, 0);
        log!("{}: {why}", self.name);
    }

    fn stop_card(&mut self) {
        if core::mem::take(&mut self.started) {
            if let Some(card) = &self.card {
                let _ = card.stop();
            }
        }
    }

    /// To `frame` by the index: the chunks from there, the clock as if it
    /// had been playing all along.
    fn go_to(&mut self, frame: u64) {
        match avi::frame_at(&self.avi, &mut self.source, frame) {
            Ok(Some(at)) => {
                self.chunks = Chunks::from(&self.avi, at);
                self.frame = frame;
                let into = frame * self.avi.video.frame_ns;
                self.paused_at = into;
                self.origin = taaj::monotonic_ns().saturating_sub(into);
                self.stop_card();
                log!("{}: to {} ms", self.name, into / 1_000_000);
            }
            Ok(None) if self.avi.index.is_none() => {
                log!("{}: no index: it cannot go to a time", self.name);
                self.app.say("this film has no index");
            }
            Ok(None) => {} // past the end: stays
            Err(why) => log!("{}: its index: {}", self.name, why.describe()),
        }
    }

    /// The next chunk played: a frame shown (or passed over, late), or
    /// sound to the card. False at the end, or on an error.
    fn step(&mut self) -> bool {
        let chunk = match self.chunks.next(&self.avi, &mut self.source) {
            Ok(Some(chunk)) => chunk,
            Ok(None) => return false,
            Err(why) => {
                log!("{}: stopped: {}", self.name, why.describe());
                return false;
            }
        };
        match chunk.what {
            What::Sound => {
                if self.card.is_some() && avi::read_chunk(&mut self.source, &chunk, &mut self.bytes).is_ok() {
                    self.sound();
                }
            }
            What::Frame => {
                let due = self.due(self.frame);
                self.frame += 1;
                let now = taaj::monotonic_ns();
                if now > due + self.avi.video.frame_ns {
                    // Late by a frame: passed over, not decoded.
                    self.passed += 1;
                    return true;
                }
                if avi::read_chunk(&mut self.source, &chunk, &mut self.bytes).is_err() {
                    self.passed += 1;
                    return true;
                }
                let limits = Limits { side: avi::SIDE_MAX, pixels: avi::PIXELS_MAX };
                match image::jpeg::decode(&self.bytes, limits) {
                    Ok(picture) => {
                        // Early: wait for its time, the window answered
                        // meanwhile.
                        if !self.wait_until(due) {
                            return true;
                        }
                        self.show(&picture);
                        self.shown += 1;
                    }
                    Err(_) => self.passed += 1, // a broken frame: the next one
                }
            }
        }
        true
    }

    /// Sound in `bytes` to the card: 8-bit samples made 16-bit, the card
    /// started first. Whole sample frames only.
    fn sound(&mut self) {
        let Some(sound) = self.avi.sound else { return };
        let Some(card) = &self.card else { return };
        if !self.started {
            if card.start(sound.rate, sound.channels as u8).is_err() {
                log!("{}: the card would not start: the film plays without sound", self.name);
                self.card = None;
                return;
            }
            self.started = true;
        }
        let frame = sound.frame_bytes() as usize;
        let whole = self.bytes.len() - self.bytes.len() % frame;
        let samples: Vec<u8> = if sound.bits == 8 {
            // Unsigned 8-bit to signed 16-bit.
            self.bytes[..whole].iter().flat_map(|&b| (((i16::from(b) - 128) << 8) as u16).to_le_bytes()).collect()
        } else {
            self.bytes[..whole].to_vec()
        };
        for piece in samples.chunks(SAMPLES_MAX - SAMPLES_MAX % 4) {
            if card.samples(piece).is_err() {
                log!("{}: the card refused the sound: the film plays without it", self.name);
                self.card = None;
                self.started = false;
                return;
            }
        }
    }

    /// Waits for `due` (clock ns), answering the window. False if the
    /// waiting was cut short by a key that changed what plays.
    fn wait_until(&mut self, due: u64) -> bool {
        loop {
            let now = taaj::monotonic_ns();
            if now >= due {
                return true;
            }
            let at = taaj::ticks() + (due - now).div_ceil(TICK_NS);
            match self.app.next_until(at) {
                None => return true,
                Some(event) => {
                    let frame = self.frame;
                    if !self.event(event) || !self.playing || self.frame != frame {
                        return false;
                    }
                }
            }
        }
    }

    /// A picture fitted to the window, in its middle, over black.
    fn show(&mut self, picture: &Picture) {
        let bounds = self.app.bounds();
        self.last = Some(picture.fitted(bounds.width, bounds.height));
        self.draw();
    }

    /// The last frame shown (black before the first), drawn again.
    fn draw(&mut self) {
        let bounds = self.app.bounds();
        let format = self.app.format;
        let black = format.pixel(0, 0, 0);
        let mut surface = self.app.window.surface();
        surface.fill(bounds, black);
        if let Some(fitted) = &self.last {
            let (x, y) = ((bounds.width - fitted.width.min(bounds.width)) / 2, (bounds.height - fitted.height.min(bounds.height)) / 2);
            draw_picture(&mut surface, &format, x as i32, y as i32, fitted, black);
        }
        self.app.window.damage(bounds);
    }

    /// One event: false when the window is to close.
    fn event(&mut self, event: AppEvent) -> bool {
        match event {
            AppEvent::Key(Key::Char(' ')) => self.play_or_pause(),
            AppEvent::Escape => {
                self.stop("stopped");
                self.app.say("stopped");
            }
            AppEvent::Key(Key::Right) => self.go_to(self.position() / self.avi.video.frame_ns + STEP_NS / self.avi.video.frame_ns),
            AppEvent::Key(Key::Left) => self.go_to((self.position().saturating_sub(STEP_NS)) / self.avi.video.frame_ns),
            AppEvent::Close => {
                self.stop_card();
                log!("closed by its close box");
                return false;
            }
            AppEvent::Gone => return false,
            AppEvent::Theme => {
                self.draw();
                log!("{}: drawn again", self.name);
            }
            _ => {}
        }
        true
    }

    /// Where it is, ns into the film.
    fn position(&self) -> u64 {
        if self.playing {
            taaj::monotonic_ns().saturating_sub(self.origin)
        } else {
            self.paused_at
        }
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let (name, file, length) = match &arguments[..] {
        // No file: no files either - the film comes from the chooser
        // (K279), asked for from a window of its own, dropped once it
        // answered (an open needs nothing more of it).
        [] => {
            let mut asking = match App::open(b"video", LEAST.0, LEAST.1) {
                Ok(app) => app,
                Err(error) => {
                    eprintln!("video: no window: {}", error.describe());
                    return 1;
                }
            };
            log!("asked for a film");
            let (name, file) = match taaj::chosen::open_one(&mut asking, "Play a film") {
                Ok(chosen) => chosen,
                Err(status) => {
                    log!("the chooser: {}", taaj::chosen::said(status));
                    return if status == gui::chooser::Status::Cancelled { 0 } else { 1 };
                }
            };
            drop(asking);
            match file.size() {
                Ok(length) => (name, file, length),
                Err(why) => {
                    eprintln!("video: {name}: {}", why.describe());
                    return 1;
                }
            }
        }
        [name] => {
            let Some(files) = taaj::file_service() else {
                eprintln!("video: started without the file service");
                return 1;
            };
            match files.open(name, open::READ).and_then(|file| Ok((file, files.size(name)?))) {
                Ok((file, length)) => (name.clone(), file, length),
                Err(why) => {
                    eprintln!("video: {name}: {}", why.describe());
                    return 1;
                }
            }
        }
        _ => {
            eprintln!("usage: video [FILE]");
            return 2;
        }
    };
    let name = &name;
    let mut source = FileSource { file, length };
    let avi = match avi::open(&mut source) {
        Ok(avi) => avi,
        Err(why) => {
            // An H.264 or VP9 film (k236-video-1): vplay's, not ours.
            let mut head = [0u8; 8];
            let read = source.read_at(0, &mut head).unwrap_or(0);
            match avi::film_kind(&head[..read]) {
                Some(kind) => eprintln!("video: {name}: not an AVI but {kind} (H.264 and VP9 films): `vplay {name}` plays it"),
                None => eprintln!("video: {name}: {}", why.describe()),
            }
            return 1;
        }
    };
    let video = avi.video;
    let card = match avi.sound {
        Some(_) => match Audio::find() {
            Ok(card) => Some(card),
            Err(why) => {
                log!("{name}: no sound card ({}): the film plays without sound", why.describe());
                None
            }
        },
        None => None,
    };
    // The window: the film's size, made to fit, its proportions kept.
    let fit = Picture { width: video.width, height: video.height, pixels: Vec::new() };
    let (width, height) = fitted_size(&fit, MOST);
    let app = match App::open(b"video", width.max(LEAST.0), height.max(LEAST.1)) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("video: no window: {}", error.describe());
            return 1;
        }
    };
    let fps10 = 10_000_000_000 / video.frame_ns;
    match avi.sound {
        Some(s) => log!("{name}: {}x{}, {}.{} frames a second, sound {} Hz {} channel(s)", video.width, video.height, fps10 / 10, fps10 % 10, s.rate, s.channels),
        None => log!("{name}: {}x{}, {}.{} frames a second, no sound", video.width, video.height, fps10 / 10, fps10 % 10),
    }
    let mut player = Player {
        app,
        name: name.clone(),
        source,
        chunks: Chunks::new(&avi),
        avi,
        bytes: Vec::new(),
        card,
        started: false,
        playing: false,
        frame: 0,
        origin: 0,
        paused_at: 0,
        shown: 0,
        passed: 0,
        last: None,
    };
    player.play_or_pause();
    loop {
        let event = if player.playing {
            if !player.step() {
                if let Some(card) = &player.card {
                    if player.started {
                        let _ = card.drain();
                        player.started = false;
                    }
                }
                let (shown, passed) = (player.shown, player.passed);
                player.stop(&alloc::format!("played to the end: {shown} frames shown, {passed} passed over"));
                player.app.say("played to the end");
                continue;
            }
            // An event waiting is taken; none, the next chunk.
            // `next_or` with the deadline now only looks (app-wait-2):
            // a window message that makes no event (the screen reader
            // turned on, a resize) is taken there, where `next` after
            // `event_by` waited for the next key or click with the film
            // stopped; keys already read come at once.
            match player.app.next_or(&[], Some(taaj::ticks())) {
                Next::Event(event) => event,
                Next::Ready(_) | Next::Timeout | Next::Failed(_) => continue,
            }
        } else {
            player.app.next()
        };
        if !player.event(event) {
            return 0;
        }
    }
}

/// The size `picture` is drawn at in a window of at most `most`.
fn fitted_size(picture: &Picture, most: (u32, u32)) -> (u32, u32) {
    let (w, h) = (u64::from(picture.width), u64::from(picture.height));
    if w <= u64::from(most.0) && h <= u64::from(most.1) {
        return (picture.width, picture.height);
    }
    if w * u64::from(most.1) >= h * u64::from(most.0) {
        (most.0, (u64::from(most.0) * h / w).max(1) as u32)
    } else {
        ((u64::from(most.1) * w / h).max(1) as u32, most.1)
    }
}
