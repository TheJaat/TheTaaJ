//! USB audio (K240): what a USB Audio Class 1 speaker says about itself,
//! the requests that set it up, and how a stream is cut into packets.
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
//! Not built here (K240's write-up, journal entry `usb-iso-1`): UAC2
//! (USB 2 high-speed audio: clock entities instead of a rate per
//! endpoint), the feedback endpoint of an asynchronous speaker (its
//! own clock: it says how many frames it wants per packet), and
//! recording (an isochronous IN endpoint).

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
pub const RATES_MAX: usize = 8;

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
    /// The endpoint takes SET_CUR of its rate.
    pub rate_control: bool,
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
}

/// The best playable setting in a configuration's bytes, if there is
/// one: an AudioStreaming alternate setting with PCM in FORMAT_TYPE I,
/// 1 to 8 channels of 1 to 4 bytes, an isochronous OUT endpoint, and a
/// rate. A descriptor whose length is under 2 or runs past the end ends
/// the walk, as in `descriptor::configuration`.
pub fn speaker(bytes: &[u8]) -> Option<Speaker> {
    let total = crate::descriptor::configuration_length(bytes)?;
    let bytes = &bytes[..usize::from(total).min(bytes.len())];
    let mut control: Option<(u8, Option<u8>)> = None;
    // The interface being walked: its number, alternate, class, subclass.
    let mut current = (0u8, 0u8, 0u8, 0u8);
    let mut reading: Option<Reading> = None;
    let mut best: Option<Speaker> = None;
    let finish = |reading: &mut Option<Reading>, best: &mut Option<Speaker>| {
        if let Some(r) = reading.take() {
            let s = r.speaker;
            let playable = r.pcm
                && r.format
                && r.endpoint
                && (1..=8).contains(&s.channels)
                && (1..=4).contains(&s.sample_bytes)
                && s.bits <= 8 * s.sample_bytes
                && (s.rate_count > 0 || (s.low > 0 && s.low <= s.high));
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
                finish(&mut reading, &mut best);
                current = (d[2], d[3], d[5], d[6]);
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
                    });
                }
            }
            CS_INTERFACE if length >= 3 => {
                let in_control = (current.2, current.3) == (CLASS_AUDIO, SUBCLASS_CONTROL);
                match (in_control, d[2], reading.as_mut()) {
                    (true, FEATURE_UNIT, _) if length >= 4 => {
                        if let Some(c) = control.as_mut().filter(|c| c.1.is_none() && c.0 == current.0) {
                            c.1 = Some(d[3]);
                        }
                    }
                    (false, AS_GENERAL, Some(r)) if length >= 7 => {
                        r.pcm = u16::from_le_bytes([d[5], d[6]]) == FORMAT_PCM;
                    }
                    (false, FORMAT_TYPE, Some(r)) if length >= 8 && d[3] == FORMAT_TYPE_I => {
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
                    if isochronous && out && !r.endpoint && packet > 0 && d[2] & 0x0F != 0 {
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
    finish(&mut reading, &mut best);
    best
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

/// The sound buffer a speaker's class driver writes its packets into
/// (K240): DMA memory of its own, init's, handed over as the sticks'
/// buffer is. Sixteen pages: each batch of packets is in a page of its
/// own (`BATCH_SPAN`), so no packet crosses a page - nor the 64 KiB
/// boundaries a TRB may not cross.
pub const BUFFER: usize = 16 * crate::xhci::layout::PAGE;
pub const BATCH_SPAN: usize = crate::xhci::layout::PAGE;
/// The most packets in one batch (one request to the bus driver).
pub const BATCH_PACKETS_MAX: usize = 8;
/// The most packets queued on the endpoint at once: its ring is 64 TRBs,
/// one of them the Link.
pub const QUEUED_MAX: usize = 48;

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

    #[test]
    fn requests_are_the_specs() {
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
}
