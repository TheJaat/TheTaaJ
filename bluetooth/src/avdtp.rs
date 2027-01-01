//! AVDTP, the Audio/Video Distribution Transport Protocol (AVDTP 1.3;
//! k219-a2dp-1, K219): how an A2DP source and sink agree on a stream,
//! on an L2CAP channel to PSM 0x0019, and the media packets the stream's
//! own channel (a second one to the same PSM) then carries.
//!
//! Each device has *stream end points* (SEPs): a source or a sink of
//! audio, with a codec. The initiator (here, the source: this host)
//! asks, in turn - each a command and its answer (accept or reject):
//!
//!   - DISCOVER: the other side's SEPs (`Sep`);
//!   - GET_CAPABILITIES of a sink: its service categories - the media
//!     transport, and its codec (for SBC: which rates, channel modes,
//!     blocks, subbands, allocations and bitpools it takes: `Sbc`);
//!   - SET_CONFIGURATION: one of each, chosen (`Sbc::choose`);
//!   - OPEN: then the stream's own L2CAP channel is opened;
//!   - START, SUSPEND (back to open), CLOSE (both channels closed), and
//!     ABORT.
//!
//! A message here is one *single* packet (a header of two bytes: the
//! transaction label, the packet type, the message type, then the
//! signal). Fragmented ones (start, continue, end) are not taken: every
//! message A2DP's SBC needs fits the signalling channel's MTU (at least
//! 48 bytes; 672 by default) many times. A command with a signal not
//! known is answered with a general reject (1.3, 8.18).
//!
//! **Read strictly**: a capability's length (LOSC) within the message, a
//! category at most once, the media transport's LOSC 0, SBC's element
//! exactly 4 bytes after the media and codec types; a SEP list of whole
//! pairs. Nothing past the bytes given is read.
//!
//! `Acceptor` is a sink's side, the simulated headset's (`sim`): one
//! SBC sink SEP, answering the commands above through its states (idle,
//! configured, open, streaming), and checking a configuration against
//! what it said it takes. The source's side, which drives a headset, is
//! `a2dp::Source`.
//!
//! **Media packets** (`media`): RTP (RFC 3550: version 2, payload type
//! 96, a sequence number and a timestamp in samples) and SBC's media
//! payload header (A2DP 1.3, 4.3.4: the number of frames, 1 to 15),
//! then the frames.

/// Signal identifiers.
pub mod signal {
    pub const DISCOVER: u8 = 0x01;
    pub const GET_CAPABILITIES: u8 = 0x02;
    pub const SET_CONFIGURATION: u8 = 0x03;
    pub const GET_CONFIGURATION: u8 = 0x04;
    pub const RECONFIGURE: u8 = 0x05;
    pub const OPEN: u8 = 0x06;
    pub const START: u8 = 0x07;
    pub const CLOSE: u8 = 0x08;
    pub const SUSPEND: u8 = 0x09;
    pub const ABORT: u8 = 0x0A;
    pub const SECURITY_CONTROL: u8 = 0x0B;
    pub const GET_ALL_CAPABILITIES: u8 = 0x0C;
    pub const DELAY_REPORT: u8 = 0x0D;
}

/// Error codes (AVDTP 1.3, 8.20.6.2; A2DP 1.3, 5.1.3 for the codec's).
pub mod error {
    pub const BAD_HEADER_FORMAT: u8 = 0x01;
    pub const BAD_LENGTH: u8 = 0x11;
    pub const BAD_ACP_SEID: u8 = 0x12;
    pub const SEP_IN_USE: u8 = 0x13;
    pub const SEP_NOT_IN_USE: u8 = 0x14;
    pub const BAD_SERV_CATEGORY: u8 = 0x17;
    pub const BAD_PAYLOAD_FORMAT: u8 = 0x18;
    pub const NOT_SUPPORTED_COMMAND: u8 = 0x19;
    pub const INVALID_CAPABILITIES: u8 = 0x1A;
    pub const BAD_STATE: u8 = 0x31;
    pub const INVALID_CODEC_TYPE: u8 = 0xC1;
    pub const NOT_SUPPORTED_CODEC_TYPE: u8 = 0xC2;
    pub const INVALID_SAMPLING_FREQUENCY: u8 = 0xC3;
    pub const INVALID_CHANNEL_MODE: u8 = 0xC5;
    pub const INVALID_SUBBANDS: u8 = 0xC7;
    pub const INVALID_ALLOCATION_METHOD: u8 = 0xC9;
    pub const INVALID_MINIMUM_BITPOOL: u8 = 0xCA;
    pub const INVALID_MAXIMUM_BITPOOL: u8 = 0xCB;
    pub const INVALID_BLOCK_LENGTH: u8 = 0xDD;
}

/// Service categories.
pub mod category {
    pub const MEDIA_TRANSPORT: u8 = 0x01;
    pub const REPORTING: u8 = 0x02;
    pub const RECOVERY: u8 = 0x03;
    pub const CONTENT_PROTECTION: u8 = 0x04;
    pub const HEADER_COMPRESSION: u8 = 0x05;
    pub const MULTIPLEXING: u8 = 0x06;
    pub const MEDIA_CODEC: u8 = 0x07;
    pub const DELAY_REPORTING: u8 = 0x08;
}

/// Media type audio, codec type SBC.
pub const MEDIA_AUDIO: u8 = 0x00;
pub const CODEC_SBC: u8 = 0x00;

/// A message's kind: its header's message type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Command,
    GeneralReject,
    Accept,
    Reject,
}

/// A message's header: its transaction label (0 to 15), kind and signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub label: u8,
    pub kind: Kind,
    pub signal: u8,
}

/// Why a message was not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unread {
    /// Shorter than a header.
    Short,
    /// A fragment (start, continue or end packet): not taken.
    Fragment,
}

/// Reads a message: its header and payload.
pub fn parse(pdu: &[u8]) -> Result<(Header, &[u8]), Unread> {
    let (&first, rest) = pdu.split_first().ok_or(Unread::Short)?;
    if (first >> 2) & 3 != 0 {
        return Err(Unread::Fragment);
    }
    let (&second, payload) = rest.split_first().ok_or(Unread::Short)?;
    let kind = match first & 3 {
        0 => Kind::Command,
        1 => Kind::GeneralReject,
        2 => Kind::Accept,
        _ => Kind::Reject,
    };
    Ok((Header { label: first >> 4, kind, signal: second & 0x3F }, payload))
}

/// Writes a message (a single packet): its length. `out` must hold the
/// header and the payload.
pub fn write(header: Header, payload: &[u8], out: &mut [u8]) -> usize {
    let kind = match header.kind {
        Kind::Command => 0,
        Kind::GeneralReject => 1,
        Kind::Accept => 2,
        Kind::Reject => 3,
    };
    out[0] = (header.label & 0x0F) << 4 | kind;
    out[1] = header.signal & 0x3F;
    out[2..2 + payload.len()].copy_from_slice(payload);
    2 + payload.len()
}

/// A stream end point, as DISCOVER's answer says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sep {
    /// 1 to 62.
    pub seid: u8,
    pub in_use: bool,
    pub media: u8,
    /// A sink (else a source).
    pub sink: bool,
}

impl Sep {
    pub fn to_bytes(&self) -> [u8; 2] {
        [self.seid << 2 | u8::from(self.in_use) << 1, self.media << 4 | u8::from(self.sink) << 3]
    }
}

/// The most SEPs read from one DISCOVER answer.
pub const SEPS_MAX: usize = 8;

/// DISCOVER's answer read: whole pairs, at least one, every SEID 1 to
/// 62; past `SEPS_MAX` not kept. None if not that.
pub fn parse_seps(payload: &[u8]) -> Option<([Option<Sep>; SEPS_MAX], usize)> {
    if payload.is_empty() || payload.len() % 2 != 0 {
        return None;
    }
    let mut seps = [None; SEPS_MAX];
    let mut count = 0;
    for pair in payload.chunks_exact(2) {
        let seid = pair[0] >> 2;
        if !(1..=62).contains(&seid) {
            return None;
        }
        if count < SEPS_MAX {
            seps[count] = Some(Sep { seid, in_use: pair[0] & 2 != 0, media: pair[1] >> 4, sink: pair[1] & 8 != 0 });
            count += 1;
        }
    }
    Some((seps, count))
}

use crate::sbc::{Allocation, Config, Mode};

/// SBC's codec information element (A2DP 1.3, 4.3.2): each field a set
/// of bits (in capabilities, what a SEP takes; in a configuration,
/// exactly one each), and the bitpool's range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sbc {
    /// 16 kHz bit 3, 32 kHz bit 2, 44.1 kHz bit 1, 48 kHz bit 0.
    pub rates: u8,
    /// Mono bit 3, dual channel 2, stereo 1, joint stereo 0.
    pub modes: u8,
    /// 4 blocks bit 3, 8 bit 2, 12 bit 1, 16 bit 0.
    pub blocks: u8,
    /// 4 subbands bit 1, 8 bit 0.
    pub subbands: u8,
    /// SNR bit 1, loudness bit 0.
    pub allocations: u8,
    pub min_bitpool: u8,
    pub max_bitpool: u8,
}

const RATE_BITS: [(u32, u8); 4] = [(16000, 8), (32000, 4), (44100, 2), (48000, 1)];
const MODE_BITS: [(Mode, u8); 4] = [(Mode::Mono, 8), (Mode::DualChannel, 4), (Mode::Stereo, 2), (Mode::JointStereo, 1)];
const BLOCK_BITS: [(u8, u8); 4] = [(4, 8), (8, 4), (12, 2), (16, 1)];

impl Sbc {
    /// Everything SBC has, bitpools 2 to 250: what a source's SEP says.
    pub const ALL: Sbc = Sbc { rates: 15, modes: 15, blocks: 15, subbands: 3, allocations: 3, min_bitpool: 2, max_bitpool: 250 };

    pub fn from_bytes(b: [u8; 4]) -> Sbc {
        Sbc { rates: b[0] >> 4, modes: b[0] & 15, blocks: b[1] >> 4, subbands: (b[1] >> 2) & 3, allocations: b[1] & 3, min_bitpool: b[2], max_bitpool: b[3] }
    }

    pub fn to_bytes(&self) -> [u8; 4] {
        [self.rates << 4 | self.modes, self.blocks << 4 | self.subbands << 2 | self.allocations, self.min_bitpool, self.max_bitpool]
    }

    /// A configuration as the element says it: one bit each, and the
    /// bitpool range given.
    pub fn of(config: &Config, bitpool_range: (u8, u8)) -> Sbc {
        Sbc {
            rates: RATE_BITS.iter().find(|(k, _)| *k == config.rate).map_or(0, |(_, b)| *b),
            modes: MODE_BITS.iter().find(|(m, _)| *m == config.mode).map_or(0, |(_, b)| *b),
            blocks: BLOCK_BITS.iter().find(|(k, _)| *k == config.blocks).map_or(0, |(_, b)| *b),
            subbands: if config.subbands == 4 { 2 } else { 1 },
            allocations: if config.allocation == Allocation::Snr { 2 } else { 1 },
            min_bitpool: bitpool_range.0,
            max_bitpool: bitpool_range.1,
        }
    }

    /// The configuration this element says, if it says exactly one of
    /// each (as SET_CONFIGURATION must), its bitpool the range's most:
    /// else the error to answer with.
    pub fn configuration(&self) -> Result<Config, u8> {
        let one = |bits: u8, b: u8| bits.count_ones() == 1 && bits == b;
        let rate = RATE_BITS.iter().find(|(_, b)| one(self.rates, *b)).map(|(r, _)| *r).ok_or(error::INVALID_SAMPLING_FREQUENCY)?;
        let mode = MODE_BITS.iter().find(|(_, b)| one(self.modes, *b)).map(|(m, _)| *m).ok_or(error::INVALID_CHANNEL_MODE)?;
        let blocks = BLOCK_BITS.iter().find(|(_, b)| one(self.blocks, *b)).map(|(k, _)| *k).ok_or(error::INVALID_BLOCK_LENGTH)?;
        let subbands = match self.subbands {
            2 => 4,
            1 => 8,
            _ => return Err(error::INVALID_SUBBANDS),
        };
        let allocation = match self.allocations {
            2 => Allocation::Snr,
            1 => Allocation::Loudness,
            _ => return Err(error::INVALID_ALLOCATION_METHOD),
        };
        if self.min_bitpool < 2 || self.min_bitpool > self.max_bitpool {
            return Err(error::INVALID_MINIMUM_BITPOOL);
        }
        let config = Config { rate, blocks, mode, allocation, subbands, bitpool: self.max_bitpool };
        if !config.valid() {
            return Err(error::INVALID_MAXIMUM_BITPOOL);
        }
        Ok(config)
    }

    /// Whether a sink that says this takes `config` (its bitpool within
    /// the range, each field among its bits).
    pub fn allows(&self, config: &Config) -> bool {
        let c = Sbc::of(config, (0, 0));
        config.valid()
            && self.rates & c.rates != 0
            && self.modes & c.modes != 0
            && self.blocks & c.blocks != 0
            && self.subbands & c.subbands != 0
            && self.allocations & c.allocations != 0
            && config.bitpool >= self.min_bitpool
            && config.bitpool <= self.max_bitpool
    }

    /// What this host asks a sink for: 48 kHz, else 44.1 (a sink must
    /// take both: A2DP 1.3, 4.3.2), else what it has; joint stereo, else
    /// stereo, dual channel, mono; 16 blocks and 8 subbands, else the
    /// most it has; loudness, else SNR; the bitpool 53 (high quality,
    /// 4.3.3), within the sink's range. None if it says nothing SBC has.
    pub fn choose(&self) -> Option<Config> {
        let rate = [48000, 44100, 32000, 16000].into_iter().find(|r| RATE_BITS.iter().any(|(k, b)| k == r && self.rates & b != 0))?;
        let mode = [Mode::JointStereo, Mode::Stereo, Mode::DualChannel, Mode::Mono].into_iter().find(|m| MODE_BITS.iter().any(|(k, b)| k == m && self.modes & b != 0))?;
        let blocks = [16, 12, 8, 4].into_iter().find(|n| BLOCK_BITS.iter().any(|(k, b)| k == n && self.blocks & b != 0))?;
        let subbands = if self.subbands & 1 != 0 {
            8
        } else if self.subbands & 2 != 0 {
            4
        } else {
            return None;
        };
        let allocation = if self.allocations & 1 != 0 {
            Allocation::Loudness
        } else if self.allocations & 2 != 0 {
            Allocation::Snr
        } else {
            return None;
        };
        let probe = Config { rate, blocks, mode, allocation, subbands, bitpool: 2 };
        let most = self.max_bitpool.min(probe.bitpool_max());
        let least = self.min_bitpool.max(2);
        if least > most {
            return None;
        }
        let bitpool = Config::high_quality(rate).bitpool.clamp(least, most);
        Some(Config { bitpool, ..probe })
    }
}

/// A SEP's service capabilities, read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub transport: bool,
    /// The media codec: its media type and codec type.
    pub codec: Option<(u8, u8)>,
    /// SBC's element, if the codec is SBC.
    pub sbc: Option<Sbc>,
    pub delay_reporting: bool,
    /// A category other than those above (reporting, recovery, content
    /// protection, ...): the first one's number.
    pub other: Option<u8>,
}

/// Why capabilities were not read: the category at fault and the error
/// (as SET_CONFIGURATION's reject says them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadCapability {
    pub category: u8,
    pub error: u8,
}

impl Capabilities {
    /// Reads a list of capabilities strictly.
    pub fn parse(mut bytes: &[u8]) -> Result<Capabilities, BadCapability> {
        let mut c = Capabilities::default();
        let mut seen = 0u32;
        while !bytes.is_empty() {
            let category = bytes[0];
            let bad = |error| BadCapability { category, error };
            let losc = usize::from(*bytes.get(1).ok_or(bad(error::BAD_LENGTH))?);
            let value = bytes.get(2..2 + losc).ok_or(bad(error::BAD_LENGTH))?;
            bytes = &bytes[2 + losc..];
            if category == 0 || category > 31 {
                return Err(bad(error::BAD_SERV_CATEGORY));
            }
            if seen & (1 << category) != 0 {
                return Err(bad(error::BAD_PAYLOAD_FORMAT));
            }
            seen |= 1 << category;
            match category {
                category::MEDIA_TRANSPORT if losc != 0 => return Err(bad(error::BAD_LENGTH)),
                category::MEDIA_TRANSPORT => c.transport = true,
                category::DELAY_REPORTING if losc != 0 => return Err(bad(error::BAD_LENGTH)),
                category::DELAY_REPORTING => c.delay_reporting = true,
                category::MEDIA_CODEC => {
                    let [media, codec, element @ ..] = value else { return Err(bad(error::BAD_LENGTH)) };
                    let media = media >> 4;
                    c.codec = Some((media, *codec));
                    if media == MEDIA_AUDIO && *codec == CODEC_SBC {
                        let &[a, b, d, e] = element else { return Err(bad(error::BAD_LENGTH)) };
                        c.sbc = Some(Sbc::from_bytes([a, b, d, e]));
                    }
                }
                other => {
                    c.other.get_or_insert(other);
                }
            }
        }
        Ok(c)
    }
}

/// Writes the media transport and SBC's codec capability: their length
/// (10 bytes).
pub fn write_sbc_capabilities(sbc: &Sbc, out: &mut [u8]) -> usize {
    let e = sbc.to_bytes();
    let bytes = [category::MEDIA_TRANSPORT, 0, category::MEDIA_CODEC, 6, MEDIA_AUDIO << 4, CODEC_SBC, e[0], e[1], e[2], e[3]];
    out[..bytes.len()].copy_from_slice(&bytes);
    bytes.len()
}

/// The longest message this module writes: a header, two SEIDs, the
/// capabilities.
pub const MESSAGE_MAX: usize = 2 + 2 + 10;

/// A sink's stream, as `Acceptor` has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamState {
    Idle,
    Configured,
    Open,
    Streaming,
    /// CLOSE or ABORT accepted: idle once the channels are gone.
    Closing,
}

/// What an acceptor's command did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Configured(Config),
    Opened,
    Started,
    Suspended,
    Closed,
    Aborted,
    /// A command refused (its signal, the error), or not known (error 0).
    Refused { signal: u8, error: u8 },
}

/// A sink's side of AVDTP's signalling: one SBC sink SEP.
pub struct Acceptor {
    pub sep: Sep,
    pub takes: Sbc,
    pub state: StreamState,
    pub config: Option<Config>,
    /// The source's SEID, from SET_CONFIGURATION.
    pub remote: u8,
}

impl Acceptor {
    pub fn new(seid: u8, takes: Sbc) -> Acceptor {
        Acceptor { sep: Sep { seid, in_use: false, media: MEDIA_AUDIO, sink: true }, takes, state: StreamState::Idle, config: None, remote: 0 }
    }

    /// The stream's channels are gone: idle again.
    pub fn reset(&mut self) {
        self.state = StreamState::Idle;
        self.config = None;
        self.sep.in_use = false;
    }

    /// A message from the source: a command is answered through `answer`
    /// (accept, reject, or a general reject), what it did returned.
    /// Answers, and anything not a command, are dropped (None).
    pub fn message(&mut self, pdu: &[u8], answer: &mut dyn FnMut(&[u8])) -> Option<Event> {
        let Ok((header, payload)) = parse(pdu) else { return None };
        if header.kind != Kind::Command {
            return None;
        }
        let mut out = [0u8; MESSAGE_MAX];
        let mut reply = |kind: Kind, body: &[u8]| {
            let n = write(Header { label: header.label, kind, signal: header.signal }, body, &mut out);
            answer(&out[..n]);
        };
        let seid = payload.first().map(|b| b >> 2);
        let ours = seid == Some(self.sep.seid);
        let refused = |error: u8| Some(Event::Refused { signal: header.signal, error });
        match header.signal {
            signal::DISCOVER => {
                reply(Kind::Accept, &self.sep.to_bytes());
                None
            }
            signal::GET_CAPABILITIES | signal::GET_ALL_CAPABILITIES => {
                let error = if payload.len() != 1 {
                    error::BAD_LENGTH
                } else if !ours {
                    error::BAD_ACP_SEID
                } else {
                    let mut caps = [0u8; 10];
                    let n = write_sbc_capabilities(&self.takes, &mut caps);
                    reply(Kind::Accept, &caps[..n]);
                    return None;
                };
                reply(Kind::Reject, &[error]);
                refused(error)
            }
            signal::SET_CONFIGURATION => {
                // A reject says the category at fault, then the error.
                let outcome = (|| {
                    if payload.len() < 2 {
                        return Err((0, error::BAD_LENGTH));
                    }
                    if !ours {
                        return Err((0, error::BAD_ACP_SEID));
                    }
                    if self.state != StreamState::Idle {
                        return Err((0, error::SEP_IN_USE));
                    }
                    let caps = Capabilities::parse(&payload[2..]).map_err(|b| (b.category, b.error))?;
                    if let Some(other) = caps.other {
                        return Err((other, error::BAD_SERV_CATEGORY));
                    }
                    if !caps.transport {
                        return Err((category::MEDIA_TRANSPORT, error::INVALID_CAPABILITIES));
                    }
                    let Some(sbc) = caps.sbc else {
                        return Err((category::MEDIA_CODEC, if caps.codec.is_some() { error::NOT_SUPPORTED_CODEC_TYPE } else { error::INVALID_CAPABILITIES }));
                    };
                    let config = sbc.configuration().map_err(|e| (category::MEDIA_CODEC, e))?;
                    if !self.takes.allows(&config) || sbc.min_bitpool < self.takes.min_bitpool {
                        return Err((category::MEDIA_CODEC, error::INVALID_CAPABILITIES));
                    }
                    Ok(config)
                })();
                match outcome {
                    Ok(config) => {
                        self.remote = payload[1] >> 2;
                        self.config = Some(config);
                        self.state = StreamState::Configured;
                        self.sep.in_use = true;
                        reply(Kind::Accept, &[]);
                        Some(Event::Configured(config))
                    }
                    Err((category, error)) => {
                        reply(Kind::Reject, &[category, error]);
                        refused(error)
                    }
                }
            }
            signal::OPEN | signal::CLOSE | signal::ABORT => {
                let (allowed, event) = match header.signal {
                    signal::OPEN => (self.state == StreamState::Configured, Event::Opened),
                    signal::CLOSE => (matches!(self.state, StreamState::Open | StreamState::Streaming), Event::Closed),
                    _ => (true, Event::Aborted),
                };
                let error = if payload.len() != 1 {
                    error::BAD_LENGTH
                } else if !ours {
                    error::BAD_ACP_SEID
                } else if !allowed {
                    error::BAD_STATE
                } else {
                    self.state = if event == Event::Opened { StreamState::Open } else { StreamState::Closing };
                    reply(Kind::Accept, &[]);
                    return Some(event);
                };
                // ABORT is never rejected (8.16): a bad one is dropped.
                if header.signal != signal::ABORT {
                    reply(Kind::Reject, &[error]);
                }
                refused(error)
            }
            signal::START | signal::SUSPEND => {
                let (from, next, event) = if header.signal == signal::START {
                    (StreamState::Open, StreamState::Streaming, Event::Started)
                } else {
                    (StreamState::Streaming, StreamState::Open, Event::Suspended)
                };
                // A reject says the first SEID at fault, then the error.
                let error = if payload.is_empty() {
                    error::BAD_LENGTH
                } else if payload.iter().any(|b| b >> 2 != self.sep.seid) {
                    error::BAD_ACP_SEID
                } else if self.state != from {
                    error::BAD_STATE
                } else {
                    self.state = next;
                    reply(Kind::Accept, &[]);
                    return Some(event);
                };
                let at_fault = payload.iter().find(|b| *b >> 2 != self.sep.seid).or(payload.first()).copied().unwrap_or(0) & 0xFC;
                reply(Kind::Reject, &[at_fault, error]);
                refused(error)
            }
            signal::GET_CONFIGURATION | signal::RECONFIGURE | signal::SECURITY_CONTROL | signal::DELAY_REPORT => {
                reply(Kind::Reject, &[error::NOT_SUPPORTED_COMMAND]);
                refused(error::NOT_SUPPORTED_COMMAND)
            }
            _ => {
                reply(Kind::GeneralReject, &[]);
                refused(0)
            }
        }
    }
}

/// Media packets: RTP's header and SBC's media payload header.
pub mod media {
    /// RTP's fixed header (12 bytes) and SBC's payload header (1).
    pub const HEADER: usize = 13;
    /// RTP's version 2, no padding, extension or CSRCs; payload type 96
    /// (dynamic, as A2DP sources use).
    pub const RTP_VERSION: u8 = 0x80;
    pub const PAYLOAD_TYPE: u8 = 96;
    /// At most 15 frames a packet (the payload header's 4 bits).
    pub const FRAMES_MAX: u8 = 15;

    /// A packet's header: `frames` SBC frames follow.
    pub fn header(sequence: u16, timestamp: u32, ssrc: u32, frames: u8) -> [u8; HEADER] {
        let mut h = [0u8; HEADER];
        h[0] = RTP_VERSION;
        h[1] = PAYLOAD_TYPE;
        h[2..4].copy_from_slice(&sequence.to_be_bytes());
        h[4..8].copy_from_slice(&timestamp.to_be_bytes());
        h[8..12].copy_from_slice(&ssrc.to_be_bytes());
        h[12] = frames & 0x0F;
        h
    }

    /// A packet read: its sequence number, timestamp, the number of
    /// frames, and the frames' bytes. RTP's version must be 2; CSRCs, an
    /// extension and padding are stepped over (a sink must take them);
    /// fragmented SBC frames (the payload header's F bit) are not taken.
    pub fn parse(packet: &[u8]) -> Option<(u16, u32, u8, &[u8])> {
        let first = *packet.first()?;
        if first >> 6 != 2 || packet.len() < 12 {
            return None;
        }
        let sequence = u16::from_be_bytes([packet[2], packet[3]]);
        let timestamp = u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]]);
        let mut at = 12 + 4 * usize::from(first & 0x0F);
        let mut end = packet.len();
        if first & 0x20 != 0 {
            end = end.checked_sub(usize::from(*packet.last()?))?;
        }
        if first & 0x10 != 0 {
            let words = packet.get(at + 2..at + 4)?;
            at += 4 + 4 * usize::from(u16::from_be_bytes([words[0], words[1]]));
        }
        let payload = packet.get(at..end)?;
        let (&sbc, frames) = payload.split_first()?;
        if sbc & 0x80 != 0 {
            return None;
        }
        Some((sequence, timestamp, sbc & 0x0F, frames))
    }
}

#[cfg(test)]
#[path = "avdtp_tests.rs"]
mod tests;
