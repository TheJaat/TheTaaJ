//! player - a media player in a window (K236's first application, on
//! the toolkit, K118): `player FILE` plays a WAV file (16-bit PCM, one or
//! two channels, `taaj::wav`) on the sound card.
//!
//! **`player` alone** (chooser-media-1, K279) has no files of its own: its
//! window opens and asks the file chooser for the sound, and it is given
//! that one file, open only to read. Cancelled, it ends (`the chooser:
//! cancelled` in the log).
//!
//! The window shows the file's name, where the playing is and how long
//! the file is; its buttons play or pause, and stop (back to the start).
//! Keys: space plays or pauses, Escape stops, Tab and Enter as in every
//! toolkit window. It starts playing when it opens, as players do.
//!
//! The file is read whole before it plays (at most `FILE_MAX`): the
//! samples go to the card a message at a time, and between two the
//! window's events are looked at without waiting - the card's own pace
//! (it takes a message when it has room) keeps the window answering
//! within a message's time, under a tenth of a second at 44.1 kHz.
//! Pausing stops the card and keeps the place; playing again starts the
//! card there.
//!
//! What it does goes to the kernel's log, for the tests:
//! `[player] tone.wav: 250 ms at 22050 Hz, 1 channel(s)`, `... playing`,
//! `... paused at N ms`, `... stopped`, `... played to the end`.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gui::text::Key;
use gui::toolkit::Button;
use gui::widgets::{column, inset, row, Form, FormEvent, Size, Widget};
use taaj::app::{App, AppEvent, Next};
use taaj::audio::{Audio, SAMPLES_MAX};
use taaj::wav::{header, Format};
use taaj::{eprintln, Buffer};

taaj::program!(main);

const WIDTH: u32 = 360;
const HEIGHT: u32 = 150;
/// The biggest file read: 32 MiB, three minutes of CD-quality stereo.
const FILE_MAX: usize = 32 << 20;

/// The widgets, by their place in the form: the file's name (0), where
/// the playing is, and the two buttons.
const WHERE: usize = 1;
const PLAY: usize = 2;
const STOP: usize = 3;

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<160>::new();
        let _ = write!(line, "[player] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

struct Player {
    app: App,
    form: Form,
    card: Audio,
    name: String,
    format: Format,
    /// The samples, and how many bytes of them have gone to the card.
    samples: Vec<u8>,
    at: usize,
    playing: bool,
    /// The card was started (and not stopped since).
    started: bool,
}

impl Player {
    /// Milliseconds into the file, at byte `at` of its samples.
    fn ms(&self, at: usize) -> u64 {
        Format { length: at as u64, ..self.format }.milliseconds()
    }

    fn show(&mut self) {
        let total = self.format.milliseconds();
        let now = self.ms(self.at);
        let state = if self.playing { "playing" } else if self.at == 0 { "stopped" } else { "paused" };
        if let Some(Widget::Label { text, .. }) = self.form.widgets.get_mut(WHERE) {
            *text = alloc::format!("{}.{} s of {}.{} s, {state}", now / 1000, now % 1000 / 100, total / 1000, total % 1000 / 100);
        }
        if let Some(Widget::Button(button)) = self.form.widgets.get_mut(PLAY) {
            button.label = if self.playing { b"Pause" } else { b"Play" };
        }
        self.app.draw(&self.form);
    }

    fn play_or_pause(&mut self) {
        if self.playing {
            self.playing = false;
            self.stop_card();
            log!("{}: paused at {} ms", self.name, self.ms(self.at));
            self.app.say("paused");
        } else {
            if self.at >= self.samples.len() {
                self.at = 0; // played to the end: again from the start
            }
            self.playing = true;
            log!("{}: playing from {} ms", self.name, self.ms(self.at));
            self.app.say("playing");
        }
        self.show();
    }

    fn stop(&mut self) {
        self.playing = false;
        self.stop_card();
        self.at = 0;
        log!("{}: stopped", self.name);
        self.app.say("stopped");
        self.show();
    }

    fn stop_card(&mut self) {
        if core::mem::take(&mut self.started) {
            let _ = self.card.stop();
        }
    }

    /// The next message of samples to the card: false when there are no
    /// more, or the card failed.
    fn feed(&mut self) -> bool {
        if !self.started {
            if let Err(why) = self.card.start(self.format.rate, self.format.channels) {
                log!("{}: the card would not start: {}", self.name, why.describe());
                return false;
            }
            self.started = true;
        }
        let frame = 2 * usize::from(self.format.channels);
        let left = self.samples.len() - self.at;
        // Whole frames, a message at most.
        let n = left.min(SAMPLES_MAX - SAMPLES_MAX % frame);
        if n == 0 {
            return false;
        }
        if let Err(why) = self.card.samples(&self.samples[self.at..self.at + n]) {
            log!("{}: the card refused the samples: {}", self.name, why.describe());
            return false;
        }
        self.at += n;
        true
    }

    /// The samples have all gone: the card drained, the window back to
    /// the start.
    fn ended(&mut self) {
        let _ = self.card.drain();
        self.started = false;
        self.playing = false;
        log!("{}: played to the end, {} ms", self.name, self.format.milliseconds());
        self.app.say("played to the end");
        self.at = 0;
        self.show();
    }
}

/// The file the chooser gave, whole, and its format; or why not.
fn load_chosen(file: &taaj::files::File) -> Result<(Format, Vec<u8>), String> {
    let bytes = taaj::chosen::read_whole(file, FILE_MAX as u64).map_err(|why| match why {
        taaj::files::FileError::Refused(taaj::files::Status::TooBig) => alloc::format!("bigger than {} MiB", FILE_MAX >> 20),
        why => String::from(why.describe()),
    })?;
    samples_of(&bytes)
}

/// The file, whole, and its format; or why not.
fn load(name: &str) -> Result<(Format, Vec<u8>), String> {
    let files = taaj::file_service().ok_or_else(|| String::from("started without the file service"))?;
    let mut bytes = Vec::new();
    let mut too_big = false;
    files
        .read(name, |piece| {
            if bytes.len() + piece.len() > FILE_MAX {
                too_big = true;
            } else {
                bytes.extend_from_slice(piece);
            }
        })
        .map_err(|why| String::from(why.describe()))?;
    if too_big {
        return Err(alloc::format!("bigger than {} MiB", FILE_MAX >> 20));
    }
    samples_of(&bytes)
}

/// A WAV file's samples, in whole frames, and its format.
fn samples_of(bytes: &[u8]) -> Result<(Format, Vec<u8>), String> {
    let (format, start) = header(&bytes).map_err(String::from)?.ok_or_else(|| String::from("no samples in it (no \"data\" chunk)"))?;
    // No more than the data chunk says (a file may go on after it), in
    // whole frames.
    let frame = 2 * usize::from(format.channels);
    let end = (start as u64 + format.length).min(bytes.len() as u64) as usize;
    let end = end - (end - start) % frame;
    let samples = bytes[start..end].to_vec();
    Ok((Format { length: samples.len() as u64, ..format }, samples))
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let open_window = || match App::open(b"player", WIDTH, HEIGHT) {
        Ok(app) => Some(app),
        Err(error) => {
            eprintln!("player: no window: {}", error.describe());
            None
        }
    };
    let find_card = || match Audio::find() {
        Ok(card) => Some(card),
        Err(why) => {
            eprintln!("player: {}", why.describe());
            None
        }
    };
    let (name, format, samples, card, app) = match &arguments[..] {
        // No file: no files either - the sound comes from the chooser
        // (K279), into the window opened to ask.
        [] => {
            let Some(mut app) = open_window() else { return 1 };
            log!("asked for a sound");
            let (name, file) = match taaj::chosen::open_one(&mut app, "Play a sound") {
                Ok(chosen) => chosen,
                Err(status) => {
                    log!("the chooser: {}", taaj::chosen::said(status));
                    return if status == gui::chooser::Status::Cancelled { 0 } else { 1 };
                }
            };
            match load_chosen(&file) {
                Ok((format, samples)) => {
                    let Some(card) = find_card() else { return 1 };
                    (name, format, samples, card, app)
                }
                Err(why) => {
                    log!("{name}: {why}");
                    eprintln!("player: {name}: {why}");
                    return 1;
                }
            }
        }
        [name] => {
            let (format, samples) = match load(name) {
                Ok(loaded) => loaded,
                Err(why) => {
                    eprintln!("player: {name}: {why}");
                    return 1;
                }
            };
            // As before chooser-media-1: the card, then the window.
            let Some(card) = find_card() else { return 1 };
            let Some(app) = open_window() else { return 1 };
            (name.clone(), format, samples, card, app)
        }
        _ => {
            eprintln!("usage: player [FILE]");
            return 2;
        }
    };
    let parts = column(inset(app.bounds(), 12), &[Size::Fixed(24), Size::Fixed(24), Size::Fill(1)], 8);
    let buttons = row(parts[2], &[Size::Fill(1), Size::Fill(1)], 8);
    let form = Form::new(Vec::from([
        Widget::Label { rect: parts[0], text: name.clone() },
        Widget::Label { rect: parts[1], text: String::new() },
        Widget::Button(Button::new(buttons[0], b"Play")),
        Widget::Button(Button::new(buttons[1], b"Stop")),
    ]));
    let mut player = Player { app, form, card, name: name.clone(), format, samples, at: 0, playing: false, started: false };
    log!("{name}: {} ms at {} Hz, {} channel(s)", format.milliseconds(), format.rate, format.channels);
    player.play_or_pause();
    let mut shown_second = 0;
    loop {
        let event = if player.playing {
            if !player.feed() {
                player.ended();
                continue;
            }
            // The place shown once a second, not at every message.
            let second = player.ms(player.at) / 1000;
            if second != shown_second {
                shown_second = second;
                player.show();
            }
            // An event waiting is taken; none, the next message goes.
            // `next_or` with the deadline now only looks (app-wait-2):
            // a window message that makes no event (the screen reader
            // turned on, a resize) is taken there, where `next` after
            // `event_by` waited for the next key or click with the sound
            // stopped; keys already read (several from one message) come
            // at once, not at the next message.
            match player.app.next_or(&[], Some(taaj::ticks())) {
                Next::Event(event) => event,
                Next::Ready(_) | Next::Timeout | Next::Failed(_) => continue,
            }
        } else {
            player.app.next()
        };
        match event {
            AppEvent::Key(Key::Char(' ')) => player.play_or_pause(),
            AppEvent::Escape => player.stop(),
            AppEvent::Key(key) => {
                let shift = player.app.shift;
                match player.form.key(key, shift) {
                    FormEvent::Clicked(PLAY) => player.play_or_pause(),
                    FormEvent::Clicked(STOP) => player.stop(),
                    _ => {
                        player.show();
                        player.app.read(&player.form);
                    }
                }
            }
            AppEvent::Pointer { x, y, buttons } => match player.form.pointer(x, y, buttons) {
                FormEvent::Clicked(PLAY) => player.play_or_pause(),
                FormEvent::Clicked(STOP) => player.stop(),
                FormEvent::Nothing => {}
                _ => player.show(),
            },
            AppEvent::Close => {
                player.stop_card();
                log!("closed by its close box");
                return 0;
            }
            AppEvent::Gone => return 2,
            AppEvent::Theme => player.show(),
            AppEvent::Wheel { .. } | AppEvent::Focus(_) | AppEvent::Copy | AppEvent::Paste(_) | AppEvent::Chosen { .. } | AppEvent::Dropped { .. } => {}
        }
    }
}
