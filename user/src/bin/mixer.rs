//! The audio service (TheTaaJ K47): several programs' sound at once.
//!
//! The sound card's driver (`audio`) plays one stream; a START ends
//! whatever was playing. This program stands between it and the
//! programs - they reach it by the name "audio", as they reached the
//! driver - and gives each program a stream of its own (a *session*:
//! `abi::audio::OPEN`), at its own rate, channels (1 to 8: 5.1 and 7.1
//! folded to two) and sample size (16, 24 or 32 bits: K242). Each is
//! made the mixer's 48 kHz stereo, 24-bit, as it comes (a windowed-sinc
//! resampler: `hda::mix`), they are added together, and the sum goes to
//! the driver a block at a time - as 24 bits in 32 if the card takes
//! them, else 16.
//!
//! Startup handles: 0, the driver's requests (send); 1, the programs'
//! requests (receive).
//!
//! **Pace** (K239). The card's: the sum goes to the driver a block
//! (`BLOCK_FRAMES`, 5 ms) at a time, one block in flight - the driver
//! answers a SAMPLES once the card has room for it within its lead (10
//! ms at first: `hda::LEAD_MS`, k239-lead-1), at the card's interrupt; the answer
//! wakes this program, which mixes the next block then. So a new sound
//! waits here for at most a block, and in the card's ring for the lead.
//! (Before K239 the sum went 100 ms ahead of the tick clock, and a
//! stream joined only with 100 ms queued: a sound was heard 100-200 ms
//! after it came.) A stream joins the sum once `JOIN_FRAMES` are queued
//! (or it is draining: all of it there) - its first pieces come a few
//! at a time, and mixed as they came, the gaps between them would be
//! heard. A
//! program's SAMPLES is answered once what it sent is in its queue and
//! the queue holds less than `QUEUE_MOST` - which keeps the program at
//! the sound's pace, as the driver did. A program that falls behind is
//! silence in the sum, not a gap for the others.
//!
//! **The end of a sound.** A DRAIN is answered once the program's sound
//! has been heard: when it was the only one, through the driver's own
//! DRAIN (exact: the card's ring and the codec's buffer played out);
//! when others still play, at the clock's time for its last frame.
//!
//! Requests on the shared channel itself (no OPEN) are one more
//! session, the shared one: a program that never opens one is served
//! as before. Recording (RECORD, TAKE, RECORD_STOP) and INFO go to the
//! driver as they are.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::collections::VecDeque;
use alloc::vec::Vec;
use abi::audio;
use hda::mix::{self, Format, Frame, Resampler, CARD_BITS, RATE, TICK_FRAMES};
use taaj::{println, Error, Handle};

taaj::program!(main);

/// The sum goes to the driver in blocks of this many frames: 5 ms.
const BLOCK_FRAMES: usize = TICK_FRAMES / 2;
/// A stream joins the sum once this much is queued: 10 ms (20 before
/// k239-lead-1, as the card's lead was) - a program's first pieces come
/// back to back (each SAMPLES is answered at once while its queue is
/// short), so this is soon, and it is enough that the next piece comes
/// before the queue runs dry: the sum takes a block (5 ms) at a time.
const JOIN_FRAMES: usize = TICK_FRAMES;
/// A program's sound held, in frames, before its SAMPLES waits.
const QUEUE_MOST: usize = 40 * TICK_FRAMES;
/// Sessions at once, the shared one among them.
const SESSIONS_MAX: usize = 16;
/// How long the driver may take to answer, in ticks (a DRAIN waits for
/// the card's ring: under 8 s).
const PATIENCE: u64 = 1000;

struct Session {
    /// Its channel; None for the shared one.
    channel: Option<Handle>,
    number: u32,
    /// Started (START): its sound made the mixer's.
    resampler: Option<Resampler>,
    queue: VecDeque<Frame>,
    /// A SAMPLES's answer, held until the queue has room.
    waiting: Option<Handle>,
    /// A DRAIN's answer, held until the sound is heard; and the frame
    /// of the sum its sound ends at, once it has all been mixed.
    draining: Option<Handle>,
    ends_at: Option<u64>,
    /// In the sum: JOIN_FRAMES were queued, or it is draining. From
    /// then on a queue run dry is silence - the program fell behind.
    joined: bool,
    /// Its own volume (K237): 0 to 100, and muted.
    level: u8,
    muted: bool,
    /// When its first samples came (ticks), until its first frames go
    /// to the card (K239: the delay the mixer adds, measured).
    came: Option<u64>,
}

impl Session {
    fn new(channel: Option<Handle>, number: u32) -> Session {
        Session { channel, number, resampler: None, queue: VecDeque::new(), waiting: None, draining: None, ends_at: None, joined: false, level: mix::LEVEL_MAX, muted: false, came: None }
    }

    fn playing(&self) -> bool {
        self.resampler.is_some()
    }

    /// In the sum now: joined, or joining - a lead's worth is queued,
    /// or all of it (draining).
    fn mixed(&mut self) -> bool {
        if self.playing() && !self.joined {
            self.joined = self.draining.is_some() || self.queue.len() >= JOIN_FRAMES;
        }
        self.playing() && self.joined
    }

    /// Ended: the queue dropped, every held answer given.
    fn end(&mut self, status: u8) {
        self.resampler = None;
        self.queue.clear();
        self.ends_at = None;
        self.joined = false;
        self.came = None;
        for held in [self.waiting.take(), self.draining.take()].into_iter().flatten() {
            answer(held, &[status]);
        }
    }
}

fn answer(to: Handle, reply: &[u8]) {
    let _ = taaj::send(to, reply, &[]);
    let _ = taaj::close(to);
}

/// The driver, and where the sum is.
struct Card {
    driver: Handle,
    /// The driver has been STARTed at the mixer's format.
    started: bool,
    /// Its sample size: the first of `CARD_BITS` it took (K242).
    bits: u8,
    /// The sum is flowing to the driver: from the first samples until
    /// the last sound has been sent (or every stream stopped).
    flowing: bool,
    /// Frames of the sum sent since it began to flow.
    sent: u64,
    /// The block sent and not yet answered: where its answer comes.
    in_flight: Option<Handle>,
    /// The noise that dithers the sum when the card takes 16 bits
    /// (sound-6): one source for the card, kept from block to block,
    /// so the hiss does not repeat with each block.
    dither: mix::Dither,
    /// How far ahead of the card the sum was at the last answer, in
    /// frames (the driver says, in bytes): `sent` less this is being
    /// heard.
    ahead: u64,
    /// The whole sound's volume (K237): 0 to 100, and muted. Not kept
    /// when the service ends: a restarted mixer is at full volume, as
    /// at boot (keeping it is the settings service's, K121, later).
    level: u8,
    muted: bool,
}

impl Card {
    /// One request to the driver; its whole answer into `reply` (its
    /// length), or the error.
    fn ask(&self, request: &[u8], reply: &mut [u8]) -> Result<usize, Error> {
        let (answer, theirs) = taaj::channel_create()?;
        if let Err(error) = taaj::send(self.driver, request, &[theirs]) {
            let _ = (taaj::close(theirs), taaj::close(answer));
            return Err(error);
        }
        let got = taaj::receive_until(answer, reply, &mut [], taaj::ticks() + PATIENCE);
        let _ = taaj::close(answer);
        got.map(|(n, _)| n)
    }

    /// A request whose answer is a status alone: OK, or what it was.
    fn tell(&self, request: &[u8]) -> u8 {
        let mut reply = [0u8; 160];
        match self.ask(request, &mut reply) {
            Ok(n) if n >= 1 => reply[0],
            _ => audio::DEVICE,
        }
    }

    /// STARTs the driver at the mixer's rate, stereo: 24 bits in 32 if
    /// the card takes them, else 16 (a driver that does not know the
    /// sixth byte - or a card of 16 bits - says UNSUPPORTED or
    /// BAD_REQUEST, and 16 is asked for in the old five bytes).
    fn start(&mut self) -> u8 {
        if self.started {
            return audio::OK;
        }
        let mut status = audio::UNSUPPORTED;
        for bits in CARD_BITS {
            let mut request = [audio::START, 0, 0, 0, 0, 2, bits];
            request[1..5].copy_from_slice(&RATE.to_le_bytes());
            let length = if bits == 16 { 6 } else { 7 };
            status = self.tell(&request[..length]);
            if status == audio::OK {
                self.bits = bits;
                break;
            }
            if status != audio::UNSUPPORTED && status != audio::BAD_REQUEST {
                break;
            }
        }
        self.started = status == audio::OK;
        // A new sound on the card: the noise shaper's memory of the last
        // one forgotten (noise-shape-1), so it starts from nothing.
        if self.started {
            self.dither.reset();
        }
        status
    }

    /// A block of the sum to the driver, not waiting for its answer
    /// (`landed` takes it).
    fn send(&mut self, request: &[u8]) -> Result<(), Error> {
        let (answer, theirs) = taaj::channel_create()?;
        if let Err(error) = taaj::send(self.driver, request, &[theirs]) {
            let _ = (taaj::close(theirs), taaj::close(answer));
            return Err(error);
        }
        self.in_flight = Some(answer);
        Ok(())
    }

    /// The block in flight answered: its status (waiting for it, if it
    /// has not come). OK when nothing was in flight.
    fn landed(&mut self) -> u8 {
        let Some(answer) = self.in_flight.take() else { return audio::OK };
        let mut reply = [0u8; 8];
        let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + PATIENCE);
        let _ = taaj::close(answer);
        match got {
            Ok((n, _)) if n >= 1 => {
                if n >= 5 {
                    self.ahead = u64::from(u32::from_le_bytes([reply[1], reply[2], reply[3], reply[4]])) / mix::card_frame_bytes(self.bits) as u64;
                }
                reply[0]
            }
            _ => audio::DEVICE,
        }
    }

    /// The frame being heard about now.
    fn heard(&self) -> u64 {
        self.sent.saturating_sub(self.ahead)
    }

    /// Done: the driver drained (or stopped), the flow ended.
    fn finish(&mut self, drain: bool) -> u8 {
        let landed = self.landed();
        let status = if !self.started {
            audio::OK
        } else if drain && landed == audio::OK {
            self.tell(&[audio::DRAIN])
        } else {
            self.tell(&[audio::STOP])
        };
        self.started = false;
        self.flowing = false;
        self.sent = 0;
        self.ahead = 0;
        if landed != audio::OK { landed } else { status }
    }
}

/// Mixes and sends the next block, if the last has been answered;
/// answers what is held.
fn pump(card: &mut Card, sessions: &mut [Session]) {
    if !card.flowing {
        // The flow starts with the first samples (not at START: the
        // samples come after it, and silence sent before them would be
        // heard as a delay).
        if !sessions.iter_mut().any(|s| s.mixed()) {
            return;
        }
        card.flowing = true;
    }
    if card.in_flight.is_none() {
        let playing = sessions.iter().filter(|s| s.playing()).count();
        // All that still play are draining: what is left of them is
        // their last, and nothing after it need be sent.
        let all_draining = playing > 0 && sessions.iter().filter(|s| s.playing()).all(|s| s.draining.is_some());
        let longest = sessions.iter_mut().filter_map(|s| s.mixed().then_some(s.queue.len())).max().unwrap_or(0);
        if all_draining && longest == 0 {
            // The last sound has all been sent: the driver's drain says
            // when it has been heard.
            let status = card.finish(true);
            for s in sessions.iter_mut().filter(|s| s.playing()) {
                s.end(status);
            }
            return;
        }
        if playing == 0 {
            card.finish(false);
            return;
        }
        let frames = if all_draining { longest.min(BLOCK_FRAMES) } else { BLOCK_FRAMES };
        // The first frames of a stream going to the card: how long they
        // waited here (K239).
        for s in sessions.iter_mut().filter(|s| s.joined) {
            if let Some(came) = s.came.take() {
                println!("[mixer] stream {}: its first sound sent to the card {} ms after it came", s.number, (taaj::ticks() - came) * 1000 / abi::TICKS_PER_SECOND);
            }
        }
        let size = mix::card_frame_bytes(card.bits);
        let mut message = [0u8; 1 + 8 * BLOCK_FRAMES];
        message[0] = audio::SAMPLES;
        let master = mix::gain(card.level, card.muted);
        mix::mix(
            sessions.iter_mut().filter_map(|s| {
                let gain = mix::gain(s.level, s.muted);
                s.mixed().then_some((&mut s.queue, gain))
            }),
            frames,
            master,
            card.bits,
            &mut card.dither,
            &mut message[1..],
        );
        if card.send(&message[..=size * frames]).is_err() {
            println!("[mixer] the driver did not take the sound: every stream stopped");
            for s in sessions.iter_mut() {
                s.end(audio::DEVICE);
            }
            card.finish(false);
            return;
        }
        card.sent += frames as u64;
        // A draining sound mixed to its end: it ends at this frame.
        for s in sessions.iter_mut().filter(|s| s.draining.is_some() && s.queue.is_empty() && s.ends_at.is_none()) {
            s.ends_at = Some(card.sent);
        }
    }
    let heard = card.heard();
    for s in sessions.iter_mut() {
        // Room again: the held SAMPLES answered.
        if s.queue.len() < QUEUE_MOST {
            if let Some(held) = s.waiting.take() {
                answer(held, &[audio::OK]);
            }
        }
        // Heard to its end while others play on.
        if s.ends_at.is_some_and(|end| heard >= end) {
            s.end(audio::OK);
        }
    }
}

/// One request from session `n` (`reply`: where to answer).
fn serve(card: &mut Card, sessions: &mut [Session], n: usize, request: &[u8], reply: Option<Handle>) {
    let give = |status: u8| {
        if let Some(to) = reply {
            answer(to, &[status]);
        }
    };
    match request.split_first() {
        Some((&audio::START, payload)) if payload.len() == 5 || payload.len() == 6 => {
            // Any rate from 1 Hz to 192 kHz, 1 to 8 channels, 16, 24 or
            // 32 bits (K242: before, only the rates the HD Audio card
            // takes, one or two channels, 16 bits).
            let Some(format) = Format::from_start(payload) else { return give(audio::UNSUPPORTED) };
            let Some(resampler) = Resampler::of(format, RATE) else { return give(audio::UNSUPPORTED) };
            let (rate, channels) = (format.rate, format.channels);
            let status = card.start();
            if status != audio::OK {
                return give(status);
            }
            let s = &mut sessions[n];
            s.end(audio::OK);
            s.resampler = Some(resampler);
            let others = sessions.iter().filter(|s| s.playing()).count() - 1;
            let bits = if format.bits == 16 { alloc::string::String::new() } else { alloc::format!(", {}-bit", format.bits) };
            println!("[mixer] stream {}: {rate} Hz, {channels} channel(s){bits}{}", sessions[n].number, if others > 0 { ", with others playing" } else { "" });
            give(audio::OK)
        }
        Some((&audio::SAMPLES, samples)) => {
            let s = &mut sessions[n];
            let Some(resampler) = s.resampler.as_mut().filter(|_| s.draining.is_none()) else {
                return give(audio::NOT_STARTED);
            };
            if s.queue.is_empty() && !s.joined && s.came.is_none() {
                s.came = Some(taaj::ticks());
            }
            resampler.push(samples, &mut s.queue);
            // A second SAMPLES while one is held (a program that does not
            // wait for its answers): the first is answered now.
            if let Some(held) = s.waiting.take() {
                answer(held, &[audio::OK]);
            }
            if s.queue.len() < QUEUE_MOST {
                give(audio::OK);
            } else {
                s.waiting = reply;
            }
        }
        Some((&audio::DRAIN, [])) => {
            let s = &mut sessions[n];
            let Some(resampler) = s.resampler.as_mut().filter(|_| s.draining.is_none()) else {
                return give(audio::NOT_STARTED);
            };
            resampler.finish(&mut s.queue);
            match reply {
                Some(to) => s.draining = Some(to),
                // No one to tell: it ends when it has been mixed.
                None => s.draining = taaj::channel_create().ok().map(|(a, b)| {
                    let _ = taaj::close(b);
                    a
                }),
            }
        }
        Some((&audio::STOP, [])) => {
            sessions[n].end(audio::OK);
            give(audio::OK);
        }
        Some((&audio::VOLUME, &[which, level, muted])) if which <= audio::VOLUME_STREAM && muted <= 1 => {
            let level = level.min(mix::LEVEL_MAX);
            if which == audio::VOLUME_ALL {
                card.level = level;
                card.muted = muted == 1;
                println!("[mixer] volume: {level}%{}", if muted == 1 { ", muted" } else { "" });
            } else {
                let s = &mut sessions[n];
                s.level = level;
                s.muted = muted == 1;
                println!("[mixer] stream {} volume: {level}%{}", s.number, if muted == 1 { ", muted" } else { "" });
            }
            give(audio::OK)
        }
        Some((&audio::VOLUME_GET, [])) => {
            let s = &sessions[n];
            if let Some(to) = reply {
                answer(to, &[audio::OK, card.level, u8::from(card.muted), s.level, u8::from(s.muted)]);
            }
        }
        // The card's own: INFO, recording, LATENCY (k239-lead-1).
        Some((&(audio::INFO | audio::RECORD | audio::TAKE | audio::RECORD_STOP | audio::LATENCY), _)) => {
            let mut answer_bytes = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
            let n = card.ask(request, &mut answer_bytes).unwrap_or_else(|_| {
                answer_bytes[0] = audio::DEVICE;
                1
            });
            if let Some(to) = reply {
                answer(to, &answer_bytes[..n.max(1)]);
            }
        }
        _ => give(audio::BAD_REQUEST),
    }
}

fn main() -> i64 {
    let (Some(driver), Some(requests)) = (taaj::startup_handle(0), taaj::startup_handle(1)) else {
        println!("[mixer] started without the driver or its requests");
        return 1;
    };
    let mut card = Card { driver, started: false, bits: 16, flowing: false, sent: 0, in_flight: None, dither: mix::Dither::new(), ahead: 0, level: mix::LEVEL_MAX, muted: false };
    // The shared session first, always there.
    let mut sessions: Vec<Session> = alloc::vec![Session::new(None, 0)];
    let mut next_number = 1;
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    println!("[mixer] {} Hz stereo, 24-bit, up to {} streams at once", RATE, SESSIONS_MAX - 1);
    loop {
        let busy = sessions.iter().any(|s| s.playing());
        let deadline = if busy { taaj::ticks() + 1 } else { u64::MAX };
        let mut watched: Vec<Handle> = alloc::vec![requests];
        watched.extend(sessions.iter().filter_map(|s| s.channel));
        // Last: the driver's answer to the block in flight - room on the
        // card for the next (K239).
        watched.extend(card.in_flight);
        let ready = match taaj::object_wait_until(&watched, deadline) {
            Ok(ready) => ready,
            Err(_) => return 0,
        };
        if ready.is_some_and(|index| card.in_flight == Some(watched[index])) {
            if card.landed() != audio::OK {
                println!("[mixer] the driver did not take the sound: every stream stopped");
                for s in sessions.iter_mut() {
                    s.end(audio::DEVICE);
                }
                card.finish(false);
            }
        } else if let Some(index) = ready {
            let channel = watched[index];
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            match taaj::receive(channel, &mut message, &mut handles) {
                Ok((length, count)) => {
                    let reply = (count >= 1).then(|| handles[0]);
                    let request = &message[..length];
                    if index == 0 && request == [audio::OPEN] {
                        // A session of its own: the second handle is its
                        // channel.
                        let status = if count < 2 {
                            audio::BAD_REQUEST
                        } else if sessions.len() >= SESSIONS_MAX {
                            let _ = taaj::close(handles[1]);
                            audio::BUSY
                        } else {
                            sessions.push(Session::new(Some(handles[1]), next_number));
                            next_number += 1;
                            audio::OK
                        };
                        if let Some(to) = reply {
                            answer(to, &[status]);
                        }
                        for &extra in handles.iter().take(count).skip(2) {
                            let _ = taaj::close(extra);
                        }
                    } else {
                        for &extra in handles.iter().take(count).skip(1) {
                            let _ = taaj::close(extra);
                        }
                        // The shared channel is session 0; the others in
                        // the order watched.
                        let n = if index == 0 { 0 } else { sessions.iter().position(|s| s.channel == Some(channel)).unwrap_or(0) };
                        serve(&mut card, &mut sessions, n, request, reply);
                    }
                }
                Err(Error::PeerClosed) if index == 0 => return 0,
                Err(Error::PeerClosed) => {
                    // The program is gone: its sound with it.
                    if let Some(n) = sessions.iter().position(|s| s.channel == Some(channel)) {
                        let mut gone = sessions.remove(n);
                        gone.end(audio::OK);
                        let _ = taaj::close(channel);
                    }
                }
                Err(_) => {}
            }
        }
        pump(&mut card, &mut sessions);
    }
}
