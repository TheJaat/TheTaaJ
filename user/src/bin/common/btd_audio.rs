//! btd's headsets (k219-a2dp-1, K219): A2DP's source on each classic
//! device whose class says audio, and the sound card they are to the
//! rest of the system.
//!
//! **A headset** (`Speaker`): paired (Just Works is enough: AVDTP needs
//! an encrypted link, not an authenticated one - a headset has no keys
//! to type a passkey on) or secured with its bond, it gets an
//! `a2dp::Source` instead of a keyboard's client: AVDTP's channels, the
//! stream agreed (SBC, 48 kHz joint stereo at bitpool 53 if it takes
//! it) and opened. Once ready it is the card's.
//!
//! **The card** ("bluetooth.audio", startup handle 7): the same requests
//! as every sound card's driver (abi::audio: INFO, START, SAMPLES, DRAIN,
//! STOP), from whoever holds the name - `bt play`, and the audio
//! service once K240's choosing and switching between cards takes it
//! (the switching is K240's; this is the device). START with no headset
//! ready is DEVICE. The sound is made the stream's rate (`hda::mix`'s
//! resampler), 16 bits (dithered, as a 16-bit card's), and sent by the
//! headset's `a2dp::Streamer` at the clock's pace; SAMPLES is answered
//! once what is queued here is within `QUEUED_MOST`, DRAIN once all of
//! it has been sent. START asks the headset to start (AVDTP START) if it
//! is not playing; `IDLE_MS` after a sound ends with nothing new, it is
//! suspended (AVDTP SUSPEND), as other hosts do, so that the headset may
//! sleep its radio.
//! PRESENT (K240's, k219-present-1) answers 1 while a headset is ready
//! to stream - connected, its stream agreed and opened - and 0 otherwise
//! (no radio too), so the audio service knows when the card can play.

use super::{ms, put, ChannelNote, Engine, Info, Queue, QUEUE};
use abi::audio;
use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::string::String;
use bluetooth::a2dp::{self, Source, Streamer};
use bluetooth::sbc::Mode;
use core::fmt::Write;
use hda::mix::{self, Format, Frame, Resampler};
use taaj::{println, Handle};

/// Headsets driven at once (one plays: the first ready).
pub const SPEAKERS: usize = 2;
/// SAMPLES is answered once what is queued here (at the stream's rate)
/// is within this: 100 ms at 48 kHz. With the streamer's lead, the sound
/// is at most this and `a2dp::LEAD_MS` ahead of the clock here.
const QUEUED_MOST: usize = 4800;
/// A sound over and nothing new for this long: the headset suspended.
const IDLE_MS: u64 = 2000;
/// "Remote user terminated": a headset's link closed when its stream is
/// over.
const TERMINATED: u8 = 0x13;

struct Speaker {
    handle: u16,
    peer: bluetooth::Address,
    source: Box<Source>,
    streamer: Option<Streamer>,
}

/// The card's sound: as START said, made the stream's rate.
struct Stream {
    format: Format,
    resampler: Resampler,
    queue: VecDeque<Frame>,
    dither: mix::Dither,
    /// A SAMPLES's answer, held until the queue is within its most.
    held: Option<Handle>,
    /// A DRAIN's answer, held until everything is sent.
    draining: Option<Handle>,
    given: u64,
}

pub struct Speakers {
    list: [Option<Speaker>; SPEAKERS],
    /// The card's requests ("bluetooth.audio").
    pub card: Option<Handle>,
    stream: Option<Stream>,
    /// When the last sound ended (for `IDLE_MS`).
    idle_since: Option<u64>,
}

fn answer(to: Handle, reply: &[u8]) {
    let _ = taaj::send(to, reply, &[]);
}

/// One frame of the mixer's (24-bit) made 16 bits, dithered.
fn narrow(frame: Frame, mono: bool, dither: &mut mix::Dither, out: &mut [i16]) {
    let clamp = |s: i32| s.clamp(-mix::FULL, mix::FULL - 1);
    if mono {
        out[0] = dither.narrow_shaped(0, clamp((frame.0 + frame.1) / 2));
    } else {
        out[0] = dither.narrow_shaped(0, clamp(frame.0));
        out[1] = dither.narrow_shaped(1, clamp(frame.1));
    }
}

fn mode_text(mode: Mode) -> &'static str {
    match mode {
        Mode::Mono => "mono",
        Mode::DualChannel => "dual channel",
        Mode::Stereo => "stereo",
        Mode::JointStereo => "joint stereo",
    }
}

impl Speakers {
    pub fn new(card: Option<Handle>) -> Speakers {
        Speakers { list: [const { None }; SPEAKERS], card, stream: None, idle_since: None }
    }

    pub fn has(&self, handle: u16) -> bool {
        self.list.iter().flatten().any(|s| s.handle == handle)
    }

    /// Whether a headset is playing (the loop then wakes each tick).
    pub fn playing(&self) -> bool {
        self.list.iter().flatten().any(|s| s.source.is_streaming())
    }

    /// A headset paired or secured on `handle`: its source started.
    #[allow(clippy::too_many_arguments)]
    pub fn start(&mut self, handle: u16, peer: bluetooth::Address, now: u64, engine: &mut Engine, queue: &mut Queue, info: &Info, close: &mut dyn FnMut(u16, u8)) {
        if self.has(handle) {
            return;
        }
        let Some(place) = self.list.iter_mut().find(|s| s.is_none()) else {
            println!("[btd] link {handle:#x}: {SPEAKERS} headsets already: not driven");
            return close(handle, TERMINATED);
        };
        *place = Some(Speaker { handle, peer, source: Box::new(Source::new()), streamer: None });
        println!("[btd] link {handle:#x}: {peer} is an audio device: A2DP, its stream being agreed");
        self.call(handle, now, engine, queue, info, close, &mut |s, o| s.start(ms(now), o));
    }

    /// Calls `handle`'s source, and does what it says.
    #[allow(clippy::too_many_arguments)]
    fn call(
        &mut self,
        handle: u16,
        now: u64,
        engine: &mut Engine,
        queue: &mut Queue,
        info: &Info,
        close: &mut dyn FnMut(u16, u8),
        call: &mut dyn FnMut(&mut Source, &mut dyn FnMut(a2dp::Out)),
    ) {
        let Some(at) = self.list.iter().position(|s| s.as_ref().is_some_and(|s| s.handle == handle)) else { return };
        let mut refused: Option<u16> = None;
        let mut over = false;
        let mut ready = None;
        {
            let Some(speaker) = self.list[at].as_mut() else { return };
            let Speaker { source, streamer, peer, .. } = speaker;
            let peer = *peer;
            call(source, &mut |o| match o {
                a2dp::Out::Connect(psm) => {
                    if let Err(why) = engine.connect(handle, psm, now, &mut |o| put(o, info, false, queue)) {
                        println!("[btd] link {handle:#x}: a channel to PSM {psm:#x} not asked for ({why:?})");
                        refused = Some(psm);
                    }
                }
                a2dp::Out::Send { cid, payload } => {
                    if let Err(why) = engine.send(handle, cid, payload, &mut |o| put(o, info, false, queue)) {
                        println!("[btd] link {handle:#x}: AVDTP's frame on channel {cid:#x} not sent ({why:?})");
                    }
                }
                a2dp::Out::Disconnect(cid) => engine.disconnect(handle, cid, now, &mut |o| put(o, info, false, queue)),
                a2dp::Out::Ready(r) => ready = Some(r),
                a2dp::Out::Started => println!("[btd] link {handle:#x}: the headset plays"),
                a2dp::Out::Suspended => println!("[btd] link {handle:#x}: the headset suspended"),
                a2dp::Out::Closed => {
                    println!("[btd] link {handle:#x}: the headset's stream closed");
                    over = true;
                }
                a2dp::Out::Failed(why) => {
                    println!("[btd] link {handle:#x}: A2DP failed ({why:?}): closed");
                    over = true;
                }
            });
            if let (Some(r), Some((cid, _))) = (ready, source.stream()) {
                let c = r.config;
                *streamer = Streamer::new(cid, r);
                println!(
                    "[btd] link {handle:#x}: the headset {peer} is ready (A2DP, SBC {} Hz, {}, {} blocks, {} subbands, bitpool {}, MTU {}): bluetooth.audio plays on it",
                    c.rate,
                    mode_text(c.mode),
                    c.blocks,
                    c.subbands,
                    c.bitpool,
                    r.mtu
                );
            }
        }
        if let Some(psm) = refused {
            return self.call(handle, now, engine, queue, info, close, &mut |s, o| s.closed(0, psm, ms(now), o));
        }
        if over {
            self.end(handle);
            close(handle, TERMINATED);
        }
    }

    /// A channel of `handle`'s link opened or closed.
    #[allow(clippy::too_many_arguments)]
    pub fn channel(&mut self, note: ChannelNote, now: u64, engine: &mut Engine, queue: &mut Queue, info: &Info, close: &mut dyn FnMut(u16, u8)) {
        match note {
            ChannelNote::Opened { handle, cid, psm, mtu } => self.call(handle, now, engine, queue, info, close, &mut |s, o| s.opened(cid, psm, mtu, ms(now), o)),
            ChannelNote::Closed { handle, cid, psm } => self.call(handle, now, engine, queue, info, close, &mut |s, o| s.closed(cid, psm, ms(now), o)),
        }
    }

    /// A frame on a channel of `handle`'s link.
    #[allow(clippy::too_many_arguments)]
    pub fn data(&mut self, handle: u16, cid: u16, payload: &[u8], now: u64, engine: &mut Engine, queue: &mut Queue, info: &Info, close: &mut dyn FnMut(u16, u8)) {
        self.call(handle, now, engine, queue, info, close, &mut |s, o| s.data(cid, payload, ms(now), o));
    }

    /// `handle`'s headset gone (its link, or its security): forgotten; a
    /// sound playing on it ended (DEVICE).
    pub fn end(&mut self, handle: u16) {
        let Some(slot) = self.list.iter_mut().find(|s| s.as_ref().is_some_and(|s| s.handle == handle)) else { return };
        if let Some(speaker) = slot.take() {
            if let Some(s) = &speaker.streamer {
                println!("[btd] link {handle:#x}: the headset was sent {} packets ({} frames); ran dry {} times", s.packets, s.frames, s.dry);
            }
            let c = speaker.source.counts();
            if c != Default::default() {
                println!("[btd] link {handle:#x}: A2DP {c:?}");
            }
        }
        if self.playing_at().is_none() {
            self.end_stream(audio::DEVICE);
        }
    }

    /// Every headset forgotten (the radio gone).
    pub fn end_all(&mut self) {
        for handle in self.list.iter().flatten().map(|s| s.handle).collect::<alloc::vec::Vec<_>>() {
            self.end(handle);
        }
    }

    /// The headset the card plays on: the first ready.
    fn playing_at(&self) -> Option<usize> {
        self.list.iter().position(|s| s.as_ref().is_some_and(|s| s.source.is_ready() && s.streamer.is_some()))
    }

    /// The card's sound ended: held answers given `status`.
    fn end_stream(&mut self, status: u8) {
        if let Some(stream) = self.stream.take() {
            for held in [stream.held, stream.draining].into_iter().flatten() {
                answer(held, &[status]);
            }
        }
    }

    /// Each turn: the sources' timeouts, the card's requests, the sound
    /// sent, held answers given.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(&mut self, now: u64, engine: &mut Engine, queue: &mut Queue, info: &Info, close: &mut dyn FnMut(u16, u8)) -> bool {
        let handles: [Option<u16>; SPEAKERS] = core::array::from_fn(|n| self.list[n].as_ref().map(|s| s.handle));
        for handle in handles.into_iter().flatten() {
            self.call(handle, now, engine, queue, info, close, &mut |s, o| s.tick(ms(now), o));
        }
        let mut busy = false;
        while let Some((request, reply_to)) = next(self.card) {
            busy = true;
            self.request(&request, reply_to, now, engine, queue, info, close);
        }
        self.pump(now, engine, queue, info);
        self.settle(now);
        // Idle: suspended.
        if let (None, Some(since), Some(at)) = (&self.stream, self.idle_since, self.playing_at()) {
            if ms(now).saturating_sub(since) >= IDLE_MS {
                self.idle_since = None;
                let handle = self.list[at].as_ref().map_or(0, |s| s.handle);
                self.call(handle, now, engine, queue, info, close, &mut |s, o| s.pause(ms(now), o));
            }
        }
        busy
    }

    /// The card's requests when no radio is driven: no headset.
    pub fn idle(&mut self) -> bool {
        let mut busy = false;
        while let Some((request, reply_to)) = next(self.card) {
            busy = true;
            let status = match request.first() {
                Some(&audio::INFO) => {
                    if let Some(to) = reply_to {
                        let mut reply = alloc::vec![audio::OK];
                        reply.extend_from_slice(b"Bluetooth audio: no radio");
                        answer(to, &reply);
                    }
                    continue;
                }
                Some(&audio::START) => audio::DEVICE,
                Some(&audio::SAMPLES | &audio::DRAIN) => audio::NOT_STARTED,
                Some(&audio::STOP) => audio::OK,
                // No radio, no headset (K240's PRESENT).
                Some(&audio::PRESENT) => {
                    if let Some(to) = reply_to {
                        answer(to, &[audio::OK, 0]);
                    }
                    continue;
                }
                Some(&audio::RECORD | &audio::TAKE | &audio::RECORD_STOP) => audio::NO_INPUT,
                _ => audio::BAD_REQUEST,
            };
            if let Some(to) = reply_to {
                answer(to, &[status]);
            }
        }
        busy
    }

    #[allow(clippy::too_many_arguments)]
    fn request(&mut self, request: &[u8], reply_to: Option<Handle>, now: u64, engine: &mut Engine, queue: &mut Queue, info: &Info, close: &mut dyn FnMut(u16, u8)) {
        let give = |status: u8| {
            if let Some(to) = reply_to {
                answer(to, &[status]);
            }
        };
        let at = self.playing_at();
        match request.split_first() {
            Some((&audio::INFO, [])) => {
                let mut text = String::new();
                match at.and_then(|at| self.list[at].as_ref()).and_then(|s| s.streamer.as_ref().map(|t| (s.peer, t.config()))) {
                    Some((peer, c)) => {
                        let _ = write!(text, "Bluetooth headset {peer} (A2DP): SBC, {} Hz, {}, bitpool {}", c.rate, mode_text(c.mode), c.bitpool);
                    }
                    None => text.push_str("Bluetooth audio: no headset connected"),
                }
                if let Some(to) = reply_to {
                    let mut reply = alloc::vec![audio::OK];
                    reply.extend_from_slice(&text.as_bytes()[..text.len().min(159)]);
                    answer(to, &reply);
                }
            }
            Some((&audio::START, start)) if start.len() == 5 || start.len() == 6 => {
                let Some(format) = mix::Format::from_start(start) else { return give(audio::UNSUPPORTED) };
                let Some(at) = at else { return give(audio::DEVICE) };
                let (handle, rate) = match self.list[at].as_ref().and_then(|s| s.streamer.as_ref().map(|t| (s.handle, t.config().rate))) {
                    Some(x) => x,
                    None => return give(audio::DEVICE),
                };
                let Some(resampler) = Resampler::of(format, rate) else { return give(audio::UNSUPPORTED) };
                self.end_stream(audio::OK);
                println!("[btd] bluetooth.audio: playing {} Hz, {} channel(s), {}-bit, made {rate} Hz on the headset", format.rate, format.channels, format.bits);
                self.stream = Some(Stream { format, resampler, queue: VecDeque::new(), dither: mix::Dither::new(), held: None, draining: None, given: 0 });
                self.idle_since = None;
                self.call(handle, now, engine, queue, info, close, &mut |s, o| {
                    s.play(ms(now), o);
                });
                give(audio::OK)
            }
            Some((&audio::SAMPLES, samples)) => {
                let Some(stream) = self.stream.as_mut() else { return give(audio::NOT_STARTED) };
                if stream.held.is_some() || stream.draining.is_some() {
                    return give(audio::BAD_REQUEST);
                }
                stream.resampler.push(samples, &mut stream.queue);
                stream.given += samples.len() as u64;
                stream.held = reply_to;
            }
            Some((&audio::DRAIN, [])) => {
                let Some(stream) = self.stream.as_mut() else { return give(audio::NOT_STARTED) };
                if stream.draining.is_some() {
                    return give(audio::BAD_REQUEST);
                }
                stream.resampler.finish(&mut stream.queue);
                match reply_to {
                    Some(to) => stream.draining = Some(to),
                    None => self.stream = None,
                }
            }
            Some((&audio::STOP, [])) => {
                self.end_stream(audio::OK);
                self.idle_since = Some(ms(now));
                give(audio::OK)
            }
            // K240's PRESENT: 1 while a headset is ready to stream (what
            // START would play on), else 0.
            Some((&audio::PRESENT, [])) => {
                if let Some(to) = reply_to {
                    answer(to, &[audio::OK, u8::from(at.is_some())]);
                }
            }
            Some((&audio::RECORD | &audio::TAKE | &audio::RECORD_STOP, _)) => give(audio::NO_INPUT),
            _ => give(audio::BAD_REQUEST),
        }
    }

    /// The card's sound, to the playing headset, as its pace allows.
    fn pump(&mut self, now: u64, engine: &mut Engine, queue: &mut Queue, info: &Info) {
        let Some(at) = self.playing_at() else { return };
        let Some(stream) = self.stream.as_mut() else { return };
        let Some(speaker) = self.list[at].as_mut() else { return };
        if !speaker.source.is_streaming() {
            return;
        }
        let handle = speaker.handle;
        let Some(streamer) = speaker.streamer.as_mut() else { return };
        let mono = streamer.config().mode == Mode::Mono;
        let per_frame = streamer.config().samples();
        let draining = stream.draining.is_some();
        let (frames, dither) = (&mut stream.queue, &mut stream.dither);
        let acl = usize::from(info.acl_length.max(1));
        // Both the room and the sending look at the queue.
        let queue = core::cell::RefCell::new(queue);
        streamer.pump(
            ms(now),
            draining,
            &mut |pcm| {
                let channels = if mono { 1 } else { 2 };
                let mut given = 0;
                for n in 0..per_frame {
                    match frames.pop_front() {
                        Some(frame) => {
                            narrow(frame, mono, dither, &mut pcm[n * channels..(n + 1) * channels]);
                            given += 1;
                        }
                        None => break,
                    }
                }
                given
            },
            // A packet's ACL pieces must all fit in the queue's room.
            &mut |bytes| (4 + bytes).div_ceil(acl) <= QUEUE - queue.borrow().count,
            &mut |cid, packet| engine.send(handle, cid, packet, &mut |o| put(o, info, false, &mut queue.borrow_mut())).is_ok(),
        );
    }

    /// Held answers given, if their time has come.
    fn settle(&mut self, now: u64) {
        let Some(stream) = self.stream.as_mut() else { return };
        if stream.queue.len() <= QUEUED_MOST {
            if let Some(held) = stream.held.take() {
                // What is queued, as bytes of START's format.
                let pending = (stream.queue.len() * stream.format.frame_bytes()) as u32;
                let mut reply = [audio::OK, 0, 0, 0, 0];
                reply[1..5].copy_from_slice(&pending.to_le_bytes());
                answer(held, &reply);
            }
        }
        if stream.draining.is_some() && stream.queue.is_empty() {
            println!("[btd] bluetooth.audio: played {} bytes", stream.given);
            if let Some(to) = stream.draining.take() {
                answer(to, &[audio::OK]);
            }
            self.stream = None;
            self.idle_since = Some(ms(now));
        }
    }
}

/// The card's next request, with its answer channel.
fn next(card: Option<Handle>) -> Option<(alloc::vec::Vec<u8>, Option<Handle>)> {
    let card = card?;
    if !matches!(taaj::poll(&[card]), Ok(Some(_))) {
        return None;
    }
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let (n, given) = taaj::receive(card, &mut message, &mut handles).ok()?;
    for &extra in handles.iter().take(given).skip(1) {
        let _ = taaj::close(extra);
    }
    Some((message[..n].to_vec(), (given >= 1).then(|| handles[0])))
}
