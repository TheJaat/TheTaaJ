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

extern crate alloc;
#[cfg(test)]
extern crate std;

use alloc::vec;
use alloc::vec::Vec;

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
    /// A receive buffer given back: its used length (untrusted), and
    /// its device-writable area - the data, then the status, one span -
    /// copied into `into`: at most `into.len()` bytes, and at most the
    /// area's own length (the transport's bound). The status is where
    /// the device put it, at `used - PCM_STATUS`: straight after the
    /// data it wrote, which is inside the data area when it wrote less
    /// than a period (QEMU's `return_rx_buffer` does that on a stop).
    fn heard(&mut self, into: &mut [u8]) -> Option<u32>;
    /// An event the device has written: its used length (untrusted)
    /// and its bytes. The transport gives the buffer back to the device.
    fn event(&mut self) -> Option<(u32, [u8; EVENT_SIZE])>;
    /// Waits a little: a tick, or until the device says something.
    fn pause(&mut self);
    /// Whether the device says it will do nothing more until it is
    /// reset (virtio's NEEDS_RESET, virtio-reset-2): asked only once it
    /// has taken nothing for GONE_WRONG_AFTER, or a drain failed - its
    /// status is a register read, an exit to the hypervisor on a VM.
    fn gone_wrong(&mut self) -> bool {
        false
    }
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

/// The playing side's pieces: a period is PERIOD_MS of sound; at most
/// PERIODS of them are with the device at once; it starts playing once
/// LEAD_PERIODS are there (or at a drain). So a sound starts 10 ms after
/// it comes, as HD Audio's lead (hda::LEAD_MS), and the device has 40 ms
/// in hand at most (K239, small-audio-1: periods of 10 ms until then -
/// 20 ms to the start, 40 in hand). Not fewer periods in hand: QEMU's
/// audio back ends take what they play in pieces of their timer's 10 ms,
/// and on a loaded host that timer comes late - 40 ms in hand rides out
/// three of its turns missed; the 10 ms start is LEAD_PERIODS', not this.
pub const PERIOD_MS: u32 = 5;
pub const PERIODS: usize = 8;
pub const LEAD_PERIODS: usize = 2;
/// A recording's period: 10 ms, as before (small-audio-1 shortened only
/// the playing side's; what is recorded waits for TAKE anyway).
pub const PERIOD_IN_MS: u32 = 10;
/// The largest period: 10 ms (a recording's; a played one is 5) of 192
/// kHz stereo, four bytes a sample. Streams this driver plays: at most
/// 2 channels (the mixer folds more), at most 192 kHz.
pub const PERIOD_MAX: usize = 192_000 / 100 * 2 * 4;
const _: () = assert!(PERIOD_IN_MS >= PERIOD_MS && PERIOD_IN_MS == 10);
pub const CHANNELS_MAX: u8 = 2;
pub const RATE_MAX: u32 = 192_000;
/// How long a drain may wait, in ticks: PERIODS periods are 40 ms; a
/// device that has not played them in 2 s will not.
pub const DRAIN_WAIT: u64 = 200;
/// How long a stop waits for the buffers to come back, in ticks.
pub const STOP_WAIT: u64 = 100;
/// How long `feed_all` waits with nothing taken and nothing given back
/// before it gives up (virtio-reset-2): as a drain, PERIODS periods are
/// 40 ms, and a device that has played none of them in 2 s will not.
pub const FEED_WAIT: u64 = 200;
/// How long `feed_all` waits with nothing taken before it asks the
/// device whether it has gone wrong (`Transport::gone_wrong`), and how
/// often after: a second.
pub const GONE_WRONG_AFTER: u64 = 100;

/// Why a request was not done - as `abi::audio` answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// A rate, channels or sample size the stream does not take.
    Unsupported,
    /// No START before.
    NotStarted,
    /// The device did not do what it was told (a status, no answer).
    Device,
    /// No input stream.
    NoInput,
    /// The device says it needs a reset (virtio-reset-2): it will do
    /// nothing more, so the driver ends and is started afresh.
    Broken,
}

/// A stream being played.
struct Out {
    stream: u32,
    period: usize,
    frame: usize,
    /// Buffers with the device, and their bytes: each one's length, in
    /// the order given (a device gives them back in that order: QEMU's
    /// queue is first in, first out).
    in_flight: usize,
    in_flight_bytes: u64,
    lengths: [usize; PERIODS],
    oldest: usize,
    /// The part of the next period not yet given (`period` bytes).
    staged: Vec<u8>,
    staged_length: usize,
    /// PCM_START sent.
    started: bool,
}

impl Out {
    /// A buffer of `length` bytes given to the device.
    fn given(&mut self, length: usize) {
        self.lengths[(self.oldest + self.in_flight) % PERIODS] = length;
        self.in_flight += 1;
        self.in_flight_bytes += length as u64;
    }

    /// The oldest buffer given back: its length.
    fn back(&mut self) -> usize {
        let length = self.lengths[self.oldest];
        self.oldest = (self.oldest + 1) % PERIODS;
        self.in_flight -= 1;
        self.in_flight_bytes = self.in_flight_bytes.saturating_sub(length as u64);
        length
    }
}

/// Recording: receive buffers of a period each with the device, at
/// most PERIODS_IN; what they bring kept in a ring until taken (RING
/// bytes: a third of a second of 48 kHz stereo in four-byte samples, as
/// `abi::audio::TAKE` asks programs to take that often).
pub const PERIODS_IN: usize = 4;
pub const RING: usize = 64 * 1024;

/// A stream being recorded.
struct In {
    stream: u32,
    period: usize,
    /// Receive buffers with the device.
    offered: usize,
    /// What came and is not yet taken: a ring.
    ring: Vec<u8>,
    start: usize,
    length: usize,
    recorded: u64,
    lost: u64,
}

impl In {
    /// `data` into the ring; when it is full, the oldest is lost.
    fn keep(&mut self, data: &[u8]) {
        for &byte in data {
            if self.length == RING {
                self.start = (self.start + 1) % RING;
                self.length -= 1;
                self.lost += 1;
            }
            self.ring[(self.start + self.length) % RING] = byte;
            self.length += 1;
        }
        self.recorded += data.len() as u64;
    }
}

/// The sound device, found and running.
pub struct Sound<T: Transport> {
    pub transport: T,
    pub found: Found,
    out: Option<Out>,
    input: Option<In>,
    /// A receive buffer's area, read here: a period and its status.
    area: Vec<u8>,
    /// Bytes played (given back) since the last START.
    pub played: u64,
    /// The device's XRUN events for the stream played.
    pub underruns: u32,
    /// Messages from the device dropped as malformed: an event or a
    /// buffer's used length too short, an id it does not have, a buffer
    /// given back that was not given, a status that is not OK.
    pub dropped: u32,
    /// Jacks plugged in, by id (the first JACKS_MAX), as the events say.
    pub jacks: u8,
    /// The device's XRUN events for the stream recorded.
    pub overruns: u32,
}

fn ok<T: Transport>(transport: &mut T, request: &[u8]) -> Result<(), u32> {
    let mut answer = [0u8; HEADER];
    match transport.control(request, &mut answer) {
        None => Err(0),
        Some(used) => status(&answer, used, HEADER).map_err(|why| match why {
            Refusal::Status(code) => code,
            _ => 0,
        }),
    }
}

impl<T: Transport> Sound<T> {
    /// The device, asked what it has (`find`).
    pub fn new(mut transport: T, jacks: u32, streams: u32) -> Result<Sound<T>, Refusal> {
        let found = find(&mut transport, jacks, streams)?;
        Ok(Sound { transport, found, out: None, input: None, area: vec![0; PERIOD_MAX + PCM_STATUS], played: 0, underruns: 0, dropped: 0, jacks: 0, overruns: 0 })
    }

    pub fn running(&self) -> bool {
        self.out.is_some()
    }

    /// The bytes given and not yet played: staged, and with the device.
    pub fn pending(&self) -> u64 {
        self.out.as_ref().map_or(0, |out| out.in_flight_bytes + out.staged_length as u64)
    }

    /// The lead: what is kept ahead of the device, in bytes.
    pub fn lead(&self) -> u64 {
        self.out.as_ref().map_or(0, |out| (out.period * LEAD_PERIODS) as u64)
    }

    /// Plays `rate` Hz, `channels`, `bits` (16, or 24 and 32 in four
    /// bytes) from now, ending whatever played: SET_PARAMS (5 ms
    /// periods, four of them), PREPARE. PCM_START is sent once the lead
    /// is with the device.
    pub fn start(&mut self, rate: u32, channels: u8, bits: u8) -> Result<(), Failure> {
        self.stop();
        let format = format_for(bits).ok_or(Failure::Unsupported)?;
        if channels > CHANNELS_MAX || rate > RATE_MAX {
            return Err(Failure::Unsupported);
        }
        let (stream, info) = self.found.output;
        let rate_index = info.takes(rate, channels, format).ok_or(Failure::Unsupported)?;
        let frame = frame_bytes(channels, format) as usize;
        let period = (rate / (1000 / PERIOD_MS)).max(1) as usize * frame;
        let params = set_params(stream, (period * PERIODS) as u32, period as u32, channels, format, rate_index);
        ok(&mut self.transport, &params).map_err(|code| if code == code::S_NOT_SUPP { Failure::Unsupported } else { Failure::Device })?;
        ok(&mut self.transport, &pcm(code::PCM_PREPARE, stream)).map_err(|_| Failure::Device)?;
        self.out = Some(Out { stream, period, frame, in_flight: 0, in_flight_bytes: 0, staged: vec![0; period], staged_length: 0, started: false, lengths: [0; PERIODS], oldest: 0 });
        self.played = 0;
        self.underruns = 0;
        Ok(())
    }

    /// Takes as much of `samples` as there is room for: whole periods go
    /// to the device while it has fewer than PERIODS. Returns how many
    /// bytes were taken (0 when full: wait, `poll`, feed again).
    pub fn feed(&mut self, samples: &[u8]) -> usize {
        let Some(out) = self.out.as_mut() else { return 0 };
        let mut taken = 0;
        while taken < samples.len() {
            if out.staged_length == out.period {
                if out.in_flight >= PERIODS || self.transport.play_room() == 0 || !self.transport.play(out.stream, &out.staged[..out.period]) {
                    break;
                }
                out.given(out.period);
                out.staged_length = 0;
            }
            let n = (out.period - out.staged_length).min(samples.len() - taken);
            out.staged[out.staged_length..out.staged_length + n].copy_from_slice(&samples[taken..taken + n]);
            out.staged_length += n;
            taken += n;
        }
        // A full period waiting goes at once, if it can.
        if out.staged_length == out.period && out.in_flight < PERIODS && self.transport.play_room() > 0 && self.transport.play(out.stream, &out.staged[..out.period]) {
            out.given(out.period);
            out.staged_length = 0;
        }
        if !out.started && out.in_flight >= LEAD_PERIODS {
            self.begin_now();
        }
        taken
    }

    /// Takes all of `samples`, waiting for the device to give buffers
    /// back as it plays (what paces the audio service, K239) - in bounded
    /// time (virtio-reset-2): until then this waited for ever on a device
    /// that had stopped, and its client with it. With nothing taken and
    /// nothing given back for GONE_WRONG_AFTER the device is asked
    /// whether it has gone wrong (Broken), and then that often; after
    /// FEED_WAIT it is given up on (Device). A buffer given back with a
    /// status that is not OK ends it at once (Device), as `poll`.
    pub fn feed_all(&mut self, samples: &[u8]) -> Result<(), Failure> {
        let mut done = 0;
        let mut since = self.transport.ticks();
        let mut asked = since;
        loop {
            let before = (done, self.played);
            done += self.feed(&samples[done..]);
            self.poll()?;
            if done >= samples.len() {
                return Ok(());
            }
            let now = self.transport.ticks();
            if (done, self.played) != before {
                (since, asked) = (now, now);
            } else {
                if now.saturating_sub(asked) >= GONE_WRONG_AFTER {
                    asked = now;
                    if self.transport.gone_wrong() {
                        return Err(Failure::Broken);
                    }
                }
                if now.saturating_sub(since) >= FEED_WAIT {
                    return Err(Failure::Device);
                }
            }
            self.transport.pause();
        }
    }

    fn begin_now(&mut self) {
        let Some(out) = self.out.as_mut() else { return };
        if out.started {
            return;
        }
        let stream = out.stream;
        out.started = true;
        if ok(&mut self.transport, &pcm(code::PCM_START, stream)).is_err() {
            self.dropped += 1;
        }
    }

    /// What the device has given back and said since the last look:
    /// played buffers counted, events read. Err if a buffer came back
    /// with a status that is not OK, or the device would not start.
    pub fn poll(&mut self) -> Result<(), Failure> {
        let mut failed = false;
        while let Some((used, status)) = self.transport.played() {
            let Some(out) = self.out.as_mut() else {
                // Nothing playing: an old buffer, or one never given.
                self.dropped += 1;
                continue;
            };
            if out.in_flight == 0 {
                self.dropped += 1;
                continue;
            }
            self.played += out.back() as u64;
            let code = u32::from_le_bytes([status[0], status[1], status[2], status[3]]);
            if (used as usize) < PCM_STATUS || code != code::S_OK {
                self.dropped += 1;
                failed = true;
            }
        }
        self.events();
        if failed { Err(Failure::Device) } else { Ok(()) }
    }

    /// The device's events: underruns of the stream played, and jacks
    /// plugged and unplugged; anything else malformed, dropped.
    fn events(&mut self) {
        while let Some((used, bytes)) = self.transport.event() {
            let Some((code, id)) = event(&bytes, used) else {
                self.dropped += 1;
                continue;
            };
            match code {
                code::EVENT_PCM_XRUN if self.out.as_ref().is_some_and(|out| out.stream == id) => self.underruns += 1,
                code::EVENT_PCM_XRUN if self.input.as_ref().is_some_and(|input| input.stream == id) => self.overruns += 1,
                code::EVENT_PCM_XRUN | code::EVENT_PCM_PERIOD_ELAPSED if id < self.found.streams.min(STREAMS_MAX as u32) => {}
                code::EVENT_JACK_CONNECTED if id < u32::from(self.found.jacks_known) => self.jacks |= 1 << id,
                code::EVENT_JACK_DISCONNECTED if id < u32::from(self.found.jacks_known) => self.jacks &= !(1 << id),
                _ => self.dropped += 1,
            }
        }
    }

    /// No more is coming: what is staged goes (padded to a whole frame),
    /// and the stream starts if it had not.
    pub fn begin(&mut self) {
        if let Some(out) = self.out.as_mut() {
            if out.staged_length > 0 && out.in_flight < PERIODS && self.transport.play_room() > 0 {
                let length = out.staged_length.div_ceil(out.frame) * out.frame;
                out.staged[out.staged_length..length].fill(0);
                if self.transport.play(out.stream, &out.staged[..length]) {
                    out.given(length);
                    out.staged_length = 0;
                }
            }
        }
        self.begin_now();
    }

    /// Plays out what was given, in bounded time (DRAIN_WAIT), then
    /// stops. Whether all of it was played.
    pub fn drain(&mut self) -> Result<(), Failure> {
        if self.out.is_none() {
            return Err(Failure::NotStarted);
        }
        let deadline = self.transport.ticks() + DRAIN_WAIT;
        let mut failed = false;
        loop {
            self.begin();
            failed |= self.poll().is_err();
            if self.pending() == 0 || self.transport.ticks() >= deadline {
                break;
            }
            self.transport.pause();
        }
        let drained = self.pending() == 0;
        self.stop();
        // Asked only when it failed (virtio-reset-2): a register read.
        if drained && !failed {
            Ok(())
        } else if self.transport.gone_wrong() {
            Err(Failure::Broken)
        } else {
            Err(Failure::Device)
        }
    }

    /// Stops at once: PCM_STOP (if started), PCM_RELEASE - the device
    /// gives every buffer back - and those are waited for, in bounded
    /// time (STOP_WAIT).
    pub fn stop(&mut self) {
        let Some(out) = self.out.as_ref() else { return };
        let stream = out.stream;
        if out.started && ok(&mut self.transport, &pcm(code::PCM_STOP, stream)).is_err() {
            self.dropped += 1;
        }
        if ok(&mut self.transport, &pcm(code::PCM_RELEASE, stream)).is_err() {
            self.dropped += 1;
        }
        let deadline = self.transport.ticks() + STOP_WAIT;
        while self.out.as_ref().is_some_and(|out| out.in_flight > 0) && self.transport.ticks() < deadline {
            let _ = self.poll();
            if self.out.as_ref().is_some_and(|out| out.in_flight > 0) {
                self.transport.pause();
            }
        }
        self.out = None;
    }
}

impl<T: Transport> Sound<T> {
    pub fn recording(&self) -> bool {
        self.input.is_some()
    }

    /// Records `rate` Hz, `channels`, `bits` from the input stream, from
    /// now; what was recorded and not taken before is dropped.
    pub fn record(&mut self, rate: u32, channels: u8, bits: u8) -> Result<(), Failure> {
        let Some((stream, info)) = self.found.input else { return Err(Failure::NoInput) };
        self.record_stop();
        let format = format_for(bits).ok_or(Failure::Unsupported)?;
        if channels > CHANNELS_MAX || rate > RATE_MAX {
            return Err(Failure::Unsupported);
        }
        let rate_index = info.takes(rate, channels, format).ok_or(Failure::Unsupported)?;
        let period = (rate / (1000 / PERIOD_IN_MS)).max(1) as usize * frame_bytes(channels, format) as usize;
        let params = set_params(stream, (period * PERIODS_IN) as u32, period as u32, channels, format, rate_index);
        ok(&mut self.transport, &params).map_err(|code| if code == code::S_NOT_SUPP { Failure::Unsupported } else { Failure::Device })?;
        ok(&mut self.transport, &pcm(code::PCM_PREPARE, stream)).map_err(|_| Failure::Device)?;
        let mut input = In { stream, period, offered: 0, ring: vec![0; RING], start: 0, length: 0, recorded: 0, lost: 0 };
        while input.offered < PERIODS_IN && self.transport.listen_room() > 0 && self.transport.listen(stream, period as u32) {
            input.offered += 1;
        }
        self.input = Some(input);
        self.overruns = 0;
        if ok(&mut self.transport, &pcm(code::PCM_START, stream)).is_err() {
            self.record_stop();
            return Err(Failure::Device);
        }
        Ok(())
    }

    /// What the device has recorded since the last look, into the ring;
    /// each buffer offered again. A buffer whose used length is under
    /// its status or over its period and status, or whose status is not
    /// OK, brings nothing: dropped (and Err).
    pub fn record_poll(&mut self) -> Result<(), Failure> {
        let mut failed = false;
        loop {
            let Some(input) = self.input.as_mut() else {
                // Not recording: a stale buffer, emptied.
                while self.transport.heard(&mut self.area).is_some() {
                    self.dropped += 1;
                }
                break;
            };
            let area = &mut self.area[..input.period + PCM_STATUS];
            let Some(used) = self.transport.heard(area) else { break };
            if input.offered == 0 {
                self.dropped += 1;
                continue;
            }
            input.offered -= 1;
            let used = used as usize;
            let good = (PCM_STATUS..=input.period + PCM_STATUS).contains(&used) && u32_at(area, used - PCM_STATUS) == code::S_OK;
            if good {
                input.keep(&area[..used - PCM_STATUS]);
            } else {
                self.dropped += 1;
                failed = true;
            }
            if self.transport.listen_room() > 0 && self.transport.listen(input.stream, input.period as u32) {
                input.offered += 1;
            }
        }
        self.events();
        if failed { Err(Failure::Device) } else { Ok(()) }
    }

    /// What has been recorded since the last take, as much as `into`
    /// holds: how many bytes.
    pub fn take(&mut self, into: &mut [u8]) -> Result<usize, Failure> {
        let polled = self.record_poll();
        let Some(input) = self.input.as_mut() else { return Err(Failure::NoInput) };
        let n = input.length.min(into.len());
        for (k, byte) in into[..n].iter_mut().enumerate() {
            *byte = input.ring[(input.start + k) % RING];
        }
        input.start = (input.start + n) % RING;
        input.length -= n;
        polled.map(|()| n)
    }

    /// Recording stopped: STOP, RELEASE, the buffers waited for (in
    /// bounded time). The bytes recorded and those lost (not taken in
    /// time) - zeros if it was not recording.
    pub fn record_stop(&mut self) -> (u64, u64) {
        let Some(input) = self.input.as_ref() else { return (0, 0) };
        let (stream, recorded, lost) = (input.stream, input.recorded, input.lost);
        if ok(&mut self.transport, &pcm(code::PCM_STOP, stream)).is_err() {
            self.dropped += 1;
        }
        if ok(&mut self.transport, &pcm(code::PCM_RELEASE, stream)).is_err() {
            self.dropped += 1;
        }
        let deadline = self.transport.ticks() + STOP_WAIT;
        while self.input.as_ref().is_some_and(|input| input.offered > 0) && self.transport.ticks() < deadline {
            // What comes back now is not kept, nor offered again.
            let input = self.input.as_mut().unwrap();
            let area = &mut self.area[..input.period + PCM_STATUS];
            match self.transport.heard(area) {
                Some(_) => input.offered -= 1,
                None => self.transport.pause(),
            }
        }
        self.input = None;
        (recorded, lost)
    }
}

#[cfg(test)]
mod tests;
