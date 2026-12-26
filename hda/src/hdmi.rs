//! HDMI and DisplayPort sound (K240, audio-rest-1): HD Audio's digital
//! display pins.
//!
//! A PC with a graphics chip that drives a monitor or a TV over HDMI or
//! DisplayPort has a second HD Audio codec for it - on Intel's chips
//! the "HDMI codec" at address 2 beside the analog one, on AMD's and
//! NVIDIA's cards a controller of their own. Its widgets are the same
//! kinds as an analog codec's, with three differences this module is
//! about:
//!
//!   - **The pins are digital** (the widget's Digital bit, 9; the pin's
//!     HDMI bit, 7, or DisplayPort bit, 24) and their converters too (an
//!     Audio Output with the Digital bit). A pin lists the converters it
//!     may take; any of them may feed it.
//!   - **What the sink takes is in its ELD** (EDID-Like Data, HD Audio
//!     spec 7.3.3.34): the graphics driver copies the monitor's EDID
//!     audio blocks into the codec, and the pin sense verb says whether
//!     something is plugged in and whether its ELD is valid. `parse_eld`
//!     reads it - untrusted: it comes from the monitor.
//!   - **The sound is described to the sink** by an *audio InfoFrame*
//!     (CEA-861, HDMI) or its DisplayPort form, sent by the pin as a
//!     data island packet (DIP): the channel count and the speakers they
//!     are (`infoframe`). And the converter's channels are put in the
//!     link's slots by the pin's channel slot verbs (`slot_map`) - CEA's
//!     order is not WAVE's (its LFE before its centre).
//!
//! The setup (`open_display`, the verbs as Linux's `patch_hdmi.c` sends
//! them): power, the pin's connection to the converter, the converter's
//! channel count, the slots, the InfoFrame (transmission stopped,
//! written, started again), the converter's stream and format, its
//! digital output enabled, the pin's output on. Intel's codecs since
//! Haswell show their second and third pins and converters only after a
//! vendor verb (`intel_enable_all`).
//!
//! QEMU has no HDMI codec: all of this is host-tested against a codec
//! made as Intel's Haswell HDMI codec is (its widgets as `alsa-info`
//! prints them) and ELDs written by the spec. What needs real hardware
//! is listed in audio-rest-1's journal.

use crate::{verb, widget, Failure, Path};
use alloc::vec::Vec;

/// The verbs (HD Audio spec 7.3.3; Linux's `hda_verbs.h` names).
pub mod verbs {
    /// Pin sense: bit 31 something plugged in, bit 30 its ELD valid.
    pub const GET_PIN_SENSE: u32 = 0xF09;
    pub const SENSE_PRESENT: u32 = 1 << 31;
    pub const SENSE_ELD_VALID: u32 = 1 << 30;
    /// A DIP buffer's size; with `DIP_SIZE_ELD` in the payload, the
    /// ELD's.
    pub const GET_DIP_SIZE: u32 = 0xF2E;
    pub const DIP_SIZE_ELD: u8 = 1 << 3;
    /// One byte of the ELD (payload: its index): bit 31 valid, 7:0 it.
    pub const GET_ELD_DATA: u32 = 0xF2F;
    pub const ELD_DATA_VALID: u32 = 1 << 31;
    /// The DIP buffer's write place: packet (7:5), byte (4:0).
    pub const SET_DIP_INDEX: u32 = 0x730;
    pub const SET_DIP_DATA: u32 = 0x731;
    /// The DIP's transmission: never, or as often as the link allows.
    pub const SET_DIP_XMIT: u32 = 0x732;
    pub const DIP_XMIT_DISABLE: u8 = 0x00;
    pub const DIP_XMIT_BEST: u8 = 0xC0;
    /// A link slot's converter channel: (channel << 4) | slot; channel
    /// 15 is none (the slot silent).
    pub const SET_CHANNEL_SLOT: u32 = 0x734;
    /// A converter's channels, less one.
    pub const SET_CONVERTER_CHANNELS: u32 = 0x72D;
    /// Digital converter control 1: bit 0 the digital output on.
    pub const SET_DIGITAL_1: u32 = 0x70D;
    pub const DIGITAL_ENABLE: u8 = 1 << 0;
    /// Intel's vendor verbs, on node 8 of a Haswell or later codec: bit
    /// 0 shows the second and third pins and converters.
    pub const INTEL_GET_VENDOR: u32 = 0xF81;
    pub const INTEL_SET_VENDOR: u32 = 0x781;
    pub const INTEL_ALL_PINS: u32 = 1 << 0;
    pub const INTEL_VENDOR_NODE: u8 = 0x08;
}

/// Widget capabilities: digital (9); the channel count is bits 15:13
/// and 0 (`(ext << 1 | lsb) + 1`).
pub const WIDGET_DIGITAL: u32 = 1 << 9;
/// Pin capabilities: presence detect (2), HDMI (7), DisplayPort (24).
pub const PIN_PRESENCE: u32 = 1 << 2;
pub const PIN_HDMI: u32 = 1 << 7;
pub const PIN_DP: u32 = 1 << 24;

/// A widget's channels (1 to 16).
pub fn widget_channels(caps: u32) -> u8 {
    ((((caps >> 13) & 7) << 1 | (caps & 1)) + 1) as u8
}

/// What answers verbs: the controller, or a test's codec.
pub trait Codec {
    fn verb(&mut self, command: u32) -> Result<u32, Failure>;
}

fn parameter(c: &mut impl Codec, codec: u8, node: u8, which: u32) -> Result<u32, Failure> {
    c.verb(verb::command(codec, node, verb::GET_PARAMETER, which as u8))
}

/// How the sink is joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    Hdmi,
    DisplayPort,
}

/// One Short Audio Descriptor (CEA-861 7.5.2): a coding, its most
/// channels, its rates (bit 0 32 kHz, then 44.1, 48, 88.2, 96, 176.4,
/// 192) and its third byte (LPCM: bit 0 16-bit, 1 20, 2 24).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sad {
    pub coding: u8,
    pub channels: u8,
    pub rates: u8,
    pub extra: u8,
}

/// CEA-861's coding of linear PCM: the only one played here.
pub const CODING_LPCM: u8 = 1;
/// The rates a SAD's bits name, in order.
pub const SAD_RATES: [u32; 7] = [32_000, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000];

impl Sad {
    fn read(bytes: &[u8]) -> Sad {
        Sad { coding: (bytes[0] >> 3) & 0xF, channels: (bytes[0] & 7) + 1, rates: bytes[1] & 0x7F, extra: bytes[2] }
    }

    pub fn takes_rate(&self, rate: u32) -> bool {
        SAD_RATES.iter().position(|&r| r == rate).is_some_and(|i| self.rates & 1 << i != 0)
    }

    /// An LPCM SAD takes `bits` (16, 20 or 24; 32 is sent as 24).
    pub fn takes_bits(&self, bits: u8) -> bool {
        match bits {
            16 => self.extra & 1 != 0,
            20 => self.extra & 2 != 0,
            24 | 32 => self.extra & 4 != 0,
            _ => false,
        }
    }
}

/// The speakers bits of the ELD (CEA-861's speaker allocation block):
/// front left and right, LFE, front centre, rear left and right, rear
/// centre, front left and right of centre, rear left and right of
/// centre.
pub mod speakers {
    pub const FL_FR: u8 = 1 << 0;
    pub const LFE: u8 = 1 << 1;
    pub const FC: u8 = 1 << 2;
    pub const RL_RR: u8 = 1 << 3;
    pub const RC: u8 = 1 << 4;
    pub const FLC_FRC: u8 = 1 << 5;
    pub const RLC_RRC: u8 = 1 << 6;
}

/// A sink's ELD read (`parse_eld`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Eld {
    /// ELD_Ver: 2 (CEA-861-D), or 31 (partial: the sink's EDID not all
    /// read yet - Linux takes it as 2).
    pub version: u8,
    pub cea_version: u8,
    pub connection: Connection,
    pub hdcp: bool,
    pub ai: bool,
    /// The sink's own audio delay to its picture, ms (0: not said).
    pub sync_delay_ms: u16,
    pub speakers: u8,
    pub port_id: u64,
    pub manufacturer: u16,
    pub product: u16,
    pub name: [u8; 16],
    pub name_length: usize,
    pub sads: Vec<Sad>,
}

/// Why an ELD was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EldError {
    /// Shorter than its fixed part, or than what it says it holds.
    Short,
    /// An ELD version this does not read.
    Version(u8),
    /// A monitor name over 16 bytes, or more than 15 SADs.
    TooMany,
    /// A connection type that is neither HDMI nor DisplayPort.
    Connection(u8),
}

/// The ELD's fixed part (the header and the baseline's first 16 bytes).
pub const ELD_FIXED: usize = 20;
/// The most an ELD buffer holds that is read.
pub const ELD_MOST: usize = 256;

/// An ELD's bytes read (HD Audio spec 7.3.3.34.1; as Linux's
/// `snd_hdmi_parse_eld`). Untrusted: every length is checked against
/// what was read.
pub fn parse_eld(bytes: &[u8]) -> Result<Eld, EldError> {
    if bytes.len() < ELD_FIXED {
        return Err(EldError::Short);
    }
    let version = bytes[0] >> 3;
    if version != 2 && version != 31 {
        return Err(EldError::Version(version));
    }
    let baseline = usize::from(bytes[2]) * 4;
    let name_length = usize::from(bytes[4] & 0x1F);
    let sad_count = usize::from(bytes[5] >> 4);
    if name_length > 16 || sad_count > 15 {
        return Err(EldError::TooMany);
    }
    let end = ELD_FIXED + name_length + 3 * sad_count;
    // The baseline block (from byte 4) must hold it, and so must what
    // was read.
    if end > bytes.len() || end > 4 + baseline {
        return Err(EldError::Short);
    }
    let connection = match (bytes[5] >> 2) & 3 {
        0 => Connection::Hdmi,
        1 => Connection::DisplayPort,
        other => return Err(EldError::Connection(other)),
    };
    let mut name = [0u8; 16];
    name[..name_length].copy_from_slice(&bytes[ELD_FIXED..ELD_FIXED + name_length]);
    let sads = bytes[ELD_FIXED + name_length..end].as_chunks::<3>().0.iter().map(|b| Sad::read(b)).collect();
    Ok(Eld {
        version,
        cea_version: bytes[4] >> 5,
        connection,
        hdcp: bytes[5] & 1 != 0,
        ai: bytes[5] & 2 != 0,
        sync_delay_ms: u16::from(bytes[6]).min(250) * 2,
        speakers: bytes[7] & 0x7F,
        port_id: u64::from_le_bytes(bytes[8..16].try_into().expect("8 bytes")),
        manufacturer: u16::from_le_bytes([bytes[16], bytes[17]]),
        product: u16::from_le_bytes([bytes[18], bytes[19]]),
        name,
        name_length,
        sads,
    })
}

impl Eld {
    /// The monitor's name, as far as it is printable ASCII.
    pub fn name(&self) -> &str {
        let bytes = &self.name[..self.name_length];
        let printable = bytes.iter().position(|b| !(0x20..0x7F).contains(b)).unwrap_or(bytes.len());
        core::str::from_utf8(&bytes[..printable]).unwrap_or("")
    }

    /// The EDID's three-letter maker (its PNP id: five bits a letter,
    /// big-endian in the EDID - the ELD keeps the EDID's two bytes).
    pub fn maker(&self) -> [u8; 3] {
        let id = self.manufacturer.swap_bytes();
        let letter = |shift: u16| b'@' + ((id >> shift) & 0x1F) as u8;
        [letter(10), letter(5), letter(0)]
    }

    /// The linear PCM it takes: the most channels and the rates and
    /// sizes of every LPCM SAD together. None if it takes none (a sink
    /// with no sound, or one that says only compressed codings).
    pub fn lpcm(&self) -> Option<Sad> {
        self.sads.iter().filter(|s| s.coding == CODING_LPCM).fold(None, |most: Option<Sad>, s| {
            Some(match most {
                None => *s,
                Some(m) => Sad { coding: CODING_LPCM, channels: m.channels.max(s.channels), rates: m.rates | s.rates, extra: m.extra | s.extra },
            })
        })
    }

    /// Whether it takes `channels` of LPCM at `rate`, `bits`: one LPCM
    /// SAD takes them all (the channels, the rate and the size go
    /// together in CEA-861).
    pub fn takes(&self, rate: u32, channels: u8, bits: u8) -> bool {
        self.sads.iter().any(|s| s.coding == CODING_LPCM && s.channels >= channels && s.takes_rate(rate) && s.takes_bits(bits))
    }
}

/// The channel allocations played (CEA-861 table 20): the CA code, its
/// channels, and the speakers the sink must have. WAVE's stereo, 4.0
/// (FL FR RL RR), 5.1 and 7.1.
const ALLOCATIONS: [(u8, u8, u8); 4] = [
    (0x00, 2, speakers::FL_FR),
    (0x08, 4, speakers::FL_FR | speakers::RL_RR),
    (0x0B, 6, speakers::FL_FR | speakers::LFE | speakers::FC | speakers::RL_RR),
    (0x13, 8, speakers::FL_FR | speakers::LFE | speakers::FC | speakers::RL_RR | speakers::RLC_RRC),
];

/// The allocation for a stream of `channels`: the CA code and the
/// channels it carries - the largest of `ALLOCATIONS` with no more
/// channels than the stream and whose speakers the sink says it has
/// (a sink that says none - speakers 0 - is taken as stereo). Stereo at
/// least: every sink takes it.
pub fn channel_allocation(channels: u8, sink_speakers: u8) -> (u8, u8) {
    ALLOCATIONS.iter().rev().find(|&&(_, n, need)| n <= channels && sink_speakers & need == need).map_or((0x00, 2), |&(ca, n, _)| (ca, n))
}

/// The pin's slot verbs for allocation `ca` (`SET_CHANNEL_SLOT`'s
/// payloads, slot 0 to 7): the stream's channels in WAVE's order (FL
/// FR FC LFE BL BR SL SR, as the mixer sends them) put in CEA's slots
/// (FL FR LFE FC RL RR RLC RRC); a slot the allocation does not use is
/// silent (channel 15). 5.1's back pair is CEA's rear pair; 7.1's side
/// pair is CEA's RL RR and its back pair RLC RRC (as ALSA's 7.1 maps
/// SL SR and RL RR - to be heard on a real 7.1 sink).
pub fn slot_map(ca: u8) -> [u8; 8] {
    // For each CEA slot, the WAVE channel that goes in it.
    let wave: [u8; 8] = match ca {
        0x00 => [0, 1, 15, 15, 15, 15, 15, 15],
        0x08 => [0, 1, 15, 15, 2, 3, 15, 15],
        0x0B => [0, 1, 3, 2, 4, 5, 15, 15],
        0x13 => [0, 1, 3, 2, 6, 7, 4, 5],
        _ => [0, 1, 15, 15, 15, 15, 15, 15],
    };
    core::array::from_fn(|slot| wave[slot] << 4 | slot as u8)
}

/// The audio InfoFrame (CEA-861 6.6; HDMI's, or DisplayPort's form of
/// it - Linux's `hdmi_audio_infoframe` and `dp_audio_infoframe`): the
/// channel count and the allocation; the coding, rate and size "as the
/// stream says". HDMI's is checksummed (all its bytes sum to 0).
pub fn infoframe(connection: Connection, channels: u8, ca: u8) -> Vec<u8> {
    let cc = channels.saturating_sub(1) & 7;
    match connection {
        Connection::Hdmi => {
            let mut frame = alloc::vec![0x84, 0x01, 0x0A, 0, cc, 0, 0, ca, 0];
            let sum = frame.iter().fold(0u8, |s, b| s.wrapping_add(*b));
            frame[3] = 0u8.wrapping_sub(sum);
            frame
        }
        Connection::DisplayPort => alloc::vec![0x84, 0x1B, 0x11 << 2, cc, 0, 0, ca, 0],
    }
}

/// A display pin with something on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Display {
    pub codec: u8,
    pub group: u8,
    pub pin: u8,
    /// The converters it may take, in its connection list's order.
    pub converters: Vec<u8>,
    /// Pin capabilities: HDMI, DisplayPort.
    pub hdmi: bool,
    pub dp: bool,
    /// The pin's own channels (a widget's count), and its first
    /// converter's.
    pub channels: u8,
    pub converter_channels: u8,
    /// The sink's ELD, if valid and read.
    pub eld: Option<Eld>,
}

impl Display {
    /// The path the player plays through: the first converter, chosen by
    /// the pin's connection.
    pub fn path(&self) -> Path {
        let mut path = Path { codec: self.codec, group: self.group, dac: self.converters[0], pin: self.pin, between: [(0, 0); 4], between_count: 1 };
        path.between[0] = (self.pin, 0);
        path
    }

    /// The most channels it is played with: the sink's LPCM, the pin's
    /// and the converter's, as an allocation carries them (2, 4, 6, 8).
    pub fn channels_most(&self, converter_channels: u8) -> u8 {
        let sink = self.eld.as_ref().and_then(Eld::lpcm).map_or(2, |s| s.channels);
        let speakers = self.eld.as_ref().map_or(0, |e| e.speakers);
        channel_allocation(sink.min(self.channels).min(converter_channels), speakers).1
    }
}

/// Whether a codec's vendor id is Intel's Haswell or a later display
/// codec (0x8086_2807 to 0x8086_281F), whose node 8 hides pins.
pub fn intel_hides_pins(vendor: u32) -> bool {
    (0x8086_2807..=0x8086_281F).contains(&vendor)
}

/// Intel's second and third pins and converters shown (Linux's
/// `intel_haswell_enable_all_pins`): read the vendor verb, and if its
/// bit is clear, set it. True if it was set now (the widget tree is
/// then to be read again).
pub fn intel_enable_all(c: &mut impl Codec, codec: u8) -> Result<bool, Failure> {
    let node = verbs::INTEL_VENDOR_NODE;
    let now = c.verb(verb::command(codec, node, verbs::INTEL_GET_VENDOR, 0))?;
    if now == u32::MAX || now & verbs::INTEL_ALL_PINS != 0 {
        return Ok(false);
    }
    c.verb(verb::command(codec, node, verbs::INTEL_SET_VENDOR, (now | verbs::INTEL_ALL_PINS) as u8))?;
    Ok(true)
}

/// Pin sense: something plugged in, and its ELD valid.
pub fn sense(c: &mut impl Codec, codec: u8, pin: u8) -> Result<(bool, bool), Failure> {
    let sense = c.verb(verb::command(codec, pin, verbs::GET_PIN_SENSE, 0))?;
    Ok((sense & verbs::SENSE_PRESENT != 0, sense & verbs::SENSE_ELD_VALID != 0))
}

/// The pin's ELD bytes, as many as its buffer says (0, as some codecs
/// say, taken as 128: Linux's workaround; at most `ELD_MOST`). None if
/// a byte comes back not valid (the sink went, or its EDID is being
/// read again).
pub fn read_eld(c: &mut impl Codec, codec: u8, pin: u8) -> Result<Option<Vec<u8>>, Failure> {
    let size = c.verb(verb::command(codec, pin, verbs::GET_DIP_SIZE, verbs::DIP_SIZE_ELD))? & 0xFF;
    let size = if size == 0 { 128 } else { (size as usize).min(ELD_MOST) };
    if size < ELD_FIXED {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(size);
    for index in 0..size {
        let answer = c.verb(verb::command(codec, pin, verbs::GET_ELD_DATA, index as u8))?;
        if answer & verbs::ELD_DATA_VALID == 0 {
            return Ok(None);
        }
        bytes.push(answer as u8);
    }
    Ok(Some(bytes))
}

/// The display pins of a function group with something plugged in:
/// digital pins that can output, with HDMI or DisplayPort, not marked
/// "nothing connected", with at least one digital converter; each with
/// its sink's ELD if it is valid and reads. In the group's order.
pub fn find_displays(c: &mut impl Codec, codec: u8, group: u8) -> Result<Vec<Display>, Failure> {
    let children = parameter(c, codec, group, verb::NODE_COUNT)?;
    let (first, count) = ((children >> 16) as u8, children as u8);
    let mut found = Vec::new();
    for pin in first..first.saturating_add(count) {
        let caps = parameter(c, codec, pin, verb::WIDGET_CAPS)?;
        if widget::kind(caps) != widget::PIN || caps & WIDGET_DIGITAL == 0 {
            continue;
        }
        let pin_caps = parameter(c, codec, pin, verb::PIN_CAPS)?;
        if pin_caps & (1 << 4) == 0 || pin_caps & (PIN_HDMI | PIN_DP) == 0 {
            continue;
        }
        let config = c.verb(verb::command(codec, pin, verb::GET_CONFIG_DEFAULT, 0))?;
        if config >> 30 == 1 {
            continue; // "nothing connected": a port the board does not wire
        }
        let mut converters = Vec::new();
        let mut converter_channels = 0;
        for next in connection_list(c, codec, pin)? {
            let next_caps = parameter(c, codec, next, verb::WIDGET_CAPS)?;
            if widget::kind(next_caps) == widget::OUTPUT && next_caps & WIDGET_DIGITAL != 0 {
                if converters.is_empty() {
                    converter_channels = widget_channels(next_caps);
                }
                converters.push(next);
            }
        }
        if converters.is_empty() {
            continue;
        }
        let (present, valid) = if pin_caps & PIN_PRESENCE != 0 { sense(c, codec, pin)? } else { (true, false) };
        if !present {
            continue;
        }
        let eld = if valid { read_eld(c, codec, pin)?.and_then(|bytes| parse_eld(&bytes).ok()) } else { None };
        found.push(Display { codec, group, pin, converters, hdmi: pin_caps & PIN_HDMI != 0, dp: pin_caps & PIN_DP != 0, channels: widget_channels(caps), converter_channels, eld });
    }
    Ok(found)
}

/// A node's connection list (short form, four to an answer; the long
/// form, two to one, when CONNECTION_COUNT's bit 7 says). At most 16.
fn connection_list(c: &mut impl Codec, codec: u8, node: u8) -> Result<Vec<u8>, Failure> {
    let length = parameter(c, codec, node, verb::CONNECTION_COUNT)?;
    let long = length & 0x80 != 0;
    let count = ((length & 0x7F) as usize).min(16);
    let per = if long { 2 } else { 4 };
    let mut list = Vec::new();
    let mut at = 0;
    while at < count {
        let answer = c.verb(verb::command(codec, node, verb::GET_CONNECTIONS, at as u8))?;
        for k in 0..per.min(count - at) {
            let entry = if long { (answer >> (16 * k)) & 0xFFFF } else { (answer >> (8 * k)) & 0xFF };
            list.push(entry as u8);
        }
        at += per;
    }
    Ok(list)
}

/// The display opened (Linux's `generic_hdmi_playback_pcm_prepare` and
/// `hdmi_setup_audio_infoframe`): `converter` (one of `d.converters`)
/// takes stream `tag` in `format`, its channels in the link's slots as
/// the allocation for the format's channels puts them, the sink told by
/// the InfoFrame. Returns the allocation's channels (the stream may
/// have more than the sink takes: the rest are in no slot).
pub fn open_display(c: &mut impl Codec, d: &Display, converter: u8, tag: u8, format: u16) -> Result<u8, Failure> {
    let (codec, pin) = (d.codec, d.pin);
    let index = d.converters.iter().position(|&n| n == converter).ok_or(Failure::NoOutput)? as u8;
    let channels = (format & 0xF) as u8 + 1;
    let (ca, carried) = channel_allocation(channels, d.eld.as_ref().map_or(0, |e| e.speakers));
    let connection = match (&d.eld, d.hdmi) {
        (Some(eld), _) => eld.connection,
        (None, true) => Connection::Hdmi,
        (None, false) => Connection::DisplayPort,
    };
    let cmd = |node: u8, v: u32, payload: u8| verb::command(codec, node, v, payload);
    c.verb(cmd(d.group, verb::SET_POWER, 0))?;
    c.verb(cmd(converter, verb::SET_POWER, 0))?;
    c.verb(cmd(pin, verb::SET_POWER, 0))?;
    c.verb(cmd(pin, verb::SET_CONNECTION, index))?;
    c.verb(cmd(converter, verbs::SET_CONVERTER_CHANNELS, channels - 1))?;
    for payload in slot_map(ca) {
        c.verb(cmd(pin, verbs::SET_CHANNEL_SLOT, payload))?;
    }
    // The InfoFrame: its sending stopped, written from byte 0 of packet
    // 0, sent again.
    c.verb(cmd(pin, verbs::SET_DIP_INDEX, 0))?;
    c.verb(cmd(pin, verbs::SET_DIP_XMIT, verbs::DIP_XMIT_DISABLE))?;
    c.verb(cmd(pin, verbs::SET_DIP_INDEX, 0))?;
    for byte in infoframe(connection, carried, ca) {
        c.verb(cmd(pin, verbs::SET_DIP_DATA, byte))?;
    }
    c.verb(cmd(pin, verbs::SET_DIP_INDEX, 0))?;
    c.verb(cmd(pin, verbs::SET_DIP_XMIT, verbs::DIP_XMIT_BEST))?;
    c.verb(cmd(converter, verb::SET_STREAM, tag << 4))?;
    c.verb(verb::command16(codec, converter, verb::SET_FORMAT, format))?;
    c.verb(cmd(converter, verbs::SET_DIGITAL_1, verbs::DIGITAL_ENABLE))?;
    c.verb(cmd(pin, verb::SET_PIN_CONTROL, verb::PIN_OUT as u8))?;
    // The pin's own amplifier (Intel's pins have one), unmuted at 0 dB.
    let caps = parameter(c, codec, pin, verb::WIDGET_CAPS)?;
    if widget::has_out_amp(caps) {
        c.verb(verb::command16(codec, pin, verb::SET_AMP, 1 << 15 | 3 << 12))?;
    }
    Ok(carried)
}

/// The display's InfoFrame no longer sent and its converter told no
/// stream (a sound ended).
pub fn close_display(c: &mut impl Codec, d: &Display, converter: u8) -> Result<(), Failure> {
    c.verb(verb::command(d.codec, d.pin, verbs::SET_DIP_INDEX, 0))?;
    c.verb(verb::command(d.codec, d.pin, verbs::SET_DIP_XMIT, verbs::DIP_XMIT_DISABLE))?;
    c.verb(verb::command(d.codec, converter, verb::SET_STREAM, 0))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;
    use alloc::vec;

    /// A monitor's ELD, byte by byte as the spec lays it out (a 24-inch
    /// monitor's audio: stereo LPCM at 32, 44.1 and 48 kHz, 16/20/24
    /// bits; its EDID's maker DEL, product 0xA0C4, name "DELL U2415" -
    /// the fields Linux prints in /proc/asound/card*/eld#*).
    const MONITOR: [u8; 36] = [
        0x10, 0x00, 0x08, 0x00, // ELD_Ver 2; baseline 8 dwords
        0x6A, 0x10, 0x00, 0x01, // CEA-861-B..D, name 10; 1 SAD, HDMI; no delay; FL/FR
        0, 0, 0, 0, 0, 0, 0, 0, // port id
        0x10, 0xAC, 0xC4, 0xA0, // maker (EDID's bytes), product
        b'D', b'E', b'L', b'L', b' ', b'U', b'2', b'4', b'1', b'5', //
        0x09, 0x07, 0x07, // LPCM, 2 channels; 32/44.1/48 kHz; 16/20/24
        0, 0, 0, // the baseline's padding
    ];

    /// An ELD by the spec: `sads` 3 bytes each.
    fn eld(version: u8, connection: u8, speakers: u8, name: &[u8], sads: &[[u8; 3]]) -> Vec<u8> {
        let length = 16 + name.len() + 3 * sads.len();
        let dwords = length.div_ceil(4);
        let mut bytes = vec![version << 3, 0, dwords as u8, 0, 0x60 | name.len() as u8, (sads.len() as u8) << 4 | connection << 2, 10, speakers];
        bytes.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0x4D, 0xD9, 0x01, 0x02]);
        bytes.extend_from_slice(name);
        for sad in sads {
            bytes.extend_from_slice(sad);
        }
        bytes.resize(4 + dwords * 4, 0);
        bytes
    }

    /// A TV through an AV receiver: 7.1 LPCM to 192 kHz, AC-3 and DTS
    /// 5.1; every speaker of 7.1.
    fn tv() -> Vec<u8> {
        eld(2, 0, 0x4F, b"SONY TV", &[[0x0F, 0x7F, 0x07], [0x15, 0x07, 0x50], [0x3D, 0x06, 0xC0]])
    }

    #[test]
    fn a_monitors_eld_is_read() {
        let e = parse_eld(&MONITOR).unwrap();
        assert_eq!((e.version, e.cea_version, e.connection), (2, 3, Connection::Hdmi));
        assert_eq!((e.hdcp, e.ai, e.sync_delay_ms, e.speakers), (false, false, 0, speakers::FL_FR));
        assert_eq!((e.manufacturer, e.product, &e.maker()), (0xAC10, 0xA0C4, b"DEL"));
        assert_eq!(e.name(), "DELL U2415");
        assert_eq!(e.sads, vec![Sad { coding: CODING_LPCM, channels: 2, rates: 0x07, extra: 0x07 }]);
        assert!(e.takes(48_000, 2, 16) && e.takes(44_100, 2, 24) && e.takes(32_000, 1, 20));
        assert!(!e.takes(96_000, 2, 16) && !e.takes(48_000, 6, 16) && !e.takes(48_000, 2, 8));
        assert_eq!(e.lpcm().map(|s| s.channels), Some(2));
    }

    #[test]
    fn a_tvs_eld_is_read() {
        let e = parse_eld(&tv()).unwrap();
        assert_eq!(e.name(), "SONY TV");
        assert_eq!((e.sync_delay_ms, e.speakers, e.port_id), (20, 0x4F, 1));
        assert_eq!(e.sads.len(), 3);
        assert_eq!(e.sads[1].coding, 2); // AC-3
        assert_eq!(e.lpcm(), Some(Sad { coding: 1, channels: 8, rates: 0x7F, extra: 0x07 }));
        assert!(e.takes(192_000, 8, 24) && e.takes(48_000, 6, 16));
        // AC-3's six channels are not LPCM's.
        let e = parse_eld(&eld(2, 0, 0x0F, b"", &[[0x09, 0x07, 0x01], [0x15, 0x07, 0x51]])).unwrap();
        assert!(!e.takes(48_000, 6, 16) && e.lpcm().unwrap().channels == 2);
    }

    #[test]
    fn displayport_and_a_partial_eld_are_read() {
        let e = parse_eld(&eld(31, 1, 0x01, b"DP-1", &[[0x09, 0x06, 0x01]])).unwrap();
        assert_eq!((e.version, e.connection), (31, Connection::DisplayPort));
        // No LPCM at all: a sink that plays none.
        let e = parse_eld(&eld(2, 0, 0, b"X", &[[0x15, 0x07, 0x50]])).unwrap();
        assert_eq!(e.lpcm(), None);
        // A name of 16 bytes, and 15 SADs: the most.
        let sads = [[0x09u8, 0x07, 0x07]; 15];
        let e = parse_eld(&eld(2, 0, 1, &[b'A'; 16], &sads)).unwrap();
        assert_eq!((e.name_length, e.sads.len()), (16, 15));
        // A name with a byte not printed: cut there.
        let e = parse_eld(&eld(2, 0, 1, b"AB\x0aC", &[])).unwrap();
        assert_eq!(e.name(), "AB");
    }

    #[test]
    fn bad_elds_are_refused() {
        assert_eq!(parse_eld(&MONITOR[..19]), Err(EldError::Short));
        let mut v1 = MONITOR;
        v1[0] = 1 << 3;
        assert_eq!(parse_eld(&v1), Err(EldError::Version(1)));
        let mut long_name = MONITOR;
        long_name[4] = 0x60 | 17;
        assert_eq!(parse_eld(&long_name), Err(EldError::TooMany));
        let mut sads = MONITOR;
        sads[5] = 3 << 4; // three SADs: not in what was read
        assert_eq!(parse_eld(&sads), Err(EldError::Short));
        let mut baseline = MONITOR;
        baseline[2] = 7; // 28 bytes: the SAD outside it
        assert_eq!(parse_eld(&baseline), Err(EldError::Short));
        let mut connection = MONITOR;
        connection[5] = 0x10 | 2 << 2;
        assert_eq!(parse_eld(&connection), Err(EldError::Connection(2)));
        assert_eq!(parse_eld(&MONITOR[..32]), Err(EldError::Short));
        assert!(parse_eld(&MONITOR[..33]).is_ok());
    }

    #[test]
    fn any_eld_is_read_without_a_panic() {
        // Every cut, and every byte made 0, 1, 0x7F, 0x80, 0xFF, of three
        // ELDs: never a panic, never a field past its bounds.
        for base in [MONITOR.to_vec(), tv(), eld(31, 1, 0x7F, &[b'z'; 16], &[[0xFF; 3]; 15])] {
            let mut tries = Vec::new();
            for cut in 0..=base.len() {
                tries.push(base[..cut].to_vec());
            }
            for i in 0..base.len() {
                for value in [0, 1, 0x7F, 0x80, 0xFF] {
                    let mut b = base.clone();
                    b[i] = value;
                    tries.push(b);
                }
            }
            for bytes in tries {
                if let Ok(e) = parse_eld(&bytes) {
                    assert!(e.name_length <= 16 && e.sads.len() <= 15 && e.sync_delay_ms <= 500);
                    assert!(ELD_FIXED + e.name_length + 3 * e.sads.len() <= bytes.len());
                    let _ = (e.name(), e.maker(), e.lpcm());
                }
            }
        }
    }

    #[test]
    fn the_allocation_is_what_the_sink_has() {
        let all = 0x4F;
        assert_eq!(channel_allocation(8, all), (0x13, 8));
        assert_eq!(channel_allocation(6, all), (0x0B, 6));
        assert_eq!(channel_allocation(7, all), (0x0B, 6)); // no 6.1 here
        assert_eq!(channel_allocation(4, all), (0x08, 4));
        assert_eq!(channel_allocation(2, all), (0x00, 2));
        assert_eq!(channel_allocation(1, all), (0x00, 2)); // stereo at least
        // A sink with fewer speakers: the largest it has.
        assert_eq!(channel_allocation(8, speakers::FL_FR), (0x00, 2));
        assert_eq!(channel_allocation(8, 0x0F), (0x0B, 6));
        assert_eq!(channel_allocation(8, speakers::FL_FR | speakers::RL_RR), (0x08, 4));
        assert_eq!(channel_allocation(8, speakers::LFE | speakers::FC | speakers::RL_RR), (0x00, 2));
        assert_eq!(channel_allocation(8, 0), (0x00, 2)); // says none: stereo
    }

    #[test]
    fn slots_put_waves_order_in_ceas() {
        assert_eq!(slot_map(0x00), [0x00, 0x11, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7]);
        assert_eq!(slot_map(0x08), [0x00, 0x11, 0xF2, 0xF3, 0x24, 0x35, 0xF6, 0xF7]);
        // 5.1: WAVE's centre (2) to CEA's slot 3, its LFE (3) to slot 2.
        assert_eq!(slot_map(0x0B), [0x00, 0x11, 0x32, 0x23, 0x44, 0x55, 0xF6, 0xF7]);
        assert_eq!(slot_map(0x13), [0x00, 0x11, 0x32, 0x23, 0x64, 0x75, 0x46, 0x57]);
        assert_eq!(slot_map(0x42), slot_map(0x00)); // one not played: stereo
        // No channel in two slots.
        for ca in [0x00, 0x08, 0x0B, 0x13] {
            let used: Vec<u8> = slot_map(ca).iter().map(|p| p >> 4).filter(|&c| c != 15).collect();
            let (_, n) = ALLOCATIONS.iter().map(|&(c, n, _)| (c, n)).find(|&(c, _)| c == ca).unwrap();
            assert_eq!(used.len(), usize::from(n));
            assert!((0..n).all(|c| used.contains(&c)));
        }
    }

    #[test]
    fn the_infoframe_says_the_channels() {
        let hdmi = infoframe(Connection::Hdmi, 2, 0x00);
        assert_eq!(hdmi, vec![0x84, 0x01, 0x0A, 0x70, 0x01, 0, 0, 0x00, 0]);
        let surround = infoframe(Connection::Hdmi, 6, 0x0B);
        assert_eq!((surround[4], surround[7]), (5, 0x0B));
        for frame in [hdmi, surround, infoframe(Connection::Hdmi, 8, 0x13)] {
            assert_eq!(frame.iter().fold(0u8, |s, b| s.wrapping_add(*b)), 0, "{frame:?}");
        }
        assert_eq!(infoframe(Connection::DisplayPort, 8, 0x13), vec![0x84, 0x1B, 0x44, 7, 0, 0, 0x13, 0]);
    }

    /// A codec made as Intel's Haswell HDMI codec is (vendor
    /// 0x80862807; as `alsa-info` shows it): converters 2-4 (Audio Output,
    /// 8 channels, digital: caps 0x6611), pins 5-7 (digital, 8 channels,
    /// an out amp: 0x40778D; HDMI, DisplayPort, presence detect, HBR:
    /// 0x09000094; each listing the three converters), node 8 the vendor
    /// widget. Only pin 5 and converter 2 show until the vendor verb.
    struct Haswell {
        all_shown: bool,
        vendor_bits: u32,
        /// Per pin: something plugged in, its ELD (valid if Some).
        sinks: BTreeMap<u8, (bool, Option<Vec<u8>>)>,
        /// Pin 7's default configuration ("nothing connected" here).
        unwired: Option<u8>,
        /// The ELD byte at this index comes back not valid.
        bad_byte: Option<usize>,
        /// The DIP size it says (0: as some codecs).
        dip_size: Option<u32>,
        log: Vec<u32>,
    }

    impl Haswell {
        fn new() -> Haswell {
            Haswell { all_shown: false, vendor_bits: 0, sinks: BTreeMap::new(), unwired: None, bad_byte: None, dip_size: None, log: Vec::new() }
        }
    }

    impl Codec for Haswell {
        fn verb(&mut self, command: u32) -> Result<u32, Failure> {
            self.log.push(command);
            assert_eq!(command >> 28, 2, "the HDMI codec is at address 2");
            let node = ((command >> 20) & 0x7F) as u8;
            let v12 = (command >> 8) & 0xFFF;
            let payload = command & 0xFF;
            let answer = match (v12, node) {
                (verb::GET_PARAMETER, 0) if payload == verb::VENDOR_ID => 0x8086_2807,
                (verb::GET_PARAMETER, 0) if payload == verb::NODE_COUNT => 1 << 16 | 1,
                (verb::GET_PARAMETER, 1) if payload == verb::GROUP_TYPE => 1,
                (verb::GET_PARAMETER, 1) if payload == verb::NODE_COUNT => 2 << 16 | 7,
                (verb::GET_PARAMETER, 2..=4) if payload == verb::WIDGET_CAPS => 0x0000_6611,
                (verb::GET_PARAMETER, 5..=7) if payload == verb::WIDGET_CAPS => 0x0040_778D,
                (verb::GET_PARAMETER, 8) if payload == verb::WIDGET_CAPS => 0x00F0_0000,
                (verb::GET_PARAMETER, 5..=7) if payload == verb::PIN_CAPS => 0x0900_0094,
                (verb::GET_PARAMETER, 5..=7) if payload == verb::CONNECTION_COUNT => {
                    if self.all_shown { 3 } else { 1 }
                }
                (verb::GET_CONNECTIONS, 5..=7) => {
                    if self.all_shown { 0x0004_0302 } else { 0x02 }
                }
                (verb::GET_CONFIG_DEFAULT, 5..=7) => {
                    if !self.all_shown && node != 5 {
                        0x5856_0010 // hidden: "nothing connected"
                    } else if self.unwired == Some(node) {
                        0x5856_0030
                    } else {
                        0x1856_0010 | u32::from(node - 4) << 4
                    }
                }
                (hdmi_verb, 5..=7) if hdmi_verb == verbs::GET_PIN_SENSE => match self.sinks.get(&node) {
                    Some((present, eld)) => (if *present { 1 << 31 } else { 0 }) | (if eld.is_some() { 1 << 30 } else { 0 }),
                    None => 0,
                },
                (hdmi_verb, 5..=7) if hdmi_verb == verbs::GET_DIP_SIZE => {
                    assert_eq!(payload, u32::from(verbs::DIP_SIZE_ELD));
                    let length = self.sinks.get(&node).and_then(|(_, e)| e.as_ref()).map_or(0, |e| e.len() as u32);
                    self.dip_size.unwrap_or(length)
                }
                (hdmi_verb, 5..=7) if hdmi_verb == verbs::GET_ELD_DATA => {
                    let eld = self.sinks.get(&node).and_then(|(_, e)| e.clone()).unwrap_or_default();
                    match eld.get(payload as usize) {
                        _ if self.bad_byte == Some(payload as usize) => 0,
                        Some(&b) => 1 << 31 | u32::from(b),
                        None => 1 << 31, // past the ELD: zeros
                    }
                }
                (v, 8) if v == verbs::INTEL_GET_VENDOR => self.vendor_bits,
                (v, 8) if v == verbs::INTEL_SET_VENDOR => {
                    self.vendor_bits = payload;
                    self.all_shown = payload & 1 != 0;
                    0
                }
                // Set verbs (the 4-bit ones: format, amp) and the rest
                // of the 12-bit sets are taken.
                (v, _) if v >> 8 == 0x7 || (command >> 16) & 0xF <= 0x3 => 0,
                other => panic!("the codec was asked {other:#x?}"),
            };
            Ok(answer)
        }
    }

    const C: u32 = 2 << 28;
    fn cmd(node: u8, v: u32, payload: u8) -> u32 {
        verb::command(2, node, v, payload)
    }

    #[test]
    fn intels_hidden_pins_are_shown_once() {
        let mut h = Haswell::new();
        h.sinks.insert(6, (true, Some(MONITOR.to_vec())));
        assert!(intel_hides_pins(0x8086_2807) && intel_hides_pins(0x8086_281F) && !intel_hides_pins(0x8086_2806) && !intel_hides_pins(0x10EC_0269));
        // Before: only pin 5, with nothing on it.
        assert_eq!(find_displays(&mut h, 2, 1).unwrap(), vec![]);
        assert!(intel_enable_all(&mut h, 2).unwrap());
        assert_eq!(h.vendor_bits, 1);
        assert!(!intel_enable_all(&mut h, 2).unwrap()); // already
        let found = find_displays(&mut h, 2, 1).unwrap();
        assert_eq!(found.len(), 1);
        let d = &found[0];
        assert_eq!((d.pin, &d.converters[..], d.hdmi, d.dp, d.channels), (6, &[2, 3, 4][..], true, true, 8));
        assert_eq!(d.eld.as_ref().unwrap().name(), "DELL U2415");
        assert_eq!((d.converter_channels, d.channels_most(8)), (8, 2));
        let p = d.path();
        assert_eq!((p.codec, p.group, p.dac, p.pin, p.between_count, p.between[0]), (2, 1, 2, 6, 1, (6, 0)));
        // A codec that says it all already (or not at all): left alone.
        let mut h = Haswell::new();
        h.vendor_bits = 1;
        assert!(!intel_enable_all(&mut h, 2).unwrap());
        assert!(h.log.iter().all(|&c| (c >> 8) & 0xFFF != verbs::INTEL_SET_VENDOR));
    }

    #[test]
    fn only_pins_with_a_sink_are_displays() {
        let mut h = Haswell::new();
        h.all_shown = true;
        h.sinks.insert(5, (false, None)); // unplugged
        h.sinks.insert(6, (true, None)); // plugged in, its ELD not (yet) valid
        h.sinks.insert(7, (true, Some(tv())));
        let found = find_displays(&mut h, 2, 1).unwrap();
        assert_eq!(found.iter().map(|d| d.pin).collect::<Vec<_>>(), vec![6, 7]);
        assert_eq!(found[0].eld, None);
        assert_eq!(found[0].channels_most(8), 2); // no ELD: stereo
        assert_eq!(found[1].channels_most(8), 8);
        assert_eq!(found[1].channels_most(2), 2); // a stereo converter
        // A pin the board does not wire is passed over, sink or not.
        h.unwired = Some(7);
        assert_eq!(find_displays(&mut h, 2, 1).unwrap().iter().map(|d| d.pin).collect::<Vec<_>>(), vec![6]);
        // An ELD byte not valid (the sink going): the display kept, its
        // ELD not.
        h.unwired = None;
        h.bad_byte = Some(9);
        let found = find_displays(&mut h, 2, 1).unwrap();
        assert_eq!((found[1].pin, found[1].eld.is_none()), (7, true));
        // A DIP size of 0 (some codecs): 128 bytes read.
        h.bad_byte = None;
        h.dip_size = Some(0);
        h.log.clear();
        assert!(read_eld(&mut h, 2, 7).unwrap().is_some());
        assert_eq!(h.log.iter().filter(|&&c| (c >> 8) & 0xFFF == verbs::GET_ELD_DATA).count(), 128);
        h.dip_size = Some(19);
        assert_eq!(read_eld(&mut h, 2, 7).unwrap(), None);
    }

    #[test]
    fn a_monitor_is_opened_as_linux_opens_it() {
        let mut h = Haswell::new();
        h.all_shown = true;
        h.sinks.insert(5, (true, Some(MONITOR.to_vec())));
        let d = find_displays(&mut h, 2, 1).unwrap().remove(0);
        h.log.clear();
        let format = crate::format_bits(48_000, 2, 16).unwrap();
        assert_eq!(open_display(&mut h, &d, 3, 1, format).unwrap(), 2);
        let mut want = vec![cmd(1, verb::SET_POWER, 0), cmd(3, verb::SET_POWER, 0), cmd(5, verb::SET_POWER, 0), cmd(5, verb::SET_CONNECTION, 1), cmd(3, verbs::SET_CONVERTER_CHANNELS, 1)];
        want.extend([0x00, 0x11, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7].map(|p| cmd(5, verbs::SET_CHANNEL_SLOT, p)));
        want.extend([cmd(5, verbs::SET_DIP_INDEX, 0), cmd(5, verbs::SET_DIP_XMIT, 0), cmd(5, verbs::SET_DIP_INDEX, 0)]);
        want.extend([0x84, 0x01, 0x0A, 0x70, 0x01, 0, 0, 0, 0].map(|b| cmd(5, verbs::SET_DIP_DATA, b)));
        want.extend([cmd(5, verbs::SET_DIP_INDEX, 0), cmd(5, verbs::SET_DIP_XMIT, 0xC0)]);
        want.extend([cmd(3, verb::SET_STREAM, 0x10), verb::command16(2, 3, verb::SET_FORMAT, format), cmd(3, verbs::SET_DIGITAL_1, 1), cmd(5, verb::SET_PIN_CONTROL, 0x40)]);
        want.extend([cmd(5, verb::GET_PARAMETER, verb::WIDGET_CAPS as u8), verb::command16(2, 5, verb::SET_AMP, 0xB000)]);
        assert_eq!(h.log, want);
        assert!(want.iter().all(|&c| c & 0xF000_0000 == C));
        // A converter it does not list: refused, nothing sent.
        h.log.clear();
        assert_eq!(open_display(&mut h, &d, 9, 1, format), Err(Failure::NoOutput));
        assert!(h.log.is_empty());
        // Closed: the InfoFrame stopped, the converter told no stream.
        close_display(&mut h, &d, 3).unwrap();
        assert_eq!(h.log, vec![cmd(5, verbs::SET_DIP_INDEX, 0), cmd(5, verbs::SET_DIP_XMIT, 0), cmd(3, verb::SET_STREAM, 0)]);
    }

    /// The payloads of `which` verbs to `node` in a log.
    fn sent(log: &[u32], node: u8, which: u32) -> Vec<u8> {
        log.iter().filter(|&&c| (c >> 20) & 0x7F == u32::from(node) && (c >> 8) & 0xFFF == which).map(|&c| c as u8).collect()
    }

    #[test]
    fn surround_to_a_tv_and_stereo_to_a_monitor() {
        let mut h = Haswell::new();
        h.all_shown = true;
        h.sinks.insert(6, (true, Some(tv())));
        h.sinks.insert(7, (true, Some(eld(2, 1, 0x01, b"DP", &[[0x09, 0x07, 0x01]]))));
        let found = find_displays(&mut h, 2, 1).unwrap();
        // 5.1 to the TV: six channels, CA 0x0B, centre and LFE swapped.
        h.log.clear();
        assert_eq!(open_display(&mut h, &found[0], 2, 1, crate::format_channels(48_000, 6, 16).unwrap()).unwrap(), 6);
        assert_eq!(sent(&h.log, 2, verbs::SET_CONVERTER_CHANNELS), vec![5]);
        assert_eq!(sent(&h.log, 6, verbs::SET_CHANNEL_SLOT), slot_map(0x0B).to_vec());
        assert_eq!(sent(&h.log, 6, verbs::SET_DIP_DATA), infoframe(Connection::Hdmi, 6, 0x0B));
        // 7.1 to a stereo DisplayPort monitor: the converter's eight
        // channels, two of them in slots; DisplayPort's InfoFrame.
        h.log.clear();
        assert_eq!(open_display(&mut h, &found[1], 4, 1, crate::format_channels(48_000, 8, 16).unwrap()).unwrap(), 2);
        assert_eq!(sent(&h.log, 4, verbs::SET_CONVERTER_CHANNELS), vec![7]);
        assert_eq!(sent(&h.log, 7, verbs::SET_CHANNEL_SLOT), slot_map(0x00).to_vec());
        assert_eq!(sent(&h.log, 7, verbs::SET_DIP_DATA), vec![0x84, 0x1B, 0x44, 1, 0, 0, 0, 0]);
        assert_eq!(sent(&h.log, 7, verb::SET_CONNECTION), vec![2]);
    }

    #[test]
    fn channel_counts_of_widgets() {
        assert_eq!(widget_channels(0x0000_6611), 8);
        assert_eq!(widget_channels(0x0040_778D), 8);
        assert_eq!(widget_channels(0x0000_0001), 2);
        assert_eq!(widget_channels(0x0000_0000), 1);
        assert_eq!(widget_channels(0x0000_E001), 16);
    }
}
