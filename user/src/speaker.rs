//! A voice for a program (K127, the screen reader's): text said through
//! the sound card by the `speech` crate's synthesizer, on a thread of
//! the program's own.
//!
//!     let speaker = Speaker::start(services)?;
//!     speaker.say("Window: terminal");   // returns at once
//!     speaker.hush();                    // whatever is being said, cut off
//!
//! `say` never waits: the text goes to the thread on a channel, and
//! the thread does the slow parts - the synthesis, and the sound card,
//! which takes samples only as fast as they are played. A program whose
//! own loop must not stop (the display) can talk without stopping.
//!
//! Only the newest text is said. A screen reader's text goes stale as
//! the user moves on: the focus on a window that has lost it again, a
//! line scrolled away. So a new text cuts off the one being said, and
//! of several waiting only the last is said - with one exception:
//! `say_after`'s text (a window's own) never cuts off `say`'s (the
//! display's words: where the user is), but waits for it to be said
//! (`speaker_queue`).
//!
//! Without a sound card, or with one that stopped answering, the text
//! is dropped: the speaker looks for the card again no more than every
//! RETRY_TICKS, so that a machine without one is not asked on every
//! word, and a card whose driver started late is still found.

use alloc::vec::Vec;

use crate::audio::{Audio, AudioError, SAMPLES_MAX};
use crate::services::Services;
use crate::speaker_queue::{cuts_off, Urgency, Waiting};
use crate::{println, Handle};

/// The rate the voice is made at: a telephone's band and more, which is
/// all a formant synthesizer's voice has - twice the work for nothing at
/// 44.1 kHz.
pub const RATE: u32 = 22_050;

/// The most text one `say` takes, in bytes: a message's worth, cut at a
/// character's edge.
pub const TEXT_MAX: usize = 480;

/// How long without a card before it is looked for again: ten seconds.
const RETRY_TICKS: u64 = 10 * abi::TICKS_PER_SECOND;

/// The program's side: where the text goes.
pub struct Speaker {
    to: Handle,
}

impl Speaker {
    /// The thread started, finding the card in `services` (by "audio",
    /// which the program's service file or manifest must give it) when
    /// it first has something to say. None if no thread or channel
    /// could be made.
    pub fn start(services: Services) -> Option<Speaker> {
        let (to, from) = crate::channel_create().ok()?;
        match crate::thread::spawn(move || speak(services, from)) {
            // It runs as long as the program: never joined.
            Ok(thread) => {
                core::mem::forget(thread);
                Some(Speaker { to })
            }
            Err(_) => {
                let _ = (crate::close(to), crate::close(from));
                None
            }
        }
    }

    /// Says `text`, cutting off whatever is being said. Returns at once;
    /// if the thread's queue is full the text is dropped - newer text is
    /// already waiting, and only the newest is said.
    pub fn say(&self, text: &str) {
        self.send(Urgency::Now, text);
    }

    /// Says `text` once what `say` gave is said, never cutting it off;
    /// it cuts off only other `say_after` text. Dropped if `say` gives
    /// newer text before it is said. For a window's own text, which must
    /// not drown the display's words saying where the user is (K127).
    pub fn say_after(&self, text: &str) {
        self.send(Urgency::After, text);
    }

    fn send(&self, urgency: Urgency, text: &str) {
        let mut end = text.len().min(TEXT_MAX);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        if end > 0 {
            let mut message = [0u8; 1 + TEXT_MAX];
            message[0] = urgency.byte();
            message[1..=end].copy_from_slice(&text.as_bytes()[..end]);
            let _ = crate::send(self.to, &message[..=end], &[]);
        }
    }

    /// Stops whatever is being said, and drops what waits (a message
    /// with no text: nothing to say).
    pub fn hush(&self) {
        let _ = crate::send(self.to, &[Urgency::Now.byte()], &[]);
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        // The thread sees the channel closed, and ends.
        let _ = crate::close(self.to);
    }
}

/// A message from the program's side, into what waits. One that is not
/// one (no kind byte) is dropped.
fn queue(message: &[u8], waiting: &mut Waiting<Vec<u8>>) {
    if let Some((urgency, text)) = Urgency::split(message) {
        waiting.push(urgency, text.to_vec());
    }
}

/// How the samples go to the card: as made (mono at RATE), or - a driver
/// taking only 44.1 kHz stereo - each sample four times, twice for the
/// rate and twice for the channels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Shape {
    Mono,
    Doubled,
}

/// The thread: the newest text, said, until the program closes its side.
fn speak(services: Services, from: Handle) {
    // Below the program's other threads: the synthesis is minutes of a
    // CPU per hour of speech, and the screen must not wait for it.
    let _ = crate::sched_set(abi::sched::THREAD, 0, abi::sched::PRIORITY, abi::sched::level(abi::sched::DEFAULT));
    // The voice's settings (voice-1): read once, then watched - changes
    // drained before each phrase, so a new rate is heard at the next.
    let mut voice = speech::Voice::default();
    let settings = ["settings", "settings.change"].iter().find_map(|name| services.lookup(name).ok());
    let changes = settings.and_then(|settings| {
        for line in voice_settings(settings) {
            take(&mut voice, &line);
        }
        watch_voice(settings)
    });
    let mut card: Option<(Audio, Shape)> = None;
    let mut next_look = 0u64;
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut waiting: Waiting<Vec<u8>> = Waiting::default();
    loop {
        // The next text, then any newer waiting: of each kind only the
        // last, the display's first (`speaker_queue`).
        if waiting.is_empty() {
            match crate::receive(from, &mut message, &mut []) {
                Ok((n, _)) => queue(&message[..n], &mut waiting),
                Err(_) => return, // the program's side closed
            }
        }
        while let Ok(Some(_)) = crate::poll(&[from]) {
            match crate::receive(from, &mut message, &mut []) {
                Ok((n, _)) => queue(&message[..n], &mut waiting),
                Err(_) => return,
            }
        }
        let Some((urgency, bytes)) = waiting.next() else { continue };
        // Nothing (a hush), or not text: nothing to say.
        let Ok(text) = core::str::from_utf8(&bytes) else { continue };
        if text.trim().is_empty() {
            continue;
        }
        if card.is_none() && crate::ticks() >= next_look {
            card = open(&services);
            if card.is_none() {
                next_look = crate::ticks() + RETRY_TICKS;
                println!("[speaker] no sound card: nothing is said (looked for again in 10 s)");
            }
        }
        let Some((audio, shape)) = card.as_ref() else { continue };
        if let Some(changes) = changes {
            let mut event = [0u8; 1 + abi::settings::NAME_MAX + 1 + abi::settings::VALUE_MAX];
            while let Ok(Some(_)) = crate::poll(&[changes]) {
                match crate::receive(changes, &mut event, &mut []) {
                    Ok((n, _)) if n > 1 && event[0] == abi::settings::CHANGED => {
                        take(&mut voice, core::str::from_utf8(&event[1..n]).unwrap_or(""));
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        }
        let samples = speech::speak(text, &voice, RATE);
        // For the record, how long - never what: the text may be what
        // the user types.
        let ms = samples.len() as u64 * 1000 / u64::from(RATE);
        match play(audio, *shape, &samples, from, urgency, &mut waiting, &mut message) {
            Ok(true) => println!("[speaker] said: {ms} ms"),
            Ok(false) => println!("[speaker] cut off by newer text"),
            Err(why) => {
                // The card stopped answering: dropped, and looked for
                // again later (its driver may have been started again).
                println!("[speaker] the sound card failed: {}", why.describe());
                card = None;
                next_look = crate::ticks() + RETRY_TICKS;
            }
        }
    }
}

/// How long the speaker waits for the settings service as it starts: a
/// quarter of a second - past that, the default voice.
const SETTINGS_WAIT: u64 = abi::TICKS_PER_SECOND / 4;

/// The voice's settings now (voice-1): `name=value` lines, those whose
/// names begin with `speech.`; none if the service does not answer.
pub fn voice_settings(settings: Handle) -> Vec<alloc::string::String> {
    let Ok((answer, theirs)) = crate::channel_create() else { return Vec::new() };
    let mut request = alloc::vec![abi::settings::LIST];
    request.extend_from_slice(speech::SETTINGS_PREFIX.as_bytes());
    if crate::send(settings, &request, &[theirs]).is_err() {
        let _ = (crate::close(theirs), crate::close(answer));
        return Vec::new();
    }
    let mut reply = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let got = crate::receive_until(answer, &mut reply, &mut [], crate::ticks() + SETTINGS_WAIT);
    let _ = crate::close(answer);
    match got {
        Ok((n, _)) if n >= 1 && reply[0] == abi::settings::OK => {
            core::str::from_utf8(&reply[1..n]).unwrap_or("").lines().map(alloc::string::String::from).collect()
        }
        _ => {
            println!("[speaker] no answer from the settings service: the default voice");
            Vec::new()
        }
    }
}

/// A channel on which the settings service tells each change of a
/// `speech.` setting (voice-1); None if it would not.
fn watch_voice(settings: Handle) -> Option<Handle> {
    let (answer, theirs) = crate::channel_create().ok()?;
    let (events, given) = match crate::channel_create() {
        Ok(pair) => pair,
        Err(_) => {
            let _ = (crate::close(answer), crate::close(theirs));
            return None;
        }
    };
    let mut request = alloc::vec![abi::settings::WATCH];
    request.extend_from_slice(speech::SETTINGS_PREFIX.as_bytes());
    if crate::send(settings, &request, &[theirs, given]).is_err() {
        let _ = (crate::close(theirs), crate::close(given), crate::close(answer), crate::close(events));
        return None;
    }
    let mut reply = [0u8; 8];
    let got = crate::receive_until(answer, &mut reply, &mut [], crate::ticks() + SETTINGS_WAIT);
    let _ = crate::close(answer);
    match got {
        Ok((n, _)) if n >= 1 && reply[0] == abi::settings::OK => Some(events),
        _ => {
            let _ = crate::close(events);
            None
        }
    }
}

/// One `name=value` taken into `voice`, and what became of it logged: a
/// value clamped or refused is said, so that a voice that sounds wrong
/// can be traced to its setting.
pub fn take(voice: &mut speech::Voice, line: &str) {
    let Some((name, value)) = line.split_once('=') else { return };
    match voice.take(name, value) {
        speech::Taken::Kept => println!("[speaker] {name}={}", value.trim()),
        speech::Taken::Clamped(to) => println!("[speaker] {name}={:?} is past its range: {to}", value),
        speech::Taken::Refused => println!("[speaker] {name}={:?} is not a whole number: left as it was", value),
        speech::Taken::Unknown => {}
    }
}

/// The card, and how it takes the voice; None without one. The stream
/// is started here only to learn which rate it takes, and stopped: a
/// stream left started keeps the mixer mixing silence.
fn open(services: &Services) -> Option<(Audio, Shape)> {
    let audio = Audio::find_in(services).ok()?;
    let shape = match audio.start(RATE, 1) {
        Ok(()) => Shape::Mono,
        Err(AudioError::Refused(_)) => {
            audio.start(44_100, 2).ok()?;
            Shape::Doubled
        }
        Err(_) => return None,
    };
    audio.stop().ok()?;
    Some((audio, shape))
}

/// `samples` played, a message's worth at a time, then the stream ended
/// (true); cut off, the stream stopped, as soon as text that may cut off
/// `urgency`'s comes (false) - a window's text during the display's
/// words is kept in `waiting` and the playing goes on. Err if the card
/// failed.
fn play(
    audio: &Audio,
    shape: Shape,
    samples: &[i16],
    from: Handle,
    urgency: Urgency,
    waiting: &mut Waiting<Vec<u8>>,
    message: &mut [u8],
) -> Result<bool, AudioError> {
    let (rate, channels, times) = match shape {
        Shape::Mono => (RATE, 1, 1),
        Shape::Doubled => (44_100, 2, 4),
    };
    audio.start(rate, channels)?;
    // Each piece: whole frames, as many as one SAMPLES message carries.
    let mut bytes: Vec<u8> = Vec::with_capacity(SAMPLES_MAX);
    for piece in samples.chunks(SAMPLES_MAX / (2 * times)) {
        while let Ok(Some(_)) = crate::poll(&[from]) {
            let Ok((n, _)) = crate::receive(from, message, &mut []) else { break };
            let cut = Urgency::split(&message[..n]).is_some_and(|(incoming, _)| cuts_off(urgency, incoming));
            queue(&message[..n], waiting);
            if cut {
                // Newer text: this is stale.
                return audio.stop().map(|()| false);
            }
        }
        bytes.clear();
        for &sample in piece {
            for _ in 0..times {
                bytes.extend_from_slice(&sample.to_le_bytes());
            }
        }
        audio.samples(&bytes)?;
    }
    // Played out; the stream then ends by itself.
    audio.drain().map(|()| true)
}
