//! USB audio (K240): what a USB Audio Class 1 speaker (and, usb-mic-1,
//! microphone) says about itself, the requests that set it up, and how
//! a stream is cut into packets.
//!
//! A USB speaker (or headset, or a DAC dongle) has two kinds of
//! interface, both of class 1 (audio):
//!
//! ```text
//!   AudioControl (subclass 1): what is inside - terminals and units,
//!     each a class-specific (CS_INTERFACE) descriptor: an input
//!     terminal (the USB stream), a feature unit (volume, mute), an
//!     output terminal (the speaker itself)
//!   AudioStreaming (subclass 2): the stream, in alternate settings -
//!     alternate 0 has no endpoint (no bandwidth used: silent);
//!     each other one is a format:
//!       AS_GENERAL: the terminal it feeds, the format tag (1: PCM)
//!       FORMAT_TYPE I: channels, bytes per sample (the "subframe"),
//!         bits used, and the sample rates it takes
//!       endpoint (9 bytes in UAC1): isochronous OUT, its largest
//!         packet, its interval
//!       EP_GENERAL (CS_ENDPOINT): whether the rate can be set on it
//! ```
//!
//! Isochronous means a packet every interval (each millisecond at full
//! speed), at a time the bus keeps, never retried: what is late is lost.
//! So the host sends exactly the samples one interval plays - 48 frames
//! a millisecond at 48 kHz - and the device plays them as they come.
//!
//! What is parsed here is all the host needs to play to the speaker;
//! `device::set_up` chooses the setting (SET_INTERFACE), sets the rate
//! where the endpoint allows (SET_CUR), and configures the endpoint.
//! Everything is tested on the host: QEMU's `usb-audio`'s descriptors,
//! a speaker with several settings, and a device's mistakes.
//!
//! **USB Audio Class 2** (k240-uac2-1; the class's 2.0 specification):
//! the interfaces say protocol 0x20. What differs from UAC1:
//!
//! ```text
//!   the rate is a clock's, not the endpoint's: a CLOCK_SOURCE entity
//!     (perhaps behind a CLOCK_SELECTOR or a CLOCK_MULTIPLIER) that
//!     the streaming terminal names; its rates are asked of it (a
//!     RANGE request: subranges of min, max and step), and it is set
//!     with a four-byte CUR, if it is programmable
//!   AS_GENERAL holds the channels and a bitmap of formats (bit 0: PCM)
//!   FORMAT_TYPE I is six bytes: the subslot (bytes a sample) and bits
//!   intervals are in microframes (125 us) at high speed
//! ```
//!
//! **The feedback endpoint** of an asynchronous speaker (its own
//! clock): an isochronous IN endpoint beside the OUT one - in UAC1 the
//! one the OUT endpoint's bSynchAddress names, in UAC2 one whose usage
//! is "feedback" - on which it says how many frames it wants each
//! interval (`feedback_rate`). Found and checked here; following it
//! while playing is usbaudio's next step.
//!
//! **A microphone** (usb-mic-1): a streaming setting whose data
//! endpoint is isochronous IN (`microphone`), found by the same walk -
//! in UAC2 its setting is linked to an output terminal (USB streaming,
//! out of the device), which names its clock. Its packets go into the
//! sound buffer's record area, each in a place of its own
//! (`record_place`), are told of with their lengths (`mic::Listener`),
//! and are made a recording's format and kept for TAKE (`put_recorded`,
//! `Kept`).

use crate::xhci::Setup;

/// The audio class, and its two interface subclasses.
pub const CLASS_AUDIO: u8 = 1;
pub const SUBCLASS_CONTROL: u8 = 1;
pub const SUBCLASS_STREAMING: u8 = 2;

/// Class-specific descriptor kinds.
pub const CS_INTERFACE: u8 = 0x24;
pub const CS_ENDPOINT: u8 = 0x25;

/// AudioControl subtypes used here.
pub const FEATURE_UNIT: u8 = 6;
/// AudioStreaming subtypes.
pub const AS_GENERAL: u8 = 1;
pub const FORMAT_TYPE: u8 = 2;
/// EP_GENERAL, the endpoint's class-specific descriptor.
pub const EP_GENERAL: u8 = 1;

/// The one format tag played: PCM.
pub const FORMAT_PCM: u16 = 1;
/// FORMAT_TYPE I: interleaved samples, little-endian.
pub const FORMAT_TYPE_I: u8 = 1;

/// The most discrete rates kept from a setting.
pub const RATES_MAX: usize = 16;
/// UAC2's interface protocol (IP_VERSION_02_00).
pub const PROTOCOL_UAC2: u8 = 0x20;
/// UAC2's clock entities (AudioControl subtypes), and the input
/// terminal's.
pub const INPUT_TERMINAL: u8 = 2;
/// The output terminal: a UAC2 microphone's streaming setting is linked
/// to one (USB streaming, out of the device), which names its clock
/// (usb-mic-1).
pub const OUTPUT_TERMINAL: u8 = 3;
pub const CLOCK_SOURCE: u8 = 0x0A;
pub const CLOCK_SELECTOR: u8 = 0x0B;
pub const CLOCK_MULTIPLIER: u8 = 0x0C;
/// UAC2's requests: CUR and RANGE, and the clock's control that the
/// rate is (SAM_FREQ_CONTROL), in wValue's high byte.
pub const CUR: u8 = 0x01;
pub const RANGE: u8 = 0x02;
pub const CLOCK_FREQ_CONTROL: u16 = 0x01;
/// The most subranges read from a RANGE answer, and the bytes asked
/// for: the count and that many (min, max, step) of four bytes each.
pub const RANGES_MAX: usize = 32;
pub const RANGE_BYTES: u16 = 2 + 12 * RANGES_MAX as u16;
/// The most AudioControl entities kept to find a terminal's clock, and
/// the most steps from the terminal to its clock source.
pub const ENTITIES_MAX: usize = 32;
pub const CLOCK_STEPS_MAX: usize = 8;
/// The rates a continuous subrange is read as: the usual ones in it.
pub const USUAL_RATES: [u32; 13] = [48_000, 44_100, 96_000, 88_200, 32_000, 24_000, 22_050, 16_000, 11_025, 8_000, 192_000, 176_400, 384_000];
/// The highest rate believed.
pub const RATE_MOST: u32 = 768_000;

/// Standard request: SET_INTERFACE (an interface's alternate setting).
pub const SET_INTERFACE: u8 = 11;
/// Audio class request SET_CUR, and the endpoint control it sets here.
pub const SET_CUR: u8 = 0x01;
pub const SAMPLING_FREQ_CONTROL: u16 = 0x01;

/// How an isochronous endpoint keeps time with the host (bits 2-3 of
/// its attributes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sync {
    None,
    /// Its own clock: it says, on a feedback endpoint, how much it wants.
    Asynchronous,
    /// It follows whatever comes.
    Adaptive,
    /// It follows the bus's frames.
    Synchronous,
}

/// One playable setting of a speaker's streaming interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Speaker {
    /// The AudioControl interface, and its first feature unit (volume,
    /// mute) if it has one - for later: the mixer sets the volume itself.
    pub control_interface: u8,
    pub feature_unit: Option<u8>,
    /// The AudioStreaming interface and the alternate setting.
    pub interface: u8,
    pub alternate: u8,
    /// The isochronous OUT endpoint: address, largest packet, bInterval.
    pub endpoint: u8,
    pub packet: u16,
    pub interval: u8,
    pub sync: Sync,
    /// The endpoint takes SET_CUR of its rate (UAC1).
    pub rate_control: bool,
    /// 1 or 2: the class's version (k240-uac2-1).
    pub version: u8,
    /// UAC2: the clock source the stream's terminal runs from, and
    /// whether the host may set its rate. (0 in UAC1.)
    pub clock: u8,
    pub clock_programmable: bool,
    /// The streaming terminal the setting feeds (AS_GENERAL's).
    pub terminal: u8,
    /// The feedback endpoint (an asynchronous speaker's), 0 if none:
    /// its address, largest packet, bInterval, and (UAC1) bRefresh.
    pub feedback: u8,
    pub feedback_packet: u16,
    pub feedback_interval: u8,
    pub feedback_refresh: u8,
    pub channels: u8,
    /// Bytes per sample (the subframe: 1 to 4), and the bits used.
    pub sample_bytes: u8,
    pub bits: u8,
    /// The rates: discrete ones, or (count 0) the range `low..=high`.
    pub rates: [u32; RATES_MAX],
    pub rate_count: u8,
    pub low: u32,
    pub high: u32,
}

impl Speaker {
    /// Bytes per frame: a sample for each channel.
    pub const fn frame_bytes(&self) -> usize {
        self.channels as usize * self.sample_bytes as usize
    }

    /// Whether it plays at `rate`.
    pub fn takes(&self, rate: u32) -> bool {
        if self.rate_count == 0 {
            (self.low..=self.high).contains(&rate)
        } else {
            self.rates[..usize::from(self.rate_count)].contains(&rate)
        }
    }

    /// The rate to play at: 48 kHz if it takes it (what the mixer will
    /// run at, K242), else 44.1 kHz, else its highest.
    pub fn best_rate(&self) -> u32 {
        for rate in [48_000, 44_100] {
            if self.takes(rate) {
                return rate;
            }
        }
        if self.rate_count == 0 {
            self.high
        } else {
            self.rates[..usize::from(self.rate_count)].iter().copied().max().unwrap_or(0)
        }
    }

    /// The time between packets, in microseconds: bInterval is 2^(n-1)
    /// frames (1 ms each) at full speed, 2^(n-1) microframes (125 us)
    /// at high speed.
    pub fn interval_us(&self, high_speed: bool) -> u32 {
        let unit = if high_speed { 125 } else { 1000 };
        unit << (self.interval.clamp(1, 16) - 1)
    }

    /// Whether the largest packet holds an interval's frames at `rate`
    /// (rounded up: an interval may carry one more than the average).
    pub fn fits(&self, rate: u32, high_speed: bool) -> bool {
        let frames = (u64::from(rate) * u64::from(self.interval_us(high_speed))).div_ceil(1_000_000) as usize;
        frames * self.frame_bytes() <= usize::from(self.packet & 0x7FF)
    }

    /// How good a setting is to play the mixer's stereo 16-bit sound:
    /// stereo first, then 16 bits (then more), then any.
    fn score(&self) -> u32 {
        let channels = match self.channels {
            2 => 30,
            1 => 10,
            _ => 20, // more: the first two are left and right (K242 down-mixes)
        };
        let bytes = match self.sample_bytes {
            2 => 3,
            3 | 4 => 2,
            _ => 1,
        };
        channels + bytes
    }
}

/// A setting being read: what came so far.
#[derive(Clone, Copy)]
struct Reading {
    speaker: Speaker,
    pcm: bool,
    format: bool,
    endpoint: bool,
    /// UAC1: the OUT endpoint's bSynchAddress (the feedback endpoint).
    synch: u8,
}

/// An AudioControl entity, kept to find a UAC2 terminal's clock: its
/// id, its subtype, the entity it runs from (an input terminal's clock,
/// a multiplier's source, a selector's first input), and (a clock
/// source) whether its rate may be set.
#[derive(Clone, Copy, Default)]
struct Entity {
    id: u8,
    kind: u8,
    from: u8,
    programmable: bool,
}

/// The clock source `terminal` runs from, following selectors (their
/// first input: the default one) and multipliers, in at most
/// CLOCK_STEPS_MAX steps (a loop of them is no clock). A speaker's
/// setting is linked to an input terminal (the USB stream into the
/// device), a microphone's to an output terminal (usb-mic-1).
fn clock_of(entities: &[Entity], terminal: u8, way: Way) -> Option<(u8, bool)> {
    let find = |id: u8| entities.iter().find(|e| e.id == id && id != 0);
    let linked = if way == Way::Out { INPUT_TERMINAL } else { OUTPUT_TERMINAL };
    let start = find(terminal).filter(|e| e.kind == linked)?;
    let mut id = start.from;
    for _ in 0..CLOCK_STEPS_MAX {
        let e = find(id)?;
        match e.kind {
            CLOCK_SOURCE => return Some((e.id, e.programmable)),
            CLOCK_SELECTOR | CLOCK_MULTIPLIER => id = e.from,
            _ => return None,
        }
    }
    None
}

/// The best playable setting in a configuration's bytes, if there is
/// one: an AudioStreaming alternate setting with PCM in FORMAT_TYPE I,
/// 1 to 8 channels of 1 to 4 bytes, an isochronous OUT endpoint, and a
/// rate. A descriptor whose length is under 2 or runs past the end ends
/// the walk, as in `descriptor::configuration`.
pub fn speaker(bytes: &[u8]) -> Option<Speaker> {
    setting(bytes, Way::Out)
}

/// Which way a streaming setting's sound goes: to the device (a
/// speaker's isochronous OUT endpoint) or from it (a microphone's
/// isochronous IN endpoint; usb-mic-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Out,
    In,
}

/// The best recording setting in a configuration's bytes, if there is
/// one (usb-mic-1): as `speaker`'s, but its data endpoint isochronous IN
/// - in UAC2 one of the data usage (0) or the implicit-feedback data
/// usage (2), never a speaker's feedback endpoint (1) - and its samples
/// 2 to 4 bytes (what `hda::mix::read_sample` reads; an 8-bit microphone
/// is not recorded). The same walk: a headset's two streaming
/// interfaces are told apart by their endpoints' direction alone, as
/// the class says (the terminal a setting is linked to is an input
/// terminal of the microphone's kind for recording, but devices are
/// lax about terminal types and Linux does not look either).
pub fn microphone(bytes: &[u8]) -> Option<Speaker> {
    setting(bytes, Way::In)
}

fn setting(bytes: &[u8], way: Way) -> Option<Speaker> {
    let total = crate::descriptor::configuration_length(bytes)?;
    let bytes = &bytes[..usize::from(total).min(bytes.len())];
    let mut control: Option<(u8, Option<u8>)> = None;
    // The interface being walked: its number, alternate, class, subclass.
    let mut current = (0u8, 0u8, 0u8, 0u8);
    let mut reading: Option<Reading> = None;
    let mut best: Option<Speaker> = None;
    let mut entities = [Entity::default(); ENTITIES_MAX];
    let mut entity_count = 0;
    let finish = |reading: &mut Option<Reading>, best: &mut Option<Speaker>, entities: &[Entity]| {
        if let Some(r) = reading.take() {
            let mut s = r.speaker;
            // UAC2: the rates are the clock's, asked later (`ranges`).
            let timed = if s.version == 2 {
                match clock_of(entities, s.terminal, way) {
                    Some((clock, programmable)) => {
                        (s.clock, s.clock_programmable) = (clock, programmable);
                        true
                    }
                    None => false,
                }
            } else {
                s.rate_count > 0 || (s.low > 0 && s.low <= s.high)
            };
            // UAC1's feedback endpoint is the one the OUT one names. (A
            // microphone's is never found: usb-mic-1.)
            if s.version == 1 && (s.feedback != r.synch || r.synch == 0) {
                (s.feedback, s.feedback_packet, s.feedback_interval, s.feedback_refresh) = (0, 0, 0, 0);
            }
            // A microphone's samples: 2 to 4 bytes (usb-mic-1).
            let smallest = if way == Way::In { 2 } else { 1 };
            let playable = r.pcm
                && r.format
                && r.endpoint
                && timed
                && (1..=8).contains(&s.channels)
                && (smallest..=4).contains(&s.sample_bytes)
                && s.bits <= 8 * s.sample_bytes;
            if playable && best.is_none_or(|b| s.score() > b.score()) {
                *best = Some(s);
            }
        }
    };
    let mut at = 0;
    while at + 2 <= bytes.len() {
        let length = usize::from(bytes[at]);
        if length < 2 || at + length > bytes.len() {
            break;
        }
        let d = &bytes[at..at + length];
        match d[1] {
            crate::descriptor::INTERFACE if length >= 9 => {
                finish(&mut reading, &mut best, &entities[..entity_count]);
                current = (d[2], d[3], d[5], d[6]);
                let version = if d[7] == PROTOCOL_UAC2 { 2 } else { 1 };
                if (d[5], d[6]) == (CLASS_AUDIO, SUBCLASS_CONTROL) && control.is_none() {
                    control = Some((d[2], None));
                }
                if (d[5], d[6]) == (CLASS_AUDIO, SUBCLASS_STREAMING) && d[3] != 0 {
                    reading = Some(Reading {
                        speaker: Speaker {
                            control_interface: control.map_or(0, |c| c.0),
                            feature_unit: control.and_then(|c| c.1),
                            interface: d[2],
                            alternate: d[3],
                            endpoint: 0,
                            packet: 0,
                            interval: 1,
                            sync: Sync::None,
                            rate_control: false,
                            version,
                            clock: 0,
                            clock_programmable: false,
                            terminal: 0,
                            feedback: 0,
                            feedback_packet: 0,
                            feedback_interval: 0,
                            feedback_refresh: 0,
                            channels: 0,
                            sample_bytes: 0,
                            bits: 0,
                            rates: [0; RATES_MAX],
                            rate_count: 0,
                            low: 0,
                            high: 0,
                        },
                        pcm: false,
                        format: false,
                        endpoint: false,
                        synch: 0,
                    });
                }
            }
            CS_INTERFACE if length >= 3 => {
                let in_control = (current.2, current.3) == (CLASS_AUDIO, SUBCLASS_CONTROL);
                let mut keep = |e: Entity| {
                    if entity_count < ENTITIES_MAX && e.id != 0 {
                        entities[entity_count] = e;
                        entity_count += 1;
                    }
                };
                match (in_control, d[2], reading.as_mut()) {
                    (true, FEATURE_UNIT, _) if length >= 4 => {
                        if let Some(c) = control.as_mut().filter(|c| c.1.is_none() && c.0 == current.0) {
                            c.1 = Some(d[3]);
                        }
                    }
                    // UAC2's: an input terminal's clock (bCSourceID), the
                    // clock entities.
                    (true, INPUT_TERMINAL, _) if length >= 17 => keep(Entity { id: d[3], kind: INPUT_TERMINAL, from: d[7], programmable: false }),
                    // UAC2's output terminal (12 bytes): its clock at 8
                    // (usb-mic-1). UAC1's are 9 bytes, and not kept.
                    (true, OUTPUT_TERMINAL, _) if length >= 12 => keep(Entity { id: d[3], kind: OUTPUT_TERMINAL, from: d[8], programmable: false }),
                    (true, CLOCK_SOURCE, _) if length >= 8 => keep(Entity { id: d[3], kind: CLOCK_SOURCE, from: 0, programmable: d[5] & 0x3 == 0x3 }),
                    (true, CLOCK_SELECTOR, _) if length >= 6 && d[4] >= 1 => keep(Entity { id: d[3], kind: CLOCK_SELECTOR, from: d[5], programmable: false }),
                    (true, CLOCK_MULTIPLIER, _) if length >= 7 => keep(Entity { id: d[3], kind: CLOCK_MULTIPLIER, from: d[4], programmable: false }),
                    (false, AS_GENERAL, Some(r)) if r.speaker.version == 2 && length >= 16 => {
                        // bTerminalLink, bmFormats (bit 0 PCM), bNrChannels.
                        r.speaker.terminal = d[3];
                        r.pcm = u32::from_le_bytes([d[6], d[7], d[8], d[9]]) & 1 != 0;
                        r.speaker.channels = d[10];
                    }
                    (false, FORMAT_TYPE, Some(r)) if r.speaker.version == 2 && length >= 6 && d[3] == FORMAT_TYPE_I => {
                        (r.speaker.sample_bytes, r.speaker.bits) = (d[4], d[5]);
                        r.format = true;
                    }
                    (false, AS_GENERAL, Some(r)) if r.speaker.version == 1 && length >= 7 => {
                        r.speaker.terminal = d[3];
                        r.pcm = u16::from_le_bytes([d[5], d[6]]) == FORMAT_PCM;
                    }
                    (false, FORMAT_TYPE, Some(r)) if r.speaker.version == 1 && length >= 8 && d[3] == FORMAT_TYPE_I => {
                        let s = &mut r.speaker;
                        (s.channels, s.sample_bytes, s.bits) = (d[4], d[5], d[6]);
                        let count = usize::from(d[7]);
                        let rate = |n: usize| -> Option<u32> {
                            let b = d.get(8 + 3 * n..11 + 3 * n)?;
                            Some(u32::from_le_bytes([b[0], b[1], b[2], 0]))
                        };
                        if count == 0 {
                            if let (Some(low), Some(high)) = (rate(0), rate(1)) {
                                (s.low, s.high) = (low, high);
                                r.format = true;
                            }
                        } else {
                            let mut kept = 0;
                            for n in 0..count {
                                let Some(hz) = rate(n) else { break };
                                if hz > 0 && kept < RATES_MAX {
                                    s.rates[kept] = hz;
                                    kept += 1;
                                }
                            }
                            s.rate_count = kept as u8;
                            r.format = kept > 0;
                        }
                    }
                    _ => {}
                }
            }
            crate::descriptor::ENDPOINT if length >= 7 => {
                if let Some(r) = reading.as_mut() {
                    let isochronous = d[3] & 0x3 == 1;
                    let out = d[2] & 0x80 == 0;
                    let packet = u16::from_le_bytes([d[4], d[5]]) & 0x7FF;
                    // A feedback endpoint: isochronous IN - in UAC2 of
                    // the feedback usage (bits 4-5: 1), in UAC1 the one
                    // the OUT endpoint names (checked at `finish`).
                    let usage = (d[3] >> 4) & 0x3;
                    let feedback_packet = if r.speaker.version == 2 { 4 } else { 3 };
                    // The setting's data endpoint: a speaker's isochronous
                    // OUT one; a microphone's (usb-mic-1) isochronous IN,
                    // not of UAC2's feedback usage. An adaptive
                    // microphone's synch endpoint (OUT: the host's clock
                    // told it) is not used - such microphones are rare,
                    // and run at their nominal rate.
                    let data = match way {
                        Way::Out => out,
                        Way::In => !out && !(r.speaker.version == 2 && usage == 1),
                    };
                    if way == Way::Out && isochronous && !out && r.speaker.feedback == 0 && d[2] & 0x0F != 0 && packet >= feedback_packet && (if r.speaker.version == 2 { usage == 1 } else { usage == 0 || usage == 1 }) {
                        let s = &mut r.speaker;
                        s.feedback = d[2];
                        s.feedback_packet = packet;
                        s.feedback_interval = d[6].clamp(1, 16);
                        s.feedback_refresh = if length >= 9 { d[7] } else { 0 };
                    }
                    if isochronous && data && !r.endpoint && packet > 0 && d[2] & 0x0F != 0 {
                        if way == Way::Out && length >= 9 {
                            r.synch = d[8];
                        }
                        let s = &mut r.speaker;
                        s.endpoint = d[2];
                        s.packet = packet;
                        s.interval = d[6].clamp(1, 16);
                        s.sync = match (d[3] >> 2) & 0x3 {
                            1 => Sync::Asynchronous,
                            2 => Sync::Adaptive,
                            3 => Sync::Synchronous,
                            _ => Sync::None,
                        };
                        r.endpoint = true;
                    }
                }
            }
            CS_ENDPOINT if length >= 4 && d[2] == EP_GENERAL => {
                if let Some(r) = reading.as_mut().filter(|r| r.endpoint) {
                    r.speaker.rate_control = d[3] & 1 != 0;
                }
            }
            _ => {}
        }
        at += length;
    }
    finish(&mut reading, &mut best, &entities[..entity_count]);
    best
}

/// UAC2: RANGE of a clock's rate - asked of the AudioControl interface,
/// the clock's id in wIndex's high byte.
pub const fn get_rate_range(clock: u8, interface: u8) -> Setup {
    Setup { request_type: 0xA1, request: RANGE, value: CLOCK_FREQ_CONTROL << 8, index: (clock as u16) << 8 | interface as u16, length: RANGE_BYTES }
}

/// UAC2: CUR of a clock's rate, read (four bytes, in Hz).
pub const fn get_rate(clock: u8, interface: u8) -> Setup {
    Setup { request_type: 0xA1, request: CUR, value: CLOCK_FREQ_CONTROL << 8, index: (clock as u16) << 8 | interface as u16, length: 4 }
}

/// UAC2: CUR of a clock's rate, set; its data the rate's four bytes.
pub const fn set_clock_rate(clock: u8, interface: u8) -> Setup {
    Setup { request_type: 0x21, request: CUR, value: CLOCK_FREQ_CONTROL << 8, index: (clock as u16) << 8 | interface as u16, length: 4 }
}

/// UAC2: a RANGE answer read into `speaker`'s rates - each subrange of
/// one rate that rate, each wider one the usual rates in it on its
/// step - at most RANGES_MAX subranges and RATES_MAX rates, none 0 or
/// past RATE_MOST, none twice. The answer is the device's: a count
/// past what came, a subrange whose min is past its max, are cut off
/// there. True if any rate was found.
pub fn ranges(answer: &[u8], speaker: &mut Speaker) -> bool {
    let Some(count) = answer.get(..2).map(|b| usize::from(u16::from_le_bytes([b[0], b[1]]))) else { return false };
    let word = |at: usize| answer.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let mut kept = 0usize;
    let mut rates = [0u32; RATES_MAX];
    let mut add = |rate: u32, kept: &mut usize| {
        if (1..=RATE_MOST).contains(&rate) && *kept < RATES_MAX && !rates[..*kept].contains(&rate) {
            rates[*kept] = rate;
            *kept += 1;
        }
    };
    for n in 0..count.min(RANGES_MAX) {
        let at = 2 + 12 * n;
        let (Some(min), Some(max), Some(step)) = (word(at), word(at + 4), word(at + 8)) else { break };
        if min > max {
            break;
        }
        if min == max {
            add(min, &mut kept);
        } else {
            for rate in USUAL_RATES {
                if (min..=max).contains(&rate) && (step == 0 || (rate - min) % step == 0) {
                    add(rate, &mut kept);
                }
            }
        }
    }
    speaker.rates = rates;
    speaker.rate_count = kept as u8;
    (speaker.low, speaker.high) = (0, 0);
    kept > 0
}

/// UAC2: a CUR answer (four bytes, Hz) as the clock's one rate - for a
/// clock that answers no RANGE. False if it is not one.
pub fn one_rate(answer: &[u8], speaker: &mut Speaker) -> bool {
    let Some(b) = answer.get(..4) else { return false };
    let rate = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    if !(1..=RATE_MOST).contains(&rate) {
        return false;
    }
    speaker.rates = [0; RATES_MAX];
    speaker.rates[0] = rate;
    speaker.rate_count = 1;
    (speaker.low, speaker.high) = (0, 0);
    true
}

/// What a feedback endpoint said, as the rate the speaker wants, in
/// thousandths of a frame a second: at full speed three bytes, frames
/// a frame (1 ms) in 10.14 fixed point; at high speed four, frames a
/// microframe (125 us) in 16.16 - though some full-speed devices send
/// four bytes in 16.16, which is told apart by its length. None for
/// anything else, or for a rate more than an eighth away from
/// `nominal` (a device's mistake, not its clock's drift).
pub fn feedback_rate(bytes: &[u8], high_speed: bool, nominal: u32) -> Option<u64> {
    let millihertz = match (high_speed, bytes.len()) {
        (false, 3) => (u64::from(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0])) * 1_000_000) >> 14,
        (false, 4) => (u64::from(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])) * 1_000_000) >> 16,
        (true, 4) => (u64::from(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])) * 8_000_000) >> 16,
        _ => return None,
    };
    let nominal = u64::from(nominal) * 1000;
    let slack = nominal / 8;
    (nominal > 0 && millihertz >= nominal - slack && millihertz <= nominal + slack).then_some(millihertz)
}

/// SET_INTERFACE: `interface` to its alternate setting `alternate`.
pub const fn set_interface(interface: u8, alternate: u8) -> Setup {
    Setup { request_type: 0x01, request: SET_INTERFACE, value: alternate as u16, index: interface as u16, length: 0 }
}

/// SET_CUR of an endpoint's sampling frequency; its data is the rate's
/// three bytes (`rate_bytes`).
pub const fn set_rate(endpoint: u8) -> Setup {
    Setup { request_type: 0x22, request: SET_CUR, value: SAMPLING_FREQ_CONTROL << 8, index: endpoint as u16, length: 3 }
}

pub fn rate_bytes(rate: u32) -> [u8; 3] {
    let b = rate.to_le_bytes();
    [b[0], b[1], b[2]]
}

/// The packets of `frames` frames cut into `packets` packets, as evenly
/// as whole frames go (the first ones longer) - frame `n` of each is
/// where the running total crosses it, so the sizes of any run of
/// packets differ from the average by less than a frame. Returns each
/// packet's frames, `packets` of them (at most `out.len()`).
pub fn split(frames: usize, packets: usize, out: &mut [usize]) -> usize {
    let packets = packets.min(out.len());
    if packets == 0 {
        return 0;
    }
    let mut given = 0;
    for (n, slot) in out.iter_mut().take(packets).enumerate() {
        let upto = (frames * (n + 1)).div_ceil(packets);
        *slot = upto - given;
        given = upto;
    }
    packets
}

/// How many packets `frames` frames need, at `per_packet` frames each
/// at most.
pub fn packets_for(frames: usize, per_packet: usize) -> usize {
    frames.div_ceil(per_packet.max(1))
}

/// How many frames each batch carries (k240-feedback-1): the rate the
/// speaker wants - its nominal one, or what its feedback endpoint said -
/// times the batch's time, the fraction carried to the next batch, so
/// that over many batches exactly that rate is sent. An asynchronous
/// speaker plays by its own clock: sent the nominal rate, its buffer
/// would slowly fill or empty, and it would drop or repeat a little.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pace {
    /// Thousandths of a frame a second.
    pub millihertz: u64,
    /// The nominal rate, which `follow` keeps within an eighth of.
    nominal: u64,
    /// What is owed of a frame, in frames times 10^-9.
    carry: u64,
}

/// A frame, in what `Pace` counts: millihertz times microseconds.
const FRAME_UNITS: u64 = 1_000_000_000;

impl Pace {
    pub const fn new(rate: u32) -> Pace {
        Pace { millihertz: rate as u64 * 1000, nominal: rate as u64 * 1000, carry: 0 }
    }

    /// The speaker said it wants this rate: taken if within an eighth
    /// of the nominal one (else it is kept as it was; false).
    pub fn follow(&mut self, millihertz: u64) -> bool {
        let slack = self.nominal / 8;
        let near = millihertz >= self.nominal - slack && millihertz <= self.nominal + slack;
        if near {
            self.millihertz = millihertz;
        }
        near
    }

    /// The frames for `packets` packets of `interval_us` each, at most
    /// `most` (the packets' room): what is owed carried on, unless the
    /// room cut it - then it is dropped, not owed for ever.
    pub fn frames(&mut self, packets: usize, interval_us: u32, most: usize) -> usize {
        let time = packets as u64 * u64::from(interval_us.min(1_000_000));
        let units = self.millihertz * time + self.carry;
        let frames = units / FRAME_UNITS;
        if frames as usize > most {
            self.carry = 0;
            return most;
        }
        self.carry = units % FRAME_UNITS;
        frames as usize
    }
}

/// What a speaker's driver keeps ahead of it, in ms (K239,
/// small-audio-1): `hda::Player`'s rule (k239-lead-1), which usbaudio
/// asserts these equal. It starts at `LEAD_MS`; an underrun makes it
/// `LEAD_STEP_MS` longer, up to `LEAD_MOST_MS`; after `RELAX_MS` of
/// sound played with no underrun, a lead that grew is a step shorter
/// again, down to `LEAD_MS`. Every underrun and every step back starts
/// the `RELAX_MS` again, so a bus that cannot keep the short lead has an
/// underrun at most every few seconds, not at each step back.
pub const LEAD_MS: u32 = 10;
pub const LEAD_STEP_MS: u32 = 10;
pub const LEAD_MOST_MS: u32 = 100;
pub const RELAX_MS: u32 = 5000;
/// The first this many ms of a stream played do not count as underruns
/// (`hda::START_GRACE_MS`'s rule): a device with a buffer of its own -
/// QEMU's `usb-audio` - takes the first batches at once, faster than it
/// plays them, and the controller answers them so; nothing is heard
/// missing. With a 10 ms lead every sound began with such an
/// "underrun" and its lead grown to 20 ms (small-audio-1's first boot).
pub const START_GRACE_MS: u32 = 100;

/// A stream's lead (`LEAD_MS`'s rule), counted in the speaker's frames
/// played - what the bus has answered - since the stream's start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lead {
    rate: u32,
    ms: u32,
    most: u32,
    /// The frames played at the last underrun or step back.
    steady_since: u64,
}

impl Lead {
    pub const fn new(rate: u32) -> Lead {
        Lead { rate, ms: LEAD_MS, most: LEAD_MS, steady_since: 0 }
    }

    /// The lead now, in ms.
    pub const fn ms(&self) -> u32 {
        self.ms
    }

    /// The longest it was since `new`, in ms.
    pub const fn most(&self) -> u32 {
        self.most
    }

    /// The lead now, in frames at the speaker's rate.
    pub fn frames(&self) -> usize {
        (u64::from(self.rate) * u64::from(self.ms) / 1000) as usize
    }

    /// The speaker ran dry with `played` frames played: a step longer,
    /// and true - unless in the start grace (`START_GRACE_MS`): then not
    /// an underrun, false.
    pub fn underrun(&mut self, played: u64) -> bool {
        if played < u64::from(self.rate) * u64::from(START_GRACE_MS) / 1000 {
            return false;
        }
        self.ms = (self.ms + LEAD_STEP_MS).min(LEAD_MOST_MS);
        self.most = self.most.max(self.ms);
        self.steady_since = played;
        true
    }

    /// `played` frames played so far: a lead that grew, steady for
    /// `RELAX_MS` since, a step shorter.
    pub fn played(&mut self, played: u64) {
        let relax = u64::from(self.rate) * u64::from(RELAX_MS) / 1000;
        if self.ms > LEAD_MS && played >= self.steady_since.saturating_add(relax) {
            self.ms = self.ms.saturating_sub(LEAD_STEP_MS).max(LEAD_MS);
            self.steady_since = played;
        }
    }
}

/// The sound buffer a speaker's class driver writes its packets into
/// (K240): DMA memory of its own, init's, handed over as the sticks'
/// buffer is. Sixteen pages: each batch of packets is in a page of its
/// own (`BATCH_SPAN`), so no packet crosses a page - nor the 64 KiB
/// boundaries a TRB may not cross.
///
/// usb-mic-1: eight more pages after those, a microphone's packets
/// (`RECORD_AT`): the controller writes each into a place of its own
/// (`record_place`), and the class driver reads it from there once the
/// bus says it came (`Message::Heard`). The speaker's batches stay in
/// the first `PLAY` bytes (`class::iso_allowed`).
pub const PLAY: usize = 16 * crate::xhci::layout::PAGE;
pub const RECORD_AT: usize = PLAY;
pub const RECORD_BYTES: usize = 8 * crate::xhci::layout::PAGE;
pub const BUFFER: usize = PLAY + RECORD_BYTES;
pub const BATCH_SPAN: usize = crate::xhci::layout::PAGE;
/// The most packets in one batch (one request to the bus driver).
pub const BATCH_PACKETS_MAX: usize = 8;
/// The most packets queued on the endpoint at once: its ring is 64 TRBs,
/// one of them the Link.
pub const QUEUED_MAX: usize = 48;

/// A microphone's packets (usb-mic-1): how many are read at once - a
/// TRB each on its ring, which is `xhci::MIC_RING_TRBS` long, one of
/// them the Link - and how long, at most, they cover: 16 ms, so that
/// the bus driver, which queues the next as each comes, may be late by
/// that much before an interval goes unread (a missed one is silence in
/// the recording, and counted).
pub const RECORD_QUEUED_MAX: usize = crate::xhci::MIC_RING_TRBS - 2;
pub const RECORD_QUEUED_US: u32 = 16_000;
/// The most packets one `Heard` tells of.
pub const HEARD_MAX: usize = 8;

/// The bytes asked for in each of a microphone's packets: what an
/// interval of its frames takes at `rate`, doubled - room for a device
/// whose clock runs fast, or that sends its frames unevenly - and at
/// most its largest packet. (Asking for its largest packet every time
/// would make the places few: a high-speed microphone may say 1024
/// bytes and send 48.) A packet longer than asked is the device's
/// mistake (Babble) and is lost. At least one frame; 0 for no frames.
pub fn record_packet(rate: u32, interval_us: u32, frame_bytes: usize, largest: u16) -> usize {
    let frames = (u64::from(rate) * u64::from(interval_us)).div_ceil(1_000_000) as usize;
    (2 * frames.max(1) * frame_bytes).min(usize::from(largest & 0x7FF))
}

/// Where packet number `n` of `packet` bytes goes in the sound buffer
/// (usb-mic-1): the places of the record area in turn, as many to a
/// page as fit whole - so none crosses a page, nor the 64 KiB a TRB may
/// not - rounded to 4 bytes. None if a packet is 0 or past a page.
pub fn record_place(n: u32, packet: usize) -> Option<usize> {
    let places = record_places(packet)?;
    let stride = packet.next_multiple_of(4);
    let per_page = BATCH_SPAN / stride;
    let k = n as usize % places;
    Some(RECORD_AT + (k / per_page) * BATCH_SPAN + (k % per_page) * stride)
}

/// How many places the record area has for packets of `packet` bytes.
pub fn record_places(packet: usize) -> Option<usize> {
    if packet == 0 || packet > BATCH_SPAN {
        return None;
    }
    Some(RECORD_BYTES / BATCH_SPAN * (BATCH_SPAN / packet.next_multiple_of(4)))
}

/// How many of a microphone's packets the bus keeps queued: 16 ms of
/// them, at least two, at most the ring's - and at most half the
/// places, so that the class driver has the other half's time to read
/// a packet before its place is written again.
pub fn record_queued(interval_us: u32, packet: usize) -> usize {
    let by_time = (RECORD_QUEUED_US / interval_us.max(1)) as usize;
    let by_places = record_places(packet).unwrap_or(0) / 2;
    by_time.clamp(2, RECORD_QUEUED_MAX).min(by_places)
}

/// A frame of the mixer's (two 24-bit samples) as a recording's, in
/// RECORD's format (usb-mic-1): `channels` 1 (the mean of left and
/// right) or 2, each sample 2 bytes (16 bits) or 4 (24 bits at the top
/// of 32, as the HD Audio driver records them: sound-7). Writes
/// `channels * sample_bytes` bytes of `out`.
pub fn put_recorded(frame: (i32, i32), channels: u8, sample_bytes: usize, out: &mut [u8]) {
    const FULL: i32 = 1 << 23;
    let samples = [frame.0, frame.1];
    let mono = [(i64::from(frame.0) + i64::from(frame.1)).div_euclid(2) as i32];
    let samples: &[i32] = if channels == 1 { &mono } else { &samples };
    for (n, &sample) in samples.iter().enumerate() {
        let sample = sample.clamp(-FULL, FULL - 1);
        let slot = &mut out[n * sample_bytes..(n + 1) * sample_bytes];
        if sample_bytes == 2 {
            slot.copy_from_slice(&((sample >> 8) as i16).to_le_bytes());
        } else {
            slot.copy_from_slice(&(sample << 8).to_le_bytes());
        }
    }
}

/// What a recording has kept for TAKE (usb-mic-1): bytes in a ring the
/// caller holds - written as packets come, taken in order - and the
/// count of what was written over before it was taken. As the HD Audio
/// driver's `Recorder`: once more than the ring less an eighth waits,
/// the oldest is given up, down to half the ring, in multiples of 8
/// bytes (whole frames of every format), so what is taken stays in
/// order and whole.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    pub written: u64,
    pub taken: u64,
    pub lost: u64,
}

impl Kept {
    pub fn waiting(&self) -> u64 {
        self.written - self.taken
    }

    fn keep_up(&mut self, size: usize) {
        let most = (size - size / 8) as u64;
        if self.waiting() > most {
            let drop = (self.waiting() - (size / 2) as u64) / 8 * 8;
            self.taken += drop;
            self.lost += drop;
        }
    }

    /// `bytes` written into `ring` after what is there. Nothing for a
    /// ring under 16 bytes or not a multiple of 8.
    pub fn put(&mut self, ring: &mut [u8], bytes: &[u8]) {
        let size = ring.len();
        if size < 16 || size % 8 != 0 {
            return;
        }
        for chunk in bytes.chunks(size / 2) {
            let mut done = 0;
            while done < chunk.len() {
                let at = (self.written % size as u64) as usize;
                let piece = (chunk.len() - done).min(size - at);
                ring[at..at + piece].copy_from_slice(&chunk[done..done + piece]);
                self.written += piece as u64;
                done += piece;
            }
            self.keep_up(size);
        }
    }

    /// What waits, as much as fits in `out`, in multiples of 8 bytes;
    /// how much.
    pub fn take(&mut self, ring: &[u8], out: &mut [u8]) -> usize {
        let size = ring.len();
        if size < 16 || size % 8 != 0 {
            return 0;
        }
        self.keep_up(size);
        let n = (self.waiting() as usize).min(out.len()) / 8 * 8;
        let mut done = 0;
        while done < n {
            let at = (self.taken % size as u64) as usize;
            let piece = (n - done).min(size - at);
            out[done..done + piece].copy_from_slice(&ring[at..at + piece]);
            self.taken += piece as u64;
            done += piece;
        }
        n
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// QEMU's `usb-audio` (hw/usb/dev-audio.c), as it describes itself
    /// with `multi=off`: an AudioControl interface (input terminal 1,
    /// feature unit 2 with mute and volume, output terminal 3: a
    /// speaker), and interface 1 - alternate 0 empty, alternate 1
    /// stereo 16-bit PCM at 48 kHz on isochronous OUT endpoint 1, 192
    /// bytes every millisecond, adaptive.
    pub fn qemu_usb_audio() -> std::vec::Vec<u8> {
        let mut c = std::vec![9, 2, 0, 0, 2, 1, 0, 0xC0, 0x32];
        c.extend_from_slice(&[9, 4, 0, 0, 0, 1, 1, 0, 0]);
        // header: bcdADC 1.00, total length, one streaming interface: 1
        c.extend_from_slice(&[9, 0x24, 1, 0x00, 0x01, 0x27, 0x00, 1, 1]);
        // input terminal 1: USB streaming, 2 channels, left/right
        c.extend_from_slice(&[12, 0x24, 2, 1, 0x01, 0x01, 0, 2, 0x03, 0, 0, 0]);
        // feature unit 2, from 1: master mute and volume, none per channel
        c.extend_from_slice(&[9, 0x24, 6, 2, 1, 1, 0x03, 0x00, 0]);
        // output terminal 3: a speaker, from 2
        c.extend_from_slice(&[9, 0x24, 3, 3, 0x01, 0x03, 0, 2, 0]);
        c.extend_from_slice(&[9, 4, 1, 0, 0, 1, 2, 0, 0]);
        c.extend_from_slice(&[9, 4, 1, 1, 1, 1, 2, 0, 0]);
        // AS_GENERAL: terminal 1, delay 1, PCM
        c.extend_from_slice(&[7, 0x24, 1, 1, 1, 0x01, 0x00]);
        // FORMAT_TYPE I: 2 channels, 2 bytes, 16 bits, one rate: 48000
        c.extend_from_slice(&[11, 0x24, 2, 1, 2, 2, 16, 1, 0x80, 0xBB, 0x00]);
        // endpoint 0x01: isochronous, adaptive; 192 bytes; every frame
        c.extend_from_slice(&[9, 5, 0x01, 0x09, 0xC0, 0x00, 1, 0, 0]);
        c.extend_from_slice(&[7, 0x25, 1, 0x00, 0, 0, 0]);
        let total = (c.len() as u16).to_le_bytes();
        c[2] = total[0];
        c[3] = total[1];
        c
    }

    #[test]
    fn qemus_speaker_is_found_as_it_is() {
        let s = speaker(&qemu_usb_audio()).expect("a speaker");
        assert_eq!((s.control_interface, s.feature_unit), (0, Some(2)));
        assert_eq!((s.interface, s.alternate, s.endpoint, s.packet, s.interval), (1, 1, 0x01, 192, 1));
        assert_eq!(s.sync, Sync::Adaptive);
        assert!(!s.rate_control);
        assert_eq!((s.channels, s.sample_bytes, s.bits), (2, 2, 16));
        assert_eq!((s.rate_count, s.rates[0]), (1, 48_000));
        assert_eq!(s.best_rate(), 48_000);
        assert_eq!(s.frame_bytes(), 4);
        assert_eq!(s.interval_us(false), 1000);
        assert!(s.fits(48_000, false));
        assert!(!s.fits(96_000, false), "96 kHz stereo is 384 bytes a millisecond");
    }

    /// A speaker with three settings: mono 16-bit, stereo 24-bit in 3
    /// bytes with a range of rates, stereo 16-bit at 44.1 or 48 kHz (the
    /// one chosen) - and a recording interface (an IN endpoint), which
    /// is not a speaker.
    fn three_settings() -> std::vec::Vec<u8> {
        let mut c = std::vec![9, 2, 0, 0, 3, 1, 0, 0x80, 50];
        c.extend_from_slice(&[9, 4, 0, 0, 0, 1, 1, 0, 0]);
        c.extend_from_slice(&[9, 4, 1, 0, 0, 1, 2, 0, 0]);
        let mut setting = |alt: u8, channels: u8, bytes: u8, bits: u8, rates: &[u8], endpoint: u8, packet: u16, rate_control: u8| {
            c.extend_from_slice(&[9, 4, 1, alt, 1, 1, 2, 0, 0]);
            c.extend_from_slice(&[7, 0x24, 1, 1, 1, 0x01, 0x00]);
            c.extend_from_slice(&[7 + rates.len() as u8, 0x24, 2, 1, channels, bytes, bits]);
            c.extend_from_slice(rates);
            let p = packet.to_le_bytes();
            c.extend_from_slice(&[9, 5, endpoint, 0x05, p[0], p[1], 1, 0, 0]);
            c.extend_from_slice(&[7, 0x25, 1, rate_control, 0, 0, 0]);
        };
        setting(1, 1, 2, 16, &[1, 0x80, 0xBB, 0x00], 0x02, 96, 1);
        // a range: 0 rates, then 8000 and 96000
        setting(2, 2, 3, 24, &[0, 0x40, 0x1F, 0x00, 0x00, 0x77, 0x01], 0x02, 588, 1);
        setting(3, 2, 2, 16, &[2, 0x44, 0xAC, 0x00, 0x80, 0xBB, 0x00], 0x02, 192, 1);
        // A microphone's setting: an IN endpoint - passed over.
        c.extend_from_slice(&[9, 4, 2, 1, 1, 1, 2, 0, 0]);
        c.extend_from_slice(&[7, 0x24, 1, 1, 1, 0x01, 0x00]);
        c.extend_from_slice(&[11, 0x24, 2, 1, 2, 2, 16, 1, 0x80, 0xBB, 0x00]);
        c.extend_from_slice(&[9, 5, 0x83, 0x05, 0xC0, 0x00, 1, 0, 0]);
        let total = (c.len() as u16).to_le_bytes();
        c[2] = total[0];
        c[3] = total[1];
        c
    }

    #[test]
    fn the_stereo_16_bit_setting_is_chosen() {
        let s = speaker(&three_settings()).expect("a speaker");
        assert_eq!((s.interface, s.alternate, s.channels, s.sample_bytes), (1, 3, 2, 2));
        assert_eq!(s.sync, Sync::Asynchronous);
        assert!(s.rate_control);
        assert!(s.takes(44_100) && s.takes(48_000) && !s.takes(96_000));
        assert_eq!(s.best_rate(), 48_000);
        assert_eq!(s.feature_unit, None);
    }

    #[test]
    fn a_range_of_rates_is_read() {
        let mut c = three_settings();
        // Cut the third setting and the microphone off: the range is best.
        let at = c.windows(4).position(|w| w == [9, 4, 1, 3]).unwrap();
        c.truncate(at);
        let total = (c.len() as u16).to_le_bytes();
        c[2] = total[0];
        c[3] = total[1];
        let s = speaker(&c).expect("a speaker");
        assert_eq!((s.alternate, s.sample_bytes, s.bits, s.rate_count), (2, 3, 24, 0));
        assert_eq!((s.low, s.high), (8_000, 96_000));
        assert!(s.takes(44_100) && s.takes(8_000) && !s.takes(192_000));
        assert_eq!(s.best_rate(), 48_000);
        assert_eq!(s.frame_bytes(), 6);
        assert!(s.fits(96_000, false), "96 frames of 6 bytes in 588");
    }

    #[test]
    fn what_is_not_a_speaker_is_not_one() {
        // A keyboard.
        let keyboard = [9, 2, 25, 0, 1, 1, 0, 0xA0, 50, 9, 4, 0, 0, 1, 3, 1, 1, 0, 7, 5, 0x81, 3, 8, 0, 10];
        assert_eq!(speaker(&keyboard), None);
        // QEMU's, with its format made something else than PCM (tag 2).
        let mut c = qemu_usb_audio();
        let at = c.windows(4).position(|w| w == [7, 0x24, 1, 1]).unwrap();
        c[at + 5] = 2;
        assert_eq!(speaker(&c), None);
        // With no rate at all.
        let mut c = qemu_usb_audio();
        let at = c.windows(3).position(|w| w == [11, 0x24, 2]).unwrap();
        c[at + 7] = 0;
        // A "range" whose bytes are missing: 11 bytes hold 1 rate, not 2.
        assert_eq!(speaker(&c), None);
        // Nine channels.
        let mut c = qemu_usb_audio();
        c[at + 4] = 9;
        assert_eq!(speaker(&c), None);
        // 24 bits in 2 bytes.
        let mut c = qemu_usb_audio();
        c[at + 6] = 24;
        assert_eq!(speaker(&c), None);
    }

    #[test]
    fn a_devices_mistakes_end_the_walk_not_the_driver() {
        let good = qemu_usb_audio();
        // Every cut, every byte changed to 0 and 0xFF: never a panic, and
        // a speaker only if what is left still says all of it.
        for cut in 0..good.len() {
            let _ = speaker(&good[..cut]);
        }
        for at in 0..good.len() {
            for value in [0u8, 1, 0xFF] {
                let mut c = good.clone();
                c[at] = value;
                if let Some(s) = speaker(&c) {
                    assert!((1..=8).contains(&s.channels) && (1..=4).contains(&s.sample_bytes));
                    assert!(s.packet > 0 && s.endpoint & 0x80 == 0);
                }
            }
        }
    }

    /// A UAC2 DAC as such dongles describe themselves (the class's 2.0
    /// specification, its example layout): an AudioControl interface
    /// of protocol 0x20 with an internal programmable clock 0x29, a USB
    /// streaming input terminal 2 run from it, a feature unit and a
    /// speaker; a streaming interface with two settings - stereo 24 bits
    /// in four bytes, and stereo 16 bits - each on isochronous OUT 0x01,
    /// asynchronous, every microframe, with feedback on IN 0x81.
    pub fn uac2_dac() -> std::vec::Vec<u8> {
        let mut c = std::vec![9, 2, 0, 0, 2, 1, 0, 0x80, 50];
        // The interface association: two interfaces from 0, audio.
        c.extend_from_slice(&[8, 0x0B, 0, 2, 1, 0, 0x20, 0]);
        c.extend_from_slice(&[9, 4, 0, 0, 0, 1, 1, 0x20, 0]);
        // header: bcdADC 2.00, category, total length, controls
        c.extend_from_slice(&[9, 0x24, 1, 0x00, 0x02, 0x08, 0x40, 0x00, 0]);
        // clock source 0x29: internal programmable (3), frequency
        // control read and written (3), validity read (1 << 2)
        c.extend_from_slice(&[8, 0x24, 0x0A, 0x29, 0x03, 0x07, 0, 0]);
        // input terminal 2: USB streaming, clock 0x29, 2 channels
        c.extend_from_slice(&[17, 0x24, 2, 2, 0x01, 0x01, 0, 0x29, 2, 0x03, 0, 0, 0, 0, 0, 0, 0]);
        // feature unit 3 from 2: master mute and volume
        c.extend_from_slice(&[18, 0x24, 6, 3, 2, 0x0F, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        // output terminal 4: a speaker, from 3, clock 0x29
        c.extend_from_slice(&[12, 0x24, 3, 4, 0x01, 0x03, 0, 3, 0x29, 0, 0, 0]);
        c.extend_from_slice(&[9, 4, 1, 0, 0, 1, 2, 0x20, 0]);
        for (alt, subslot, bits, packet) in [(1u8, 4u8, 24u8, 64u16), (2, 2, 16, 32)] {
            c.extend_from_slice(&[9, 4, 1, alt, 2, 1, 2, 0x20, 0]);
            // AS_GENERAL: terminal 2, controls, type I, formats PCM, 2 channels
            c.extend_from_slice(&[16, 0x24, 1, 2, 0, 1, 0x01, 0, 0, 0, 2, 0x03, 0, 0, 0, 0]);
            c.extend_from_slice(&[6, 0x24, 2, 1, subslot, bits]);
            let p = packet.to_le_bytes();
            c.extend_from_slice(&[7, 5, 0x01, 0x05, p[0], p[1], 1]);
            c.extend_from_slice(&[8, 0x25, 1, 0, 0, 0, 0, 0]);
            // feedback: isochronous IN, usage feedback, 4 bytes, every 8 microframes
            c.extend_from_slice(&[7, 5, 0x81, 0x11, 4, 0, 4]);
        }
        let total = (c.len() as u16).to_le_bytes();
        c[2] = total[0];
        c[3] = total[1];
        c
    }

    /// The RANGE answer of a clock: `subranges` of (min, max, step).
    pub fn range_answer(subranges: &[(u32, u32, u32)]) -> std::vec::Vec<u8> {
        let mut a = (subranges.len() as u16).to_le_bytes().to_vec();
        for &(min, max, step) in subranges {
            for w in [min, max, step] {
                a.extend_from_slice(&w.to_le_bytes());
            }
        }
        a
    }

    #[test]
    fn a_uac2_dac_is_found_with_its_clock_and_feedback() {
        let mut s = speaker(&uac2_dac()).expect("a speaker");
        assert_eq!(s.version, 2);
        assert_eq!((s.interface, s.alternate, s.channels, s.sample_bytes, s.bits), (1, 2, 2, 2, 16), "16 bits chosen");
        assert_eq!((s.control_interface, s.terminal, s.clock, s.clock_programmable), (0, 2, 0x29, true));
        assert_eq!((s.endpoint, s.packet, s.interval, s.sync), (0x01, 32, 1, Sync::Asynchronous));
        assert_eq!((s.feedback, s.feedback_interval), (0x81, 4));
        assert_eq!(s.feature_unit, Some(3));
        assert_eq!(s.rate_count, 0, "the clock's rates are asked for");
        assert!(!s.rate_control);
        assert_eq!(s.interval_us(true), 125);
        // Its rates: 44.1 and 48 kHz alone, and 88.2 to 192 kHz on a
        // step of 88.2 kHz - 88.2 and 176.4 only.
        assert!(ranges(&range_answer(&[(44_100, 44_100, 0), (48_000, 48_000, 0), (88_200, 192_000, 88_200)]), &mut s));
        assert_eq!(&s.rates[..usize::from(s.rate_count)], &[44_100, 48_000, 88_200, 176_400]);
        assert_eq!(s.best_rate(), 48_000);
        assert!(s.fits(48_000, true), "6 frames of 4 bytes in 32");
        assert!(!s.fits(176_400, true), "23 frames of 4 bytes are not in 32");
        // The 24-bit setting alone (the 16-bit one cut off).
        let mut c = uac2_dac();
        let at = c.windows(4).position(|w| w == [9, 4, 1, 2]).unwrap();
        c.truncate(at);
        let t = (c.len() as u16).to_le_bytes();
        (c[2], c[3]) = (t[0], t[1]);
        let s = speaker(&c).expect("a speaker");
        assert_eq!((s.alternate, s.sample_bytes, s.bits, s.packet), (1, 4, 24, 64));
    }

    #[test]
    fn a_clock_is_found_through_selectors_and_multipliers_and_loops_are_none() {
        let e = |id, kind, from| Entity { id, kind, from, programmable: kind == CLOCK_SOURCE };
        let terminal = e(2, INPUT_TERMINAL, 0x30);
        let chain = [terminal, e(0x30, CLOCK_SELECTOR, 0x31), e(0x31, CLOCK_MULTIPLIER, 0x29), e(0x29, CLOCK_SOURCE, 0)];
        assert_eq!(clock_of(&chain, 2, Way::Out), Some((0x29, true)));
        assert_eq!(clock_of(&chain, 3, Way::Out), None, "no such terminal");
        assert_eq!(clock_of(&chain, 0x30, Way::Out), None, "a selector is not a terminal");
        // A loop: selector to multiplier to selector.
        let looped = [terminal, e(0x30, CLOCK_SELECTOR, 0x31), e(0x31, CLOCK_MULTIPLIER, 0x30)];
        assert_eq!(clock_of(&looped, 2, Way::Out), None);
        // A clock named that is not there, or not a clock.
        assert_eq!(clock_of(&[terminal], 2, Way::Out), None);
        assert_eq!(clock_of(&[terminal, e(0x30, INPUT_TERMINAL, 0x29), e(0x29, CLOCK_SOURCE, 0)], 2, Way::Out), None);
        // Seven steps are followed; a chain longer than CLOCK_STEPS_MAX is not.
        let mut long = std::vec![e(2, INPUT_TERMINAL, 0x40)];
        for n in 0..7u8 {
            long.push(e(0x40 + n, CLOCK_MULTIPLIER, 0x41 + n));
        }
        long.push(e(0x47, CLOCK_SOURCE, 0));
        assert_eq!(clock_of(&long, 2, Way::Out), Some((0x47, true)));
        long.insert(1, e(0x3F, CLOCK_MULTIPLIER, 0x40));
        long[0].from = 0x3F;
        assert_eq!(clock_of(&long, 2, Way::Out), None);
        // A fixed clock is found, not programmable.
        assert_eq!(clock_of(&[terminal, Entity { id: 0x30, kind: CLOCK_SOURCE, from: 0, programmable: false }], 2, Way::Out), Some((0x30, false)));
    }

    #[test]
    fn a_uac2_setting_without_its_clock_is_not_played() {
        // The input terminal names clock 0x28, which is not there.
        let mut c = uac2_dac();
        let at = c.windows(4).position(|w| w == [17, 0x24, 2, 2]).unwrap();
        c[at + 7] = 0x28;
        assert_eq!(speaker(&c), None);
        // Its AS_GENERAL names another terminal.
        let mut c = uac2_dac();
        for at in 0..c.len() - 4 {
            if c[at..at + 3] == [16, 0x24, 1] {
                c[at + 3] = 9;
            }
        }
        assert_eq!(speaker(&c), None);
        // Not PCM (bmFormats bit 0 clear).
        let mut c = uac2_dac();
        for at in 0..c.len() - 4 {
            if c[at..at + 3] == [16, 0x24, 1] {
                c[at + 6] = 0x02;
            }
        }
        assert_eq!(speaker(&c), None);
    }

    #[test]
    fn what_a_range_answer_holds_is_bounded() {
        let mut s = speaker(&uac2_dac()).unwrap();
        assert!(!ranges(&[], &mut s) && !ranges(&[1], &mut s), "no count");
        // What a speaker had before is gone, a range too.
        (s.low, s.high) = (8_000, 96_000);
        assert!(!ranges(&range_answer(&[]), &mut s), "no subrange");
        assert!(!s.takes(48_000), "an old range is not kept");
        assert!(!ranges(&range_answer(&[]), &mut s), "no subrange");
        // A count past what came: read as far as it goes.
        let mut a = range_answer(&[(48_000, 48_000, 0)]);
        a[0] = 9;
        assert!(ranges(&a, &mut s));
        assert_eq!(&s.rates[..usize::from(s.rate_count)], &[48_000]);
        // A subrange's min past its max ends the reading; 0 and past
        // RATE_MOST are not rates; none twice.
        assert!(ranges(&range_answer(&[(0, 0, 0), (1_000_000, 1_000_000, 0), (44_100, 44_100, 0), (44_100, 44_100, 0), (96_000, 48_000, 0), (48_000, 48_000, 0)]), &mut s));
        assert_eq!(&s.rates[..usize::from(s.rate_count)], &[44_100]);
        // A wide subrange with no step: every usual rate in it.
        assert!(ranges(&range_answer(&[(8_000, 384_000, 0)]), &mut s));
        assert_eq!(usize::from(s.rate_count), USUAL_RATES.len());
        assert_eq!(s.best_rate(), 48_000);
        // A step that misses them all: none.
        assert!(!ranges(&range_answer(&[(44_101, 200_000, 100_000)]), &mut s));
        // At most RATES_MAX, at most RANGES_MAX subranges read.
        let many: std::vec::Vec<(u32, u32, u32)> = (1..=40).map(|n| (1000 * n, 1000 * n, 0)).collect();
        assert!(ranges(&range_answer(&many), &mut s));
        assert_eq!(usize::from(s.rate_count), RATES_MAX);
        let late: std::vec::Vec<(u32, u32, u32)> = (0..40).map(|n| if n < RANGES_MAX { (0, 0, 0) } else { (48_000, 48_000, 0) }).collect();
        assert!(!ranges(&range_answer(&late), &mut s), "the 33rd subrange is not read");
        // A CUR answer as the one rate.
        assert!(one_rate(&48_000u32.to_le_bytes(), &mut s));
        assert_eq!((s.rate_count, s.rates[0], s.rates[1]), (1, 48_000, 0));
        assert!(!one_rate(&[0x80, 0xBB, 0], &mut s) && !one_rate(&0u32.to_le_bytes(), &mut s) && !one_rate(&(RATE_MOST + 1).to_le_bytes(), &mut s));
    }

    #[test]
    fn feedback_is_read_in_both_formats_and_checked() {
        // 48 kHz at full speed: 48 frames a frame, 10.14: 48 << 14.
        assert_eq!(feedback_rate(&[0x00, 0x00, 0x0C], false, 48_000), Some(48_000_000));
        // 44.1 kHz: 44.1 << 14 = 722534.4, sent as 722534.
        let v = 722_534u32.to_le_bytes();
        assert_eq!(feedback_rate(&v[..3], false, 44_100), Some(44_099_975));
        // The same, sent in 16.16 in four bytes (a full-speed device's mistake).
        assert_eq!(feedback_rate(&(48u32 << 16).to_le_bytes(), false, 48_000), Some(48_000_000));
        // High speed: 6 frames a microframe in 16.16; a little fast.
        assert_eq!(feedback_rate(&(6u32 << 16).to_le_bytes(), true, 48_000), Some(48_000_000));
        assert_eq!(feedback_rate(&((6u32 << 16) + 66).to_le_bytes(), true, 48_000), Some(48_008_056));
        // Wrong lengths; more than an eighth away; no nominal rate.
        assert_eq!(feedback_rate(&[0, 0, 0x0C], true, 48_000), None);
        assert_eq!(feedback_rate(&[0, 0x0C], false, 48_000), None);
        assert_eq!(feedback_rate(&(7u32 << 16).to_le_bytes(), true, 48_000), None, "56 kHz");
        assert_eq!(feedback_rate(&(5u32 << 16).to_le_bytes(), true, 48_000), None, "40 kHz");
        assert_eq!(feedback_rate(&((54u32 << 14)).to_le_bytes()[..3], false, 48_000), Some(54_000_000), "an eighth over: kept");
        assert_eq!(feedback_rate(&((42u32 << 14)).to_le_bytes()[..3], false, 48_000), Some(42_000_000), "an eighth under: kept");
        assert_eq!(feedback_rate(&((54u32 << 14) + 1).to_le_bytes()[..3], false, 48_000), None);
        assert_eq!(feedback_rate(&[0, 0, 0x0C], false, 0), None);
        assert_eq!(feedback_rate(&[0, 0, 0], false, 0), None, "no rate played: no feedback believed");
    }

    #[test]
    fn only_a_feedback_endpoint_is_the_feedback() {
        // UAC2: an IN endpoint of data usage (0) or implicit feedback (2) is not it.
        for attributes in [0x05u8, 0x25] {
            let mut c = uac2_dac();
            for at in 0..c.len() - 4 {
                if c[at..at + 4] == [7, 5, 0x81, 0x11] {
                    c[at + 3] = attributes;
                }
            }
            assert_eq!(speaker(&c).unwrap().feedback, 0, "{attributes:#x}");
        }
        // A second IN endpoint after it does not replace it.
        let mut c = uac2_dac();
        let at = c.len() - 7;
        assert_eq!(&c[at..at + 4], &[7, 5, 0x81, 0x11]);
        c.extend_from_slice(&[7, 5, 0x82, 0x11, 4, 0, 1]);
        let t = (c.len() as u16).to_le_bytes();
        (c[2], c[3]) = (t[0], t[1]);
        let s = speaker(&c).unwrap();
        assert_eq!((s.feedback, s.feedback_interval), (0x81, 4));
    }

    #[test]
    fn a_fixed_clock_is_not_programmable() {
        let mut c = uac2_dac();
        let at = c.windows(4).position(|w| w == [8, 0x24, 0x0A, 0x29]).unwrap();
        c[at + 4] = 0x01; // internal fixed
        c[at + 5] = 0x01; // its frequency read only
        let s = speaker(&c).unwrap();
        assert_eq!((s.clock, s.clock_programmable), (0x29, false));
    }

    #[test]
    fn a_uac1_speakers_feedback_is_the_endpoint_it_names() {
        let mut c = three_settings();
        let at = c.windows(4).position(|w| w == [9, 4, 1, 3]).unwrap();
        // The third setting's OUT endpoint names 0x84; then 0x84 itself.
        let ep = at + c[at..].windows(3).position(|w| w == [9, 5, 0x02]).unwrap();
        c[ep + 8] = 0x84;
        let cs = ep + 9 + 7;
        c.splice(cs..cs, [9, 5, 0x84, 0x01, 3, 0, 1, 5, 0]);
        let t = (c.len() as u16).to_le_bytes();
        (c[2], c[3]) = (t[0], t[1]);
        let s = speaker(&c).expect("a speaker");
        assert_eq!((s.version, s.alternate, s.feedback, s.feedback_refresh), (1, 3, 0x84, 5));
        // Named another: none.
        c[ep + 8] = 0x85;
        let s = speaker(&c).expect("a speaker");
        assert_eq!(s.feedback, 0);
        // QEMU's has none.
        assert_eq!(speaker(&qemu_usb_audio()).unwrap().feedback, 0);
    }

    #[test]
    fn a_uac2_devices_mistakes_end_the_walk_not_the_driver() {
        let good = uac2_dac();
        for cut in 0..good.len() {
            let _ = speaker(&good[..cut]);
        }
        for at in 0..good.len() {
            for value in [0u8, 1, 0x20, 0x29, 0xFF] {
                let mut c = good.clone();
                c[at] = value;
                if let Some(s) = speaker(&c) {
                    assert!((1..=8).contains(&s.channels) && (1..=4).contains(&s.sample_bytes));
                    assert!(s.packet > 0 && s.endpoint & 0x80 == 0);
                    assert!(s.version == 1 || s.clock != 0);
                    assert!(s.feedback == 0 || s.feedback & 0x80 != 0);
                }
            }
        }
    }

    #[test]
    fn a_pace_sends_its_rate_over_many_batches() {
        // 48 kHz, five 1 ms packets: 240 a batch, exactly.
        let mut p = Pace::new(48_000);
        assert!((0..100).all(|_| p.frames(5, 1000, 1000) == 240));
        // 44.1 kHz: 220.5 a batch - 220 and 221 by turns, 22050 in 100.
        let mut p = Pace::new(44_100);
        let sent: std::vec::Vec<usize> = (0..100).map(|_| p.frames(5, 1000, 1000)).collect();
        assert_eq!(sent.iter().sum::<usize>(), 22_050);
        assert!(sent.iter().all(|&f| f == 220 || f == 221));
        // Followed: a speaker a little fast (48.008056 kHz at high speed,
        // eight 125 us packets): 48008 frames in 1000 batches of a ms.
        let mut p = Pace::new(48_000);
        assert!(p.follow(48_008_056));
        let sent: usize = (0..1000).map(|_| p.frames(8, 125, 1000)).sum();
        assert_eq!(sent, 48_008);
        // More than an eighth away: not followed, the old rate kept.
        assert!(!p.follow(54_000_001) && !p.follow(41_999_999));
        assert_eq!(p.millihertz, 48_008_056);
        assert!(p.follow(54_000_000) && p.follow(42_000_000));
        // The room cuts it, and what is owed is dropped, not kept.
        let mut p = Pace::new(44_100);
        assert_eq!(p.frames(5, 1000, 1000), 220, "half a frame owed");
        assert_eq!(p.frames(5, 1000, 200), 200);
        assert_eq!(p.frames(5, 1000, 1000), 220, "no half frame owed from the cut batch");
        assert_eq!(p.frames(5, 1000, 1000), 221);
        // No packets, no frames; a huge interval does not overflow.
        assert_eq!(p.frames(0, 1000, 1000), 0);
        let mut p = Pace::new(RATE_MOST);
        assert_eq!(p.frames(BATCH_PACKETS_MAX, u32::MAX, usize::MAX), RATE_MOST as usize * BATCH_PACKETS_MAX);
    }

    #[test]
    fn a_lead_grows_with_underruns_and_steps_back_after_steady_playing() {
        // 48 kHz: 10 ms is 480 frames, 5 s 240000.
        let mut l = Lead::new(48_000);
        assert_eq!((l.ms(), l.most(), l.frames()), (10, 10, 480));
        // Steady from the start: never shorter than LEAD_MS.
        l.played(10_000_000);
        assert_eq!(l.ms(), 10);
        // In the first 100 ms (4800 frames) a dry speaker is the
        // device filling its own buffer: not an underrun.
        assert!(!l.underrun(0) && !l.underrun(4799));
        assert_eq!((l.ms(), l.most()), (10, 10));
        // Two stalls: 30 ms.
        assert!(l.underrun(4800));
        assert!(l.underrun(6000));
        assert_eq!((l.ms(), l.most(), l.frames()), (30, 30, 1440));
        // Not back before 5 s from the last underrun.
        l.played(6000 + 239_999);
        assert_eq!(l.ms(), 30);
        // One step at 5 s, not two.
        l.played(6000 + 240_000);
        assert_eq!((l.ms(), l.most(), l.frames()), (20, 30, 960), "the lead now, not its longest");
        l.played(6000 + 240_000 + 239_999);
        assert_eq!(l.ms(), 20, "the step back starts the 5 s again");
        l.played(6000 + 480_000);
        assert_eq!((l.ms(), l.most()), (10, 30));
        // An underrun after a step back starts the 5 s again too.
        l.underrun(1_000_000);
        l.played(1_000_000 + 239_999);
        assert_eq!(l.ms(), 20);
        l.played(1_000_000 + 240_000);
        assert_eq!(l.ms(), 10);
        // At most LEAD_MOST_MS, however many underruns.
        for n in 0..20 {
            l.underrun(2_000_000 + n);
        }
        assert_eq!((l.ms(), l.most(), l.frames()), (100, 100, 4800));
        // A huge count does not overflow; 44.1 kHz rounds down.
        l.played(u64::MAX);
        assert_eq!(l.ms(), 90);
        assert_eq!(Lead::new(44_100).frames(), 441);
        assert_eq!(Lead::new(RATE_MOST).frames(), RATE_MOST as usize / 100);
    }

    #[test]
    fn requests_are_the_specs() {
        let r = get_rate_range(0x29, 0);
        assert_eq!((r.request_type, r.request, r.value, r.index, r.length), (0xA1, 2, 0x0100, 0x2900, 386));
        let r = get_rate(0x29, 3);
        assert_eq!((r.request_type, r.request, r.value, r.index, r.length), (0xA1, 1, 0x0100, 0x2903, 4));
        let r = set_clock_rate(0x29, 0);
        assert_eq!((r.request_type, r.request, r.value, r.index, r.length), (0x21, 1, 0x0100, 0x2900, 4));
        assert_eq!(set_interface(1, 1).to_u64(), 0x0000_0001_0001_0B01);
        let s = set_rate(0x01);
        assert_eq!((s.request_type, s.request, s.value, s.index, s.length), (0x22, 1, 0x0100, 1, 3));
        assert_eq!(rate_bytes(48_000), [0x80, 0xBB, 0x00]);
        assert_eq!(rate_bytes(44_100), [0x44, 0xAC, 0x00]);
    }

    #[test]
    fn frames_are_split_as_evenly_as_they_go() {
        let mut out = [0usize; BATCH_PACKETS_MAX];
        // 48 kHz: 240 frames in five 1 ms packets, 48 each.
        assert_eq!(split(240, 5, &mut out), 5);
        assert_eq!(&out[..5], &[48; 5]);
        // 44.1 kHz: 220.5 frames in 5 ms - 220 or 221: 44 or 45 a packet.
        split(221, 5, &mut out);
        assert_eq!(&out[..5], &[45, 44, 44, 44, 44]);
        assert_eq!(out[..5].iter().sum::<usize>(), 221);
        // The last of a sound: fewer frames than a full batch.
        let n = packets_for(100, 48);
        assert_eq!(n, 3);
        split(100, n, &mut out);
        assert_eq!(&out[..3], &[34, 33, 33]);
        // Never more packets than there is room for, none for none.
        assert_eq!(split(10, 20, &mut out), BATCH_PACKETS_MAX);
        assert_eq!(out.iter().sum::<usize>(), 10);
        assert_eq!(split(10, 0, &mut out), 0);
        assert_eq!(packets_for(0, 48), 0);
        // Every split sums to its frames, no packet past a whole share.
        for frames in 0..500 {
            for packets in 1..=BATCH_PACKETS_MAX {
                split(frames, packets, &mut out);
                assert_eq!(out[..packets].iter().sum::<usize>(), frames);
                assert!(out[..packets].iter().all(|&f| f <= frames.div_ceil(packets)));
            }
        }
    }

    /// A C-Media CM108 USB sound adapter as it is used for a microphone
    /// alone (0d8c:013c, "USB PnP Sound Device"), as `lsusb -v` shows
    /// it (usb-mic-1; github gist matoken/457f5e5f0ecb35d7f252): full
    /// speed; AudioControl 0 - microphone input terminal 2, feature
    /// unit 10 (mute, volume, AGC), selector 8, USB streaming output
    /// terminal 7; streaming interface 1 - alternate 1 mono 16-bit PCM
    /// at 48 or 44.1 kHz on isochronous IN 0x82, adaptive, 100 bytes
    /// every frame, its rate settable (EP_GENERAL 0x01); and interface 2
    /// HID (its buttons: report protocol, interrupt IN 0x87; the dump
    /// cut its HID descriptor - 4 bytes every 32 ms and a 50-byte report
    /// descriptor written here, as the headset's below).
    pub fn cm108_microphone() -> std::vec::Vec<u8> {
        let mut c = std::vec![9, 2, 0, 0, 3, 1, 0, 0x80, 50];
        c.extend_from_slice(&[9, 4, 0, 0, 0, 1, 1, 0, 0]);
        c.extend_from_slice(&[9, 0x24, 1, 0x00, 0x01, 55, 0, 1, 1]);
        // input terminal 2: a microphone, mono
        c.extend_from_slice(&[12, 0x24, 2, 2, 0x01, 0x02, 0, 1, 0x01, 0x00, 0, 0]);
        // output terminal 7: USB streaming, from selector 8
        c.extend_from_slice(&[9, 0x24, 3, 7, 0x01, 0x01, 0, 8, 0]);
        // selector 8: one input, feature unit 10
        c.extend_from_slice(&[7, 0x24, 5, 8, 1, 10, 0]);
        // feature units 10 and 13 from 2
        c.extend_from_slice(&[9, 0x24, 6, 10, 2, 1, 0x43, 0x00, 0]);
        c.extend_from_slice(&[9, 0x24, 6, 13, 2, 1, 0x03, 0x00, 0]);
        c.extend_from_slice(&[9, 4, 1, 0, 0, 1, 2, 0, 0]);
        c.extend_from_slice(&[9, 4, 1, 1, 1, 1, 2, 0, 0]);
        c.extend_from_slice(&[7, 0x24, 1, 7, 1, 0x01, 0x00]);
        // FORMAT_TYPE I: mono, 2 bytes, 16 bits, 48000 and 44100
        c.extend_from_slice(&[14, 0x24, 2, 1, 1, 2, 16, 2, 0x80, 0xBB, 0x00, 0x44, 0xAC, 0x00]);
        // isochronous IN 0x82, adaptive (0x09), 100 bytes, every frame
        c.extend_from_slice(&[9, 5, 0x82, 0x09, 100, 0, 1, 0, 0]);
        c.extend_from_slice(&[7, 0x25, 1, 0x01, 0, 0, 0]);
        // HID: interface 2, its descriptor (a 50-byte report), IN 0x87
        c.extend_from_slice(&[9, 4, 2, 0, 1, 3, 0, 0, 0]);
        c.extend_from_slice(&[9, 0x21, 0x00, 0x01, 0, 1, 0x22, 50, 0]);
        c.extend_from_slice(&[7, 5, 0x87, 0x03, 4, 0, 32]);
        let total = (c.len() as u16).to_le_bytes();
        (c[2], c[3]) = (total[0], total[1]);
        c
    }

    /// A C-Media USB headset (0d8c:000c, "C-Media USB Headphone Set"),
    /// as `lsusb -v` shows it (usb-mic-1; github gist
    /// matoken/1c1c1217a4af9cdd8be2): full speed; a speaker on interface
    /// 1 (stereo 16-bit at 48 or 44.1 kHz, isochronous OUT 0x01,
    /// adaptive, 200 bytes), a microphone on interface 2 (mono 16-bit at
    /// 48 or 44.1 kHz, isochronous IN 0x82, asynchronous, 100 bytes,
    /// its rate settable), and its buttons on interface 3 (HID, report
    /// protocol, IN 0x83, a 50-byte report descriptor). Its mixer and
    /// selector units are left out: nothing here reads them.
    pub fn cmedia_headset() -> std::vec::Vec<u8> {
        let mut c = std::vec![9, 2, 0, 0, 4, 1, 0, 0xA0, 50];
        c.extend_from_slice(&[9, 4, 0, 0, 0, 1, 1, 0, 0]);
        c.extend_from_slice(&[10, 0x24, 1, 0x00, 0x01, 100, 0, 2, 1, 2]);
        c.extend_from_slice(&[12, 0x24, 2, 1, 0x01, 0x01, 0, 2, 0x03, 0x00, 0, 0]);
        c.extend_from_slice(&[12, 0x24, 2, 2, 0x01, 0x02, 0, 1, 0x01, 0x00, 0, 0]);
        c.extend_from_slice(&[9, 0x24, 3, 6, 0x01, 0x03, 0, 9, 0]);
        c.extend_from_slice(&[9, 0x24, 3, 7, 0x01, 0x01, 0, 8, 0]);
        c.extend_from_slice(&[7, 0x24, 5, 8, 1, 10, 0]);
        c.extend_from_slice(&[10, 0x24, 6, 9, 15, 1, 0x01, 0x02, 0x02, 0]);
        c.extend_from_slice(&[9, 0x24, 6, 10, 2, 1, 0x43, 0x00, 0]);
        // the speaker: interface 1
        c.extend_from_slice(&[9, 4, 1, 0, 0, 1, 2, 0, 0]);
        c.extend_from_slice(&[9, 4, 1, 1, 1, 1, 2, 0, 0]);
        c.extend_from_slice(&[7, 0x24, 1, 1, 1, 0x01, 0x00]);
        c.extend_from_slice(&[14, 0x24, 2, 1, 2, 2, 16, 2, 0x80, 0xBB, 0x00, 0x44, 0xAC, 0x00]);
        c.extend_from_slice(&[9, 5, 0x01, 0x09, 200, 0, 1, 0, 0]);
        c.extend_from_slice(&[7, 0x25, 1, 0x01, 1, 1, 0]);
        // the microphone: interface 2
        c.extend_from_slice(&[9, 4, 2, 0, 0, 1, 2, 0, 0]);
        c.extend_from_slice(&[9, 4, 2, 1, 1, 1, 2, 0, 0]);
        c.extend_from_slice(&[7, 0x24, 1, 7, 1, 0x01, 0x00]);
        c.extend_from_slice(&[14, 0x24, 2, 1, 1, 2, 16, 2, 0x80, 0xBB, 0x00, 0x44, 0xAC, 0x00]);
        c.extend_from_slice(&[9, 5, 0x82, 0x05, 100, 0, 1, 0, 0]);
        c.extend_from_slice(&[7, 0x25, 1, 0x01, 0, 0, 0]);
        // its buttons: interface 3
        c.extend_from_slice(&[9, 4, 3, 0, 1, 3, 0, 0, 0]);
        c.extend_from_slice(&[9, 0x21, 0x00, 0x01, 0, 1, 0x22, 50, 0]);
        c.extend_from_slice(&[7, 5, 0x83, 0x03, 4, 0, 32]);
        let total = (c.len() as u16).to_le_bytes();
        (c[2], c[3]) = (total[0], total[1]);
        c
    }

    /// A UAC2 headset, written from the class's 2.0 specification (no
    /// such device has been read here): `uac2_dac`'s speaker, and a
    /// microphone on interface 2 run from the same clock 0x29 - input
    /// terminal 5 a microphone, output terminal 7 USB streaming (its
    /// clock at byte 8) - mono 24 bits in four bytes on isochronous IN
    /// 0x82, asynchronous, every microframe, 32 bytes at most.
    pub fn uac2_headset() -> std::vec::Vec<u8> {
        let mut c = uac2_dac();
        c[4] = 3;
        // The interface association: three interfaces.
        c[9 + 3] = 3;
        // The AudioControl interface's entities, after its header: a
        // microphone input terminal 5 and an output terminal 7.
        let at = c.iter().position(|&b| b == 0x0A).map(|n| n - 2).unwrap();
        let mut more = std::vec![17, 0x24, 2, 5, 0x01, 0x02, 0, 0x29, 1, 0x01, 0, 0, 0, 0, 0, 0, 0];
        more.extend_from_slice(&[12, 0x24, 3, 7, 0x01, 0x01, 0, 5, 0x29, 0, 0, 0]);
        c.splice(at..at, more);
        c.extend_from_slice(&[9, 4, 2, 0, 0, 1, 2, 0x20, 0]);
        c.extend_from_slice(&[9, 4, 2, 1, 1, 1, 2, 0x20, 0]);
        // AS_GENERAL: terminal 7, PCM, one channel
        c.extend_from_slice(&[16, 0x24, 1, 7, 0, 1, 0x01, 0, 0, 0, 1, 0x01, 0, 0, 0, 0]);
        c.extend_from_slice(&[6, 0x24, 2, 1, 4, 24]);
        c.extend_from_slice(&[7, 5, 0x82, 0x05, 32, 0, 1]);
        c.extend_from_slice(&[8, 0x25, 1, 0, 0, 0, 0, 0]);
        let total = (c.len() as u16).to_le_bytes();
        (c[2], c[3]) = (total[0], total[1]);
        c
    }

    #[test]
    fn a_cm108_microphone_is_found_as_it_is() {
        let m = microphone(&cm108_microphone()).expect("a microphone");
        assert_eq!((m.control_interface, m.feature_unit, m.interface, m.alternate), (0, Some(10), 1, 1));
        assert_eq!((m.endpoint, m.packet, m.interval, m.sync, m.rate_control), (0x82, 100, 1, Sync::Adaptive, true));
        assert_eq!((m.channels, m.sample_bytes, m.bits, m.version, m.terminal), (1, 2, 16, 1, 7));
        assert_eq!(&m.rates[..2], &[48_000, 44_100]);
        assert_eq!((m.best_rate(), m.feedback), (48_000, 0));
        assert!(m.fits(48_000, false), "49 frames of 2 bytes in 100");
        assert_eq!(speaker(&cm108_microphone()), None, "no speaker in it");
        assert_eq!(microphone(&qemu_usb_audio()), None, "no microphone in QEMU's");
    }

    #[test]
    fn a_headsets_speaker_and_microphone_are_each_found() {
        let c = cmedia_headset();
        let s = speaker(&c).expect("its speaker");
        assert_eq!((s.interface, s.endpoint, s.packet, s.channels, s.sync), (1, 0x01, 200, 2, Sync::Adaptive));
        let m = microphone(&c).expect("its microphone");
        assert_eq!((m.interface, m.endpoint, m.packet, m.channels, m.sync, m.terminal), (2, 0x82, 100, 1, Sync::Asynchronous, 7));
        assert_eq!(m.feedback, 0, "a microphone has no feedback endpoint");
    }

    #[test]
    fn a_uac2_microphone_is_found_by_its_output_terminals_clock() {
        let c = uac2_headset();
        let s = speaker(&c).expect("its speaker");
        assert_eq!((s.clock, s.feedback), (0x29, 0x81));
        let m = microphone(&c).expect("its microphone");
        assert_eq!((m.version, m.clock, m.clock_programmable, m.terminal), (2, 0x29, true, 7));
        assert_eq!((m.endpoint, m.packet, m.channels, m.sample_bytes, m.bits), (0x82, 32, 1, 4, 24));
        // The speaker's feedback endpoint (IN, usage 1) is never a
        // microphone: the DAC alone has none.
        assert_eq!(microphone(&uac2_dac()), None);
        // Its endpoint of the feedback usage (a speaker's feedback, as
        // UAC2 marks it) is not a microphone's data.
        let mut usage = c.clone();
        let ep = usage.windows(4).rposition(|w| w == [7, 5, 0x82, 0x05]).unwrap();
        usage[ep + 3] = 0x15;
        assert_eq!(microphone(&usage), None);
        usage[ep + 3] = 0x25;
        assert!(microphone(&usage).is_some(), "implicit feedback data is data");
        // Linked to an input terminal (a speaker's), it has no clock.
        let mut wrong = c.clone();
        let link = wrong.windows(4).rposition(|w| w == [16, 0x24, 1, 7]).unwrap();
        wrong[link + 3] = 2;
        assert_eq!(microphone(&wrong), None);
        // Of an 8-bit microphone nothing is recorded.
        let mut narrow = cm108_microphone();
        let format = narrow.windows(4).position(|w| w == [14, 0x24, 2, 1]).unwrap();
        (narrow[format + 5], narrow[format + 6]) = (1, 8);
        assert_eq!(microphone(&narrow), None);
        assert!(speaker(&qemu_usb_audio()).is_some());
    }

    #[test]
    fn a_microphones_mistakes_end_the_walk_not_the_driver() {
        for good in [cm108_microphone(), cmedia_headset(), uac2_headset()] {
            for cut in 0..good.len() {
                let _ = microphone(&good[..cut]);
            }
            for at in 0..good.len() {
                for value in [0u8, 1, 0x80, 0xFF] {
                    let mut c = good.clone();
                    c[at] = value;
                    if let Some(m) = microphone(&c) {
                        assert!((1..=8).contains(&m.channels) && (2..=4).contains(&m.sample_bytes), "{at} {value}");
                        assert!(m.packet > 0 && m.endpoint & 0x80 != 0 && m.endpoint & 0x0F != 0, "{at} {value}");
                        assert_eq!(m.feedback, 0);
                    }
                    if let Some(s) = speaker(&c) {
                        assert!(s.endpoint & 0x80 == 0, "{at} {value}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_microphones_packets_have_places_of_their_own() {
        // 48 kHz mono 16-bit every millisecond: 48 frames, 96 bytes,
        // asked for 192 - within the 100 a CM108 says, so 100.
        assert_eq!(record_packet(48_000, 1000, 2, 100), 100);
        assert_eq!(record_packet(48_000, 1000, 4, 1023), 384);
        assert_eq!(record_packet(44_100, 1000, 2, 1023), 180, "45 frames, doubled");
        assert_eq!(record_packet(48_000, 125, 4, 1024), 48, "high speed: 6 frames a microframe");
        assert_eq!(record_packet(8_000, 125, 2, 0x1800 | 64), 4, "the transactions bits are not bytes");
        assert_eq!(record_places(0), None);
        assert_eq!(record_places(BATCH_SPAN + 1), None);
        assert_eq!(record_places(100), Some(8 * 40));
        assert_eq!(record_places(BATCH_SPAN), Some(8));
        for packet in [1usize, 3, 48, 100, 192, 384, 1000, 1023, 4096] {
            let places = record_places(packet).unwrap();
            let mut seen = std::collections::HashSet::new();
            for n in 0..2 * places as u32 {
                let at = record_place(n, packet).unwrap();
                assert!(at >= RECORD_AT && at + packet <= BUFFER, "{packet} {n}");
                assert_eq!(at / BATCH_SPAN, (at + packet - 1) / BATCH_SPAN, "{packet} {n}: across a page");
                assert_eq!(at % 4, 0);
                if n < places as u32 {
                    assert!(seen.insert(at), "{packet}: place {n} used twice");
                } else {
                    assert_eq!(at, record_place(n - places as u32, packet).unwrap(), "round again");
                }
            }
            // Places never overlap.
            let mut all: std::vec::Vec<usize> = seen.into_iter().collect();
            all.sort();
            assert!(all.windows(2).all(|w| w[1] - w[0] >= packet), "{packet}");
        }
        assert_eq!(record_place(0, 0), None);
        // 16 ms of packets, within the ring and half the places.
        assert_eq!(record_queued(1000, 100), 16);
        assert_eq!(record_queued(125, 48), RECORD_QUEUED_MAX, "high speed: the ring's most");
        assert_eq!(record_queued(8000, 100), 2, "at least two");
        assert_eq!(record_queued(1000, 4096), 4, "half the places");
        assert_eq!(record_queued(0, 100), RECORD_QUEUED_MAX);
    }

    #[test]
    fn a_recorded_frame_is_put_as_record_asks() {
        let mut out = [0u8; 8];
        put_recorded((0x12_3456, -0x12_3456), 2, 2, &mut out);
        assert_eq!(&out[..4], &[0x34, 0x12, 0xCB, 0xED]);
        put_recorded((0x12_3456, -0x12_3456), 2, 4, &mut out);
        assert_eq!(out, [0, 0x56, 0x34, 0x12, 0, 0xAA, 0xCB, 0xED]);
        put_recorded((1 << 22, 0), 1, 2, &mut out);
        assert_eq!(&out[..2], &0x2000i16.to_le_bytes(), "mono: the mean");
        put_recorded((i32::MAX, i32::MIN), 2, 2, &mut out);
        assert_eq!(&out[..4], &[0xFF, 0x7F, 0x00, 0x80], "clamped to full scale");
        put_recorded((i32::MAX, i32::MAX), 1, 4, &mut out);
        assert_eq!(&out[..4], &((((1 << 23) - 1) << 8) as i32).to_le_bytes(), "no overflow in the mean");
    }

    #[test]
    fn what_is_recorded_is_taken_in_order_and_what_was_too_late_is_counted() {
        let mut ring = [0u8; 64];
        let mut kept = Kept::default();
        let bytes: std::vec::Vec<u8> = (0..=255).collect();
        kept.put(&mut ring, &bytes[..40]);
        let mut out = [0u8; 100];
        assert_eq!(kept.take(&ring, &mut out[..20]), 16, "whole 8-byte pieces");
        assert_eq!(&out[..16], &bytes[..16]);
        assert_eq!(kept.take(&ring, &mut out), 24);
        assert_eq!(&out[..24], &bytes[16..40]);
        assert_eq!(kept.take(&ring, &mut out), 0);
        // Round the ring: still in order.
        kept.put(&mut ring, &bytes[40..90]);
        assert_eq!(kept.take(&ring, &mut out), 48);
        assert_eq!(&out[..48], &bytes[40..88]);
        assert_eq!(kept.lost, 0);
        // Far more than the ring: the oldest given up, what is taken is
        // the newest, in order, and the count says how much was lost.
        let before = kept.taken + kept.waiting();
        kept.put(&mut ring, &bytes[90..250]);
        let n = kept.take(&ring, &mut out);
        assert!(n > 0 && n <= 64 && n % 8 == 0);
        // Byte k written is bytes[k]: what was taken last ends at taken.
        let end = kept.taken as usize;
        assert_eq!(&out[..n], &bytes[end - n..end]);
        assert_eq!(kept.written - before, 160, "written: all of it");
        assert_eq!(kept.taken + kept.waiting(), kept.written);
        assert!(kept.lost > 0 && kept.lost % 8 == 0);
        assert_eq!(kept.written, 250);
        assert_eq!(kept.taken - kept.lost, 88 + n as u64, "taken: what was given out, and what was lost");
        // A ring of no use takes nothing.
        let mut tiny = [0u8; 12];
        kept.put(&mut tiny, &bytes);
        assert_eq!(kept.take(&tiny, &mut out), 0);
    }
}
