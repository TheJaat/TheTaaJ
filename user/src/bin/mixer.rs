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
//! Startup handles: 0, the cards channel (receive: init's CARD
//! messages, each a card's name and its requests); 1, the programs'
//! requests (receive). (Before k240-switch-1, 0 was the one card's
//! requests.)
//!
//! **Pace** (K239). The card's: the sum goes to the driver a block
//! (`BLOCK_FRAMES`, 2.5 ms since audio-k239-k242-1; 5 before) at a
//! time, one block in flight - the driver answers a SAMPLES once the
//! card has room for it within its lead (two of the card's segments and
//! its FIFO: 6.7 ms on QEMU's HD Audio, `hda::Player::shortest_lead`;
//! 10 ms with k239-lead-1), at the card's interrupt; the answer wakes
//! this program, which mixes the next block then. So a new sound waits
//! here for at most a block, and in the card's ring for the lead.
//! A program that streams (a game, a synth) can hold its own queue here
//! short too: PACE (audio-k239-k242-1) - its SAMPLES is answered once
//! its queue is under the pace, which is its cue to write the next; and
//! DELAY says how far ahead of the card its next sample is.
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
//!
//! **Channels** (K242's surround, audio-k239-k242-1). The sum has the
//! card's channels: the card is STARTed at 7.1, 5.1, four channels or
//! two - the first it takes (a driver that cannot says UNSUPPORTED, or
//! BAD_REQUEST if it is from before layouts), the last that worked
//! tried first next time. Each stream is folded to the card's layout as
//! it comes (`hda::mix::DownMix`: ITU-R BS.775's down-mix, a stream of
//! the card's layout passed as it is), so a 7.1 film on a stereo card
//! costs what a stereo one does, and on a 5.1 card keeps its centre and
//! surrounds. A program says its layout in START's ten bytes; without
//! it, its channels are the WAVE order's (`Layout::default_for`). When
//! the sound moves to a card of other channels (K240), what is queued is
//! folded to the new card's.
//!
//! **Cards** (K240, k240-switch-1). init gives this program every
//! sound card there may be, on its cards channel, by name: the built-in
//! one (`hda`, or `virtio-sound` on AArch64's and RISC-V's `virt`), a
//! USB speaker's driver (`usbaudio`), a Bluetooth headset's card
//! (`bluetooth.audio`, btd's). The sum goes to one of them, chosen by
//! `hda::cards::Outputs`'s rules: the chosen card (CHOOSE, kept in
//! settingsd's `audio.output` and put here by `volumed`) while it is
//! there, else the first card there. A removable card is asked PRESENT
//! once a second. When the card changes - chosen, unplugged, refusing
//! the sound - what is playing moves to the new one: the old one is
//! STOPped, the new one STARTed at the mixer's format, and the next
//! block goes there. A program notices nothing but a gap of the old
//! card's lead (about 10 ms); each card's driver makes the mixer's 48
//! kHz its own rate (usbaudio and btd resample, as before). A card
//! plugged in does not take the sound unless it is the chosen one, or
//! the choice says `follow`. CARDS lists them (`sound`). Recording goes
//! to the card the sound goes to if it has a way in, else to the first
//! card there that has.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use abi::audio;
use hda::cards::{Outputs, Presence};
use hda::mix::{self, DownMix, Format, Layout, Queue, Resampler, CARD_BITS, RATE, TICK_FRAMES};
use taaj::{println, Error, Handle};

taaj::program!(main);

/// The sum goes to the driver in blocks of this many frames: 2.5 ms
/// (audio-k239-k242-1: 5 ms before) - about a segment of the card's
/// ring (`hda::SEGMENT_US`), so that each of the card's interrupts finds
/// the next block already with the driver, and a new sound waits here
/// for at most 2.5 ms before it is mixed.
const BLOCK_FRAMES: usize = TICK_FRAMES / 4;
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
/// The layouts a card is asked for, the most channels first
/// (audio-k239-k242-1): the sum has the first it takes.
const CARD_LAYOUTS: [Layout; 4] = [Layout::SURROUND_71, Layout::SURROUND_51, Layout::QUAD, Layout::STEREO];
// START's layout bits are WAVE's channel mask in both: kept the same.
const _: () = assert!(audio::LAYOUT_71 == Layout::SURROUND_71.0 && audio::LAYOUT_51 == Layout::SURROUND_51.0);
const _: () = assert!(audio::SPEAKER_SR == mix::speaker::SR && audio::SPEAKER_BC == mix::speaker::BC && audio::SPEAKERS_KNOWN == mix::speaker::KNOWN);

/// How long the driver may take to answer, in ticks (a DRAIN waits for
/// the card's ring: under 8 s).
const PATIENCE: u64 = 1000;

struct Session {
    /// Its channel; None for the shared one.
    channel: Option<Handle>,
    number: u32,
    /// Started (START): its sound made the mixer's.
    resampler: Option<Resampler>,
    /// Its sound, made the mixer's rate and the card's channels.
    queue: Queue,
    /// Its queue held to this many frames (PACE, audio-k239-k242-1);
    /// None: `QUEUE_MOST`.
    pace: Option<usize>,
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
    /// What of it the card has played (POSITION, audio-k239-k242-1),
    /// its START rate, and the card's underruns when it STARTed.
    played: mix::Played,
    rate: u32,
    card_underruns_at: u64,
}

impl Session {
    fn new(channel: Option<Handle>, number: u32, channels: usize) -> Session {
        Session { channel, number, resampler: None, queue: Queue::new(channels), pace: None, waiting: None, draining: None, ends_at: None, joined: false, level: mix::LEVEL_MAX, muted: false, came: None, played: mix::Played::new(), rate: RATE, card_underruns_at: 0 }
    }

    /// The most it queues before its SAMPLES waits: its pace, or
    /// QUEUE_MOST.
    fn most(&self) -> usize {
        self.pace.unwrap_or(QUEUE_MOST)
    }

    fn playing(&self) -> bool {
        self.resampler.is_some()
    }

    /// In the sum now: joined, or joining - a lead's worth is queued,
    /// or all of it (draining).
    fn mixed(&mut self) -> bool {
        if self.playing() && !self.joined {
            // A paced stream joins with its pace queued: it never holds
            // more (audio-k239-k242-1).
            self.joined = self.draining.is_some() || self.queue.len() >= JOIN_FRAMES.min(self.most());
        }
        self.playing() && self.joined
    }

    /// Ended: the queue dropped, every held answer given.
    fn end(&mut self, status: u8) {
        // POSITION's count: a sound drained and heard to its end is all
        // played; one stopped or cut off stands where it was.
        if status == audio::OK && self.draining.is_some() && self.playing() {
            self.played.all_heard();
        } else {
            self.played.stop();
        }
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

/// One request to a driver (`to`); its whole answer into `reply` (its
/// length), or the error.
fn ask(to: Handle, request: &[u8], reply: &mut [u8]) -> Result<usize, Error> {
    let (answer, theirs) = taaj::channel_create()?;
    if let Err(error) = taaj::send(to, request, &[theirs]) {
        let _ = (taaj::close(theirs), taaj::close(answer));
        return Err(error);
    }
    let got = taaj::receive_until(answer, reply, &mut [], taaj::ticks() + PATIENCE);
    let _ = taaj::close(answer);
    got.map(|(n, _)| n)
}

/// The driver the sum goes to, and where the sum is.
struct Card {
    /// The requests of the card the sound goes to now (K240: one of
    /// `Cards`'s); None while no card is there.
    driver: Option<Handle>,
    /// The driver has been STARTed at the mixer's format.
    started: bool,
    /// Its sample size: the first of `CARD_BITS` it took (K242).
    bits: u8,
    /// Its channels: the first of `CARD_LAYOUTS` it took
    /// (audio-k239-k242-1) - the sum's.
    layout: Layout,
    /// What it took the last time, tried first the next (so a stereo
    /// card is not asked for 7.1 at every sound); forgotten when the
    /// sound moves to another card.
    known: Option<(Layout, u8)>,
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
    /// When that answer came (monotonic ns), and the frames of the block
    /// in flight: DELAY's reckoning (audio-k239-k242-1).
    ahead_at: u64,
    in_flight_frames: u64,
    /// The whole sound's volume (K237): 0 to 100, and muted. Not kept
    /// when the service ends: a restarted mixer is at full volume, as
    /// at boot (keeping it is the settings service's, K121, later).
    level: u8,
    muted: bool,
    /// The driver's underruns since the service began (POSITION): its
    /// SAMPLES answer says its count since START, `driver_underruns`
    /// the last it said.
    underruns: u64,
    driver_underruns: u32,
}

impl Card {
    /// One request to the driver; its whole answer into `reply` (its
    /// length), or the error.
    fn ask(&self, request: &[u8], reply: &mut [u8]) -> Result<usize, Error> {
        ask(self.driver.ok_or(Error::NotFound)?, request, reply)
    }

    /// A request whose answer is a status alone: OK, or what it was.
    fn tell(&self, request: &[u8]) -> u8 {
        let mut reply = [0u8; 160];
        match self.ask(request, &mut reply) {
            Ok(n) if n >= 1 => reply[0],
            _ => audio::DEVICE,
        }
    }

    /// STARTs the driver at the mixer's rate, with the most channels it
    /// takes (audio-k239-k242-1: 7.1, 5.1, four, two) and 24 bits in 32
    /// if it takes them, else 16 (a driver that does not know the sixth
    /// byte - or a card of 16 bits - says UNSUPPORTED or BAD_REQUEST, and
    /// 16 is asked for in the old five bytes; stereo in START's old
    /// bytes, as before layouts). What worked last is asked first.
    fn start(&mut self) -> u8 {
        if self.started {
            return audio::OK;
        }
        let mut tries: Vec<(Layout, u8)> = self.known.into_iter().collect();
        for layout in CARD_LAYOUTS {
            for bits in CARD_BITS {
                if self.known != Some((layout, bits)) {
                    tries.push((layout, bits));
                }
            }
        }
        let mut status = audio::UNSUPPORTED;
        for (layout, bits) in tries {
            let Some(format) = Format::with_layout(RATE, layout.channels() as u8, bits, layout.0) else { continue };
            let mut payload = [0u8; 10];
            let n = format.card_start_payload(&mut payload);
            let mut request = [0u8; 11];
            request[0] = audio::START;
            request[1..=n].copy_from_slice(&payload[..n]);
            status = self.tell(&request[..=n]);
            if status == audio::OK {
                if self.known != Some((layout, bits)) && layout != Layout::STEREO {
                    println!("[mixer] the card takes {} channels (layout {:#x}): every stream is folded to them", layout.channels(), layout.0);
                }
                self.bits = bits;
                self.layout = layout;
                self.known = Some((layout, bits));
                break;
            }
            if status != audio::UNSUPPORTED && status != audio::BAD_REQUEST {
                break;
            }
        }
        self.started = status == audio::OK;
        // The driver counts its underruns from its START.
        self.driver_underruns = 0;
        // A new sound on the card: the noise shaper's memory of the last
        // one forgotten (noise-shape-1), so it starts from nothing.
        if self.started {
            self.dither.reset();
        }
        status
    }

    /// The bytes a frame of the sum takes on the card.
    fn frame_bytes(&self) -> usize {
        mix::card_frame_bytes_n(self.bits, self.layout.channels())
    }

    /// Frames between a sample sent now by a stream whose queue holds
    /// `queued` and its being read by the card (DELAY): the queue, the
    /// block in flight, and what was ahead of the card at the last
    /// answer less the time since.
    fn delay(&self, queued: usize) -> u64 {
        let since = taaj::monotonic_ns().saturating_sub(self.ahead_at);
        let played = since.saturating_mul(u64::from(RATE)) / 1_000_000_000;
        let in_flight = if self.in_flight.is_some() { self.in_flight_frames } else { 0 };
        queued as u64 + in_flight + if self.flowing { self.ahead.saturating_sub(played) } else { 0 }
    }

    /// A block of the sum to the driver, not waiting for its answer
    /// (`landed` takes it).
    fn send(&mut self, request: &[u8]) -> Result<(), Error> {
        let driver = self.driver.ok_or(Error::NotFound)?;
        let (answer, theirs) = taaj::channel_create()?;
        if let Err(error) = taaj::send(driver, request, &[theirs]) {
            let _ = (taaj::close(theirs), taaj::close(answer));
            return Err(error);
        }
        self.in_flight = Some(answer);
        self.in_flight_frames = ((request.len() - 1) / self.frame_bytes().max(1)) as u64;
        Ok(())
    }

    /// The block in flight answered: its status (waiting for it, if it
    /// has not come). OK when nothing was in flight.
    fn landed(&mut self) -> u8 {
        let Some(answer) = self.in_flight.take() else { return audio::OK };
        // Status, what is ahead, the underruns (audio-k239-k242-1).
        let mut reply = [0u8; 9];
        let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + PATIENCE);
        let _ = taaj::close(answer);
        match got {
            Ok((n, _)) if n >= 1 => {
                if n >= 5 {
                    self.ahead = u64::from(u32::from_le_bytes([reply[1], reply[2], reply[3], reply[4]])) / self.frame_bytes() as u64;
                    self.ahead_at = taaj::monotonic_ns();
                }
                // Its underruns since START (audio-k239-k242-1; a driver
                // from before says only the five bytes).
                if n >= 9 {
                    let count = u32::from_le_bytes([reply[5], reply[6], reply[7], reply[8]]);
                    self.underruns += u64::from(count.checked_sub(self.driver_underruns).unwrap_or(count));
                    self.driver_underruns = count;
                }
                reply[0]
            }
            _ => audio::DEVICE,
        }
    }

    /// The frame of the sum being heard now, to the frame the card's
    /// position reporting allows (POSITION): `heard`'s, without the
    /// block in flight, and the card's playing since the last answer.
    fn heard_now(&self) -> u64 {
        if !self.flowing {
            return self.sent;
        }
        let in_flight = if self.in_flight.is_some() { self.in_flight_frames } else { 0 };
        mix::heard_now(self.sent, in_flight, self.ahead, taaj::monotonic_ns().saturating_sub(self.ahead_at))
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

    /// The sum goes to `to` from its next block (K240): the old card's
    /// block in flight landed and the old card stopped - what was in its
    /// lead is not heard, the switch's gap - and the new one STARTed by
    /// the next `pump`. `sent` goes on, so a draining stream's end is
    /// still counted in the same frames; nothing is ahead on the new
    /// card yet.
    fn switch(&mut self, to: Option<Handle>) {
        if self.driver == to {
            return;
        }
        let _ = self.landed();
        if self.started {
            let _ = self.tell(&[audio::STOP]);
        }
        self.started = false;
        self.ahead = 0;
        self.driver = to;
        // Another card: its formats are its own.
        self.known = None;
    }
}

/// The card STARTed (`Card::start`); if it took other channels than the
/// sum had (a card switched to, K240), every stream's queue and filter
/// folded to its layout (audio-k239-k242-1).
fn start_card(card: &mut Card, sessions: &mut [Session]) -> u8 {
    let before = card.layout;
    let status = card.start();
    if status == audio::OK && card.layout != before {
        let fold = DownMix::new(before, card.layout);
        for s in sessions.iter_mut() {
            s.queue.remap(&fold);
            if let Some(resampler) = s.resampler.as_mut() {
                resampler.set_output(card.layout);
            }
        }
    }
    status
}

/// How often a removable card is asked PRESENT, in ticks: a speaker
/// plugged in is used (if chosen) within a second, and a second of
/// asking costs a message each.
const PROBE_TICKS: u64 = abi::TICKS_PER_SECOND;

/// How long a START with no card there waits for the removable cards'
/// PRESENT (`Cards::confirm`), in ticks: a driver that is running
/// answers in well under a millisecond; one that has not started yet
/// (usbaudio before usb hands it the bus) is not waited for longer.
const CONFIRM_TICKS: u64 = abi::TICKS_PER_SECOND / 10;

/// The cards init gave (K240, k240-switch-1): `outputs` chooses among
/// them; their requests and their PRESENT in flight, by the same index.
struct Cards {
    outputs: Outputs,
    handles: Vec<Handle>,
    probes: Vec<Option<Handle>>,
    /// When the removable cards are next asked.
    probe_at: u64,
    /// init's channel: more cards may come on it (a headset's).
    channel: Option<Handle>,
    /// The card RECORD went to: TAKE and RECORD_STOP go there too.
    recording: Option<Handle>,
}

impl Cards {
    /// A CARD message from init: its card added (its handle closed if
    /// it is not one: a bad name, one given already, too many).
    fn take(&mut self, message: &[u8], handle: Option<Handle>) {
        let added = match (message.split_first(), handle) {
            (Some((&kind, name)), Some(handle)) if kind <= audio::CARD_REMOVABLE && audio::card_name_ok(name) => {
                let name = core::str::from_utf8(name).unwrap_or("?");
                let added = self.outputs.add(name, kind == audio::CARD_REMOVABLE).is_some();
                if added {
                    self.handles.push(handle);
                    self.probes.push(None);
                    println!("[mixer] card {}: {name}{}", self.handles.len() - 1, if kind == audio::CARD_REMOVABLE { " (removable)" } else { "" });
                    // Asked at once, not a second later.
                    self.probe_at = 0;
                }
                added
            }
            _ => false,
        };
        if !added {
            if let Some(handle) = handle {
                let _ = taaj::close(handle);
            }
            println!("[mixer] a card that is not one was offered: not used");
        }
    }

    /// The card the sound should go to now, as `outputs` says.
    fn wanted(&self) -> Option<Handle> {
        self.outputs.current().map(|index| self.handles[index])
    }

    fn name(&self, index: Option<usize>) -> &str {
        index.map_or("no card", |i| self.outputs.cards()[i].name.as_str())
    }

    /// Each removable card asked PRESENT, if its last answer came and
    /// its time is due: the answer comes on a channel of its own, waited
    /// on with the rest (a driver that has not started yet - usbaudio
    /// before usb hands it the bus - keeps it unanswered, and the mixer
    /// never waits for it).
    fn probe(&mut self) {
        let now = taaj::ticks();
        if now < self.probe_at {
            return;
        }
        self.probe_at = now + PROBE_TICKS;
        for index in 0..self.handles.len() {
            if !self.outputs.cards()[index].removable || self.probes[index].is_some() {
                continue;
            }
            let Ok((answer, theirs)) = taaj::channel_create() else { return };
            match taaj::send(self.handles[index], &[audio::PRESENT], &[theirs]) {
                Ok(()) => self.probes[index] = Some(answer),
                Err(_) => {
                    // Its driver is gone (a closed channel): so is the card.
                    let _ = (taaj::close(theirs), taaj::close(answer));
                    self.outputs.presence(index, Presence::Absent);
                }
            }
        }
    }

    /// No card is there and a sound wants one (audio-k239-k242-1, bug
    /// 11): the removable cards asked PRESENT now - their answers
    /// waited for, `CONFIRM_TICKS` at most - not at the next probe.
    /// A speaker that came after the last probe is used by this START,
    /// not refused (usbaudio64-test: `beep` typed within the second
    /// after usbaudio began; the mixer's probe of before it had said
    /// not there, and the first beep got DEVICE).
    fn confirm(&mut self) {
        self.probe_at = 0;
        self.probe();
        let deadline = taaj::ticks() + CONFIRM_TICKS;
        loop {
            let waiting: Vec<Handle> = self.probes.iter().flatten().copied().collect();
            if waiting.is_empty() {
                return;
            }
            match taaj::object_wait_until(&waiting, deadline) {
                Ok(Some(index)) => {
                    self.probed(waiting[index]);
                }
                _ => return,
            }
        }
    }

    /// The PRESENT answer on `channel` came, if it is one of theirs:
    /// true then.
    fn probed(&mut self, channel: Handle) -> bool {
        let Some(index) = self.probes.iter().position(|p| *p == Some(channel)) else { return false };
        self.probes[index] = None;
        let mut reply = [0u8; 8];
        let presence = match taaj::receive(channel, &mut reply, &mut []) {
            Ok((2.., _)) if reply[0] == audio::OK => if reply[1] == 1 { Presence::Present } else { Presence::Absent },
            // A driver from before PRESENT: it does not say.
            Ok((1.., _)) if reply[0] == audio::BAD_REQUEST => Presence::Unknown,
            _ => Presence::Absent,
        };
        let _ = taaj::close(channel);
        let card = &self.outputs.cards()[index];
        if card.presence != presence {
            let said = match presence {
                Presence::Present => "is there",
                Presence::Absent => "is not there",
                Presence::Unknown => "does not say whether it is there (a driver from before PRESENT): used only when chosen",
            };
            println!("[mixer] {} {said}", card.name);
        }
        self.outputs.presence(index, presence);
        true
    }

    /// CARDS's answer: the choice, then every card with its flags.
    fn list(&self) -> Vec<u8> {
        let mut out = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        out[0] = audio::OK;
        let mut n = 1 + audio::Cards::encode_head(self.outputs.follow(), self.outputs.chosen().unwrap_or(""), &mut out[1..]).unwrap_or(0);
        for (index, card) in self.outputs.cards().iter().enumerate() {
            let mut flags = 0;
            if card.presence == Presence::Present && !card.failed {
                flags |= audio::CARD_PRESENT;
            }
            if self.outputs.current() == Some(index) {
                flags |= audio::CARD_PLAYING;
            }
            if card.removable {
                flags |= audio::CARD_IS_REMOVABLE;
            }
            n += audio::Cards::encode_card(flags, &card.name, &mut out[n..]).unwrap_or(0);
        }
        out.truncate(n);
        out
    }
}

/// The sum moved to the card `cards` wants, if it is not the one it
/// goes to (K240): said, with the streams it moves. No card at all:
/// every stream ended, as when the one card refused before.
fn follow_cards(card: &mut Card, cards: &Cards, sessions: &mut [Session], was: Option<usize>) {
    let to = cards.wanted();
    if card.driver == to {
        return;
    }
    let playing = sessions.iter().filter(|s| s.playing()).count();
    println!("[mixer] the sound goes to {} (was {}): {playing} stream(s) moved", cards.name(cards.outputs.current()), cards.name(was));
    card.switch(to);
    if to.is_none() {
        for s in sessions.iter_mut() {
            s.end(audio::DEVICE);
        }
        card.finish(false);
    }
}

/// The card the sound goes to refused it (DEVICE, or its channel
/// closed): the next one takes it, if there is one.
fn refused(card: &mut Card, cards: &mut Cards, sessions: &mut [Session]) {
    let was = cards.outputs.current();
    println!("[mixer] {} did not take the sound", cards.name(was));
    if let Some(index) = was {
        cards.outputs.failed(index);
    }
    // The block in flight was the old card's: not waited for again.
    if let Some(answer) = card.in_flight.take() {
        let _ = taaj::close(answer);
    }
    // Its STOP is not sent: it refused already.
    card.started = false;
    if cards.outputs.current().is_some() && cards.outputs.current() == was {
        // No other card: the built-in one is the last resort, asked
        // again by the next sound - this one ends, as before K240.
        println!("[mixer] no other card: every stream stopped");
        for s in sessions.iter_mut() {
            s.end(audio::DEVICE);
        }
        card.finish(false);
        return;
    }
    follow_cards(card, cards, sessions, was);
}

/// Mixes and sends the next block, if the last has been answered;
/// answers what is held.
fn pump(card: &mut Card, cards: &mut Cards, sessions: &mut [Session]) {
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
        // The card the sound goes to STARTed, if it has not been: a
        // card switched to (K240) is started here, with the next block.
        if !card.started && start_card(card, sessions) != audio::OK {
            refused(card, cards, sessions);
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
        let size = card.frame_bytes();
        let channels = card.layout.channels();
        let mut message = [0u8; 1 + 4 * mix::CHANNELS_MAX as usize * BLOCK_FRAMES];
        message[0] = audio::SAMPLES;
        let master = mix::gain(card.level, card.muted);
        // Each stream's queue before the block: what it gives to it is
        // POSITION's (audio-k239-k242-1).
        let before: Vec<Option<usize>> = sessions.iter_mut().map(|s| s.mixed().then_some(s.queue.len())).collect();
        mix::mix_queues(
            sessions.iter_mut().filter_map(|s| {
                let gain = mix::gain(s.level, s.muted);
                s.mixed().then_some((&mut s.queue, gain))
            }),
            frames,
            channels,
            master,
            card.bits,
            &mut card.dither,
            &mut message[1..],
        );
        if card.send(&message[..=size * frames]).is_err() {
            // Its driver gone: the block to the next card, if there is
            // one (K240); else every stream ended, as before.
            refused(card, cards, sessions);
            return;
        }
        for (s, before) in sessions.iter_mut().zip(before) {
            if let Some(before) = before {
                let taken = before.saturating_sub(s.queue.len()) as u64;
                s.played.mixed(card.sent, taken, frames as u64, s.draining.is_none());
            }
        }
        card.sent += frames as u64;
        // What has been heard is not kept: each stream's blocks pruned.
        let now = card.heard_now();
        for s in sessions.iter_mut().filter(|s| s.playing()) {
            s.played.at(now);
        }
        // A draining sound mixed to its end: it ends at this frame.
        for s in sessions.iter_mut().filter(|s| s.draining.is_some() && s.queue.is_empty() && s.ends_at.is_none()) {
            s.ends_at = Some(card.sent);
        }
    }
    let heard = card.heard();
    for s in sessions.iter_mut() {
        // Room again: the held SAMPLES answered - a paced stream's cue
        // to write its next (audio-k239-k242-1).
        if s.queue.len() < s.most() {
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
fn serve(card: &mut Card, cards: &mut Cards, sessions: &mut [Session], n: usize, request: &[u8], reply: Option<Handle>) {
    let give = |status: u8| {
        if let Some(to) = reply {
            answer(to, &[status]);
        }
    };
    match request.split_first() {
        Some((&audio::START, payload)) if matches!(payload.len(), 5 | 6 | 10) => {
            // Any rate from 1 Hz to 192 kHz, 1 to 8 channels, 16, 24 or
            // 32 bits (K242: before, only the rates the HD Audio card
            // takes, one or two channels, 16 bits), and its channels'
            // speakers (audio-k239-k242-1: ten bytes).
            let Some(format) = Format::from_start(payload) else { return give(audio::UNSUPPORTED) };
            if Resampler::of(format, RATE).is_none() {
                return give(audio::UNSUPPORTED);
            }
            let (rate, channels) = (format.rate, format.channels);
            // No card there: the removable ones asked now (bug 11).
            if card.driver.is_none() && cards.outputs.cards().iter().any(|c| c.removable) {
                let was = card_index(card, cards);
                cards.confirm();
                follow_cards(card, cards, sessions, was);
            }
            // The card the sound goes to; if it refuses, the next (K240)
            // - each at most once, since a refusal is kept.
            let mut status = start_card(card, sessions);
            for _ in 0..hda::cards::CARDS_MAX {
                if status == audio::OK || card.driver.is_none() {
                    break;
                }
                let before = card.driver;
                refused(card, cards, sessions);
                if card.driver == before {
                    break;
                }
                status = start_card(card, sessions);
            }
            if status != audio::OK {
                return give(if card.driver.is_none() { audio::DEVICE } else { status });
            }
            let s = &mut sessions[n];
            s.end(audio::OK);
            // POSITION counts from here.
            s.played = mix::Played::new();
            s.rate = rate;
            s.card_underruns_at = card.underruns;
            // Made the card's channels as it comes (now the card has said
            // which it takes).
            s.resampler = Resampler::to_layout(format, RATE, card.layout);
            s.queue = Queue::new(card.layout.channels());
            let others = sessions.iter().filter(|s| s.playing()).count() - 1;
            let bits = if format.bits == 16 { alloc::string::String::new() } else { alloc::format!(", {}-bit", format.bits) };
            let layout = if Layout::default_for(channels) == Some(format.layout) { alloc::string::String::new() } else { alloc::format!(", layout {:#x}", format.layout.0) };
            println!("[mixer] stream {}: {rate} Hz, {channels} channel(s){bits}{layout}{}", sessions[n].number, if others > 0 { ", with others playing" } else { "" });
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
            resampler.push_queue(samples, &mut s.queue);
            // A second SAMPLES while one is held (a program that does not
            // wait for its answers): the first is answered now.
            if let Some(held) = s.waiting.take() {
                answer(held, &[audio::OK]);
            }
            if s.queue.len() < s.most() {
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
            resampler.finish_queue(&mut s.queue);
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
        // K239 (audio-k239-k242-1): the session's queue held to `ms`.
        Some((&audio::PACE, &[ms])) => {
            let s = &mut sessions[n];
            s.pace = (ms > 0).then(|| (usize::from(ms) * RATE as usize / 1000).max(1));
            // Shorter now: a SAMPLES held for room may be answered at the
            // next block; longer: at once.
            if s.queue.len() < s.most() {
                if let Some(held) = s.waiting.take() {
                    answer(held, &[audio::OK]);
                }
            }
            give(audio::OK)
        }
        // How far ahead of the card this session's next sample is.
        Some((&audio::DELAY, [])) => {
            let frames = u32::try_from(card.delay(sessions[n].queue.len())).unwrap_or(u32::MAX);
            if let Some(to) = reply {
                let [a, b, c, d] = frames.to_le_bytes();
                answer(to, &[audio::OK, a, b, c, d]);
            }
        }
        // How much of this session the card has played (vplay's clock:
        // TheJat-WSL's mail 464), its gaps, and the card's underruns.
        Some((&audio::POSITION, [])) => {
            let now = card.heard_now();
            let s = &mut sessions[n];
            let position = audio::Position {
                played: mix::stream_frames(s.played.at(now), s.rate),
                gaps: s.played.gaps,
                card_underruns: u32::try_from(card.underruns.saturating_sub(s.card_underruns_at)).unwrap_or(u32::MAX),
            };
            if let Some(to) = reply {
                let mut out = [0u8; 1 + audio::Position::BYTES];
                out[1..].copy_from_slice(&position.encode());
                answer(to, &out);
            }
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
        // The cards (K240): listed, and one chosen.
        Some((&audio::CARDS, [])) => {
            if let Some(to) = reply {
                answer(to, &cards.list());
            }
        }
        Some((&audio::CHOOSE, [follow, name @ ..])) if *follow <= 1 && (name.is_empty() || audio::card_name_ok(name)) => {
            let name = core::str::from_utf8(name).ok().filter(|n| !n.is_empty());
            let was = cards.outputs.current();
            cards.outputs.choose(name, *follow == 1);
            println!("[mixer] the card chosen: {}{}", name.unwrap_or("automatic"), if *follow == 1 { ", a card plugged in takes over" } else { "" });
            follow_cards(card, cards, sessions, was);
            give(audio::OK)
        }
        // Recording (K48; K240): from the card the sound goes to if it
        // has a way in, else from the first card there that has - a USB
        // headset's microphone with its speaker, the built-in one's
        // otherwise. TAKE and RECORD_STOP go where RECORD went.
        Some((&audio::RECORD, _)) => {
            let mut order: Vec<Handle> = card.driver.into_iter().collect();
            for (index, c) in cards.outputs.cards().iter().enumerate() {
                if c.presence == Presence::Present && !c.failed && !order.contains(&cards.handles[index]) {
                    order.push(cards.handles[index]);
                }
            }
            let mut answer_bytes = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
            let mut n = 0;
            answer_bytes[0] = audio::NO_INPUT;
            for to in order {
                n = ask(to, request, &mut answer_bytes).unwrap_or(0);
                if n >= 1 && answer_bytes[0] == audio::OK {
                    cards.recording = Some(to);
                    break;
                }
                if !(n >= 1 && answer_bytes[0] == audio::NO_INPUT) {
                    break;
                }
            }
            if n == 0 {
                answer_bytes[0] = audio::DEVICE;
            }
            if let Some(to) = reply {
                answer(to, &answer_bytes[..n.max(1)]);
            }
        }
        // The card's own: INFO, the rest of recording, LATENCY
        // (k239-lead-1). INFO with no card there: the first card's (a
        // USB speaker's driver says none is plugged in).
        Some((&(audio::INFO | audio::TAKE | audio::RECORD_STOP | audio::LATENCY), _)) => {
            let recording = matches!(request[0], audio::TAKE | audio::RECORD_STOP);
            let to = if recording { cards.recording.or(card.driver) } else { card.driver.or(cards.handles.first().copied()) };
            if request[0] == audio::RECORD_STOP {
                cards.recording = None;
            }
            let mut answer_bytes = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
            let n = to.and_then(|to| ask(to, request, &mut answer_bytes).ok()).unwrap_or_else(|| {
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
    let (Some(cards_channel), Some(requests)) = (taaj::startup_handle(0), taaj::startup_handle(1)) else {
        println!("[mixer] started without its cards or its requests");
        return 1;
    };
    let mut card = Card { driver: None, started: false, bits: 16, layout: Layout::STEREO, known: None, flowing: false, sent: 0, in_flight: None, dither: mix::Dither::new(), ahead: 0, ahead_at: 0, in_flight_frames: 0, level: mix::LEVEL_MAX, muted: false, underruns: 0, driver_underruns: 0 };
    let mut cards = Cards { outputs: Outputs::new(), handles: Vec::new(), probes: Vec::new(), probe_at: 0, channel: Some(cards_channel), recording: None };
    // The shared session first, always there.
    let mut sessions: Vec<Session> = alloc::vec![Session::new(None, 0, 2)];
    let mut next_number = 1;
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    println!("[mixer] {} Hz stereo, 24-bit, up to {} streams at once", RATE, SESSIONS_MAX - 1);
    // The cards init gave before starting this program, before the first
    // request: a START finds its card.
    while let Ok(Some(_)) = taaj::poll(&[cards_channel]) {
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        match taaj::receive(cards_channel, &mut message, &mut handles) {
            Ok((length, count)) => {
                for &extra in handles.iter().take(count).skip(1) {
                    let _ = taaj::close(extra);
                }
                cards.take(&message[..length], (count >= 1).then(|| handles[0]));
            }
            Err(_) => break,
        }
    }
    follow_cards(&mut card, &cards, &mut sessions, None);
    loop {
        let busy = sessions.iter().any(|s| s.playing());
        cards.probe();
        let was = card_index(&card, &cards);
        follow_cards(&mut card, &cards, &mut sessions, was);
        let deadline = if busy { taaj::ticks() + 1 } else if cards.outputs.cards().iter().any(|c| c.removable) { cards.probe_at } else { u64::MAX };
        let mut watched: Vec<Handle> = alloc::vec![requests];
        watched.extend(sessions.iter().filter_map(|s| s.channel));
        let programs = watched.len();
        // Then init's cards channel and the PRESENT answers (K240).
        watched.extend(cards.channel);
        watched.extend(cards.probes.iter().flatten());
        // Last: the driver's answer to the block in flight - room on the
        // card for the next (K239).
        watched.extend(card.in_flight);
        let ready = match taaj::object_wait_until(&watched, deadline) {
            Ok(ready) => ready,
            Err(_) => return 0,
        };
        if ready.is_some_and(|index| card.in_flight == Some(watched[index])) {
            if card.landed() != audio::OK {
                // The card refused the block (a speaker unplugged): the
                // sound to the next card, if there is one (K240).
                refused(&mut card, &mut cards, &mut sessions);
            }
        } else if let Some(index) = ready.filter(|&index| index >= programs) {
            let channel = watched[index];
            let was = card_index(&card, &cards);
            if !cards.probed(channel) {
                // init's cards channel: a card more, or init gone (it
                // keeps the channel; an init started again finds it).
                let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                match taaj::receive(channel, &mut message, &mut handles) {
                    Ok((length, count)) => {
                        for &extra in handles.iter().take(count).skip(1) {
                            let _ = taaj::close(extra);
                        }
                        cards.take(&message[..length], (count >= 1).then(|| handles[0]));
                    }
                    Err(Error::PeerClosed) => {
                        let _ = taaj::close(channel);
                        cards.channel = None;
                    }
                    Err(_) => {}
                }
            }
            follow_cards(&mut card, &cards, &mut sessions, was);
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
                            sessions.push(Session::new(Some(handles[1]), next_number, card.layout.channels()));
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
                        serve(&mut card, &mut cards, &mut sessions, n, request, reply);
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
        pump(&mut card, &mut cards, &mut sessions);
    }
}

/// The index of the card the sum goes to now (for what is said when it
/// moves).
fn card_index(card: &Card, cards: &Cards) -> Option<usize> {
    card.driver.and_then(|driver| cards.handles.iter().position(|&h| h == driver))
}
