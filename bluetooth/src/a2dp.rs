//! A2DP's source (Advanced Audio Distribution Profile 1.3; k219-a2dp-1,
//! K219): what makes a paired headset play this host's sound. As `hidp`
//! is for keyboards, it does no I/O: L2CAP's channels are the caller's
//! (`l2cap::Engine`), asked for with `Out::Connect` and given back with
//! `opened`, `data` and `closed`; time comes in as ms.
//!
//! On a link that pairing (or a bond) made at least encrypted (AVDTP's
//! floor: `l2cap::floor`), `Source`, the initiator:
//!
//! 1. opens AVDTP's signalling channel (PSM 0x0019) - or takes the one
//!    the headset opened itself;
//! 2. DISCOVERs its stream end points, and of each audio sink not in use
//!    asks its capabilities (GET_CAPABILITIES), until one takes SBC;
//! 3. chooses SBC's configuration (`avdtp::Sbc::choose`: 48 kHz or
//!    44.1, joint stereo, 16 blocks, 8 subbands, loudness, bitpool 53
//!    within the sink's range) and sets it (SET_CONFIGURATION, from this
//!    host's one source SEP, `SEID`), then OPENs the stream;
//! 4. opens the stream's own channel (a second one to PSM 0x0019): then
//!    it is ready (`Out::Ready`, the configuration and the channel's MTU)
//!    - open, not playing;
//! 5. `play` STARTs it (`Out::Started`); `pause` SUSPENDs it; `stop`
//!    CLOSEs it. The headset may START, SUSPEND, CLOSE or ABORT it
//!    itself (its play button, its power): those are accepted and said
//!    the same way. It may also DISCOVER this host and ask its
//!    capabilities: answered (one SBC source, everything SBC has).
//!
//! A command of ours unanswered for `ANSWER_MS`, a reject, a sink that
//! takes no SBC, the signalling channel closed: the stream is over
//! (`Out::Failed`), both channels closed. Only one command of ours is
//! outstanding at a time; an answer whose label or signal is not the
//! one awaited is dropped and counted.
//!
//! **Sending sound** (`Streamer`): interleaved 16-bit samples at the
//! configuration's rate are encoded (`sbc::Encoder`) a frame at a time
//! and sent as media packets (`avdtp::media`: RTP, then SBC's payload
//! header) of as many whole frames as the stream's MTU holds (at most
//! 15), each packet's timestamp its first sample. The pace is the
//! clock's (`Pace`): frames are sent as their time comes, `LEAD_MS`
//! ahead - the headset's own buffer plays them at its clock. Run dry
//! (no samples when a frame is due), the pace starts again from the
//! next samples, rather than sending a burst to catch up.

use crate::avdtp::{self, media, signal, Capabilities, Header, Kind, Sbc, Sep, SEPS_MAX};
use crate::l2cap::PSM_AVDTP;
use crate::sbc::{self, Config, Encoder};

/// This host's one stream end point: an SBC source.
pub const SEID: u8 = 1;
/// How long a command of ours waits for its answer (AVDTP's signalling
/// timer, at most 3 s).
pub const ANSWER_MS: u64 = 3000;
/// How far ahead of the clock frames are sent.
pub const LEAD_MS: u64 = 60;
/// The longest media packet built here (an L2CAP frame's payload, as
/// `l2cap::FRAME_MAX`).
pub const PACKET_MAX: usize = crate::l2cap::FRAME_MAX;
/// RTP's synchronisation source: any fixed number.
pub const SSRC: u32 = 0x5441_414A;

/// Whether a classic device's class says audio and video (major class
/// 4: headsets, headphones, speakers): what btd drives with A2DP rather
/// than as a keyboard.
pub fn is_audio_class(class: u32) -> bool {
    (class >> 8) & 0x1F == 4
}

/// Why a stream is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// No audio sink not in use among its SEPs.
    NoSink,
    /// No sink that takes SBC (with a configuration this host can make).
    NoSbc,
    /// A command of ours rejected: its signal, the error.
    Rejected { signal: u8, error: u8 },
    /// A command of ours unanswered.
    TimedOut(u8),
    /// An answer that could not be read: its signal.
    Malformed(u8),
    /// A channel was refused or closed under the stream.
    Closed,
}

/// The stream, ready.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ready {
    pub config: Config,
    /// The most the stream's channel takes in one packet.
    pub mtu: u16,
}

/// What the source asks of its caller.
#[derive(Debug, PartialEq, Eq)]
pub enum Out<'a> {
    /// Open a channel to this PSM on the link: `opened` when it is,
    /// `closed` (with CID 0) if it is refused.
    Connect(u16),
    /// A frame on channel `cid`.
    Send { cid: u16, payload: &'a [u8] },
    /// Close channel `cid` (forgotten here already).
    Disconnect(u16),
    /// Configured and open: `play` starts it.
    Ready(Ready),
    Started,
    Suspended,
    /// Closed as asked (`stop`, or the headset's CLOSE). Nothing more is
    /// said.
    Closed,
    /// Over. Nothing more is said.
    Failed(Why),
}

/// What was dropped or answered, for the log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Messages not read (fragments, too short), answers not awaited,
    /// frames on a channel not the signalling one.
    pub dropped: u32,
    /// The headset's commands answered.
    pub answered: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Idle,
    /// The signalling channel asked for.
    Connecting,
    /// A command's answer awaited (DISCOVER, GET_CAPABILITIES,
    /// SET_CONFIGURATION, OPEN).
    Agreeing,
    /// The stream's channel asked for.
    Transport,
    Open,
    Streaming,
    Over,
}

/// A command of ours, awaiting its answer.
#[derive(Clone, Copy, Debug)]
struct Waiting {
    signal: u8,
    label: u8,
    since: u64,
}

/// A2DP's source on one link.
pub struct Source {
    step: Step,
    signalling: Option<u16>,
    transport: Option<u16>,
    mtu: u16,
    label: u8,
    waiting: Option<Waiting>,
    seps: [Option<Sep>; SEPS_MAX],
    /// The sink being asked, or configured.
    remote: Option<Sep>,
    config: Option<Config>,
    counts: Counts,
}

impl Default for Source {
    fn default() -> Self {
        Self::new()
    }
}

impl Source {
    pub const fn new() -> Source {
        Source { step: Step::Idle, signalling: None, transport: None, mtu: 0, label: 0, waiting: None, seps: [None; SEPS_MAX], remote: None, config: None, counts: Counts { dropped: 0, answered: 0 } }
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    /// Open, or playing.
    pub fn is_ready(&self) -> bool {
        matches!(self.step, Step::Open | Step::Streaming)
    }

    pub fn is_streaming(&self) -> bool {
        self.step == Step::Streaming
    }

    pub fn is_over(&self) -> bool {
        self.step == Step::Over
    }

    /// The stream's channel and configuration, once ready.
    pub fn stream(&self) -> Option<(u16, Ready)> {
        match (self.transport, self.config, self.is_ready()) {
            (Some(cid), Some(config), true) => Some((cid, Ready { config, mtu: self.mtu })),
            _ => None,
        }
    }

    /// Starts: the signalling channel asked for (unless the headset has
    /// opened one: `opened` before `start` keeps it).
    pub fn start(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        if self.step != Step::Idle {
            return;
        }
        if self.signalling.is_some() {
            return self.discover(now, out);
        }
        self.step = Step::Connecting;
        out(Out::Connect(PSM_AVDTP));
    }

    fn command(&mut self, signal: u8, payload: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        let Some(cid) = self.signalling else { return };
        self.label = (self.label + 1) & 0x0F;
        let mut message = [0u8; avdtp::MESSAGE_MAX];
        let n = avdtp::write(Header { label: self.label, kind: Kind::Command, signal }, payload, &mut message);
        self.waiting = Some(Waiting { signal, label: self.label, since: now });
        out(Out::Send { cid, payload: &message[..n] });
    }

    fn discover(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        self.step = Step::Agreeing;
        self.command(signal::DISCOVER, &[], now, out);
    }

    /// Over: both channels closed, `why` said (None: closed as asked).
    fn end(&mut self, why: Option<Why>, out: &mut dyn FnMut(Out)) {
        if self.step == Step::Over {
            return;
        }
        self.step = Step::Over;
        self.waiting = None;
        for cid in [self.transport.take(), self.signalling.take()].into_iter().flatten() {
            out(Out::Disconnect(cid));
        }
        out(match why {
            Some(why) => Out::Failed(why),
            None => Out::Closed,
        });
    }

    /// A channel opened on the link (any PSM: others are not ours).
    pub fn opened(&mut self, cid: u16, psm: u16, mtu: u16, now: u64, out: &mut dyn FnMut(Out)) {
        if psm != PSM_AVDTP || self.step == Step::Over {
            return;
        }
        if self.signalling.is_none() {
            self.signalling = Some(cid);
            if self.step == Step::Connecting {
                self.discover(now, out);
            }
            return;
        }
        if self.step == Step::Transport && self.transport.is_none() {
            self.transport = Some(cid);
            self.mtu = mtu;
            self.step = Step::Open;
            if let Some(config) = self.config {
                out(Out::Ready(Ready { config, mtu }));
            }
            return;
        }
        // A third channel, or one before the stream is open: not taken.
        self.counts.dropped += 1;
        out(Out::Disconnect(cid));
    }

    /// A channel closed (CID 0: one asked for was refused).
    pub fn closed(&mut self, cid: u16, psm: u16, _now: u64, out: &mut dyn FnMut(Out)) {
        if psm != PSM_AVDTP || self.step == Step::Over {
            return;
        }
        let ours = cid == 0 && matches!(self.step, Step::Connecting | Step::Transport);
        if Some(cid) == self.signalling || Some(cid) == self.transport || ours {
            if Some(cid) == self.signalling {
                self.signalling = None;
            } else if Some(cid) == self.transport {
                self.transport = None;
            }
            self.end(Some(Why::Closed), out);
        }
    }

    /// A frame on a channel of the link.
    pub fn data(&mut self, cid: u16, payload: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        if Some(cid) != self.signalling || self.step == Step::Over {
            self.counts.dropped += u32::from(Some(cid) != self.transport);
            return;
        }
        let Ok((header, body)) = avdtp::parse(payload) else {
            self.counts.dropped += 1;
            return;
        };
        if header.kind == Kind::Command {
            return self.answer(header, body, now, out);
        }
        let Some(w) = self.waiting.filter(|w| w.label == header.label && w.signal == header.signal) else {
            self.counts.dropped += 1;
            return;
        };
        self.waiting = None;
        if header.kind != Kind::Accept {
            // A reject's error: its last byte (after a category or a
            // SEID for some signals); a general reject has none.
            let error = if header.kind == Kind::Reject { body.last().copied().unwrap_or(0) } else { 0 };
            if w.signal == signal::GET_CAPABILITIES {
                return self.next_sink(now, out);
            }
            return self.end(Some(Why::Rejected { signal: w.signal, error }), out);
        }
        match w.signal {
            signal::DISCOVER => {
                let Some((seps, count)) = avdtp::parse_seps(body) else { return self.end(Some(Why::Malformed(w.signal)), out) };
                self.seps = [None; SEPS_MAX];
                let mut kept = 0;
                for sep in seps[..count].iter().flatten().filter(|s| s.sink && s.media == avdtp::MEDIA_AUDIO && !s.in_use) {
                    self.seps[kept] = Some(*sep);
                    kept += 1;
                }
                if kept == 0 {
                    return self.end(Some(Why::NoSink), out);
                }
                self.next_sink(now, out);
            }
            signal::GET_CAPABILITIES => {
                let choice = Capabilities::parse(body).ok().filter(|c| c.transport).and_then(|c| c.sbc).and_then(|sbc| sbc.choose().map(|config| (sbc, config)));
                let (Some((sbc, config)), Some(remote)) = (choice, self.remote) else { return self.next_sink(now, out) };
                self.config = Some(config);
                let least = sbc.min_bitpool.max(2).min(config.bitpool);
                let mut payload = [0u8; 2 + 10];
                payload[0] = remote.seid << 2;
                payload[1] = SEID << 2;
                avdtp::write_sbc_capabilities(&Sbc::of(&config, (least, config.bitpool)), &mut payload[2..]);
                self.command(signal::SET_CONFIGURATION, &payload, now, out);
            }
            signal::SET_CONFIGURATION => {
                let seid = self.remote.map_or(0, |r| r.seid);
                self.command(signal::OPEN, &[seid << 2], now, out);
            }
            signal::OPEN => {
                self.step = Step::Transport;
                out(Out::Connect(PSM_AVDTP));
            }
            signal::START => {
                self.step = Step::Streaming;
                out(Out::Started);
            }
            signal::SUSPEND => {
                self.step = Step::Open;
                out(Out::Suspended);
            }
            signal::CLOSE => self.end(None, out),
            _ => self.counts.dropped += 1,
        }
    }

    /// The next sink found to ask its capabilities (they are asked in
    /// turn, the first that takes SBC kept); none left: no SBC.
    fn next_sink(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        let next = self.seps.iter_mut().find_map(Option::take);
        self.remote = next;
        match next {
            Some(sep) => self.command(signal::GET_CAPABILITIES, &[sep.seid << 2], now, out),
            None => self.end(Some(Why::NoSbc), out),
        }
    }

    /// A command of the headset's, answered.
    fn answer(&mut self, header: Header, body: &[u8], _now: u64, out: &mut dyn FnMut(Out)) {
        let Some(cid) = self.signalling else { return };
        self.counts.answered += 1;
        let ours = body.first().map(|b| b >> 2) == Some(SEID);
        let mut message = [0u8; avdtp::MESSAGE_MAX];
        let mut send = |kind: Kind, payload: &[u8], out: &mut dyn FnMut(Out)| {
            let n = avdtp::write(Header { label: header.label, kind, signal: header.signal }, payload, &mut message);
            out(Out::Send { cid, payload: &message[..n] });
        };
        match header.signal {
            signal::DISCOVER => {
                let sep = Sep { seid: SEID, in_use: self.config.is_some(), media: avdtp::MEDIA_AUDIO, sink: false };
                send(Kind::Accept, &sep.to_bytes(), out);
            }
            signal::GET_CAPABILITIES | signal::GET_ALL_CAPABILITIES if body.len() == 1 && ours => {
                let mut caps = [0u8; 10];
                let n = avdtp::write_sbc_capabilities(&Sbc::ALL, &mut caps);
                send(Kind::Accept, &caps[..n], out);
            }
            signal::GET_CAPABILITIES | signal::GET_ALL_CAPABILITIES => send(Kind::Reject, &[avdtp::error::BAD_ACP_SEID], out),
            signal::START if ours && self.step == Step::Open => {
                send(Kind::Accept, &[], out);
                self.step = Step::Streaming;
                out(Out::Started);
            }
            signal::SUSPEND if ours && self.step == Step::Streaming => {
                send(Kind::Accept, &[], out);
                self.step = Step::Open;
                out(Out::Suspended);
            }
            signal::START | signal::SUSPEND => {
                let seid = body.first().copied().unwrap_or(0) & 0xFC;
                let error = if ours { avdtp::error::BAD_STATE } else { avdtp::error::BAD_ACP_SEID };
                send(Kind::Reject, &[seid, error], out);
            }
            signal::CLOSE if ours && self.is_ready() => {
                send(Kind::Accept, &[], out);
                self.end(None, out);
            }
            signal::ABORT if ours => {
                send(Kind::Accept, &[], out);
                self.end(Some(Why::Closed), out);
            }
            // A bad ABORT is never answered (AVDTP 1.3, 8.16).
            signal::ABORT => {}
            signal::CLOSE | signal::OPEN => {
                let error = if ours { avdtp::error::BAD_STATE } else { avdtp::error::BAD_ACP_SEID };
                send(Kind::Reject, &[error], out);
            }
            // This host configures; it is not configured.
            signal::SET_CONFIGURATION | signal::RECONFIGURE => send(Kind::Reject, &[0, avdtp::error::SEP_IN_USE], out),
            signal::GET_CONFIGURATION | signal::SECURITY_CONTROL | signal::DELAY_REPORT => send(Kind::Reject, &[avdtp::error::NOT_SUPPORTED_COMMAND], out),
            _ => send(Kind::GeneralReject, &[], out),
        }
    }

    /// Starts the sound (START), if open; true if asked or playing.
    pub fn play(&mut self, now: u64, out: &mut dyn FnMut(Out)) -> bool {
        match self.step {
            Step::Streaming => true,
            Step::Open if self.waiting.is_none() => {
                let seid = self.remote.map_or(0, |r| r.seid);
                self.command(signal::START, &[seid << 2], now, out);
                true
            }
            _ => false,
        }
    }

    /// Suspends it (SUSPEND), if playing.
    pub fn pause(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        if self.step == Step::Streaming && self.waiting.is_none() {
            let seid = self.remote.map_or(0, |r| r.seid);
            self.command(signal::SUSPEND, &[seid << 2], now, out);
        }
    }

    /// Closes the stream (CLOSE; before it is open, its channels).
    pub fn stop(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        if self.is_ready() && self.waiting.is_none() {
            let seid = self.remote.map_or(0, |r| r.seid);
            self.command(signal::CLOSE, &[seid << 2], now, out);
        } else {
            self.end(None, out);
        }
    }

    /// Gives up on a command unanswered for `ANSWER_MS`.
    pub fn tick(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        if let Some(w) = self.waiting.filter(|w| now.saturating_sub(w.since) > ANSWER_MS) {
            self.end(Some(Why::TimedOut(w.signal)), out);
        }
    }
}

/// The clock frames are sent by: how many are due at a time.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    rate: u64,
    samples_per_frame: u64,
    /// When the sound started, and the frames sent since.
    started: Option<u64>,
    sent: u64,
}

impl Pace {
    pub fn new(config: &Config) -> Pace {
        Pace { rate: u64::from(config.rate), samples_per_frame: config.samples() as u64, started: None, sent: 0 }
    }

    /// The frames due by `now` (ms) that are not sent yet: those whose
    /// first sample's time is before `now + LEAD_MS`.
    pub fn due(&mut self, now: u64) -> u64 {
        let started = *self.started.get_or_insert(now);
        let by = (now - started.min(now) + LEAD_MS) * self.rate / 1000;
        let frames = by.div_ceil(self.samples_per_frame);
        frames.saturating_sub(self.sent)
    }

    pub fn sent(&mut self, frames: u64) {
        self.sent += frames;
    }

    /// Run dry: the next frame starts the clock again.
    pub fn restart(&mut self) {
        self.started = None;
        self.sent = 0;
    }
}

/// What a stream sends: samples encoded, packed and paced.
pub struct Streamer {
    encoder: Encoder,
    pace: Pace,
    cid: u16,
    /// Frames a packet: as many as the MTU holds, at most 15.
    per_packet: usize,
    sequence: u16,
    timestamp: u32,
    /// Counted for the log.
    pub packets: u32,
    pub frames: u32,
    pub dry: u32,
}

impl Streamer {
    /// For a ready stream (`Source::stream`). None if its MTU cannot
    /// hold one frame.
    pub fn new(cid: u16, ready: Ready) -> Option<Streamer> {
        let encoder = Encoder::new(ready.config)?;
        let room = usize::from(ready.mtu).min(PACKET_MAX).checked_sub(media::HEADER)?;
        let per_packet = (room / ready.config.frame_bytes()).min(usize::from(media::FRAMES_MAX));
        (per_packet > 0).then(|| Streamer { encoder, pace: Pace::new(&ready.config), cid, per_packet, sequence: 1, timestamp: 0, packets: 0, frames: 0, dry: 0 })
    }

    pub fn config(&self) -> Config {
        self.encoder.config()
    }

    pub fn frames_per_packet(&self) -> usize {
        self.per_packet
    }

    /// Sends what is due by `now` (ms): `take` fills a frame's samples
    /// (`samples()` x `channels()`, interleaved) and says how many
    /// samples per channel it gave - fewer at a sound's end (the rest
    /// left silent), 0 when it has none. `send` sends a packet on the stream's channel, false if
    /// it could not (then nothing more is sent now; that packet's frames
    /// are lost, as a radio's would be). Before each packet `room` is
    /// asked whether one of that many bytes can be sent now (the ACL
    /// queue's room): if not, nothing is encoded and its frames stay due
    /// for the next call. A packet is sent when its frames are all due,
    /// or (`draining`) with whatever is left.
    pub fn pump(
        &mut self,
        now: u64,
        draining: bool,
        take: &mut dyn FnMut(&mut [i16]) -> usize,
        room: &mut dyn FnMut(usize) -> bool,
        send: &mut dyn FnMut(u16, &[u8]) -> bool,
    ) {
        let config = self.encoder.config();
        let per_frame = config.samples() * config.channels();
        let length = config.frame_bytes();
        loop {
            let due = self.pace.due(now) as usize;
            if due == 0 || (due < self.per_packet && !draining) {
                return;
            }
            let want = due.min(self.per_packet);
            if !room(media::HEADER + want * length) {
                return;
            }
            let mut packet = [0u8; PACKET_MAX];
            let mut count = 0;
            let mut ended = false;
            while count < want && !ended {
                let mut pcm = [0i16; 2 * sbc::SAMPLES_MAX];
                let given = take(&mut pcm[..per_frame]);
                if given == 0 {
                    ended = true;
                    break;
                }
                let at = media::HEADER + count * length;
                self.encoder.encode(&pcm[..per_frame], &mut packet[at..at + length]);
                count += 1;
            }
            if count == 0 {
                // Dry: start the clock again when samples come.
                self.dry += 1;
                self.pace.restart();
                return;
            }
            packet[..media::HEADER].copy_from_slice(&media::header(self.sequence, self.timestamp, SSRC, count as u8));
            self.sequence = self.sequence.wrapping_add(1);
            self.timestamp = self.timestamp.wrapping_add((count * config.samples()) as u32);
            self.pace.sent(count as u64);
            self.frames += count as u32;
            self.packets += 1;
            if !send(self.cid, &packet[..media::HEADER + count * length]) || ended {
                if ended {
                    self.dry += 1;
                    self.pace.restart();
                }
                return;
            }
        }
    }
}

#[cfg(test)]
#[path = "a2dp_tests.rs"]
mod tests;
