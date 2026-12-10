//! virtio-snd (virtio 1.2, section 5.14): the sound device of QEMU's
//! `virtio-sound-device` (virtio-mmio, device 25) and of other virtual
//! machines - the sound on TheTaaJ's AArch64 and RISC-V machines, which
//! have no HD Audio (K127: the screen reader's voice).
//!
//! This crate is the driver's logic: the messages, built and read, and
//! a stream played or recorded through them. The queues are the
//! program's (`Transport`), so the logic is tested here against a
//! simulated device. Nothing in it is particular to one architecture.
//!
//! **Everything the device says is untrusted**: how many streams and
//! jacks it has, each answer's length and status, each stream's
//! formats, rates and channels, the used length of each buffer it gives
//! back, its events and their ids. A device that lies is refused or its
//! message dropped - never an index out of bounds, a length believed,
//! or a wait without end.

#![no_std]

#[cfg(test)]
extern crate std;

/// The device's configuration (its CONFIG space): jacks, streams and
/// channel maps, u32 LE each.
pub const CONFIG_JACKS: u32 = 0;
pub const CONFIG_STREAMS: u32 = 4;
pub const CONFIG_CHMAPS: u32 = 8;

/// The queues.
pub const QUEUE_CONTROL: u16 = 0;
pub const QUEUE_EVENT: u16 = 1;
pub const QUEUE_TX: u16 = 2;
pub const QUEUE_RX: u16 = 3;

/// Request and event codes, and statuses (`enum` in the specification).
pub mod code {
    pub const JACK_INFO: u32 = 1;
    pub const PCM_INFO: u32 = 0x0100;
    pub const PCM_SET_PARAMS: u32 = 0x0101;
    pub const PCM_PREPARE: u32 = 0x0102;
    pub const PCM_RELEASE: u32 = 0x0103;
    pub const PCM_START: u32 = 0x0104;
    pub const PCM_STOP: u32 = 0x0105;
    pub const EVENT_JACK_CONNECTED: u32 = 0x1000;
    pub const EVENT_JACK_DISCONNECTED: u32 = 0x1001;
    pub const EVENT_PCM_PERIOD_ELAPSED: u32 = 0x1100;
    pub const EVENT_PCM_XRUN: u32 = 0x1101;
    pub const S_OK: u32 = 0x8000;
    pub const S_BAD_MSG: u32 = 0x8001;
    pub const S_NOT_SUPP: u32 = 0x8002;
    pub const S_IO_ERR: u32 = 0x8003;
}

/// A stream's direction.
pub const OUTPUT: u8 = 0;
pub const INPUT: u8 = 1;

/// Sample formats: bit numbers in `PcmInfo::formats`, and the format
/// byte of SET_PARAMS. Only these two are asked for: 16 bits, and 32
/// (which carries the mixer's 24 at the top - as `abi::audio` puts
/// them).
pub const FORMAT_S16: u8 = 5;
pub const FORMAT_S32: u8 = 17;

/// Rates: bit n of `PcmInfo::rates` is RATES[n] Hz.
pub const RATES: [u32; 14] = [5512, 8000, 11025, 16000, 22050, 32000, 44100, 48000, 64000, 88200, 96000, 176400, 192000, 384000];

/// The sizes of the messages, as the specification lays them out.
pub const HEADER: usize = 4;
pub const PCM_INFO_SIZE: usize = 32;
pub const JACK_INFO_SIZE: usize = 24;
pub const SET_PARAMS_SIZE: usize = 24;
pub const PCM_HEADER: usize = 8;
pub const XFER_HEADER: usize = 4;
pub const PCM_STATUS: usize = 8;
pub const EVENT_SIZE: usize = 8;

/// The most streams and jacks asked about: more than any real device
/// has, and the bound on what a device that says "4 billion" costs.
pub const STREAMS_MAX: usize = 8;
pub const JACKS_MAX: usize = 8;

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from(u32_at(bytes, at)) | u64::from(u32_at(bytes, at + 4)) << 32
}

/// What a stream can do: PCM_INFO's answer for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PcmInfo {
    pub features: u32,
    pub formats: u64,
    pub rates: u64,
    pub direction: u8,
    pub channels_min: u8,
    pub channels_max: u8,
}

impl PcmInfo {
    /// One `virtio_snd_pcm_info`, 32 bytes: the header (hda_fn_nid),
    /// features, formats, rates, direction, channels min and max.
    pub fn read(bytes: &[u8; PCM_INFO_SIZE]) -> PcmInfo {
        PcmInfo {
            features: u32_at(bytes, 4),
            formats: u64_at(bytes, 8),
            rates: u64_at(bytes, 16),
            direction: bytes[24],
            channels_min: bytes[25],
            channels_max: bytes[26],
        }
    }

    /// Whether it plays (or records) `rate` Hz, `channels`, `format`:
    /// the rate's index in RATES, if so.
    pub fn takes(&self, rate: u32, channels: u8, format: u8) -> Option<u8> {
        let index = RATES.iter().position(|&r| r == rate)?;
        let rate_ok = self.rates & (1 << index) != 0;
        let format_ok = format < 64 && self.formats & (1 << format) != 0;
        let channels_ok = channels >= 1 && self.channels_min <= channels && channels <= self.channels_max;
        (rate_ok && format_ok && channels_ok).then_some(index as u8)
    }
}

/// A jack: JACK_INFO's answer for it - only whether something is
/// plugged in is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JackInfo {
    pub connected: bool,
}

/// Why a device is not driven.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A control request was not answered in time.
    NoAnswer,
    /// An answer shorter than its own header, or than what was asked
    /// (its used length, and what was needed).
    Short { got: u32, needed: u32 },
    /// The answer's status was not OK: what it was.
    Status(u32),
    /// No stream plays: none of its streams is an output with 16 or 32
    /// bit samples, at 44.1 or 48 kHz, in stereo or mono.
    NoOutput,
}

impl core::fmt::Display for Refusal {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match *self {
            Refusal::NoAnswer => write!(f, "the device did not answer a control request in time - not driven"),
            Refusal::Short { got, needed } => write!(f, "an answer of {got} bytes where {needed} were needed - not driven"),
            Refusal::Status(status) => write!(f, "the device answered status {status:#06x}, not OK - not driven"),
            Refusal::NoOutput => write!(f, "no output stream takes 16 or 32-bit samples at 44.1 or 48 kHz - not driven"),
        }
    }
}

/// An answer's status, from its header - if the device wrote at least
/// that (`used`) and at least `needed` in all.
pub fn status(answer: &[u8], used: u32, needed: usize) -> Result<(), Refusal> {
    if (used as usize) < HEADER || answer.len() < HEADER {
        return Err(Refusal::Short { got: used, needed: needed as u32 });
    }
    let status = u32_at(answer, 0);
    if status != code::S_OK {
        return Err(Refusal::Status(status));
    }
    if (used as usize) < needed || answer.len() < needed {
        return Err(Refusal::Short { got: used, needed: needed as u32 });
    }
    Ok(())
}

/// A query (`virtio_snd_query_info`): code, first id, count, each
/// answer's size.
pub fn query(code: u32, count: u32, size: usize) -> [u8; 16] {
    let mut request = [0u8; 16];
    request[0..4].copy_from_slice(&code.to_le_bytes());
    request[8..12].copy_from_slice(&count.to_le_bytes());
    request[12..16].copy_from_slice(&(size as u32).to_le_bytes());
    request
}

/// A request about one stream (`virtio_snd_pcm_hdr`): PREPARE,
/// RELEASE, START, STOP.
pub fn pcm(code: u32, stream: u32) -> [u8; PCM_HEADER] {
    let mut request = [0u8; PCM_HEADER];
    request[0..4].copy_from_slice(&code.to_le_bytes());
    request[4..8].copy_from_slice(&stream.to_le_bytes());
    request
}

/// SET_PARAMS (`virtio_snd_pcm_set_params`).
pub fn set_params(stream: u32, buffer_bytes: u32, period_bytes: u32, channels: u8, format: u8, rate: u8) -> [u8; SET_PARAMS_SIZE] {
    let mut request = [0u8; SET_PARAMS_SIZE];
    request[0..8].copy_from_slice(&pcm(code::PCM_SET_PARAMS, stream));
    request[8..12].copy_from_slice(&buffer_bytes.to_le_bytes());
    request[12..16].copy_from_slice(&period_bytes.to_le_bytes());
    // features 0: none asked for.
    request[20] = channels;
    request[21] = format;
    request[22] = rate;
    request
}

/// The format for `bits` as `abi::audio` gives them: 16 in two bytes;
/// 24 or 32 in four, at the top - a 32-bit sample either way.
pub fn format_for(bits: u8) -> Option<u8> {
    match bits {
        16 => Some(FORMAT_S16),
        24 | 32 => Some(FORMAT_S32),
        _ => None,
    }
}

/// A frame's size: channels times the format's sample.
pub fn frame_bytes(channels: u8, format: u8) -> u32 {
    u32::from(channels) * if format == FORMAT_S32 { 4 } else { 2 }
}

/// One event (`virtio_snd_event`): its code and its data (a jack's or
/// a stream's id) - if the device wrote all eight bytes of it.
pub fn event(bytes: &[u8; EVENT_SIZE], used: u32) -> Option<(u32, u32)> {
    (used as usize >= EVENT_SIZE).then(|| (u32_at(bytes, 0), u32_at(bytes, 4)))
}

/// The queues, which the program owns.
pub trait Transport {
    /// One control request, and the device's answer written into
    /// `answer`: the used length the device gave (untrusted), or None
    /// if it did not answer in a bounded time.
    fn control(&mut self, request: &[u8], answer: &mut [u8]) -> Option<u32>;
    /// Transmit buffers that can still be given.
    fn play_room(&mut self) -> usize;
    /// A transmit buffer given: the header (the stream), `data`, and a
    /// place for the status. False if there was no room.
    fn play(&mut self, stream: u32, data: &[u8]) -> bool;
    /// A transmit buffer given back: its used length (untrusted) and
    /// the status the device wrote.
    fn played(&mut self) -> Option<(u32, [u8; PCM_STATUS])>;
    /// Receive buffers that can still be given.
    fn listen_room(&mut self) -> usize;
    /// A receive buffer of `length` bytes given, for `stream`.
    fn listen(&mut self, stream: u32, length: u32) -> bool;
    /// A receive buffer given back: its used length (untrusted), the
    /// status, and its bytes copied into `into` (at most `into.len()`,
    /// and at most the buffer's own length - the transport's bound).
    fn heard(&mut self, into: &mut [u8]) -> Option<(u32, [u8; PCM_STATUS])>;
    /// An event the device has written: its used length (untrusted)
    /// and its bytes. The transport gives the buffer back to the device.
    fn event(&mut self) -> Option<(u32, [u8; EVENT_SIZE])>;
    /// Waits a little: a tick, or until the device says something.
    fn pause(&mut self);
    /// The time, in ticks (100 a second).
    fn ticks(&mut self) -> u64;
}

/// What the device has, as the start found it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    /// The device's own counts (untrusted, said as they were).
    pub jacks: u32,
    pub streams: u32,
    /// The output stream played through, and its info.
    pub output: (u32, PcmInfo),
    /// The input recorded from, if there is one.
    pub input: Option<(u32, PcmInfo)>,
    /// Jacks asked about (at most JACKS_MAX), and those plugged in.
    pub jacks_known: u8,
    pub jacks_connected: u8,
}

/// Asks the device what it has: its streams (PCM_INFO) and jacks
/// (JACK_INFO; an error there is only said, not a refusal). Chooses the
/// first output that plays 16-bit stereo at 48 or 44.1 kHz (or mono:
/// the mixer folds), and the first input.
pub fn find<T: Transport>(transport: &mut T, jacks: u32, streams: u32) -> Result<Found, Refusal> {
    let asked = (streams as usize).min(STREAMS_MAX);
    let mut answer = [0u8; HEADER + STREAMS_MAX * PCM_INFO_SIZE];
    let needed = HEADER + asked * PCM_INFO_SIZE;
    let used = transport.control(&query(code::PCM_INFO, asked as u32, PCM_INFO_SIZE), &mut answer[..needed]).ok_or(Refusal::NoAnswer)?;
    status(&answer[..needed], used, needed)?;
    let mut output = None;
    let mut input = None;
    for n in 0..asked {
        let at = HEADER + n * PCM_INFO_SIZE;
        let info = PcmInfo::read(answer[at..at + PCM_INFO_SIZE].try_into().unwrap());
        let plays = [48000, 44100].iter().any(|&rate| [2, 1].iter().any(|&channels| info.takes(rate, channels, FORMAT_S16).is_some()));
        match info.direction {
            OUTPUT if output.is_none() && plays => output = Some((n as u32, info)),
            INPUT if input.is_none() && plays => input = Some((n as u32, info)),
            _ => {}
        }
    }
    let output = output.ok_or(Refusal::NoOutput)?;
    let mut found = Found { jacks, streams, output, input, jacks_known: 0, jacks_connected: 0 };
    let known = (jacks as usize).min(JACKS_MAX);
    if known > 0 {
        let mut answer = [0u8; HEADER + JACKS_MAX * JACK_INFO_SIZE];
        let needed = HEADER + known * JACK_INFO_SIZE;
        let used = transport.control(&query(code::JACK_INFO, known as u32, JACK_INFO_SIZE), &mut answer[..needed]);
        if used.is_some_and(|used| status(&answer[..needed], used, needed).is_ok()) {
            found.jacks_known = known as u8;
            found.jacks_connected = (0..known).filter(|n| answer[HEADER + n * JACK_INFO_SIZE + 16] != 0).count() as u8;
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests;
