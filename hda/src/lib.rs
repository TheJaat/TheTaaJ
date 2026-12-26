//! Intel High Definition Audio: how a PC plays sound (TheTaaJ K47).
//!
//! Since 2004 nearly every PC's sound is "HD Audio": a *controller* on
//! PCI (class 04, subclass 03), and behind it, on a serial link, one or
//! more *codecs* - the chips that turn numbers into a voltage on the
//! headphone socket and back. QEMU has both (`-device intel-hda` and
//! `-device hda-output` or `hda-duplex`).
//!
//! How it works:
//!
//!   - **The controller** has registers in memory (BAR 0): global
//!     control (GCTL: reset), which codecs answered (STATESTS), a way to
//!     send a codec a command and read its answer, and *stream
//!     descriptors*: one per DMA stream, input ones first, then output.
//!   - **A codec** is a tree of numbered *nodes*. Node 0 is the root;
//!     under it are *function groups* (the audio one); under that are
//!     *widgets*: DACs (numbers to sound), ADCs, mixers, selectors and
//!     *pins* (the sockets). Each widget lists what it is connected to.
//!     Sound goes DAC -> (mixer, selector...) -> pin.
//!   - **Commands** ("verbs") are 32 bits: codec, node, verb, payload.
//!     The answer is 32 bits. They go through the CORB/RIRB rings, or one
//!     at a time through the *immediate command* registers, which this
//!     crate uses: three registers and no DMA. (Most controllers have
//!     them; QEMU's does.)
//!   - **A stream** plays from a ring of buffers in memory, listed in a
//!     *buffer descriptor list* (BDL). The controller reads round the
//!     ring for ever, and says where it is (LPIB). Its *tag* (a stream
//!     number, 1 to 15) is also given to the DAC: the link carries
//!     samples by tag, and the DAC takes those with its own.
//!   - **The format** (rate, bits, channels) is one 16-bit word, given to
//!     both the stream and the DAC.
//!
//! This crate is everything that is not a system call - written against
//! `Bus`, so it is tested on the host against a simulated controller
//! and codec (`tests.rs`). The program that drives a real one is
//! `user/src/bin/audio.rs`.

#![cfg_attr(not(test), no_std)]

use core::sync::atomic::{fence, Ordering};

extern crate alloc;

use alloc::vec::Vec;

pub mod cards;
pub mod mix;
pub mod quirks;
pub mod echo;
pub mod hdmi;
pub mod voice;

#[cfg(test)]
mod tests;

/// The PCI class of an HD Audio controller: multimedia (04), HD audio
/// (03). Any vendor's, any interface.
pub const CLASS: u8 = 0x04;
pub const SUBCLASS: u8 = 0x03;

/// The controller's registers: offsets into BAR 0.
pub mod reg {
    /// Global capabilities (16 bits): output streams in 15:12, input
    /// streams in 11:8, bidirectional in 7:3, 64-bit addresses in 0.
    pub const GCAP: usize = 0x00;
    pub const VMIN: usize = 0x02;
    pub const VMAJ: usize = 0x03;
    /// Global control: CRST (bit 0) - 0 holds the link in reset.
    pub const GCTL: usize = 0x08;
    pub const GCTL_RUN: u32 = 1 << 0;
    /// Which codecs answered after the reset: bit n for codec n.
    pub const STATESTS: usize = 0x0E;
    /// The immediate command interface: the command out, the answer in,
    /// and its status - busy (ICB, bit 0) and an answer waiting (IRV,
    /// bit 1, cleared by writing 1).
    pub const ICOI: usize = 0x60;
    pub const ICII: usize = 0x64;
    pub const ICIS: usize = 0x68;
    pub const ICIS_BUSY: u16 = 1 << 0;
    pub const ICIS_VALID: u16 = 1 << 1;
    /// Stream descriptor n's registers begin here, 0x20 apart: the
    /// input streams' first, then the output streams'.
    pub const STREAMS: usize = 0x80;
    pub const STREAM_SIZE: usize = 0x20;
    /// Interrupt control: GIE (bit 31) lets the controller interrupt at
    /// all, SIE bit n for stream descriptor n (K239).
    pub const INTCTL: usize = 0x20;
    pub const INTCTL_GIE: u32 = 1 << 31;

    /// A stream descriptor's registers, from its start.
    pub mod sd {
        /// Control (24 bits) and status (the byte after it).
        pub const CTL: usize = 0x00;
        pub const CTL_RESET: u32 = 1 << 0;
        pub const CTL_RUN: u32 = 1 << 1;
        /// Interrupt on completion: a BDL entry marked IOC raises the
        /// stream's interrupt when it has been read (K239).
        pub const CTL_IOCE: u32 = 1 << 2;
        /// The stream's tag, 1 to 15, in bits 23:20.
        pub const CTL_TAG_SHIFT: u32 = 20;
        pub const STS: usize = 0x03;
        /// Where in the ring the controller is, in bytes.
        pub const LPIB: usize = 0x04;
        /// The ring's length in bytes, and its last BDL entry.
        pub const CBL: usize = 0x08;
        pub const LVI: usize = 0x0C;
        /// FIFO size (audio-r4-1): the most bytes the controller may
        /// have fetched from the ring ahead of LPIB. Valid once FMT is
        /// set (the standard's 3.3.40).
        pub const FIFOS: usize = 0x10;
        pub const FMT: usize = 0x12;
        pub const BDPL: usize = 0x18;
        pub const BDPU: usize = 0x1C;
    }

    pub const fn streams(gcap: u16) -> (usize, usize) {
        (((gcap >> 8) & 0xF) as usize, ((gcap >> 12) & 0xF) as usize)
    }
}

/// Verbs: what a command asks a node to do.
pub mod verb {
    /// Read a parameter (payload: which).
    pub const GET_PARAMETER: u32 = 0xF00;
    pub const GET_CONNECTIONS: u32 = 0xF02;
    pub const GET_CONFIG_DEFAULT: u32 = 0xF1C;
    pub const SET_CONNECTION: u32 = 0x701;
    pub const SET_POWER: u32 = 0x705;
    /// The stream tag (7:4) and first channel (3:0) a DAC takes.
    pub const SET_STREAM: u32 = 0x706;
    pub const SET_PIN_CONTROL: u32 = 0x707;
    pub const PIN_OUT: u32 = 0x40;
    /// A pin's input on (the pin control's bit 5): a microphone or a
    /// line in.
    pub const PIN_IN: u32 = 0x20;
    pub const SET_EAPD: u32 = 0x70C;
    /// EAPD's bit in SET_EAPD's payload (bit 1: the external amplifier
    /// powered; bit 0 is BTL, bit 2 L-R swap).
    pub const EAPD: u8 = 0x02;
    /// The function group's subsystem id (K241, k241-codecs-1): the
    /// PC maker's, as its BIOS wrote it - 32 bits, like PCI's.
    pub const GET_SUBSYSTEM_ID: u32 = 0xF20;
    /// The function group's GPIO lines (K241): which are used, which
    /// are outputs, and what they say - an external amplifier's enable
    /// on some machines.
    pub const SET_GPIO_DATA: u32 = 0x715;
    pub const SET_GPIO_MASK: u32 = 0x716;
    pub const SET_GPIO_DIRECTION: u32 = 0x717;
    /// A pin's capabilities (PIN_CAPS): bit 16, it has an EAPD.
    pub const PIN_CAP_EAPD: u32 = 1 << 16;
    /// The 4-bit verbs, with a 16-bit payload.
    pub const SET_FORMAT: u32 = 0x2;
    pub const SET_AMP: u32 = 0x3;

    /// Parameters.
    /// The root node's: the codec's vendor (31:16) and device (15:0).
    pub const VENDOR_ID: u32 = 0x00;
    pub const NODE_COUNT: u32 = 0x04;
    /// A converter's (or its group's) sample sizes and rates: bits
    /// 16-20 are 8, 16, 20, 24 and 32 bits (K242).
    pub const SUPPORTED_PCM: u32 = 0x0A;
    pub const GROUP_TYPE: u32 = 0x05;
    pub const WIDGET_CAPS: u32 = 0x09;
    pub const PIN_CAPS: u32 = 0x0C;
    pub const CONNECTION_COUNT: u32 = 0x0E;
    pub const OUT_AMP_CAPS: u32 = 0x12;

    /// A command: codec, node, a 12-bit verb and an 8-bit payload.
    pub const fn command(codec: u8, node: u8, verb: u32, payload: u8) -> u32 {
        (codec as u32) << 28 | (node as u32) << 20 | verb << 8 | payload as u32
    }

    /// A command with a 4-bit verb and a 16-bit payload.
    pub const fn command16(codec: u8, node: u8, verb: u32, payload: u16) -> u32 {
        (codec as u32) << 28 | (node as u32) << 20 | verb << 16 | payload as u32
    }
}

/// A widget's type: WIDGET_CAPS bits 23:20.
pub mod widget {
    pub const OUTPUT: u32 = 0x0;
    /// An ADC: sound to numbers.
    pub const INPUT: u32 = 0x1;
    pub const MIXER: u32 = 0x2;
    pub const SELECTOR: u32 = 0x3;
    pub const PIN: u32 = 0x4;

    pub const fn kind(caps: u32) -> u32 {
        (caps >> 20) & 0xF
    }
    pub const fn has_out_amp(caps: u32) -> bool {
        caps & (1 << 2) != 0
    }
    pub const fn has_in_amp(caps: u32) -> bool {
        caps & (1 << 1) != 0
    }
}

/// The controller's registers, and time: what the crate needs from
/// whoever runs it. Every access is the size the register is.
pub trait Bus {
    fn read8(&mut self, register: usize) -> u8;
    fn read16(&mut self, register: usize) -> u16;
    fn read32(&mut self, register: usize) -> u32;
    fn write8(&mut self, register: usize, value: u8);
    fn write16(&mut self, register: usize, value: u16);
    fn write32(&mut self, register: usize, value: u32);
    /// Time, in ticks (10 ms), and a short wait.
    fn ticks(&mut self) -> u64;
    fn pause(&mut self);
}

/// The largest sample size a SUPPORTED_PCM word names that TheTaaJ
/// uses: 32 (bit 20), 24 (bit 19), else 16. (A converter of 20 bits
/// at most, bit 18, is used at 16.)
pub const fn largest_bits(pcm: u32) -> u8 {
    if pcm & 1 << 20 != 0 {
        32
    } else if pcm & 1 << 19 != 0 {
        24
    } else {
        16
    }
}

/// How long the controller may take to come out of reset, and a codec
/// to answer a command, in ticks.
pub const RESET_WAIT: u64 = 50;
pub const COMMAND_WAIT: u64 = 10;

/// The format word for `rate` Hz, 16 bits, `channels` (1 or 2): the
/// rates a 48 kHz or 44.1 kHz base gives whole. None for any other.
pub fn format(rate: u32, channels: u8) -> Option<u16> {
    format_bits(rate, channels, 16)
}

/// As `format`, with samples of `bits`: 16, or 24 or 32 - each in a
/// 32-bit container, the sample at its top (K242). The mixer's 32-bit
/// stream (24 bits used) is the same bytes for a DAC of 24 or of 32.
pub fn format_bits(rate: u32, channels: u8, bits: u8) -> Option<u16> {
    let size: u16 = match bits {
        16 => 1,
        24 => 3,
        32 => 4,
        _ => return None,
    };
    // Base (bit 14: 44.1 kHz), multiple (13:11), divisor (10:8).
    let rate_bits: u16 = match rate {
        48_000 => 0,
        44_100 => 1 << 14,
        96_000 => 1 << 11,
        24_000 => 1 << 8,
        22_050 => 1 << 14 | 1 << 8,
        16_000 => 2 << 8,
        8_000 => 5 << 8,
        _ => return None,
    };
    if !(1..=2).contains(&channels) {
        return None;
    }
    // Bits per sample (6:4): 001 is 16, 011 24, 100 32. Channels - 1
    // (3:0).
    Some(rate_bits | size << 4 | u16::from(channels - 1))
}

/// As `format_bits`, for an output of up to eight channels
/// (audio-k239-k242-1: a surround card's stream, its channels spread
/// over several DACs - `Player::start`). The stream's format word says
/// them all; each DAC is given the same word, and plays the two its
/// channel number (SET_STREAM's low bits) says.
pub fn format_channels(rate: u32, channels: u8, bits: u8) -> Option<u16> {
    if !(1..=mix::CHANNELS_MAX).contains(&channels) {
        return None;
    }
    let two = format_bits(rate, 2, bits)?;
    Some(two & !0xF | u16::from(channels - 1))
}

/// The layout an output of `pins` line-out pins plays (audio-k239-k242-1):
/// one pin is stereo, two quad, three 5.1, four 7.1 - and the stream's
/// channel order for it: each pin (in its sequence's order - front,
/// back, centre and LFE, side: the order the HD Audio pin configuration
/// guidelines give, and ALSA's) takes two channels of the stream, in
/// turn. `order[j]` is the channel of the layout's WAVE order that goes
/// in the stream's slot j.
pub fn pins_layout(pins: usize) -> (mix::Layout, [usize; 8]) {
    match pins {
        0 | 1 => (mix::Layout::STEREO, [0, 1, 2, 3, 4, 5, 6, 7]),
        2 => (mix::Layout::QUAD, [0, 1, 2, 3, 4, 5, 6, 7]),
        // WAVE's 5.1 is FL FR FC LFE BL BR; the pins' FL FR BL BR FC LFE.
        3 => (mix::Layout::SURROUND_51, [0, 1, 4, 5, 2, 3, 6, 7]),
        // 7.1: FL FR FC LFE BL BR SL SR; the pins' FL FR BL BR FC LFE SL SR.
        _ => (mix::Layout::SURROUND_71, [0, 1, 4, 5, 2, 3, 6, 7]),
    }
}

/// Frames of `channels` samples of `width` bytes, in WAVE's order, put
/// in the stream's order `order` (`pins_layout`), in place. A piece
/// that is not whole frames has its last part left as it is (the mixer
/// sends whole frames).
pub fn to_stream_order(bytes: &mut [u8], channels: usize, width: usize, order: &[usize; 8]) {
    let size = channels * width;
    if channels <= 2 || size == 0 || order[..channels].iter().enumerate().all(|(j, &c)| j == c) {
        return;
    }
    let mut frame = [0u8; 4 * mix::CHANNELS_MAX as usize];
    for chunk in bytes.chunks_exact_mut(size) {
        frame[..size].copy_from_slice(chunk);
        for (slot, &from) in order[..channels].iter().enumerate() {
            chunk[slot * width..(slot + 1) * width].copy_from_slice(&frame[from * width..(from + 1) * width]);
        }
    }
}

/// Why something failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The controller did not come out of reset.
    Reset,
    /// No codec answered after the reset.
    NoCodec,
    /// A codec did not answer a command in time.
    NoAnswer,
    /// No output pin with a DAC behind it.
    NoOutput,
    /// The controller has no output stream.
    NoStream,
    /// No ADC with an input pin before it (K48's microphone), or no
    /// input stream, or no memory for one.
    NoInput,
}

/// The way out to the sockets: the codec, its audio function group, a
/// DAC, the pin, and what is between them (mixers, selectors), pin
/// first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path {
    pub codec: u8,
    pub group: u8,
    pub dac: u8,
    pub pin: u8,
    /// (node, which of its connections leads on), pin first, the DAC
    /// not among them.
    pub between: [(u8, u8); 4],
    pub between_count: usize,
}

/// The way in from a socket: the codec, its audio function group, an
/// ADC, the input pin, and what is between them, the ADC first (each
/// with the connection that leads on towards the pin).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputPath {
    pub codec: u8,
    pub group: u8,
    pub adc: u8,
    pub pin: u8,
    pub between: [(u8, u8); 4],
    pub between_count: usize,
}

impl<B: Bus> hdmi::Codec for Controller<B> {
    fn verb(&mut self, command: u32) -> Result<u32, Failure> {
        self.command(command)
    }
}

/// The controller, reset and with its codecs found.
pub struct Controller<B: Bus> {
    bus: B,
    pub codecs: u16,
    pub version: (u8, u8),
    inputs: usize,
    outputs: usize,
    /// The output stream interrupts as each BDL entry is read (K239):
    /// set by `interrupts`.
    interrupting: bool,
    /// The codecs known and their fixes (K241): `quirks::QUIRKS`; a
    /// test gives its own.
    pub quirks: &'static [quirks::Quirk],
    /// Each codec's vendor id and subsystem id, once read (k241-codecs-1).
    ids: [Option<(u32, u32)>; 15],
}

impl<B: Bus> Controller<B> {
    /// Resets the controller and its link: CRST 0, then 1, then a wait
    /// for the codecs to say they are there (STATESTS).
    pub fn start(bus: B) -> Result<Controller<B>, Failure> {
        let mut c = Controller { bus, codecs: 0, version: (0, 0), inputs: 0, outputs: 0, interrupting: false, quirks: quirks::QUIRKS, ids: [None; 15] };
        let gctl = c.bus.read32(reg::GCTL);
        c.bus.write32(reg::GCTL, gctl & !reg::GCTL_RUN);
        if !c.wait(RESET_WAIT, |bus| bus.read32(reg::GCTL) & reg::GCTL_RUN == 0) {
            return Err(Failure::Reset);
        }
        c.bus.write32(reg::GCTL, gctl | reg::GCTL_RUN);
        if !c.wait(RESET_WAIT, |bus| bus.read32(reg::GCTL) & reg::GCTL_RUN != 0) {
            return Err(Failure::Reset);
        }
        // Codecs announce themselves within 521 us of the reset's end;
        // a tick or two is plenty.
        let mut waited = 0;
        while c.bus.read16(reg::STATESTS) & 0x7FFF == 0 && waited < 10 {
            c.bus.pause();
            waited += 1;
        }
        c.codecs = c.bus.read16(reg::STATESTS) & 0x7FFF;
        if c.codecs == 0 {
            return Err(Failure::NoCodec);
        }
        c.version = (c.bus.read8(reg::VMAJ), c.bus.read8(reg::VMIN));
        (c.inputs, c.outputs) = reg::streams(c.bus.read16(reg::GCAP));
        Ok(c)
    }

    fn wait(&mut self, limit: u64, mut done: impl FnMut(&mut B) -> bool) -> bool {
        let deadline = self.bus.ticks() + limit;
        loop {
            if done(&mut self.bus) {
                return true;
            }
            if self.bus.ticks() >= deadline {
                return false;
            }
            self.bus.pause();
        }
    }

    /// Sends one command through the immediate interface and returns
    /// the codec's answer.
    pub fn command(&mut self, command: u32) -> Result<u32, Failure> {
        if !self.wait(COMMAND_WAIT, |bus| bus.read16(reg::ICIS) & reg::ICIS_BUSY == 0) {
            return Err(Failure::NoAnswer);
        }
        // An old answer cleared, then the command, then "send it".
        self.bus.write16(reg::ICIS, reg::ICIS_VALID);
        self.bus.write32(reg::ICOI, command);
        self.bus.write16(reg::ICIS, reg::ICIS_BUSY);
        if !self.wait(COMMAND_WAIT, |bus| bus.read16(reg::ICIS) & (reg::ICIS_BUSY | reg::ICIS_VALID) == reg::ICIS_VALID) {
            return Err(Failure::NoAnswer);
        }
        let answer = self.bus.read32(reg::ICII);
        self.bus.write16(reg::ICIS, reg::ICIS_VALID);
        Ok(answer)
    }

    fn parameter(&mut self, codec: u8, node: u8, which: u32) -> Result<u32, Failure> {
        self.command(verb::command(codec, node, verb::GET_PARAMETER, which as u8))
    }

    /// A codec's vendor and device id (K241).
    pub fn vendor(&mut self, codec: u8) -> Result<u32, Failure> {
        self.parameter(codec, 0, verb::VENDOR_ID)
    }

    /// A codec's vendor id and its audio function group's subsystem id
    /// (k241-codecs-1; 0 if it has none or says none), read once.
    pub fn ids(&mut self, codec: u8) -> Option<(u32, u32)> {
        let slot = usize::from(codec);
        if let Some(known) = self.ids.get(slot).copied().flatten() {
            return Some(known);
        }
        let vendor = self.vendor(codec).ok()?;
        let mut subsystem = 0;
        if let Ok((first, count)) = self.children(codec, 0) {
            for group in first..first.saturating_add(count) {
                if self.parameter(codec, group, verb::GROUP_TYPE).is_ok_and(|t| t & 0xFF == 1) {
                    subsystem = self.command(verb::command(codec, group, verb::GET_SUBSYSTEM_ID, 0)).unwrap_or(0);
                    break;
                }
            }
        }
        if let Some(cache) = self.ids.get_mut(slot) {
            *cache = Some((vendor, subsystem));
        }
        Some((vendor, subsystem))
    }

    /// The codec's entry in the quirk table, if it has one: the one for
    /// its machine (subsystem id) first, else the codec's own.
    pub fn quirk(&mut self, codec: u8) -> Option<&'static quirks::Quirk> {
        let (id, subsystem) = self.ids(codec)?;
        quirks::find(self.quirks, id, subsystem)
    }

    /// A pin's default configuration: the quirk table's, if it has one
    /// for this codec and pin (K241), else the codec's own.
    fn config_default(&mut self, codec: u8, pin: u8) -> Result<u32, Failure> {
        if let Some(config) = self.quirk(codec).and_then(|q| q.pin(pin)) {
            return Ok(config);
        }
        self.command(verb::command(codec, pin, verb::GET_CONFIG_DEFAULT, 0))
    }

    /// The largest sample a path's DAC takes, in bits: 32, 24 or 16
    /// (K242) - its own SUPPORTED_PCM, or its group's when it has none;
    /// 16 for a codec the quirk table says to keep at 16.
    pub fn dac_bits(&mut self, path: &Path) -> u8 {
        self.converter_bits(path.codec, path.group, path.dac)
    }

    /// The same for the way in's ADC (sound-7: recording at 24 bits).
    /// The quirk that keeps a codec's DAC at 16 keeps its ADC there
    /// too: the codecs it is for (noise at 24 bits) have one clock and
    /// one sample size for both.
    pub fn adc_bits(&mut self, path: &InputPath) -> u8 {
        self.converter_bits(path.codec, path.group, path.adc)
    }

    fn converter_bits(&mut self, codec: u8, group: u8, node: u8) -> u8 {
        if self.quirk(codec).is_some_and(|q| q.only_16_bits) {
            return 16;
        }
        let mut pcm = self.parameter(codec, node, verb::SUPPORTED_PCM).unwrap_or(0);
        if pcm == 0 {
            pcm = self.parameter(codec, group, verb::SUPPORTED_PCM).unwrap_or(0);
        }
        largest_bits(pcm)
    }

    /// A node's children: (first, how many).
    fn children(&mut self, codec: u8, node: u8) -> Result<(u8, u8), Failure> {
        let count = self.parameter(codec, node, verb::NODE_COUNT)?;
        Ok(((count >> 16) as u8, count as u8))
    }

    /// What a widget is connected to (short-form lists only: up to 4 a
    /// command, 8 bits each), at most 16.
    fn connections(&mut self, codec: u8, node: u8) -> Result<([u8; 16], usize), Failure> {
        let mut list = [0u8; 16];
        let length = self.parameter(codec, node, verb::CONNECTION_COUNT)?;
        if length & 0x80 != 0 {
            return Ok((list, 0)); // long form (16-bit entries): not followed
        }
        let count = ((length & 0x7F) as usize).min(16);
        let mut n = 0;
        while n < count {
            let four = self.command(verb::command(codec, node, verb::GET_CONNECTIONS, n as u8))?;
            for k in 0..4 {
                if n + k < count {
                    list[n + k] = (four >> (8 * k)) as u8;
                }
            }
            n += 4;
        }
        Ok((list, count))
    }

    /// Finds a way out: on the first codec with an audio function group,
    /// an output-capable pin that is connected to something (its
    /// default configuration says so), and a DAC behind it - directly,
    /// or through up to three mixers or selectors.
    pub fn find_output(&mut self) -> Result<Path, Failure> {
        for codec in 0..15u8 {
            if self.codecs & (1 << codec) == 0 {
                continue;
            }
            let (first, count) = self.children(codec, 0)?;
            for group in first..first.saturating_add(count) {
                if self.parameter(codec, group, verb::GROUP_TYPE)? & 0xFF != 1 {
                    continue; // not the audio function group
                }
                if let Some(path) = self.find_in_group(codec, group)? {
                    return Ok(path);
                }
            }
        }
        Err(Failure::NoOutput)
    }

    fn find_in_group(&mut self, codec: u8, group: u8) -> Result<Option<Path>, Failure> {
        let (first, count) = self.children(codec, group)?;
        for pin in first..first.saturating_add(count) {
            let caps = self.parameter(codec, pin, verb::WIDGET_CAPS)?;
            // A digital pin (HDMI, DisplayPort, S/PDIF) is not a way
            // out of this kind: its sink must be told the sound
            // (`hdmi`; audio-rest-1).
            if widget::kind(caps) != widget::PIN || caps & hdmi::WIDGET_DIGITAL != 0 || self.parameter(codec, pin, verb::PIN_CAPS)? & (1 << 4) == 0 {
                continue;
            }
            // Port connectivity (31:30): 01 is "nothing is connected".
            let config = self.config_default(codec, pin)?;
            if config >> 30 == 1 {
                continue;
            }
            let mut path = Path { codec, group, dac: 0, pin, between: [(0, 0); 4], between_count: 0 };
            if self.find_dac(codec, pin, 0, &mut path)? {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }

    /// Depth-first from `node` towards a DAC, noting each step in `path`.
    fn find_dac(&mut self, codec: u8, node: u8, depth: usize, path: &mut Path) -> Result<bool, Failure> {
        self.find_dac_but(codec, node, depth, path, &[])
    }

    /// `find_dac`, to a DAC not in `used` (audio-k239-k242-1: each pin of
    /// a surround output has its own).
    fn find_dac_but(&mut self, codec: u8, node: u8, depth: usize, path: &mut Path, used: &[u8]) -> Result<bool, Failure> {
        if depth == 4 {
            return Ok(false);
        }
        let (list, count) = self.connections(codec, node)?;
        for (index, &next) in list[..count].iter().enumerate() {
            let kind = widget::kind(self.parameter(codec, next, verb::WIDGET_CAPS)?);
            path.between[depth] = (node, index as u8);
            path.between_count = depth + 1;
            if kind == widget::OUTPUT {
                if used.contains(&next) {
                    continue;
                }
                path.dac = next;
                return Ok(true);
            }
            if (kind == widget::MIXER || kind == widget::SELECTOR) && self.find_dac_but(codec, next, depth + 1, path, used)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// A display to play to (K240, audio-rest-1), for a machine whose
    /// codecs have no analog way out: on each codec's audio function
    /// group, Intel's hidden pins shown first (`hdmi::intel_enable_all`),
    /// then the display pins with something on them
    /// (`hdmi::find_displays`); the first whose sink's ELD says it takes
    /// linear PCM, else the first with no ELD read (sound sent to it as
    /// stereo). A sink whose ELD says it takes no PCM is passed over.
    pub fn find_display(&mut self) -> Result<Option<hdmi::Display>, Failure> {
        let mut fallback = None;
        for codec in 0..15u8 {
            if self.codecs & (1 << codec) == 0 {
                continue;
            }
            let vendor = self.vendor(codec)?;
            let (first, count) = self.children(codec, 0)?;
            for group in first..first.saturating_add(count) {
                if self.parameter(codec, group, verb::GROUP_TYPE)? & 0xFF != 1 {
                    continue;
                }
                if hdmi::intel_hides_pins(vendor) {
                    hdmi::intel_enable_all(self, codec)?;
                }
                for display in hdmi::find_displays(self, codec, group)? {
                    match &display.eld {
                        Some(eld) if eld.lpcm().is_some() => return Ok(Some(display)),
                        Some(_) => {}
                        None => fallback = fallback.or(Some(display)),
                    }
                }
            }
        }
        Ok(fallback)
    }

    /// The surround output's pins (audio-k239-k242-1, K242): `front`'s
    /// fellows - the connected output pins of its group whose default
    /// configuration says the same association (bits 7:4) and the same
    /// default device (23:20: line out, speaker...) - in their sequence's
    /// order (3:0), each with a DAC of its own. Returned with the front
    /// one first: the one of lowest sequence, which may not be `front`
    /// (find_output's first). At most four (7.1). A pin whose
    /// association is 0 or 15 (none, or "a pin alone": the standard's)
    /// is stereo alone: `[front]`. A fellow with no DAC left for it is
    /// left out, and so is every pin after it in sequence - a 5.1 with
    /// its rear pair missing is not one.
    pub fn find_surround(&mut self, front: &Path) -> Result<Vec<Path>, Failure> {
        let (codec, group) = (front.codec, front.group);
        let config = self.config_default(codec, front.pin)?;
        let (association, device) = ((config >> 4) & 0xF, (config >> 20) & 0xF);
        if association == 0 || association == 0xF {
            return Ok(alloc::vec![front.clone()]);
        }
        let (first, count) = self.children(codec, group)?;
        let mut pins: Vec<(u32, u8)> = Vec::new();
        for pin in first..first.saturating_add(count) {
            let caps = self.parameter(codec, pin, verb::WIDGET_CAPS)?;
            if widget::kind(caps) != widget::PIN || caps & hdmi::WIDGET_DIGITAL != 0 || self.parameter(codec, pin, verb::PIN_CAPS)? & (1 << 4) == 0 {
                continue;
            }
            let c = self.config_default(codec, pin)?;
            if c >> 30 == 1 || (c >> 4) & 0xF != association || (c >> 20) & 0xF != device {
                continue;
            }
            pins.push((c & 0xF, pin));
        }
        pins.sort_unstable();
        pins.dedup_by_key(|p| p.0);
        let mut paths: Vec<Path> = Vec::new();
        // DACs taken in the pins' sequence order: the first pins get one
        // first (find_output's pin keeps its own if it is still free).
        let mut used: Vec<u8> = Vec::new();
        for &(_, pin) in pins.iter().take(4) {
            let path = if pin == front.pin && !used.contains(&front.dac) {
                used.push(front.dac);
                front.clone()
            } else {
                let mut path = Path { codec, group, dac: 0, pin, between: [(0, 0); 4], between_count: 0 };
                if !self.find_dac_but(codec, pin, 0, &mut path, &used)? {
                    break;
                }
                used.push(path.dac);
                path
            };
            paths.push(path);
        }
        if paths.is_empty() {
            paths.push(front.clone());
        }
        Ok(paths)
    }

    /// Finds a way in (K48): on any codec's audio function group, an ADC
    /// with an input pin before it that is connected to something -
    /// directly, or through up to three mixers or selectors. A codec
    /// with no output (QEMU's `hda-micro` has both) may be another than
    /// the one `find_output` chose.
    pub fn find_input(&mut self) -> Result<InputPath, Failure> {
        for codec in 0..15u8 {
            if self.codecs & (1 << codec) == 0 {
                continue;
            }
            let (first, count) = self.children(codec, 0)?;
            for group in first..first.saturating_add(count) {
                if self.parameter(codec, group, verb::GROUP_TYPE)? & 0xFF != 1 {
                    continue;
                }
                let (first, count) = self.children(codec, group)?;
                for adc in first..first.saturating_add(count) {
                    if widget::kind(self.parameter(codec, adc, verb::WIDGET_CAPS)?) != widget::INPUT {
                        continue;
                    }
                    let mut path = InputPath { codec, group, adc, pin: 0, between: [(0, 0); 4], between_count: 0 };
                    if self.find_pin(codec, adc, 0, &mut path)? {
                        return Ok(path);
                    }
                }
            }
        }
        Err(Failure::NoInput)
    }

    /// Depth-first from `node` (an ADC, then mixers and selectors)
    /// towards a connected input pin, noting each step in `path`.
    fn find_pin(&mut self, codec: u8, node: u8, depth: usize, path: &mut InputPath) -> Result<bool, Failure> {
        if depth == 4 {
            return Ok(false);
        }
        let (list, count) = self.connections(codec, node)?;
        for (index, &next) in list[..count].iter().enumerate() {
            let kind = widget::kind(self.parameter(codec, next, verb::WIDGET_CAPS)?);
            path.between[depth] = (node, index as u8);
            path.between_count = depth + 1;
            if kind == widget::PIN {
                // Input-capable (pin caps bit 5), and something is
                // connected (port connectivity 01 is "nothing").
                let input = self.parameter(codec, next, verb::PIN_CAPS)? & (1 << 5) != 0;
                let config = self.config_default(codec, next)?;
                if input && config >> 30 != 1 {
                    path.pin = next;
                    return Ok(true);
                }
                continue;
            }
            if (kind == widget::MIXER || kind == widget::SELECTOR) && self.find_pin(codec, next, depth + 1, path)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Sets the way in up to record stream `tag` in `format`: powered,
    /// the ADC told the tag and the format, each node choosing the
    /// connection towards the pin, the amplifiers unmuted at 0 dB, the
    /// pin's input on.
    pub fn open_input(&mut self, path: &InputPath, tag: u8, format: u16) -> Result<(), Failure> {
        let c = path.codec;
        self.command(verb::command(c, path.group, verb::SET_POWER, 0))?;
        for &(node, index) in &path.between[..path.between_count] {
            self.command(verb::command(c, node, verb::SET_POWER, 0))?;
            self.command(verb::command(c, node, verb::SET_CONNECTION, index))?;
            self.unmute(c, node, index)?;
        }
        self.command(verb::command(c, path.adc, verb::SET_STREAM, tag << 4))?;
        self.command(verb::command16(c, path.adc, verb::SET_FORMAT, format))?;
        self.command(verb::command(c, path.pin, verb::SET_POWER, 0))?;
        self.unmute(c, path.pin, 0)?;
        self.command(verb::command(c, path.pin, verb::SET_PIN_CONTROL, verb::PIN_IN as u8))?;
        Ok(())
    }

    /// Sets the path up to play stream `tag` in `format`: everything
    /// powered (D0), the DAC told the tag and the format, each node on
    /// the way choosing the connection that leads to the DAC, every
    /// amplifier unmuted at 0 dB, the pin's output and its external
    /// amplifier (EAPD) on.
    pub fn open(&mut self, path: &Path, tag: u8, format: u16) -> Result<(), Failure> {
        self.open_at(path, tag, 0, format)
    }

    /// `open`, the DAC taking the stream's channels `channel` and the
    /// next (audio-k239-k242-1: a surround output's second, third and
    /// fourth pins take 2, 4 and 6).
    pub fn open_at(&mut self, path: &Path, tag: u8, channel: u8, format: u16) -> Result<(), Failure> {
        let c = path.codec;
        self.command(verb::command(c, path.group, verb::SET_POWER, 0))?;
        self.command(verb::command(c, path.dac, verb::SET_POWER, 0))?;
        self.command(verb::command(c, path.dac, verb::SET_STREAM, tag << 4 | (channel & 0xF)))?;
        self.command(verb::command16(c, path.dac, verb::SET_FORMAT, format))?;
        self.unmute(c, path.dac, 0)?;
        for &(node, index) in &path.between[..path.between_count] {
            self.command(verb::command(c, node, verb::SET_POWER, 0))?;
            // A selector (and a pin with several) plays what is chosen;
            // a mixer adds them all, and its input amps say which.
            self.command(verb::command(c, node, verb::SET_CONNECTION, index))?;
            self.unmute(c, node, index)?;
        }
        self.command(verb::command(c, path.pin, verb::SET_PIN_CONTROL, verb::PIN_OUT as u8))?;
        self.command(verb::command(c, path.pin, verb::SET_EAPD, verb::EAPD))?;
        self.amplifiers(path)
    }

    /// A DAC told no stream (tag 0): it plays nothing (a surround pin's,
    /// while the stream is stereo).
    pub fn close_dac(&mut self, path: &Path) -> Result<(), Failure> {
        self.command(verb::command(path.codec, path.dac, verb::SET_STREAM, 0))?;
        Ok(())
    }

    /// The codec's entry's amplifiers on (K241, k241-codecs-1): EAPD on
    /// the pins it names - or on every pin of the group, for an entry
    /// that says so - each only if it is a pin with an EAPD (an EAPD
    /// verb to anything else is not sent); then its GPIO lines, if it
    /// has some, set on the function group: mask, direction, data.
    fn amplifiers(&mut self, path: &Path) -> Result<(), Failure> {
        let Some(q) = self.quirk(path.codec) else { return Ok(()) };
        let c = path.codec;
        let (first, count) = if q.eapd_all { self.children(c, path.group)? } else { (0, 0) };
        for node in q.eapd.iter().copied().chain(first..first.saturating_add(count)) {
            if node == path.pin {
                continue;
            }
            let caps = self.parameter(c, node, verb::WIDGET_CAPS)?;
            if widget::kind(caps) == widget::PIN && self.parameter(c, node, verb::PIN_CAPS)? & verb::PIN_CAP_EAPD != 0 {
                self.command(verb::command(c, node, verb::SET_EAPD, verb::EAPD))?;
            }
        }
        if let Some(g) = q.gpio {
            self.command(verb::command(c, path.group, verb::SET_GPIO_MASK, g.mask))?;
            self.command(verb::command(c, path.group, verb::SET_GPIO_DIRECTION, g.direction))?;
            self.command(verb::command(c, path.group, verb::SET_GPIO_DATA, g.data))?;
        }
        Ok(())
    }

    /// A node's amplifiers on, at 0 dB: its output amp, and the input
    /// amp of connection `index`.
    fn unmute(&mut self, codec: u8, node: u8, index: u8) -> Result<(), Failure> {
        let caps = self.parameter(codec, node, verb::WIDGET_CAPS)?;
        if widget::has_out_amp(caps) {
            // 0 dB is the "offset" step (6:0); output (15), left and
            // right (13, 12); bit 7 clear: not muted.
            let gain = (self.parameter(codec, node, verb::OUT_AMP_CAPS)? & 0x7F) as u16;
            self.command(verb::command16(codec, node, verb::SET_AMP, 1 << 15 | 3 << 12 | gain))?;
        }
        if widget::has_in_amp(caps) {
            self.command(verb::command16(codec, node, verb::SET_AMP, 1 << 14 | 3 << 12 | u16::from(index) << 8))?;
        }
        Ok(())
    }

    /// The first output stream's registers.
    fn stream(&self) -> Result<usize, Failure> {
        if self.outputs == 0 {
            return Err(Failure::NoStream);
        }
        Ok(reg::STREAMS + reg::STREAM_SIZE * self.inputs)
    }

    /// The first input stream's registers: the first of all (K48).
    fn input_stream(&self) -> Result<usize, Failure> {
        if self.inputs == 0 {
            return Err(Failure::NoInput);
        }
        Ok(reg::STREAMS)
    }

    /// Sets the first output stream up: reset, then `tag`, the BDL at
    /// `bdl` with `entries` buffers making `length` bytes, the format.
    /// Not yet running.
    pub fn stream_setup(&mut self, tag: u8, bdl: u64, entries: u16, length: u32, format: u16) -> Result<(), Failure> {
        let sd = self.stream()?;
        self.setup_at(sd, tag, bdl, entries, length, format)?;
        if self.interrupting {
            // Its interrupt on: the stream's IOCE, its bit in INTCTL and
            // the controller's (GIE).
            let ctl = self.bus.read32(sd + reg::sd::CTL);
            self.bus.write32(sd + reg::sd::CTL, ctl | reg::sd::CTL_IOCE);
            let n = (sd - reg::STREAMS) / reg::STREAM_SIZE;
            self.bus.write32(reg::INTCTL, reg::INTCTL_GIE | 1 << n);
        }
        Ok(())
    }

    /// The output stream to interrupt as it reads each BDL entry (an
    /// entry is a `SEGMENT`): from its next `stream_setup` (K239).
    pub fn interrupts(&mut self) {
        self.interrupting = true;
    }

    /// The output stream's interrupt answered: its status bits cleared
    /// (BCIS among them), so that the next completion interrupts again.
    pub fn acknowledge(&mut self) -> Result<(), Failure> {
        let sd = self.stream()?;
        self.bus.write8(sd + reg::sd::STS, 0x1C);
        Ok(())
    }

    /// `stream_setup` for the first input stream.
    pub fn input_setup(&mut self, tag: u8, bdl: u64, entries: u16, length: u32, format: u16) -> Result<(), Failure> {
        let sd = self.input_stream()?;
        self.setup_at(sd, tag, bdl, entries, length, format)
    }

    fn setup_at(&mut self, sd: usize, tag: u8, bdl: u64, entries: u16, length: u32, format: u16) -> Result<(), Failure> {
        self.bus.write32(sd + reg::sd::CTL, reg::sd::CTL_RESET);
        if !self.wait(RESET_WAIT, |bus| bus.read32(sd + reg::sd::CTL) & reg::sd::CTL_RESET != 0) {
            return Err(Failure::Reset);
        }
        self.bus.write32(sd + reg::sd::CTL, 0);
        if !self.wait(RESET_WAIT, |bus| bus.read32(sd + reg::sd::CTL) & reg::sd::CTL_RESET == 0) {
            return Err(Failure::Reset);
        }
        self.bus.write32(sd + reg::sd::CTL, u32::from(tag) << reg::sd::CTL_TAG_SHIFT);
        self.bus.write8(sd + reg::sd::STS, 0x1C); // old statuses cleared
        self.bus.write32(sd + reg::sd::BDPL, bdl as u32);
        self.bus.write32(sd + reg::sd::BDPU, (bdl >> 32) as u32);
        self.bus.write32(sd + reg::sd::CBL, length);
        self.bus.write16(sd + reg::sd::LVI, entries - 1);
        self.bus.write16(sd + reg::sd::FMT, format);
        Ok(())
    }

    /// The stream running (true) or stopped.
    pub fn stream_run(&mut self, run: bool) -> Result<(), Failure> {
        let sd = self.stream()?;
        self.run_at(sd, run)
    }

    /// The input stream running (true) or stopped.
    pub fn input_run(&mut self, run: bool) -> Result<(), Failure> {
        let sd = self.input_stream()?;
        self.run_at(sd, run)
    }

    fn run_at(&mut self, sd: usize, run: bool) -> Result<(), Failure> {
        let ctl = self.bus.read32(sd + reg::sd::CTL) & 0x00FF_FFFF;
        fence(Ordering::SeqCst); // the buffers are in memory first
        self.bus.write32(sd + reg::sd::CTL, if run { ctl | reg::sd::CTL_RUN } else { ctl & !reg::sd::CTL_RUN });
        Ok(())
    }

    /// Where the controller is in the ring, in bytes.
    pub fn position(&mut self) -> Result<u32, Failure> {
        let sd = self.stream()?;
        Ok(self.bus.read32(sd + reg::sd::LPIB))
    }

    /// How many bytes the output stream may have fetched ahead of where
    /// it says it is (`position`): its FIFOS, read after `stream_setup`
    /// set the format (audio-r4-1).
    pub fn fifo_size(&mut self) -> Result<u16, Failure> {
        let sd = self.stream()?;
        Ok(self.bus.read16(sd + reg::sd::FIFOS))
    }

    /// Where the controller is in the input ring, in bytes.
    pub fn input_position(&mut self) -> Result<u32, Failure> {
        let sd = self.input_stream()?;
        Ok(self.bus.read32(sd + reg::sd::LPIB))
    }

    pub fn bus(&mut self) -> &mut B {
        &mut self.bus
    }
}

/// The ring of buffers a stream plays round, from the player's side:
/// how much has been written into it and how much played, in bytes
/// since the start - so that the writer never overtakes the player by
/// more than the ring, nor falls behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ring {
    pub size: u32,
    /// Bytes written (data or silence) since the start.
    pub written: u64,
    /// Bytes the controller has played since the start.
    pub played: u64,
    /// The last position read, to see the ring wrap.
    last: u32,
}

impl Ring {
    pub fn new(size: u32) -> Ring {
        Ring { size, written: 0, played: 0, last: 0 }
    }

    /// The controller is at `position`: what it played since the last
    /// look. A position lower than the last means it went round.
    pub fn advance(&mut self, position: u32) {
        let position = position % self.size;
        let moved = if position >= self.last { position - self.last } else { self.size - self.last + position };
        self.played += u64::from(moved);
        self.last = position;
    }

    /// How many bytes may be written now: the ring less what is written
    /// and not yet played. Kept a little short of the whole, so that the
    /// buffer the controller is reading is never written into.
    pub fn room(&self) -> u32 {
        let ahead = self.written.saturating_sub(self.played) as u32;
        (self.size - self.size / 8).saturating_sub(ahead)
    }

    /// Where in the ring the next byte written goes.
    pub fn at(&self) -> u32 {
        (self.written % u64::from(self.size)) as u32
    }

    /// Whether everything written has been played.
    pub fn drained(&self) -> bool {
        self.played >= self.written
    }
}

/// A buffer descriptor list entry: the buffer's address and length,
/// and whether to interrupt when it has been read (IOC, bit 0 of the
/// last word: K239 - the output's entries have it; the input's do not,
/// it is polled).
pub fn bdl_entry(address: u64, length: u32, interrupt: bool) -> [u32; 4] {
    [address as u32, (address >> 32) as u32, length, u32::from(interrupt)]
}

/// The driver's DMA memory: physically contiguous, its address known.
/// Its first page is the BDL; the ring's buffers follow, a page each.
pub struct Dma {
    base: *mut u8,
    physical: u64,
    size: usize,
}

/// The layout: the BDL in the first page, the ring after it.
pub const PAGE: usize = 4096;
pub const RING: usize = PAGE;
/// The output ring's BDL entries before the first `start`: a quarter of
/// a page. Each entry is an interrupt when it has been read, so that
/// the driver hears of room in the ring that often, not every 23 ms (a
/// page) or at the next 10 ms tick (K239). Since audio-k239-k242-1 each
/// `start` makes them `segment_for` its format: about `SEGMENT_US`.
pub const SEGMENT: usize = PAGE / 4;

/// How long a segment is meant to be, in microseconds (K239,
/// audio-k239-k242-1): the controller interrupts this often, and the
/// lead is two of them and the FIFO (`Player::shortest_lead`). A
/// quarter page was 5.3 ms at 48 kHz stereo 16-bit, and the lead 10 ms;
/// 2.5 ms segments make it 6.7 ms. Shorter would be more interrupts
/// (400 a second here) for little: the mixer's block is as long.
pub const SEGMENT_US: u32 = 2_500;

/// The segment for a stream of `per_second` bytes in a ring of `ring`
/// bytes: the smallest power of two of at least `SEGMENT_US` of it -
/// whole entries of 128 bytes or more (the standard's buffers are
/// 128-byte aligned), dividing a page - and no more than 256 of them in
/// the ring (the BDL's LVI is a byte). 512 bytes at 48 kHz stereo 16-bit
/// (2.67 ms), 1024 at 32-bit; a page at most.
pub fn segment_for(per_second: u32, ring: u32) -> u32 {
    let wanted = u64::from(per_second) * u64::from(SEGMENT_US) / 1_000_000;
    let mut segment = 128u32;
    while u64::from(segment) < wanted && segment < PAGE as u32 {
        segment *= 2;
    }
    while ring / segment > 256 && segment < PAGE as u32 {
        segment *= 2;
    }
    segment
}

impl Dma {
    /// # Safety
    /// `base` must be `size` bytes of memory that are this Dma's alone,
    /// mapped, at physical `physical` for the device.
    pub unsafe fn new(base: *mut u8, physical: u64, size: usize) -> Dma {
        Dma { base, physical, size }
    }

    /// The first `pages` pages, and the rest: two parts that are each
    /// their own (the driver's output and input rings, K48).
    pub fn split(self, pages: usize) -> (Dma, Dma) {
        let at = (pages * PAGE).min(self.size);
        // SAFETY: two parts of memory that was this Dma's alone, apart.
        let rest = unsafe { Dma::new(self.base.add(at), self.physical + at as u64, self.size - at) };
        (Dma { base: self.base, physical: self.physical, size: at }, rest)
    }

    fn read_bytes(&self, offset: usize, bytes: &mut [u8]) {
        assert!(offset + bytes.len() <= self.size);
        // SAFETY: inside the memory, which is ours; the controller writes
        // it, and only ahead of where it is read (`Recorder::take`).
        unsafe { core::ptr::copy_nonoverlapping(self.base.add(offset), bytes.as_mut_ptr(), bytes.len()) };
    }

    fn write_words(&mut self, offset: usize, words: &[u32]) {
        assert!(offset + 4 * words.len() <= self.size);
        for (n, &word) in words.iter().enumerate() {
            // SAFETY: inside the memory (checked above), which is ours;
            // every offset used is a multiple of four.
            unsafe { self.base.add(offset + 4 * n).cast::<u32>().write_volatile(word.to_le()) };
        }
    }

    fn write_bytes(&mut self, offset: usize, bytes: &[u8]) {
        assert!(offset + bytes.len() <= self.size);
        // SAFETY: inside the memory, which is ours; the controller reads
        // it, and only behind the play position (`Ring::room`).
        unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), self.base.add(offset), bytes.len()) };
    }

    fn zero(&mut self, offset: usize, length: usize) {
        assert!(offset + length <= self.size);
        // SAFETY: as for `write_bytes`.
        unsafe { core::ptr::write_bytes(self.base.add(offset), 0, length) };
    }
}

/// The output ring's BDL: entries of `segment` bytes over `ring` bytes
/// after the BDL's page, each interrupting when read.
fn write_bdl(dma: &mut Dma, ring: usize, segment: u32) {
    for n in 0..ring / segment as usize {
        let entry = bdl_entry(dma.physical + (RING + n * segment as usize) as u64, segment, true);
        dma.write_words(16 * n, &entry);
    }
}

/// Sound out of the first output stream: the controller, its path, the
/// DMA memory and the ring. `feed` writes samples as far as there is
/// room; `poll` keeps the ring ahead of the controller - with silence
/// when nothing is fed, so that it never plays what it played a ring
/// ago.
pub struct Player<B: Bus> {
    pub controller: Controller<B>,
    pub path: Path,
    /// The surround output's other pins, in sequence (back, centre and
    /// LFE, side: `Controller::find_surround`; audio-k239-k242-1), each
    /// with its DAC - empty for a stereo card (QEMU's).
    pub surround: Vec<Path>,
    /// The display played to, when the codecs have no analog way out
    /// (K240, audio-rest-1: `Controller::find_display`); `path` is then
    /// its pin and first converter.
    pub display: Option<hdmi::Display>,
    /// The stream's channels now (from its format).
    channels: u8,
    dma: Dma,
    ring: Ring,
    /// Where the last byte fed ends, in the ring's count: what is
    /// written past it is silence `poll` added, which need not be
    /// waited for. (`ring.written` alone never stops growing once
    /// the stream runs, so it cannot say when the sound has ended.)
    fed: u64,
    running: bool,
    /// The stream's bytes a second (from its format).
    per_second: u32,
    /// How far ahead of the controller what is fed may be, in bytes:
    /// `feed` takes no more (K239). Starts at `LEAD_MS`, and grows by
    /// `LEAD_STEP_MS` with each underrun, to `LEAD_MOST_MS`; after
    /// `RELAX_MS` played with none, it is a step shorter again
    /// (k239-lead-1), down to `LEAD_MS`.
    lead: u32,
    /// Underruns since `start`: the controller caught up with what was
    /// fed while the sound went on.
    pub underruns: u32,
    /// The longest the lead was since `start`, in bytes (k239-lead-1:
    /// for the driver's line, as the lead may have grown and shrunk).
    pub lead_most: u32,
    /// Where the controller was at the last underrun or the last step
    /// back: the lead steps back once `RELAX_MS` more is played.
    steady_since: u64,
    /// How far ahead of `ring.played` the controller may already have
    /// read (audio-r4-1): its FIFO size (`Controller::fifo_size`), at
    /// most a segment. What is fed closer to it than this may land
    /// behind what it fetched, so `feed` takes the feeding to have
    /// fallen behind.
    read_ahead: u32,
    /// The ring's BDL entries, in bytes (`segment_for` the format, at
    /// `start`; audio-k239-k242-1): the controller interrupts after each.
    segment: u32,
    /// Bytes played and made silent again behind the controller.
    cleared: u64,
    /// Asked to start whatever is fed so far (`begin`).
    begun: bool,
    /// The way in, if the card has one (K48).
    pub recorder: Option<Recorder>,
    /// The time now, as the driver last said (`at`, monotonic ns), or
    /// its clock (`set_clock`): what `poll` measures the controller's
    /// bursts against. Neither: not measured (the lead is then the
    /// wake's and the FIFO's).
    now: Option<u64>,
    clock: Option<fn() -> u64>,
    /// The last look at the controller (audio-k239-k242-1): when (ns)
    /// and where it was.
    last_look: Option<(u64, u64)>,
    /// The card's read burst, in ns: how far the controller's position
    /// was seen to run ahead of a steady clock - the most it reads at
    /// once. A real card's DMA reads its FIFO at a time (a fraction of
    /// a millisecond); QEMU's codec reads what its audio backend took
    /// on its own timer (`timer-period`, 10 ms by default) all at once,
    /// so a lead shorter than that is read past at every burst - the
    /// first boot of this branch: 6.7 ms, two or three underruns a
    /// sound, the lead grown to 26 ms. A burst counts once it is seen
    /// twice (the second longest): a card that reads in bursts does so
    /// over and over, while the host holding QEMU up once, its codec
    /// then catching up at a go, is not the card's way (the third boot:
    /// one "burst" of 99.7 ms, and a 102 ms lead for the rest of that
    /// sound). The stream's lead is at least the longer of this stream's
    /// and the last's (it is the card's: its format may change, so it is
    /// time, not bytes) - not every one seen since boot (the second
    /// boot: 2.0, 6.1, then 11.7 ms over four sounds).
    burst_ns: u64,
    /// The last stream's burst (its second longest), if it was measured.
    burst_carried: u64,
    /// This stream's two longest bursts, longest first, and whether it
    /// was measured at all (played past the start's fill).
    burst_seen: [u64; 2],
    burst_measured: bool,
    /// A stream on this card has been measured since boot (bug 9 of
    /// audio-k239-k242-1): until then its bursts are not known, and a
    /// stream starts as if it read `UNKNOWN_BURST_MS` at once. Without
    /// it the first sound after boot had the wake's 6.7 ms until two
    /// bursts were seen, and on QEMU's default timer was read past at
    /// its start (audioswitch64-test: hda's first tone broken into
    /// 40 ms pieces).
    card_known: bool,
    /// In the stream's start grace (`START_GRACE_MS`; bug 12 of
    /// audio-k239-k242-1): the lead is the one for a card read
    /// `UNKNOWN_BURST_MS` at once, and steps to the stream's own when
    /// the grace ends with no underrun.
    starting: bool,
    /// The card is known to read nothing ahead at a stream's start: the
    /// start lead is its own. Only the tests' simulated cards are (their
    /// figures are a steady card's; the start lead has its own test).
    plain_start: bool,
}



/// The lead k239-lead-1 kept, in milliseconds: the delay from a
/// sample's arrival to its being read (K239). It was 100 ms (ten
/// ticks), the mixer's own lead on top; sound-3 made it 20, k239-lead-1
/// 10 - two of the output's segments (5.3 ms each at 48 kHz stereo).
/// audio-k239-k242-1 made it what the card needs, no more: two segments
/// of `SEGMENT_US` and the FIFO (`Player::shortest_lead`: 6.7 ms at 48
/// kHz stereo 16-bit on QEMU) - under this at the mixer's rate (a test
/// says so); a controller that is polled needs a tick more. The stream
/// starts on its own once the lead is fed; a drain starts it sooner
/// (`begin`).
pub const LEAD_MS: u32 = 10;

/// The read burst a card is taken to have until a stream on it has been
/// measured (audio-k239-k242-1, bug 9), in milliseconds: QEMU's default
/// audio timer's, the longest seen on a card that bursts. The first
/// sound after boot gets that lead (12.7 ms at 48 kHz stereo); the next
/// ones the card's own.
pub const UNKNOWN_BURST_MS: u64 = 10;
/// A tick, in milliseconds: how often a controller without an interrupt
/// is looked at (the driver polls it once a tick).
pub const POLL_MS: u32 = 10;
/// An underrun - the feeding fell behind the controller - makes the
/// lead this much longer, up to `LEAD_MOST_MS` (the old 100 ms): a
/// machine that cannot keep up with 20 ms gets the lead it can keep,
/// with one gap per step, not a gap every few milliseconds.
pub const LEAD_STEP_MS: u32 = 10;
pub const LEAD_MOST_MS: u32 = 100;
/// After this much sound played with no underrun, a lead that grew is a
/// step (`LEAD_STEP_MS`) shorter again, down to `LEAD_MS` (k239-lead-1):
/// a stall of the machine's (another program's burst) costs a longer
/// delay for a while, not for the rest of the sound. Long enough that a
/// machine that cannot keep the short lead gets an underrun only every
/// few seconds, not each time the lead steps back.
pub const RELAX_MS: u32 = 5000;
/// The first this many milliseconds of a stream do not count as
/// underruns: a device first fills a buffer of its own at once (QEMU's
/// `hda-output` takes 8 KiB, 46 ms at 44.1 kHz stereo), and catches up
/// with the ring that once, not again.
pub const START_GRACE_MS: u32 = 100;
/// When the feeding has fallen behind, what comes next is written this
/// far ahead of the controller, in bytes: past what it may already have
/// read (a segment). The gap of silence an underrun costs. (The
/// quarter page before the first `start`; since audio-k239-k242-1 the
/// format's own segment - `Player::segment`.)
///
/// It is not the test of whether the feeding has fallen behind: that is
/// the controller's FIFO (`Player::read_ahead`, a few hundred bytes).
/// Until audio-r4-1 it was this segment, and with k239-lead-1's 10 ms
/// lead (1920 bytes at 48 kHz stereo) the controller is less than a
/// segment behind what was fed after each segment's interrupt - so
/// nearly every piece fed was moved on to a segment past the controller,
/// leaving tens of bytes of silence before it and counting no underrun:
/// a tone heard about 8% longer and lower, with a gap every 5 to 10 ms
/// (round 4's audio64-test and video64-test).
pub const AHEAD_OF_CONTROLLER: u32 = SEGMENT as u32;

/// `ms` milliseconds of a stream of `per_second` bytes, in whole 4-byte
/// steps (a 16-bit stereo frame; a 32-bit one is two - the ring is
/// bytes, and what is fed whole frames, so a lead that ends inside one
/// only means the rest of it is fed with the next).
pub fn bytes_for(ms: u32, per_second: u32) -> u32 {
    (u64::from(per_second) * u64::from(ms) / 1000 / 4 * 4).max(4) as u32
}

/// A format word's bytes a second, and None for a word `format_bits`
/// would not make.
pub fn bytes_per_second(format: u16) -> Option<u32> {
    let base = if format & 1 << 14 != 0 { 44_100 } else { 48_000 };
    let multiple = u32::from((format >> 11) & 7) + 1;
    let divisor = u32::from((format >> 8) & 7) + 1;
    // 16 bits in two bytes; 24 and 32 in four (K242).
    let container = match (format >> 4) & 7 {
        1 => 2,
        3 | 4 => 4,
        _ => return None,
    };
    let channels = u32::from(format & 0xF) + 1;
    Some(base * multiple / divisor * channels * container)
}

/// The stream tag the driver uses: any of 1 to 15, the same on both
/// sides of the link.
pub const TAG: u8 = 1;

impl<B: Bus> Player<B> {
    /// The controller started, a way out found, the BDL written: as many
    /// buffers of a page as the memory holds after it (at least 2, at
    /// most 32).
    pub fn new(bus: B, dma: Dma) -> Result<Player<B>, Failure> {
        Player::with_input(bus, dma, None)
    }

    /// `new`, and a way in (K48) if the codecs have one and `input`
    /// memory is given: its own BDL and ring, for `record`.
    pub fn with_input(bus: B, mut dma: Dma, input: Option<Dma>) -> Result<Player<B>, Failure> {
        let mut controller = Controller::start(bus)?;
        // No analog way out: a display's, if one has a sink (K240,
        // audio-rest-1).
        let (path, surround, display) = match controller.find_output() {
            Ok(found) => {
                // Its fellows, if it is the front of a surround output;
                // the front one is then the path (audio-k239-k242-1).
                let mut pins = controller.find_surround(&found)?;
                let path = pins.remove(0);
                (path, pins, None)
            }
            Err(Failure::NoOutput) => match controller.find_display()? {
                Some(display) => (display.path(), Vec::new(), Some(display)),
                None => return Err(Failure::NoOutput),
            },
            Err(other) => return Err(other),
        };
        // No way in is not an error: a card may only play.
        let recorder = match input {
            Some(memory) => match controller.find_input() {
                Ok(way) => Recorder::new(way, memory).ok(),
                Err(Failure::NoInput) => None,
                Err(other) => return Err(other),
            },
            None => None,
        };
        let buffers = ((dma.size - RING) / PAGE).min(32);
        if buffers < 2 {
            return Err(Failure::NoStream);
        }
        write_bdl(&mut dma, buffers * PAGE, SEGMENT as u32);
        Ok(Player {
            controller,
            path,
            surround,
            display,
            channels: 2,
            dma,
            ring: Ring::new((buffers * PAGE) as u32),
            fed: 0,
            running: false,
            per_second: 176_400,
            lead: bytes_for(LEAD_MS, 176_400),
            underruns: 0,
            lead_most: bytes_for(LEAD_MS, 176_400),
            steady_since: 0,
            read_ahead: AHEAD_OF_CONTROLLER,
            segment: SEGMENT as u32,
            cleared: 0,
            begun: false,
            recorder,
            now: None,
            clock: None,
            last_look: None,
            burst_ns: 0,
            burst_carried: 0,
            burst_seen: [0; 2],
            burst_measured: false,
            card_known: false,
            starting: false,
            plain_start: false,
        })
    }

    /// Ready to play `format`: the ring silent, the stream set up and
    /// the path opened. Not running until the first `poll` after a
    /// `feed`.
    pub fn start(&mut self, format: u16) -> Result<(), Failure> {
        self.stop()?;
        let size = self.ring.size;
        self.dma.zero(RING, size as usize);
        self.ring = Ring::new(size);
        self.fed = 0;
        self.begun = false;
        self.per_second = bytes_per_second(format).unwrap_or(176_400);
        // The format's segments (audio-k239-k242-1): the BDL written
        // again, the stream stopped.
        self.segment = segment_for(self.per_second, size);
        write_bdl(&mut self.dma, size as usize, self.segment);
        self.underruns = 0;
        self.steady_since = 0;
        self.cleared = 0;
        self.last_look = None;
        // The last stream's burst, if it measured one; this stream's
        // own from here (audio-k239-k242-1).
        if self.burst_measured {
            self.burst_carried = self.burst_seen[1];
            self.card_known = true;
        }
        self.burst_ns = if self.card_known { self.burst_carried } else { UNKNOWN_BURST_MS * 1_000_000 };
        (self.burst_seen, self.burst_measured) = ([0; 2], false);
        self.channels = (format & 0xF) as u8 + 1;
        if let Some(display) = &self.display {
            hdmi::open_display(&mut self.controller, display, self.path.dac, TAG, format)?;
        } else {
            self.controller.open(&self.path, TAG, format)?;
        }
        // A surround stream's other channels, two to each other pin
        // (audio-k239-k242-1); the pins not needed told no stream.
        for (n, path) in self.surround.clone().iter().enumerate() {
            if usize::from(self.channels) > 2 * (n + 1) {
                self.controller.open_at(path, TAG, 2 * (n as u8 + 1), format)?;
            } else {
                self.controller.close_dac(path)?;
            }
        }
        let entries = (size / self.segment) as u16;
        self.controller.stream_setup(TAG, self.dma.physical, entries, size, format)?;
        // The FIFO is the format's (read after it is set); a controller
        // that says more than a segment (or all ones: gone) is taken
        // at a segment, the most this player ever assumed.
        self.read_ahead = u32::from(self.controller.fifo_size()?).min(self.segment);
        // Through the start grace, the lead of a card whose bursts are
        // not known (bug 12): what the device does at a stream's start
        // (QEMU's codec fills a buffer of its own) is not measured -
        // `measure` leaves it out, an underrun in it is not counted -
        // so a lead from the bursts measured after it does not hold
        // there. audioswitch64-test: the tone moved back to the HD
        // Audio card started with the 6.7 ms measured before, and had
        // 2 and 3 ms of silence in its first 40 ms, no underrun said.
        let unknown = if self.plain_start { 0 } else { self.lead_for(UNKNOWN_BURST_MS * 1_000_000) };
        self.lead = self.shortest_lead().max(unknown);
        self.lead_most = self.lead;
        self.starting = true;
        Ok(())
    }

    /// The shortest lead this stream may keep, in bytes (K239,
    /// audio-k239-k242-1): from one wake of the driver to the next the
    /// controller reads a segment (it interrupts after each), so what
    /// is ahead of it at a wake must last that long and still be past
    /// what it may have fetched (its FIFO) - two segments and the FIFO
    /// leave a whole segment for the wake to be late by. A controller
    /// without an interrupt is polled once a tick (`POLL_MS`): a tick,
    /// a segment and the FIFO. Never more than half the ring. (At 48
    /// kHz stereo this is under `LEAD_MS`; a slow stream's segments are
    /// longer - the BDL's 256 entries - and so is its lead.)
    ///
    /// And at least the card's read burst (`burst_ns`, measured by
    /// `poll`) and twice the FIFO: the controller jumps that far at
    /// once, and what is left ahead of it after must still be past what
    /// it may have fetched - the refill after a burst is in time for
    /// the next, the wake landing in the quiet between them. (QEMU's
    /// 10 ms bursts at 48 kHz stereo 16-bit: 1920 + 2 x 256 bytes, 12.7
    /// ms; a real card's DMA reads its FIFO at a time, and its lead is
    /// the wake's.)
    pub fn shortest_lead(&self) -> u32 {
        self.lead_for(self.burst_ns)
    }

    /// The shortest lead for a card that reads `burst_ns` at once.
    fn lead_for(&self, burst_ns: u64) -> u32 {
        let wake = if self.controller.interrupting {
            2 * self.segment
        } else {
            bytes_for(POLL_MS, self.per_second) + self.segment
        };
        let burst = (u128::from(burst_ns) * u128::from(self.per_second) / 1_000_000_000) as u32;
        ((wake.max(burst + self.read_ahead) + self.read_ahead) / 4 * 4).clamp(4, self.ring.size / 2)
    }

    /// The time now (monotonic ns), for `poll` to measure the card's
    /// bursts against: the driver says it before it feeds or polls.
    pub fn at(&mut self, now_ns: u64) {
        self.now = Some(now_ns);
    }

    /// The clock `poll` reads (monotonic ns) to measure the card's
    /// bursts: the driver's, once.
    pub fn set_clock(&mut self, clock: fn() -> u64) {
        self.clock = Some(clock);
    }

    /// The card's read burst measured so far (ns; `burst_ns`).
    pub fn burst_ns(&self) -> u64 {
        self.burst_ns
    }

    /// The controller's position, `played`, against the clock
    /// (audio-k239-k242-1): a jump since the last look that came in
    /// less than half the time it plays for is a burst - the card read
    /// it at once - and the second longest is kept (`burst_ns`). A card read
    /// steadily moves as the clock does; a guest that stood still sees
    /// both move together: neither is a burst. Not in the stream's
    /// first half `START_GRACE_MS` - the device first fills a buffer of
    /// its own (QEMU's takes 8 KiB at once), a jump that is not its
    /// steady reading - nor without a time.
    fn measure(&mut self) {
        let Some(now) = self.clock.map(|clock| clock()).or(self.now) else { return };
        let played = self.ring.played;
        if played < u64::from(bytes_for(START_GRACE_MS / 2, self.per_second)) || self.per_second == 0 {
            return;
        }
        let Some((then, before)) = self.last_look.replace((now, played)) else { return };
        self.burst_measured = true;
        let (jump, took) = (played.saturating_sub(before), now.saturating_sub(then));
        let jump_ns = jump * 1_000_000_000 / u64::from(self.per_second);
        // At most the longest lead: past it is a stall of the device,
        // not its way of reading.
        if 2 * took >= jump_ns || jump_ns > u64::from(LEAD_MOST_MS) * 1_000_000 {
            return;
        }
        let seen = &mut self.burst_seen;
        if jump_ns > seen[0] {
            *seen = [jump_ns, seen[0]];
        } else if jump_ns > seen[1] {
            seen[1] = jump_ns;
        }
        // Seen twice: the card's.
        if seen[1] > self.burst_ns {
            self.burst_ns = seen[1];
            // The lead at least what the card was now seen to need.
            self.lead = self.lead.max(self.shortest_lead());
            self.lead_most = self.lead_most.max(self.lead);
        }
    }

    /// The layout this card plays at most (`pins_layout`): stereo, or
    /// a surround output's (audio-k239-k242-1).
    pub fn layout(&self) -> mix::Layout {
        pins_layout(self.pins()).0
    }

    /// The pins `layout` and `plays` count: a display's channels as
    /// pairs (its sink's, its pin's and its converter's: K240), else
    /// the analog output's pins.
    fn pins(&self) -> usize {
        match &self.display {
            Some(d) => usize::from(d.channels_most(d.converter_channels) / 2),
            None => 1 + self.surround.len(),
        }
    }

    /// The stream's channel order for a stream of more than two
    /// channels (`to_stream_order`): a surround output's pins'
    /// (`pins_layout`); WAVE's own for a display, whose pin puts each
    /// channel in its link slot (`hdmi::slot_map`).
    pub fn stream_order(&self) -> [usize; 8] {
        if self.display.is_some() {
            [0, 1, 2, 3, 4, 5, 6, 7]
        } else {
            pins_layout(self.pins()).1
        }
    }

    /// Whether `layout` is one this card plays: its own, or one of
    /// fewer pins (a 7.1 card plays 5.1 on three of its four pins), or
    /// mono and stereo.
    pub fn plays(&self, layout: mix::Layout) -> bool {
        (1..=self.pins()).any(|pins| pins_layout(pins).0 == layout) || layout.channels() <= 2
    }

    /// The stream's channels, as `start` set them.
    pub fn channels(&self) -> u8 {
        self.channels
    }

    /// The ring's BDL entries now, in bytes (`segment_for`).
    pub fn segment(&self) -> u32 {
        self.segment
    }

    /// How far ahead of where it says it is the controller may have
    /// read, in bytes (its FIFO, from `start`).
    pub fn read_ahead(&self) -> u32 {
        self.read_ahead
    }

    /// Writes as much of `samples` as there is room for - in the ring,
    /// and within the lead; how much.
    pub fn feed(&mut self, samples: &[u8]) -> usize {
        // Where the controller is now, not at the last look: what is
        // fed must not land behind it.
        if self.running && self.poll().is_err() {
            return 0;
        }
        let fetched = self.ring.played + u64::from(self.read_ahead);
        if self.running && !samples.is_empty() && fetched >= self.ring.written {
            // The controller has caught up with what was fed (or may
            // have: its FIFO may hold the last of it): what comes now
            // goes after where it is - the ring there is silence, `poll`
            // keeps it so. An underrun, if it may have read all that was
            // fed (audio-r4-1: within its FIFO too, not only past it).
            if fetched >= self.fed && self.ring.played > u64::from(bytes_for(START_GRACE_MS, self.per_second)) {
                self.underruns += 1;
                let most = bytes_for(LEAD_MOST_MS, self.per_second).min(self.ring.size / 2);
                self.lead = (self.lead + bytes_for(LEAD_STEP_MS, self.per_second)).min(most);
                self.lead_most = self.lead_most.max(self.lead);
                self.steady_since = self.ring.played;
            }
            self.ring.written = self.ring.played + u64::from(self.segment);
        }
        // The start grace over with no underrun: the stream's own lead
        // (bug 12). After one, the lead stays and steps back as below.
        if self.starting && self.ring.played > u64::from(bytes_for(START_GRACE_MS, self.per_second)) {
            self.starting = false;
            if self.underruns == 0 {
                self.lead = self.shortest_lead();
            }
        }
        // A lead that grew, steady for RELAX_MS since: a step back.
        let shortest = self.shortest_lead();
        if self.lead > shortest && self.ring.played >= self.steady_since + u64::from(bytes_for(RELAX_MS, self.per_second)) {
            self.lead = self.lead.saturating_sub(bytes_for(LEAD_STEP_MS, self.per_second)).max(shortest);
            self.steady_since = self.ring.played;
        }
        let ahead = self.ring.written.saturating_sub(self.ring.played);
        let within = u64::from(self.lead).saturating_sub(ahead) as usize;
        let n = (self.ring.room() as usize).min(samples.len()).min(within);
        let mut done = 0;
        while done < n {
            let at = self.ring.at() as usize;
            let piece = (n - done).min(self.ring.size as usize - at);
            self.dma.write_bytes(RING + at, &samples[done..done + piece]);
            self.ring.written += piece as u64;
            done += piece;
        }
        if n > 0 {
            self.fed = self.ring.written;
        }
        n
    }

    /// Reads where the controller is, and starts it once a lead's worth
    /// is fed (or when asked: `begin`). What it has played is made
    /// silent again behind it: if the feeding falls behind, it plays
    /// silence, never the ring's old sound - and nothing is written
    /// ahead of it that is not sound, so that what is fed in time is
    /// never kept waiting behind padding (K239: before, three ticks of
    /// silence were kept ahead of it, a gap in the sound whenever the
    /// lead was shorter than they were).
    pub fn poll(&mut self) -> Result<(), Failure> {
        if !self.running {
            let enough = u64::from(self.lead);
            if self.ring.written == 0 || (self.ring.written < enough && !self.begun) {
                return Ok(());
            }
            self.controller.stream_run(true)?;
            self.running = true;
        }
        let position = self.controller.position()?;
        self.ring.advance(position);
        self.measure();
        // Silence behind it - at most a ring's worth, the rest already is.
        let behind = self.ring.played.saturating_sub(self.cleared).min(u64::from(self.ring.size));
        let mut at = ((self.ring.played - behind) % u64::from(self.ring.size)) as usize;
        let mut left = behind as usize;
        while left > 0 {
            let piece = left.min(self.ring.size as usize - at);
            self.dma.zero(RING + at, piece);
            left -= piece;
            at = (at + piece) % self.ring.size as usize;
        }
        self.cleared = self.ring.played;
        Ok(())
    }

    /// The lead now, in bytes (`LEAD_MS`, longer after underruns).
    pub fn lead(&self) -> u32 {
        self.lead
    }

    /// Starts the stream at the next `poll`, however little is fed: no
    /// more is coming (a drain).
    pub fn begin(&mut self) {
        self.begun = true;
    }

    /// Bytes fed and not yet played (the silence after them is not
    /// counted).
    pub fn pending(&self) -> u64 {
        self.fed.saturating_sub(self.ring.played)
    }

    /// Whether the stream is running.
    pub fn running(&self) -> bool {
        self.running
    }

    pub fn ring(&self) -> Ring {
        self.ring
    }

    /// The stream stopped.
    pub fn stop(&mut self) -> Result<(), Failure> {
        if self.running {
            self.controller.stream_run(false)?;
            self.running = false;
        }
        Ok(())
    }

    /// Recording in `format` from now (K48): the input ring emptied, the
    /// way in opened, the input stream running. What was recorded and
    /// not taken before is dropped.
    pub fn record(&mut self, format: u16) -> Result<(), Failure> {
        self.record_stop()?;
        let recorder = self.recorder.as_mut().ok_or(Failure::NoInput)?;
        let size = recorder.ring.size;
        recorder.ring = Ring::new(size);
        recorder.taken = 0;
        recorder.lost = 0;
        recorder.per_second = bytes_per_second(format).unwrap_or(176_400);
        let (path, physical, buffers) = (recorder.path.clone(), recorder.dma.physical, (size as usize / PAGE) as u16);
        self.controller.open_input(&path, INPUT_TAG, format)?;
        self.controller.input_setup(INPUT_TAG, physical, buffers, size, format)?;
        self.controller.input_run(true)?;
        if let Some(recorder) = self.recorder.as_mut() {
            recorder.running = true;
        }
        Ok(())
    }

    /// Reads where the input stream is: what it has written since the
    /// last look. Once a tick while recording - a ring is a third of a
    /// second or more, so nothing is missed between looks.
    pub fn record_poll(&mut self) -> Result<(), Failure> {
        let Some(recorder) = self.recorder.as_mut().filter(|r| r.running) else { return Ok(()) };
        let position = self.controller.input_position()?;
        recorder.ring.advance(position);
        recorder.keep_up();
        Ok(())
    }

    /// What has been recorded and not yet taken, as much as fits in
    /// `out`, in multiples of 8 bytes - whole frames of every format
    /// (sound-7: a stereo frame of 24 bits in 32 is 8 bytes; 4 would
    /// split one between two takes); how much.
    pub fn take(&mut self, out: &mut [u8]) -> Result<usize, Failure> {
        self.record_poll()?;
        let recorder = self.recorder.as_mut().ok_or(Failure::NoInput)?;
        Ok(recorder.take(out))
    }

    /// Where both streams are, read one right after the other (K242:
    /// the echo canceller's line-up, `echo::EchoLink::anchor`): the
    /// input's bytes written and the output's bytes played since each
    /// started. None unless both run.
    pub fn positions(&mut self) -> Result<Option<(u64, u64)>, Failure> {
        if !self.running || !self.recording() {
            return Ok(None);
        }
        self.poll()?;
        self.record_poll()?;
        Ok(self.recorder.as_ref().map(|r| (r.ring.played, self.ring.played)))
    }

    /// Whether the input stream runs.
    pub fn recording(&self) -> bool {
        self.recorder.as_ref().is_some_and(|r| r.running)
    }

    /// The input stream stopped; what it recorded and how much was
    /// lost (written over before it was taken).
    pub fn record_stop(&mut self) -> Result<(u64, u64), Failure> {
        let Some(recorder) = self.recorder.as_mut() else { return Ok((0, 0)) };
        if !recorder.running {
            return Ok((recorder.ring.played, recorder.lost));
        }
        recorder.running = false;
        self.controller.input_run(false)?;
        let recorder = self.recorder.as_ref().expect("checked above");
        Ok((recorder.ring.played, recorder.lost))
    }
}

/// The stream tag of the input stream: its own, apart from the output's.
pub const INPUT_TAG: u8 = 2;

/// The way in (K48): its path, its DMA memory (the BDL in the first
/// page, the ring after it) and what of the ring is taken. `ring.played`
/// counts what the controller has *written* - the same count, the other
/// way round.
pub struct Recorder {
    pub path: InputPath,
    dma: Dma,
    ring: Ring,
    /// Bytes taken since the start.
    taken: u64,
    /// Bytes written over before they were taken.
    lost: u64,
    per_second: u32,
    running: bool,
}

impl Recorder {
    fn new(path: InputPath, mut dma: Dma) -> Result<Recorder, Failure> {
        let buffers = (dma.size.saturating_sub(RING) / PAGE).min(32);
        if buffers < 2 {
            return Err(Failure::NoInput);
        }
        for n in 0..buffers {
            let entry = bdl_entry(dma.physical + (RING + n * PAGE) as u64, PAGE as u32, false);
            dma.write_words(16 * n, &entry);
        }
        Ok(Recorder { path, dma, ring: Ring::new((buffers * PAGE) as u32), taken: 0, lost: 0, per_second: 176_400, running: false })
    }

    /// The ring's size in bytes.
    pub fn size(&self) -> u32 {
        self.ring.size
    }

    /// Bytes written since the start.
    pub fn recorded(&self) -> u64 {
        self.ring.played
    }

    /// Bytes taken (or lost) since the start: where the next `take`
    /// begins in the input's count.
    pub fn taken(&self) -> u64 {
        self.taken
    }

    /// Bytes recorded and not yet taken.
    pub fn waiting(&self) -> u64 {
        self.ring.played - self.taken
    }

    /// If the controller is about to write over what was not taken (more
    /// than the ring less an eighth waits: the buffer it writes next),
    /// the oldest is given up - counted as lost - down to half the ring,
    /// in multiples of 8 bytes (whole frames of every format), so that
    /// what is taken stays in order.
    fn keep_up(&mut self) {
        let waiting = self.waiting();
        let most = u64::from(self.ring.size - self.ring.size / 8);
        if waiting > most {
            let drop = (waiting - u64::from(self.ring.size / 2)) / 8 * 8;
            self.taken += drop;
            self.lost += drop;
        }
    }

    fn take(&mut self, out: &mut [u8]) -> usize {
        self.keep_up();
        let n = (self.waiting() as usize).min(out.len()) / 8 * 8;
        let mut done = 0;
        while done < n {
            let at = (self.taken % u64::from(self.ring.size)) as usize;
            let piece = (n - done).min(self.ring.size as usize - at);
            self.dma.read_bytes(RING + at, &mut out[done..done + piece]);
            self.taken += piece as u64;
            done += piece;
        }
        n
    }

    /// The stream's bytes a second.
    pub fn per_second(&self) -> u32 {
        self.per_second
    }
}
