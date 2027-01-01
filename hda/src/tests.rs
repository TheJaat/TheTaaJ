//! The crate against a simulated HD Audio controller and codec.
//!
//! The controller: GCTL's reset, STATESTS, the immediate command
//! registers, and one input and one output stream descriptor. A running
//! output stream reads its ring, through its BDL, at the format's rate:
//! a tick's worth of bytes each `pause` (a tick), into `played`. The
//! codec: a tree of nodes as QEMU's `hda-output` has them, or one with a
//! mixer between DAC and pin, a pin with nothing connected and an input
//! pin - to find the way out through. And (K48) the input stream: a
//! running one writes a tick's worth of a known sound each tick into
//! its ring, through its BDL - the bytes 0, 1, 2... of `heard`, so that
//! what is taken can be checked byte for byte.

use super::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::vec::Vec;

const PHYSICAL: u64 = 0x10_0000;

#[derive(Clone, Copy, Default)]
struct Node {
    caps: u32,
    pin_caps: u32,
    config: u32,
    connections: [u8; 4],
    connection_count: u8,
    children: (u8, u8),
    group_type: u32,
    out_amp_caps: u32,
    /// The root node's VENDOR_ID; a converter's SUPPORTED_PCM (K241,
    /// K242).
    vendor: u32,
    pcm: u32,
    // Set by commands.
    power: Option<u8>,
    stream: Option<u8>,
    /// SET_STREAM's channel (its low four bits: audio-k239-k242-1).
    channel: Option<u8>,
    format: Option<u16>,
    chosen: Option<u8>,
    pin_control: u8,
    eapd: u8,
    out_amp: Option<u16>,
    in_amp: Option<u16>,
    /// A function group's subsystem id, and its GPIO lines as set
    /// (mask, direction, data) (k241-codecs-1).
    subsystem: u32,
    gpio: (Option<u8>, Option<u8>, Option<u8>),
}

struct State {
    /// How many pauses make a tick (10 ms) of playing and recording
    /// (k239-lead-1: a 10 ms lead is fed more often than once a tick).
    parts: u32,
    /// Pauses between the output's reads (audio-k239-k242-1): 1 reads a
    /// pause's bytes each pause; n reads n pauses' at every nth - as
    /// QEMU's codec reads what its audio backend took on its timer.
    burst: u32,
    held: u32,
    /// Bytes read at the stream's first reads, more than the pauses':
    /// QEMU's codec filling its own 8 KiB buffer - 4 KiB a pause, so the
    /// fill is two jumps, as a card's bursts are more than one.
    fill: u32,
    gctl: u32,
    /// Ticks until the link comes out of reset once GCTL.CRST is set.
    reset_delay: u64,
    reset_at: Option<u64>,
    statests: u16,
    icoi: u32,
    icii: u32,
    icis: u16,
    nodes: Vec<Node>,
    commands: Vec<u32>,
    /// The output stream's registers.
    ctl: u32,
    lpib: u32,
    cbl: u32,
    lvi: u16,
    fmt: u16,
    bdl: u64,
    memory: Vec<u8>,
    played: Vec<u8>,
    time: u64,
    /// No codec answers commands.
    mute_codec: bool,
    /// The input stream's registers.
    input: Stream,
    /// How many bytes the input stream has written: byte n is `heard(n)`.
    heard: u64,
    /// Interrupt control, as last written.
    intctl: u32,
    /// The output stream's FIFOS: what it may have read ahead of LPIB
    /// (audio-r4-1).
    fifos: u16,
    /// A display's sink (audio-rest-1): every HDMI pin has it plugged in
    /// with this ELD, or nothing plugged in if None.
    eld: Option<Vec<u8>>,
}

#[derive(Default)]
struct Stream {
    ctl: u32,
    lpib: u32,
    cbl: u32,
    lvi: u16,
    fmt: u16,
    bdl: u64,
}

/// The known sound the simulated microphone hears: its byte n.
fn heard(n: u64) -> u8 {
    (n * 13 + n / 1000) as u8
}

#[derive(Clone)]
struct Sim(Rc<RefCell<State>>);

const OUTPUT_SD: usize = reg::STREAMS + reg::STREAM_SIZE; // after one input stream
const INPUT_SD: usize = reg::STREAMS;
/// QEMU's intel-hda says its streams' FIFO is this many bytes (its
/// FIFOS; the driver's "playing" line says it, audio-r4-1).
const QEMU_FIFOS: u16 = 256;

impl State {
    fn answer(&mut self, command: u32) -> u32 {
        let node = ((command >> 20) & 0x7F) as usize;
        let n = self.nodes.get_mut(node).unwrap_or_else(|| panic!("a command for node {node}, which is not there"));
        let verb12 = (command >> 8) & 0xFFF;
        let verb4 = (command >> 16) & 0xF;
        let payload = command & 0xFF;
        match verb12 {
            verb::GET_PARAMETER => {
                return match payload {
                    verb::NODE_COUNT => u32::from(n.children.0) << 16 | u32::from(n.children.1),
                    verb::GROUP_TYPE => n.group_type,
                    verb::WIDGET_CAPS => n.caps,
                    verb::PIN_CAPS => n.pin_caps,
                    verb::CONNECTION_COUNT => u32::from(n.connection_count),
                    verb::OUT_AMP_CAPS => n.out_amp_caps,
                    verb::VENDOR_ID => n.vendor,
                    verb::SUPPORTED_PCM => n.pcm,
                    other => panic!("parameter {other:#x}"),
                };
            }
            verb::GET_CONNECTIONS => {
                assert_eq!(payload % 4, 0, "connections are asked for four at a time");
                return u32::from_le_bytes(n.connections);
            }
            verb::GET_CONFIG_DEFAULT => return n.config,
            verb::SET_CONNECTION => n.chosen = Some(payload as u8),
            verb::SET_POWER => n.power = Some(payload as u8),
            verb::SET_STREAM => {
                n.stream = Some((payload >> 4) as u8);
                n.channel = Some((payload & 0xF) as u8);
            }
            verb::SET_PIN_CONTROL => n.pin_control = payload as u8,
            verb::SET_EAPD => n.eapd = payload as u8,
            verb::GET_SUBSYSTEM_ID => {
                assert_eq!(n.group_type & 0xFF, 1, "a subsystem id asked of what is not the audio function group");
                return n.subsystem;
            }
            verb::SET_GPIO_MASK => n.gpio.0 = Some(payload as u8),
            verb::SET_GPIO_DIRECTION => n.gpio.1 = Some(payload as u8),
            verb::SET_GPIO_DATA => n.gpio.2 = Some(payload as u8),
            // A display pin's (audio-rest-1): its sink, and the verbs
            // that set it up (kept in `commands`).
            crate::hdmi::verbs::GET_PIN_SENSE => return self.eld.as_ref().map_or(0, |_| 3 << 30),
            crate::hdmi::verbs::GET_DIP_SIZE => return self.eld.as_ref().map_or(0, |e| e.len() as u32),
            crate::hdmi::verbs::GET_ELD_DATA => return self.eld.as_ref().map_or(0, |e| 1 << 31 | u32::from(e.get(payload as usize).copied().unwrap_or(0))),
            0x72D | 0x70D | 0x730..=0x734 => {}
            _ => match verb4 {
                verb::SET_FORMAT => n.format = Some(command as u16),
                verb::SET_AMP => {
                    let value = command as u16;
                    if value & 1 << 15 != 0 {
                        n.out_amp = Some(value);
                    }
                    if value & 1 << 14 != 0 {
                        n.in_amp = Some(value);
                    }
                }
                _ => panic!("command {command:#010x}"),
            },
        }
        0
    }

    /// One tick of recording: the format's bytes a tick of `heard`,
    /// written round the input ring through its BDL.
    fn record(&mut self) {
        if self.input.ctl & reg::sd::CTL_RUN == 0 {
            return;
        }
        let bytes = u64::from(bytes_per_second(self.input.fmt).expect("a format the crate makes") / 100 / self.parts);
        for _ in 0..bytes {
            let mut at = self.input.lpib;
            let mut entry = 0;
            loop {
                let e = (self.input.bdl - PHYSICAL) as usize + 16 * entry;
                let length = u32::from_le_bytes(self.memory[e + 8..e + 12].try_into().unwrap());
                if at < length {
                    let address = u64::from_le_bytes(self.memory[e..e + 8].try_into().unwrap());
                    self.memory[(address - PHYSICAL) as usize + at as usize] = heard(self.heard);
                    break;
                }
                at -= length;
                entry += 1;
                assert!(entry <= usize::from(self.input.lvi), "the input BDL is shorter than CBL");
            }
            self.heard += 1;
            self.input.lpib = (self.input.lpib + 1) % self.input.cbl;
        }
    }

    /// One tick of playing: the format's bytes a tick, read round the
    /// ring through the BDL.
    fn play(&mut self) {
        if self.ctl & reg::sd::CTL_RUN == 0 {
            return;
        }
        let rate = if self.fmt & 1 << 14 != 0 { 44_100 } else { 48_000 };
        let channels = u32::from(self.fmt & 0xF) + 1;
        self.held += 1;
        if self.held < self.burst {
            return;
        }
        let fill = self.fill.min(4096);
        self.fill -= fill;
        let bytes = rate * channels * 2 / 100 / self.parts * self.held + fill;
        self.held = 0;
        for _ in 0..bytes {
            // Which buffer the position is in, by the BDL.
            let mut at = self.lpib;
            let mut entry = 0;
            loop {
                let e = (self.bdl - PHYSICAL) as usize + 16 * entry;
                let length = u32::from_le_bytes(self.memory[e + 8..e + 12].try_into().unwrap());
                if at < length {
                    let address = u64::from_le_bytes(self.memory[e..e + 8].try_into().unwrap());
                    let byte = self.memory[(address - PHYSICAL) as usize + at as usize];
                    self.played.push(byte);
                    break;
                }
                at -= length;
                entry += 1;
                assert!(entry <= usize::from(self.lvi), "the BDL is shorter than CBL");
            }
            self.lpib = (self.lpib + 1) % self.cbl;
        }
    }
}

impl Bus for Sim {
    fn read8(&mut self, register: usize) -> u8 {
        match register {
            reg::VMAJ => 1,
            reg::VMIN => 0,
            _ => panic!("an 8-bit read of {register:#x}"),
        }
    }

    fn read16(&mut self, register: usize) -> u16 {
        let s = self.0.borrow();
        match register {
            reg::GCAP => 1 << 12 | 1 << 8 | 1, // one output, one input, 64-bit
            reg::STATESTS => s.statests,
            reg::ICIS => s.icis,
            r if r == OUTPUT_SD + reg::sd::FIFOS => s.fifos,
            _ => panic!("a 16-bit read of {register:#x}"),
        }
    }

    fn read32(&mut self, register: usize) -> u32 {
        let s = self.0.borrow();
        match register {
            reg::GCTL => s.gctl,
            reg::ICII => s.icii,
            r if r == OUTPUT_SD + reg::sd::CTL => s.ctl,
            r if r == OUTPUT_SD + reg::sd::LPIB => s.lpib,
            r if r == INPUT_SD + reg::sd::CTL => s.input.ctl,
            r if r == INPUT_SD + reg::sd::LPIB => s.input.lpib,
            _ => panic!("a 32-bit read of {register:#x}"),
        }
    }

    fn write8(&mut self, register: usize, _value: u8) {
        assert!(register == OUTPUT_SD + reg::sd::STS || register == INPUT_SD + reg::sd::STS, "an 8-bit write of {register:#x}");
    }

    fn write16(&mut self, register: usize, value: u16) {
        let mut s = self.0.borrow_mut();
        match register {
            reg::ICIS => {
                if value & reg::ICIS_VALID != 0 {
                    s.icis &= !reg::ICIS_VALID;
                }
                if value & reg::ICIS_BUSY != 0 && !s.mute_codec {
                    let command = s.icoi;
                    s.commands.push(command);
                    s.icii = s.answer(command);
                    s.icis |= reg::ICIS_VALID;
                }
            }
            r if r == OUTPUT_SD + reg::sd::LVI => s.lvi = value,
            r if r == OUTPUT_SD + reg::sd::FMT => s.fmt = value,
            r if r == INPUT_SD + reg::sd::LVI => s.input.lvi = value,
            r if r == INPUT_SD + reg::sd::FMT => s.input.fmt = value,
            _ => panic!("a 16-bit write of {register:#x}"),
        }
    }

    fn write32(&mut self, register: usize, value: u32) {
        let mut s = self.0.borrow_mut();
        match register {
            reg::GCTL => {
                if value & reg::GCTL_RUN == 0 {
                    s.gctl = 0;
                    s.statests = 0;
                    s.reset_at = None;
                } else if s.gctl & reg::GCTL_RUN == 0 {
                    let at = s.time + s.reset_delay;
                    s.reset_at = Some(at);
                }
            }
            reg::ICOI => s.icoi = value,
            reg::INTCTL => s.intctl = value,
            r if r == OUTPUT_SD + reg::sd::CTL => {
                if value & reg::sd::CTL_RESET != 0 {
                    s.lpib = 0;
                }
                if value & reg::sd::CTL_RUN != 0 && s.ctl & reg::sd::CTL_RUN == 0 {
                    // The link carries the stream by tag: the DAC must
                    // have the same, and the same format.
                    let tag = (value >> reg::sd::CTL_TAG_SHIFT) as u8 & 0xF;
                    let fmt = s.fmt;
                    assert!(s.nodes.iter().any(|n| n.stream == Some(tag) && n.format == Some(fmt)), "no DAC on tag {tag} in format {fmt:#x}");
                }
                s.ctl = value;
            }
            r if r == OUTPUT_SD + reg::sd::CBL => s.cbl = value,
            r if r == OUTPUT_SD + reg::sd::BDPL => s.bdl = s.bdl & !0xFFFF_FFFF | u64::from(value),
            r if r == OUTPUT_SD + reg::sd::BDPU => s.bdl = s.bdl & 0xFFFF_FFFF | u64::from(value) << 32,
            r if r == INPUT_SD + reg::sd::CTL => {
                if value & reg::sd::CTL_RESET != 0 {
                    s.input.lpib = 0;
                }
                if value & reg::sd::CTL_RUN != 0 && s.input.ctl & reg::sd::CTL_RUN == 0 {
                    // The ADC must have the stream's tag and format, and
                    // the pin its input on.
                    let tag = (value >> reg::sd::CTL_TAG_SHIFT) as u8 & 0xF;
                    let fmt = s.input.fmt;
                    let adc = s.nodes.iter().position(|n| widget::kind(n.caps) == widget::INPUT && n.stream == Some(tag) && n.format == Some(fmt));
                    assert!(adc.is_some(), "no ADC on tag {tag} in format {fmt:#x}");
                    assert!(s.nodes.iter().any(|n| widget::kind(n.caps) == widget::PIN && n.pin_control & verb::PIN_IN as u8 != 0), "no pin's input on");
                }
                s.input.ctl = value;
            }
            r if r == INPUT_SD + reg::sd::CBL => s.input.cbl = value,
            r if r == INPUT_SD + reg::sd::BDPL => s.input.bdl = s.input.bdl & !0xFFFF_FFFF | u64::from(value),
            r if r == INPUT_SD + reg::sd::BDPU => s.input.bdl = s.input.bdl & 0xFFFF_FFFF | u64::from(value) << 32,
            _ => panic!("a 32-bit write of {register:#x}"),
        }
    }

    fn ticks(&mut self) -> u64 {
        self.0.borrow().time
    }

    fn pause(&mut self) {
        let mut s = self.0.borrow_mut();
        s.time += 1;
        if s.reset_at.is_some_and(|at| s.time >= at) {
            s.reset_at = None;
            s.gctl = reg::GCTL_RUN;
            s.statests = 1; // codec 0
        }
        s.play();
        s.record();
    }
}

fn caps(kind: u32, extra: u32) -> u32 {
    kind << 20 | extra
}

/// QEMU's hda-output: the root (0), the audio function group (1), a
/// DAC with an output amp (2), a line-out pin connected to it (3).
fn qemu_output() -> Vec<Node> {
    vec![
        Node { children: (1, 1), ..Node::default() },
        Node { children: (2, 2), group_type: 1, ..Node::default() },
        Node { caps: caps(widget::OUTPUT, 1 | 4), out_amp_caps: 0x4A, ..Node::default() },
        Node { caps: caps(widget::PIN, 1 << 8), pin_caps: 1 << 4, connections: [2, 0, 0, 0], connection_count: 1, ..Node::default() },
    ]
}

/// A codec with more on the way: a modem group first (skipped), then
/// in the audio group an input pin (5), a pin with nothing connected
/// (6), and a headphone pin (7) through a selector (8) to a mixer (9)
/// whose second input is the DAC (4).
fn mixer_codec() -> Vec<Node> {
    let mut nodes = vec![Node::default(); 10];
    nodes[0].children = (1, 2);
    nodes[1].group_type = 2; // modem
    nodes[2].group_type = 1;
    nodes[2].children = (4, 6);
    nodes[4].caps = caps(widget::OUTPUT, 1);
    nodes[5] = Node { caps: caps(widget::PIN, 1 << 8), pin_caps: 1 << 5, ..Node::default() };
    nodes[6] = Node { caps: caps(widget::PIN, 1 << 8), pin_caps: 1 << 4, config: 1 << 30, connections: [4, 0, 0, 0], connection_count: 1, ..Node::default() };
    nodes[7] = Node { caps: caps(widget::PIN, 1 << 8 | 4), pin_caps: 1 << 4, out_amp_caps: 0x1F, connections: [8, 0, 0, 0], connection_count: 1, ..Node::default() };
    nodes[8] = Node { caps: caps(widget::SELECTOR, 1 << 8), connections: [9, 0, 0, 0], connection_count: 1, ..Node::default() };
    nodes[9] = Node { caps: caps(widget::MIXER, 1 << 8 | 2), connections: [5, 4, 0, 0], connection_count: 2, ..Node::default() };
    nodes
}

fn machine(nodes: Vec<Node>, pages: usize) -> Sim {
    Sim(Rc::new(RefCell::new(State {
        parts: 1,
        burst: 1,
        held: 0,
        fill: 0,
        gctl: reg::GCTL_RUN,
        reset_delay: 3,
        reset_at: None,
        statests: 1,
        icoi: 0,
        icii: 0,
        icis: 0,
        nodes,
        commands: Vec::new(),
        ctl: 0,
        lpib: 0,
        cbl: 1,
        lvi: 0,
        fmt: 0,
        bdl: PHYSICAL,
        memory: vec![0; pages * PAGE],
        played: Vec::new(),
        time: 0,
        mute_codec: false,
        input: Stream::default(),
        heard: 0,
        intctl: 0,
        fifos: QEMU_FIFOS,
        eld: None,
    })))
}

/// QEMU's hda-micro: as hda-output (DAC 2 to a speaker pin 3), and an
/// ADC (4) with an input amp, connected to a microphone pin (5).
fn qemu_micro() -> Vec<Node> {
    let mut nodes = qemu_output();
    nodes[1].children = (2, 4);
    nodes.push(Node { caps: caps(widget::INPUT, 1 << 8 | 2), connections: [5, 0, 0, 0], connection_count: 1, ..Node::default() });
    nodes.push(Node { caps: caps(widget::PIN, 0), pin_caps: 1 << 5, ..Node::default() });
    nodes
}

/// A player with a way in: the memory's first `output` pages for the
/// output ring, the rest for the input's.
fn player_with_input(sim: &Sim, output: usize) -> Result<Player<Sim>, Failure> {
    let (base, size) = {
        let mut s = sim.0.borrow_mut();
        (s.memory.as_mut_ptr(), s.memory.len())
    };
    // SAFETY: as for `player`.
    let (out, input) = unsafe { Dma::new(base, PHYSICAL, size) }.split(output);
    Player::with_input(sim.clone(), out, Some(input)).map(known)
}

/// The tests' cards have been measured already (bug 9): their figures
/// are a known card's. `the_first_sound_on_a_card_not_measured_...`
/// tests the first.
fn known(mut p: Player<Sim>) -> Player<Sim> {
    p.card_known = true;
    p.plain_start = true;
    p
}

/// Takes for `ticks` ticks, one take a tick into a buffer of `piece`
/// bytes, and returns all that was taken.
fn take_for(p: &mut Player<Sim>, ticks: usize, piece: usize) -> Vec<u8> {
    let mut all = Vec::new();
    let mut buffer = vec![0u8; piece];
    for _ in 0..ticks {
        p.controller.bus().pause();
        let n = p.take(&mut buffer).unwrap();
        all.extend_from_slice(&buffer[..n]);
    }
    all
}

#[test]
fn the_way_in_on_qemu_s_micro_codec_is_pin_5_to_adc_4() {
    let sim = machine(qemu_micro(), 8);
    let mut c = Controller::start(sim.clone()).unwrap();
    let path = c.find_output().unwrap();
    assert_eq!((path.dac, path.pin), (2, 3), "the way out as before");
    let way = c.find_input().unwrap();
    assert_eq!((way.codec, way.group, way.adc, way.pin), (0, 1, 4, 5));
    assert_eq!(&way.between[..way.between_count], &[(4, 0)]);
    c.open_input(&way, INPUT_TAG, 0x0010).unwrap();
    let s = sim.0.borrow();
    let adc = s.nodes[4];
    assert_eq!((adc.stream, adc.format, adc.power, adc.chosen), (Some(INPUT_TAG), Some(0x0010), Some(0), Some(0)));
    assert_eq!(adc.in_amp, Some(1 << 14 | 3 << 12), "the ADC's input from the pin unmuted");
    assert_eq!(s.nodes[5].pin_control, 0x20, "the pin's input on");
}

#[test]
fn a_codec_with_no_way_in_says_so() {
    // hda-output has no ADC; the mixer codec has an input pin, but no
    // ADC behind it.
    for nodes in [qemu_output(), mixer_codec()] {
        let sim = machine(nodes, 8);
        let mut c = Controller::start(sim).unwrap();
        assert_eq!(c.find_input(), Err(Failure::NoInput));
    }
    // And a player is made all the same, without a recorder.
    let sim = machine(qemu_output(), 1 + 4 + 1 + 4);
    let mut p = player_with_input(&sim, 5).unwrap();
    assert!(p.recorder.is_none());
    assert_eq!(p.record(format(22_050, 1).unwrap()), Err(Failure::NoInput));
}

/// What the microphone hears is taken in order, byte for byte, at the
/// rate - however the takes fall against the ring's end.
#[test]
fn what_is_recorded_is_taken_in_order() {
    let sim = machine(qemu_micro(), 1 + 8 + 1 + 8);
    let mut p = player_with_input(&sim, 9).unwrap();
    assert_eq!(p.recorder.as_ref().unwrap().size(), 8 * PAGE as u32);
    p.record(format(44_100, 2).unwrap()).unwrap();
    // 1000 bytes a take, under the 1764 a tick: it falls behind, then
    // catches up with bigger takes.
    let mut all = take_for(&mut p, 30, 1000);
    all.extend(take_for(&mut p, 30, 8000));
    let (recorded, lost) = p.record_stop().unwrap();
    assert_eq!(lost, 0);
    assert_eq!(recorded, 60 * 1764, "a tick's worth a tick");
    assert!(all.len() as u64 >= recorded - 4, "all of it taken: {} of {recorded}", all.len());
    assert!(all.iter().enumerate().all(|(n, &b)| b == heard(n as u64)), "in order, as heard");
    // Stopped: no more.
    sim.0.borrow_mut().heard = 0;
    assert!(take_for(&mut p, 5, 8000).len() <= 4);
    assert_eq!(sim.0.borrow().heard, 0);
}

/// Not taken for longer than the ring holds: the oldest is given up and
/// counted, and what is taken after stays in order - no ring-old sound.
#[test]
fn taken_too_late_the_oldest_is_lost_and_counted() {
    let sim = machine(qemu_micro(), 1 + 4 + 1 + 4); // 16 KiB rings
    let mut p = player_with_input(&sim, 5).unwrap();
    p.record(format(44_100, 2).unwrap()).unwrap();
    for _ in 0..9 {
        // 9 ticks are 15876 bytes: past the ring less an eighth.
        p.controller.bus().pause();
        p.record_poll().unwrap();
    }
    let mut buffer = vec![0u8; 16384];
    let n = p.take(&mut buffer).unwrap();
    let (recorded, lost) = p.record_stop().unwrap();
    assert!(lost > 0, "nothing counted lost");
    // Taken in multiples of 8 bytes (sound-7): 15876 recorded leaves 4
    // for the next take.
    let left = recorded - lost - n as u64;
    assert!(left < 8, "each byte taken, lost, or (under 8) left for the next take: {left} left");
    assert!(lost % 8 == 0 && n % 8 == 0, "lost and taken in whole frames of any format");
    assert!(buffer[..n].iter().enumerate().all(|(k, &b)| b == heard(lost + k as u64)), "what is taken follows on from what was lost");
}

/// Playing and recording at once, each its own stream on one
/// controller.
#[test]
fn it_plays_and_records_at_once() {
    let sim = machine(qemu_micro(), 1 + 8 + 1 + 8);
    // Fed four times a tick: the 10 ms lead is a tick (k239-lead-1).
    sim.0.borrow_mut().parts = 4;
    let mut p = player_with_input(&sim, 9).unwrap();
    p.start(format(44_100, 2).unwrap()).unwrap();
    p.record(format(22_050, 1).unwrap()).unwrap();
    let sound = vec![0x5Au8; 20_000];
    let mut fed = 0;
    let mut taken = Vec::new();
    let mut buffer = vec![0u8; 4096];
    for _ in 0..160 {
        fed += p.feed(&sound[fed..]);
        p.poll().unwrap();
        p.controller.bus().pause();
        let n = p.take(&mut buffer).unwrap();
        taken.extend_from_slice(&buffer[..n]);
    }
    assert!(sim.0.borrow().played[..20_000].iter().all(|&b| b == 0x5A), "played");
    // 22.05 kHz mono: 441 bytes a tick (110 a quarter), 40 ticks.
    assert!(taken.len() >= 160 * 110 - 4 && taken.iter().enumerate().all(|(n, &b)| b == heard(n as u64)), "recorded");
}

/// A player whose controller interrupts at each segment, as the driver
/// sets it up with MSI (K239): its lead is two segments and the FIFO.
fn interrupting(sim: &Sim) -> Player<Sim> {
    let mut p = player(sim).unwrap();
    p.controller.interrupts();
    p
}

/// Both positions together (K242's line-up), only while both streams
/// run; and where each take begins.
#[test]
fn both_positions_are_read_together() {
    let sim = machine(qemu_micro(), 1 + 8 + 1 + 8);
    sim.0.borrow_mut().parts = 4;
    let mut p = player_with_input(&sim, 9).unwrap();
    assert_eq!(p.positions().unwrap(), None);
    p.record(format(22_050, 1).unwrap()).unwrap();
    assert_eq!(p.positions().unwrap(), None, "not playing");
    p.start(format(44_100, 2).unwrap()).unwrap();
    let sound = vec![0x5Au8; 20_000];
    let mut fed = 0;
    let mut buffer = vec![0u8; 4096];
    let mut last = (0, 0);
    for _ in 0..40 {
        fed += p.feed(&sound[fed..]);
        p.poll().unwrap();
        p.controller.bus().pause();
        let (captured, played) = p.positions().unwrap().expect("both run");
        assert_eq!((captured, played), (p.recorder.as_ref().unwrap().recorded(), p.ring().played));
        assert!(captured > last.0 && played > last.1, "both move on");
        last = (captured, played);
        let before = p.recorder.as_ref().unwrap().taken();
        let n = p.take(&mut buffer).unwrap();
        assert_eq!(p.recorder.as_ref().unwrap().taken(), before + n as u64);
    }
    // 44.1 kHz stereo is four times 22.05 kHz mono's bytes.
    assert!(last.1.abs_diff(4 * last.0) <= 4 * 441, "{last:?}");
    p.stop().unwrap();
    assert_eq!(p.positions().unwrap(), None, "stopped");
}

fn player(sim: &Sim) -> Result<Player<Sim>, Failure> {
    let (base, size) = {
        let mut s = sim.0.borrow_mut();
        (s.memory.as_mut_ptr(), s.memory.len())
    };
    // SAFETY: the Vec stays alive (never resized) as long as the Sim,
    // which the Player holds.
    let dma = unsafe { Dma::new(base, PHYSICAL, size) };
    Player::new(sim.clone(), dma).map(known)
}

/// The same, a card not measured yet: as at boot.
fn fresh_player(sim: &Sim) -> Result<Player<Sim>, Failure> {
    let (base, size) = {
        let mut s = sim.0.borrow_mut();
        (s.memory.as_mut_ptr(), s.memory.len())
    };
    // SAFETY: as for `player`.
    let dma = unsafe { Dma::new(base, PHYSICAL, size) };
    Player::new(sim.clone(), dma)
}

#[test]
fn a_format_word_says_its_bytes_a_second() {
    assert_eq!(bytes_per_second(format(44_100, 2).unwrap()), Some(176_400));
    assert_eq!(bytes_per_second(format(22_050, 1).unwrap()), Some(44_100));
    assert_eq!(bytes_per_second(format(96_000, 2).unwrap()), Some(384_000));
    assert_eq!(bytes_per_second(format(8_000, 1).unwrap()), Some(16_000));
}

#[test]
fn formats_are_the_words_the_standard_gives() {
    assert_eq!(format(48_000, 2), Some(0x0011));
    assert_eq!(format(44_100, 2), Some(0x4011));
    assert_eq!(format(44_100, 1), Some(0x4010));
    assert_eq!(format(8_000, 1), Some(0x0510));
    assert_eq!(format(11_025, 2), None);
    assert_eq!(format(48_000, 3), None);
    // K242: 24 and 32 bits, in 32-bit containers.
    assert_eq!(format_bits(48_000, 2, 24), Some(0x0031));
    assert_eq!(format_bits(48_000, 2, 32), Some(0x0041));
    assert_eq!(format_bits(48_000, 2, 20), None);
    assert_eq!(bytes_per_second(0x0011), Some(192_000));
    assert_eq!(bytes_per_second(0x0031), Some(384_000));
    assert_eq!(bytes_per_second(0x0041), Some(384_000));
    assert_eq!(bytes_per_second(0x0021), None, "20 bits: not made here");
}

#[test]
fn the_controller_is_reset_and_its_codec_found() {
    let sim = machine(qemu_output(), 8);
    let c = Controller::start(sim.clone()).unwrap();
    assert_eq!(c.codecs, 1);
    assert_eq!(c.version, (1, 0));
    assert!(sim.0.borrow().time >= 3, "it waited for the link");
    // No codec: said so.
    let sim = machine(qemu_output(), 8);
    sim.0.borrow_mut().reset_delay = 1000;
    assert_eq!(Controller::start(sim).err(), Some(Failure::Reset));
}

#[test]
fn the_way_out_on_qemu_s_codec_is_dac_2_to_pin_3() {
    let sim = machine(qemu_output(), 8);
    let mut c = Controller::start(sim.clone()).unwrap();
    let path = c.find_output().unwrap();
    assert_eq!((path.codec, path.group, path.dac, path.pin), (0, 1, 2, 3));
    assert_eq!(&path.between[..path.between_count], &[(3, 0)]);
    c.open(&path, 1, 0x4011).unwrap();
    let s = sim.0.borrow();
    let dac = s.nodes[2];
    assert_eq!((dac.stream, dac.format, dac.power), (Some(1), Some(0x4011), Some(0)));
    assert_eq!(dac.out_amp, Some(1 << 15 | 3 << 12 | 0x4A), "unmuted, at 0 dB");
    assert_eq!((s.nodes[3].pin_control, s.nodes[3].eapd), (0x40, 0x02));
}

#[test]
fn the_way_out_is_found_through_a_selector_and_a_mixer() {
    let sim = machine(mixer_codec(), 8);
    let mut c = Controller::start(sim.clone()).unwrap();
    let path = c.find_output().unwrap();
    assert_eq!((path.group, path.dac, path.pin), (2, 4, 7), "the input pin and the unconnected one passed over");
    assert_eq!(&path.between[..path.between_count], &[(7, 0), (8, 0), (9, 1)]);
    c.open(&path, 1, 0x0011).unwrap();
    let s = sim.0.borrow();
    assert_eq!(s.nodes[9].chosen, Some(1));
    assert_eq!(s.nodes[9].in_amp, Some(1 << 14 | 3 << 12 | 1 << 8), "the mixer's input from the DAC unmuted");
    assert_eq!(s.nodes[7].out_amp, Some(1 << 15 | 3 << 12 | 0x1F));
}

/// K241: the quirk table's pin configurations come before the codec's
/// own. Pin 6 says "nothing connected" and is passed over; a quirk for
/// this codec that says it is a speaker makes it the way out.
#[test]
fn a_quirk_puts_a_pin_back_that_the_codec_said_was_not_there() {
    static FIXED: &[quirks::Quirk] = &[quirks::Quirk { id: 0x10EC_0001, name: "a test codec", pins: &[(6, 0x9017_0110)], only_16_bits: false, note: "pin 6 is the speaker", ..quirks::NONE }];
    let mut nodes = mixer_codec();
    nodes[0].vendor = 0x10EC_0001;
    let sim = machine(nodes.clone(), 8);
    let mut c = Controller::start(sim.clone()).unwrap();
    assert_eq!(c.find_output().unwrap().pin, 7, "without the quirk");
    c.quirks = FIXED;
    assert_eq!(c.quirk(0).map(|q| q.name), Some("a test codec"));
    let path = c.find_output().unwrap();
    assert_eq!((path.dac, path.pin), (4, 6), "the pin the quirk says is a speaker");
    // Another codec: the quirk is not its.
    nodes[0].vendor = 0x10EC_0002;
    let mut c = Controller::start(machine(nodes, 8)).unwrap();
    c.quirks = FIXED;
    assert_eq!((c.quirk(0), c.find_output().unwrap().pin), (None, 7));
}

/// k241-codecs-1: an entry's amplifiers are turned on when the path
/// opens - EAPD on the pins it names that have one (not on a pin
/// without, nor on what is not a pin), GPIO on the function group - and
/// a machine's entry (by the group's subsystem id) comes before its
/// codec's. An entry for every pin turns on each pin that has an EAPD.
#[test]
fn an_entrys_amplifiers_are_turned_on() {
    static TABLE: &[quirks::Quirk] = &[
        quirks::Quirk { id: 0x10EC_0001, name: "codec", eapd: &[5, 6, 9], note: "EAPD", ..quirks::NONE },
        quirks::Quirk { id: 0x10EC_0001, subsystem: 0x1028_0123, name: "machine", gpio: Some(quirks::Gpio { mask: 0x03, direction: 0x01, data: 0x01 }), note: "GPIO", ..quirks::NONE },
        quirks::Quirk { id: 0x14F1_0001, name: "every pin", eapd_all: true, note: "EAPD on all", ..quirks::NONE },
    ];
    let codec = |vendor: u32, subsystem: u32| {
        let mut nodes = mixer_codec();
        nodes[0].vendor = vendor;
        nodes[2].subsystem = subsystem;
        nodes[5].pin_caps |= verb::PIN_CAP_EAPD;
        nodes[9].pin_caps |= verb::PIN_CAP_EAPD; // a mixer: not a pin, whatever it says
        let sim = machine(nodes, 8);
        let mut c = Controller::start(sim.clone()).unwrap();
        c.quirks = TABLE;
        let path = c.find_output().unwrap();
        c.open(&path, 1, 0x0011).unwrap();
        (sim, c.ids(0))
    };
    let (sim, ids) = codec(0x10EC_0001, 0x1028_0999);
    assert_eq!(ids, Some((0x10EC_0001, 0x1028_0999)));
    {
        let s = sim.0.borrow();
        let eapd: Vec<u8> = s.nodes.iter().map(|n| n.eapd).collect();
        assert_eq!((eapd[5], eapd[6], eapd[7], eapd[9]), (verb::EAPD, 0, verb::EAPD, 0), "the path's pin and pin 5 only");
        assert_eq!(s.nodes[2].gpio, (None, None, None), "the codec's entry has no GPIO");
    }
    let (sim, _) = codec(0x10EC_0001, 0x1028_0123);
    {
        let s = sim.0.borrow();
        assert_eq!(s.nodes[2].gpio, (Some(0x03), Some(0x01), Some(0x01)), "the machine's entry: its GPIO");
        assert_eq!(s.nodes[5].eapd, 0, "the machine's entry names no EAPD pin");
    }
    let (sim, _) = codec(0x14F1_0001, 0);
    {
        let s = sim.0.borrow();
        assert_eq!((s.nodes[5].eapd, s.nodes[6].eapd, s.nodes[7].eapd, s.nodes[9].eapd), (verb::EAPD, 0, verb::EAPD, 0), "every pin with an EAPD");
    }
    // No entry: only the path's own pin, as before.
    let (sim, _) = codec(0x10EC_0002, 0);
    let s = sim.0.borrow();
    assert_eq!((s.nodes[5].eapd, s.nodes[7].eapd), (0, verb::EAPD));
}

/// k241-codecs-1: a codec's ids are asked once - the quirk table is
/// looked at for every pin, and each look is not four commands more.
#[test]
fn a_codecs_ids_are_asked_once() {
    let mut nodes = mixer_codec();
    nodes[2].subsystem = 0x17AA_2233;
    let sim = machine(nodes, 8);
    let mut c = Controller::start(sim.clone()).unwrap();
    assert_eq!(c.ids(0), Some((0, 0x17AA_2233)));
    let before = sim.0.borrow().commands.len();
    assert_eq!(c.ids(0), Some((0, 0x17AA_2233)));
    let _ = c.quirk(0);
    assert_eq!(sim.0.borrow().commands.len(), before, "nothing asked again");
}

/// K242: the DAC's sample sizes, from its SUPPORTED_PCM - or its
/// group's when it says none - and a quirk that keeps it at 16.
#[test]
fn the_dacs_sample_sizes_are_read() {
    let mut nodes = qemu_output();
    let mut bits = |dac_pcm: u32, group_pcm: u32, only_16: bool| {
        static SIXTEEN: &[quirks::Quirk] = &[quirks::Quirk { id: 0x1234_5678, name: "16 only", pins: &[], only_16_bits: true, note: "plays 24 bits as noise", ..quirks::NONE }];
        nodes[0].vendor = 0x1234_5678;
        nodes[2].pcm = dac_pcm;
        nodes[1].pcm = group_pcm;
        let mut c = Controller::start(machine(nodes.clone(), 8)).unwrap();
        if only_16 {
            c.quirks = SIXTEEN;
        }
        let path = c.find_output().unwrap();
        c.dac_bits(&path)
    };
    assert_eq!(bits(1 << 17, 0, false), 16, "16 bits only (QEMU's)");
    assert_eq!(bits(1 << 17 | 1 << 19, 0, false), 24);
    assert_eq!(bits(1 << 17 | 1 << 19 | 1 << 20, 0, false), 32);
    assert_eq!(bits(0, 1 << 17 | 1 << 20, false), 32, "the group's, when the DAC says none");
    assert_eq!(bits(1 << 20, 0, true), 16, "kept at 16 by its quirk");
}

/// sound-7: the ADC's sizes, read as the DAC's are; QEMU's micro codec
/// says 16 only.
#[test]
fn the_adcs_sample_sizes_are_read() {
    let mut nodes = qemu_micro();
    let mut bits = |adc_pcm: u32, group_pcm: u32, only_16: bool| {
        static SIXTEEN: &[quirks::Quirk] = &[quirks::Quirk { id: 0x1234_5678, name: "16 only", pins: &[], only_16_bits: true, note: "records 24 bits as noise", ..quirks::NONE }];
        nodes[0].vendor = 0x1234_5678;
        nodes[4].pcm = adc_pcm;
        nodes[1].pcm = group_pcm;
        let mut c = Controller::start(machine(nodes.clone(), 8)).unwrap();
        if only_16 {
            c.quirks = SIXTEEN;
        }
        let way = c.find_input().unwrap();
        c.adc_bits(&way)
    };
    assert_eq!(bits(1 << 17, 0, false), 16, "16 bits only (QEMU's)");
    assert_eq!(bits(1 << 17 | 1 << 18, 0, false), 16, "20 bits is used at 16");
    assert_eq!(bits(1 << 17 | 1 << 19, 0, false), 24);
    assert_eq!(bits(1 << 17 | 1 << 19 | 1 << 20, 0, false), 32);
    assert_eq!(bits(0, 1 << 17 | 1 << 19, false), 24, "the group's, when the ADC says none");
    assert_eq!(bits(1 << 19, 0, true), 16, "kept at 16 by its quirk");
}

#[test]
fn a_codec_that_does_not_answer_is_an_error_not_a_hang() {
    let sim = machine(qemu_output(), 8);
    let mut c = Controller::start(sim.clone()).unwrap();
    sim.0.borrow_mut().mute_codec = true;
    assert_eq!(c.find_output(), Err(Failure::NoAnswer));
}

/// Samples fed in pieces as room allows come out of the controller in
/// order, whole, at the rate; then silence.
#[test]
fn what_is_fed_is_played_in_order_then_silence() {
    let sim = machine(qemu_output(), 1 + 8); // the BDL and 8 buffers: 32 KiB
    // Fed four times a tick: the 10 ms lead is a tick (k239-lead-1).
    sim.0.borrow_mut().parts = 4;
    let mut p = player(&sim).unwrap();
    p.start(format(44_100, 2).unwrap()).unwrap();
    let sound: Vec<u8> = (0..100_000u32).map(|i| (i * 7 + i / 300) as u8).collect();
    let mut fed = 0;
    let mut ticks = 0;
    while fed < sound.len() || p.pending() > 0 {
        fed += p.feed(&sound[fed..]);
        p.poll().unwrap();
        p.controller.bus().pause();
        ticks += 1;
        assert!(ticks < 4000, "it never finished");
    }
    assert!(p.ring().played >= sound.len() as u64, "nothing pending means all of it played");
    // The silence after it is not waited for: pending stays 0.
    for _ in 0..20 {
        p.poll().unwrap();
        p.controller.bus().pause();
        assert_eq!(p.pending(), 0);
    }
    let played = sim.0.borrow().played.clone();
    assert!(played.len() >= sound.len());
    assert!(played[..sound.len()] == sound[..], "the samples came out as they went in");
    // 100000 bytes at 176400 a second: 57 ticks (228 quarters), a few
    // more to start.
    assert!((227..240).contains(&ticks), "{ticks} quarter ticks");
    assert_eq!(p.underruns, 0, "fed four times a tick, the 10 ms lead holds");
}

/// Fed too slowly: the controller plays silence, never a ring-old
/// sound, and what comes later is played after it, whole.
#[test]
fn starved_it_plays_silence_and_then_what_comes() {
    // 64 KiB, as the driver has: a quarter of it is 16 KiB of silence,
    // which the old padding put in front of what came next.
    let sim = machine(qemu_output(), 1 + 16);
    let mut p = player(&sim).unwrap();
    p.start(format(44_100, 2).unwrap()).unwrap();
    let first = vec![0x11u8; 1500];
    assert_eq!(p.feed(&first), 1500);
    // Too little to start on its own: nothing plays until it is begun.
    for _ in 0..3 {
        p.poll().unwrap();
        p.controller.bus().pause();
    }
    assert!(sim.0.borrow().played.is_empty(), "started with too little in the ring");
    p.begin();
    for _ in 0..30 {
        p.poll().unwrap();
        p.controller.bus().pause();
    }
    let second = vec![0x22u8; 1500];
    let fed_at = sim.0.borrow().played.len();
    assert_eq!(p.feed(&second), 1500);
    for _ in 0..30 {
        p.poll().unwrap();
        p.controller.bus().pause();
    }
    let played = sim.0.borrow().played.clone();
    assert!(played[..1500].iter().all(|&b| b == 0x11));
    let gap = &played[1500..];
    let start = gap.iter().position(|&b| b != 0).expect("the second sound was played");
    assert!(start > 0, "silence between them");
    assert!(gap[start..start + 1500].iter().all(|&b| b == 0x22), "the second sound whole");
    assert!(gap[start + 1500..].iter().all(|&b| b == 0), "then silence, not the ring again");
    // Once fed, the second sound waits only for the segment it is put
    // ahead of the controller (AHEAD_OF_CONTROLLER, 1 KiB) and the tick
    // the simulated controller plays at once - not a quarter of the
    // ring, nor (K239) three ticks of silence kept ahead.
    let waited = 1500 + start - fed_at;
    assert!(waited <= 4 * 1764, "it was heard {waited} bytes after it was fed");
}

/// Fed as the driver feeds it (audio-r4-1; audio-k239-k242-1's pace):
/// the mixer's 2.5 ms blocks (480 bytes at 48 kHz stereo), each as room
/// comes within the lead (two 512-byte segments and the FIFO: 1280
/// bytes), the next one coming after the controller has read on - so
/// each piece is fed with the controller less than a segment behind
/// what was fed before. All of it is played as it was fed: no silence
/// between the pieces, no underrun. Before audio-r4-1 every piece was
/// moved a segment past the controller (64 bytes of silence before
/// each), and no underrun was counted: round 4's audio64-test heard
/// every tone about 8% longer and lower.
#[test]
fn blocks_fed_at_the_cards_pace_are_played_without_gaps() {
    let sim = machine(qemu_output(), 1 + 16);
    // 480 bytes (2.5 ms) played per pause: one of the mixer's blocks.
    sim.0.borrow_mut().parts = 4;
    let mut p = interrupting(&sim);
    p.start(format(48_000, 2).unwrap()).unwrap();
    assert_eq!(p.read_ahead(), u32::from(QEMU_FIFOS));
    assert_eq!((p.segment(), p.lead()), (512, 1280));
    let sound: Vec<u8> = (0..96_000u32).map(|i| (i * 7 + i / 300) as u8 | 1).collect();
    for block in sound.chunks(480) {
        let mut done = 0;
        while done < block.len() {
            done += p.feed(&block[done..]);
            p.poll().unwrap();
            if done < block.len() {
                p.controller.bus().pause();
            }
        }
        // The answer to the mixer, its next block: the card reads on.
        p.controller.bus().pause();
    }
    p.begin();
    for _ in 0..10 {
        p.poll().unwrap();
        p.controller.bus().pause();
    }
    let played = sim.0.borrow().played.clone();
    let start = played.iter().position(|&b| b != 0).expect("something was played");
    assert_eq!(start, 0, "the stream started with the sound");
    let gaps = played[..sound.len()].iter().filter(|&&b| b == 0).count();
    assert_eq!(gaps, 0, "{gaps} bytes of silence inside the sound");
    assert!(played[..sound.len()] == sound[..], "the samples came out as they went in");
    assert_eq!(p.underruns, 0);
}

/// The feeding fell behind to within the controller's FIFO, though not
/// past what was fed (audio-r4-1): what comes next goes a segment past
/// the controller, and it counts as an underrun - the controller may
/// have read all that was fed - so the lead grows. 100 bytes ahead, and
/// exactly the FIFO's 256 (it may have read to the end of them).
#[test]
fn feeding_within_the_fifo_of_the_controller_is_an_underrun() {
    for left in [100u64, u64::from(QEMU_FIFOS)] {
        let sim = machine(qemu_output(), 1 + 16);
        sim.0.borrow_mut().parts = 4;
        let mut p = interrupting(&sim);
        p.start(format(48_000, 2).unwrap()).unwrap();
        let lead = p.lead();
        // Past the start's grace (100 ms), steadily: 2.5 ms blocks.
        let steady = vec![0x11u8; 480];
        for _ in 0..80 {
            let mut done = 0;
            while done < steady.len() {
                done += p.feed(&steady[done..]);
                p.poll().unwrap();
                if done < steady.len() {
                    p.controller.bus().pause();
                }
            }
            p.controller.bus().pause();
        }
        assert_eq!(p.underruns, 0);
        // A little more, then a pause: `left` bytes ahead of the
        // controller, within its FIFO, not yet past what was fed.
        p.poll().unwrap();
        assert_eq!(p.pending(), 480);
        let more = vec![0x22u8; left as usize];
        assert_eq!(p.feed(&more), more.len());
        p.poll().unwrap();
        p.controller.bus().pause();
        p.poll().unwrap();
        assert_eq!(p.pending(), left);
        let fed_at = sim.0.borrow().played.len();
        let next = vec![0x33u8; 480];
        assert_eq!(p.feed(&next), 480);
        assert_eq!(p.underruns, 1, "fed {left} bytes ahead, within the FIFO: an underrun");
        assert_eq!(p.lead(), lead + bytes_for(LEAD_STEP_MS, 192_000));
        p.begin();
        for _ in 0..10 {
            p.poll().unwrap();
            p.controller.bus().pause();
        }
        let played = sim.0.borrow().played.clone();
        let after = &played[fed_at..];
        let left = left as usize;
        assert!(after[..left].iter().all(|&b| b == 0x22), "what was fed before is played");
        let at = after.iter().position(|&b| b == 0x33).expect("the next piece was played");
        assert_eq!(at, p.segment() as usize, "a segment past the controller");
        assert!(after[left..at].iter().all(|&b| b == 0), "silence between");
    }
}

/// A controller whose FIFOS says more than a segment is taken at a
/// segment (audio-r4-1) - the format's (audio-k239-k242-1: 512 bytes at
/// 48 kHz stereo 16-bit); one that says none, at none.
#[test]
fn the_fifo_is_read_at_start_and_kept_within_a_segment() {
    for (fifos, expected) in [(0u16, 0u32), (64, 64), (1024, 512), (0xFFFF, 512)] {
        let sim = machine(qemu_output(), 1 + 16);
        sim.0.borrow_mut().fifos = fifos;
        let mut p = player(&sim).unwrap();
        assert_eq!(p.read_ahead(), AHEAD_OF_CONTROLLER, "a quarter page until the format is set");
        p.start(format(48_000, 2).unwrap()).unwrap();
        assert_eq!(p.read_ahead(), expected, "FIFOS {fifos:#x}");
    }
}

/// audio-k239-k242-1: a segment is the smallest power of two of 128
/// bytes to a page that holds 2.5 ms, and the ring at most 256 of them.
#[test]
fn a_segment_is_about_two_and_a_half_milliseconds() {
    let ring = 16 * PAGE as u32;
    // 48 kHz stereo 16-bit: 480 bytes, so 512 (2.67 ms); 32-bit: 1024.
    assert_eq!(segment_for(192_000, ring), 512);
    assert_eq!(segment_for(384_000, ring), 1024);
    // 44.1 kHz stereo 16-bit: 441, so 512 (2.9 ms).
    assert_eq!(segment_for(176_400, ring), 512);
    // 7.1 at 48 kHz, 32-bit: 3840 bytes, so a page - the most.
    assert_eq!(segment_for(1_536_000, ring), 4096);
    assert_eq!(segment_for(10_000_000, ring), 4096);
    // 8 kHz mono: 40 bytes - but 128 would be 512 entries in 64 KiB.
    assert_eq!(segment_for(16_000, ring), 256);
    assert_eq!(segment_for(16_000, 4 * PAGE as u32), 128);
}

/// audio-k239-k242-1: the lead is two segments and the FIFO on a
/// controller that interrupts - 1280 bytes (6.7 ms) on QEMU at 48 kHz
/// stereo 16-bit, 2304 (6 ms) at 32-bit - and a tick, a segment and the
/// FIFO on one that is polled; under LEAD_MS at the mixer's rate.
#[test]
fn the_lead_is_what_the_card_needs() {
    let sim = machine(qemu_output(), 1 + 16);
    let mut p = interrupting(&sim);
    p.start(format(48_000, 2).unwrap()).unwrap();
    assert_eq!(p.lead(), 2 * 512 + 256);
    p.start(format_bits(48_000, 2, 32).unwrap()).unwrap();
    assert_eq!(p.lead(), 2 * 1024 + 256);
    // A FIFO as long as a segment: 3 segments, still within LEAD_MS.
    sim.0.borrow_mut().fifos = 512;
    p.start(format(48_000, 2).unwrap()).unwrap();
    assert_eq!(p.lead(), 3 * 512);
    assert!(p.lead() <= bytes_for(LEAD_MS, 192_000));
    // 8 kHz mono, 16-bit: 16000 bytes a second, 256-byte segments (the
    // BDL's 256 entries over 64 KiB): two of them and the FIFO, 48 ms -
    // not held to LEAD_MS, which would be less than a segment.
    sim.0.borrow_mut().fifos = 256;
    p.start(format(8_000, 1).unwrap()).unwrap();
    assert_eq!(p.lead(), 2 * 256 + 256);
    // Polled: a tick (1920), a segment, the FIFO.
    let sim = machine(qemu_output(), 1 + 16);
    let mut p = player(&sim).unwrap();
    p.start(format(48_000, 2).unwrap()).unwrap();
    assert_eq!(p.lead(), 1920 + 512 + 256);
}

#[test]
fn the_ring_counts_what_is_played_round_its_end() {
    let mut ring = Ring::new(1000);
    ring.written = 900;
    assert_eq!(ring.room(), 875 - 900_u32.min(875));
    ring.advance(600);
    assert_eq!(ring.played, 600);
    ring.advance(100); // round the end
    assert_eq!(ring.played, 1100);
    assert!(ring.drained());
    assert_eq!(ring.at(), 900);
}

/// K239: no more is taken than the lead - two segments and the FIFO
/// (audio-k239-k242-1), 1280 bytes at 44.1 kHz stereo - and once that
/// much is in, the stream starts on its own.
#[test]
fn what_is_taken_is_bounded_by_the_lead_and_starts_the_stream() {
    let sim = machine(qemu_output(), 1 + 16);
    sim.0.borrow_mut().parts = 4;
    let mut p = interrupting(&sim);
    p.start(format(44_100, 2).unwrap()).unwrap();
    assert_eq!(p.lead(), 1280);
    let sound = vec![0x33u8; 20_000];
    assert_eq!(p.feed(&sound), 1280, "the lead and no more");
    assert_eq!(p.feed(&sound), 0, "nothing more until the controller moves");
    assert!(!p.running());
    p.poll().unwrap();
    assert!(p.running(), "a lead's worth starts it");
    p.controller.bus().pause(); // a quarter tick: 441 bytes played
    assert_eq!(p.feed(&sound), 441, "room as it plays");
    assert_eq!(p.underruns, 0);
}

/// K239: the feeding falling behind the controller (past the start's
/// grace) is an underrun: counted, and the lead grows by 10 ms - to the
/// old 100 ms at most. Within the start's grace it is not one.
#[test]
fn an_underrun_lengthens_the_lead_up_to_its_most() {
    let sim = machine(qemu_output(), 1 + 32);
    let mut p = interrupting(&sim);
    p.start(format(44_100, 2).unwrap()).unwrap();
    let piece = vec![0x44u8; 1280];
    assert_eq!(p.feed(&piece), 1280);
    p.poll().unwrap();
    // Starved within the first 100 ms (two ticks played): the device
    // filling its own buffer, not counted.
    for _ in 0..2 {
        p.controller.bus().pause();
    }
    assert!(p.feed(&piece) > 0);
    assert_eq!((p.underruns, p.lead()), (0, 1280));
    let mut leads = Vec::new();
    for _ in 0..12 {
        // Starved for long past the grace: the controller passes all of it.
        for _ in 0..12 {
            p.controller.bus().pause();
        }
        assert!(p.feed(&piece) > 0);
        leads.push(p.lead());
    }
    assert_eq!(p.underruns, 12);
    assert_eq!(&leads[..3], &[3044, 4808, 6572], "10 ms more each time");
    assert_eq!(*leads.last().unwrap(), 17640, "100 ms at most");
    assert_eq!(p.lead_most, 17640);
}

/// k239-lead-1: a lead that grew steps back, 10 ms for each RELAX_MS
/// (5 s) of sound played with no underrun, to the shortest and no
/// shorter; the longest it was stays in `lead_most`.
#[test]
fn a_lead_that_grew_steps_back_after_steady_playing() {
    let sim = machine(qemu_output(), 1 + 32);
    sim.0.borrow_mut().parts = 4;
    let mut p = interrupting(&sim);
    p.start(format(44_100, 2).unwrap()).unwrap();
    let sound = vec![0x55u8; 4096];
    let step = |p: &mut Player<Sim>, n: u32| {
        for _ in 0..n {
            p.feed(&sound);
            p.poll().unwrap();
            p.controller.bus().pause();
        }
    };
    step(&mut p, 60); // past the start's grace, fed in time
    assert_eq!((p.underruns, p.lead()), (0, 1280));
    // Two stalls: 20 ms more.
    for _ in 0..2 {
        for _ in 0..60 {
            p.controller.bus().pause();
        }
        step(&mut p, 1);
    }
    assert_eq!((p.underruns, p.lead()), (2, 4808));
    // Just short of 5 s steady (500 ticks, 2000 quarters): not yet.
    step(&mut p, 1990);
    assert_eq!(p.lead(), 4808, "not yet");
    step(&mut p, 20);
    assert_eq!(p.lead(), 3044, "a step back after 5 s");
    step(&mut p, 2010);
    assert_eq!(p.lead(), 1280, "and another");
    step(&mut p, 4020);
    assert_eq!(p.lead(), 1280, "never shorter than the shortest");
    assert_eq!((p.underruns, p.lead_most), (2, 4808));
    // The next sound starts anew: its own longest.
    p.start(format(44_100, 2).unwrap()).unwrap();
    assert_eq!((p.underruns, p.lead(), p.lead_most), (0, 1280, 1280));
}

/// K239: the output's BDL is in segments (the format's, about 2.5 ms
/// since audio-k239-k242-1; a quarter page before), each one
/// interrupting when read, and the stream's interrupt is let through:
/// its IOCE, and GIE with its bit in INTCTL (stream descriptor 1 - the
/// input's is 0).
#[test]
fn the_output_interrupts_at_every_segment() {
    let sim = machine(qemu_output(), 1 + 8);
    let mut p = player(&sim).unwrap();
    p.controller.interrupts();
    p.start(format(48_000, 2).unwrap()).unwrap();
    let s = sim.0.borrow();
    // The format's segments (audio-k239-k242-1): 512 bytes at 48 kHz
    // stereo 16-bit, 64 of them in 32 KiB.
    assert_eq!(usize::from(s.lvi) + 1, 8 * PAGE / 512);
    assert_eq!(p.segment(), 512);
    for n in 0..=usize::from(s.lvi) {
        let at = (s.bdl - PHYSICAL) as usize + 16 * n;
        let words: Vec<u32> = (0..4).map(|w| u32::from_le_bytes(s.memory[at + 4 * w..at + 4 * w + 4].try_into().unwrap())).collect();
        assert_eq!(words[2], 512);
        assert_eq!(u64::from(words[0]) | u64::from(words[1]) << 32, PHYSICAL + (RING + 512 * n) as u64);
        assert_eq!(words[3] & 1, 1, "IOC on entry {n}");
    }
    assert_ne!(s.ctl & reg::sd::CTL_IOCE, 0);
    assert_eq!(s.intctl, reg::INTCTL_GIE | 1 << 1);
}

/// Without `interrupts` nothing is let through: a driver that polls
/// gets no interrupts it does not answer.
#[test]
fn a_polling_player_leaves_interrupts_off() {
    let sim = machine(qemu_output(), 1 + 8);
    let mut p = player(&sim).unwrap();
    p.start(format(48_000, 2).unwrap()).unwrap();
    let s = sim.0.borrow();
    assert_eq!(s.ctl & reg::sd::CTL_IOCE, 0);
    assert_eq!(s.intctl, 0);
}

/// A PC's surround codec (audio-k239-k242-1): the audio group (1) with
/// four DACs (2-5) and, out of order, four line-out pins of association
/// 1 - sequence 2 (centre/LFE, 6), 0 (front, 7), 3 (side, 8), 1 (back,
/// 9) - each connected to every DAC, and a headphone pin (10) of
/// association 2. Its colours are left out: the sequence orders them.
fn surround_codec(pins: &[(u8, u32)]) -> Vec<Node> {
    let mut nodes = vec![Node::default(); 11];
    nodes[0].children = (1, 1);
    nodes[1] = Node { children: (2, 9), group_type: 1, ..Node::default() };
    for dac in &mut nodes[2..=5] {
        *dac = Node { caps: caps(widget::OUTPUT, 1 | 4), out_amp_caps: 0x4A, ..Node::default() };
    }
    for &(pin, config) in pins {
        nodes[pin as usize] = Node { caps: caps(widget::PIN, 1 << 8), pin_caps: 1 << 4, config, connections: [2, 3, 4, 5], connection_count: 4, ..Node::default() };
    }
    nodes[10] = Node { caps: caps(widget::PIN, 1 << 8), pin_caps: 1 << 4, config: 2 << 20 | 2 << 4, connections: [2, 3, 0, 0], connection_count: 2, ..Node::default() };
    nodes
}

/// Line out (device 0), association 1, sequence `seq`, a jack.
fn line_out(seq: u32) -> u32 {
    1 << 4 | seq
}

const SEVEN_ONE: [(u8, u32); 4] = [(6, 1 << 4 | 2), (7, 1 << 4), (8, 1 << 4 | 3), (9, 1 << 4 | 1)];

/// audio-k239-k242-1: the front pin's fellows - same association, same
/// device - found in sequence order, each with its own DAC; the
/// headphones (another association) left out.
#[test]
fn a_surround_output_is_its_pins_in_sequence_each_with_a_dac() {
    let sim = machine(surround_codec(&SEVEN_ONE), 1 + 16);
    let p = interrupting(&sim);
    let pins: Vec<u8> = core::iter::once(p.path.pin).chain(p.surround.iter().map(|q| q.pin)).collect();
    assert_eq!(pins, [7, 9, 6, 8], "front, back, centre/LFE, side");
    let mut dacs: Vec<u8> = core::iter::once(p.path.dac).chain(p.surround.iter().map(|q| q.dac)).collect();
    dacs.sort_unstable();
    assert_eq!(dacs, [2, 3, 4, 5], "a DAC each");
    assert_eq!(p.layout(), mix::Layout::SURROUND_71);
    assert!(p.plays(mix::Layout::SURROUND_51) && p.plays(mix::Layout::QUAD) && p.plays(mix::Layout::STEREO));
    // Three pins: 5.1, which plays 5.1 and less but not 7.1.
    let sim = machine(surround_codec(&SEVEN_ONE[..2].iter().chain(&SEVEN_ONE[3..]).copied().collect::<Vec<_>>()), 1 + 16);
    let p = interrupting(&sim);
    assert_eq!(p.layout(), mix::Layout::SURROUND_51);
    assert!(!p.plays(mix::Layout::SURROUND_71));
    // A pin alone (association 15), or none (0): stereo.
    for config in [0xF << 4, 0] {
        let sim = machine(surround_codec(&[(7, config), (9, line_out(1))]), 1 + 16);
        let p = interrupting(&sim);
        assert!(p.surround.is_empty(), "{config:#x}");
        assert_eq!(p.layout(), mix::Layout::STEREO);
    }
}

/// Only two DACs for four pins: the front and back pairs play (quad);
/// the pins after the first without a DAC are left out.
#[test]
fn a_pin_without_a_dac_ends_the_surround_there() {
    let mut nodes = surround_codec(&SEVEN_ONE);
    for pin in [6, 7, 8, 9] {
        nodes[pin].connections = [2, 3, 0, 0];
        nodes[pin].connection_count = 2;
    }
    let sim = machine(nodes, 1 + 16);
    let p = interrupting(&sim);
    assert_eq!(p.surround.len(), 1);
    assert_eq!(p.layout(), mix::Layout::QUAD);
}

/// A 7.1 stream: one format word for the stream and every DAC, the DACs
/// on its tag at channels 0, 2, 4 and 6 in the pins' order; then a
/// stereo one tells the other DACs no stream.
#[test]
fn a_surround_stream_spreads_its_channels_over_the_dacs() {
    let sim = machine(surround_codec(&SEVEN_ONE), 1 + 16);
    let mut p = interrupting(&sim);
    let word = format_channels(48_000, 8, 16).unwrap();
    assert_eq!(word, format(48_000, 2).unwrap() & !0xF | 7);
    p.start(word).unwrap();
    assert_eq!(p.channels(), 8);
    let order: Vec<u8> = core::iter::once(&p.path).chain(&p.surround).map(|q| q.dac).collect();
    {
        let s = sim.0.borrow();
        for (n, &dac) in order.iter().enumerate() {
            let node = &s.nodes[dac as usize];
            assert_eq!((node.stream, node.channel, node.format), (Some(TAG), Some(2 * n as u8), Some(word)), "DAC {dac}");
        }
    }
    // 48 kHz, 8 channels of 16 bits: 768000 bytes a second; 2048-byte
    // segments (1920 wanted), and the lead two of them and the FIFO.
    assert_eq!(p.segment(), 2048);
    assert_eq!(p.lead(), 2 * 2048 + 256);
    let sound = vec![0x5Au8; 64];
    p.feed(&sound);
    p.begin();
    p.poll().unwrap();
    assert!(p.running());
    p.start(format(48_000, 2).unwrap()).unwrap();
    let s = sim.0.borrow();
    assert_eq!(s.nodes[order[0] as usize].stream, Some(TAG));
    for &dac in &order[1..] {
        assert_eq!(s.nodes[dac as usize].stream, Some(0), "DAC {dac} off while the stream is stereo");
    }
}

/// The stream's channel order (audio-k239-k242-1): WAVE's 5.1 and 7.1
/// (FL FR FC LFE BL BR [SL SR]) put in the pins' (FL FR BL BR FC LFE
/// [SL SR]); stereo and quad as they are; a part frame left alone.
#[test]
fn wave_order_is_put_in_the_pins_order() {
    let (layout, order) = pins_layout(4);
    assert_eq!(layout, mix::Layout::SURROUND_71);
    let mut bytes: Vec<u8> = (0..8u8).flat_map(|c| [c, 0x10 | c]).chain([0xEE, 0xEF]).collect();
    to_stream_order(&mut bytes, 8, 2, &order);
    let firsts: Vec<u8> = bytes[..16].chunks(2).map(|b| b[0]).collect();
    assert_eq!(firsts, [0, 1, 4, 5, 2, 3, 6, 7]);
    assert!(bytes[..16].chunks(2).all(|b| b[1] == 0x10 | b[0]), "each sample's bytes together");
    assert_eq!(&bytes[16..], &[0xEE, 0xEF]);
    let (layout, order) = pins_layout(3);
    assert_eq!(layout, mix::Layout::SURROUND_51);
    let mut words: Vec<u8> = (0..12u8).flat_map(|c| [c, 0, 0, 0]).collect();
    to_stream_order(&mut words, 6, 4, &order);
    let firsts: Vec<u8> = words.chunks(4).map(|b| b[0]).collect();
    assert_eq!(firsts, [0, 1, 4, 5, 2, 3, 6, 7, 10, 11, 8, 9]);
    for pins in [1, 2] {
        let (_, order) = pins_layout(pins);
        let mut same: Vec<u8> = (0..16).collect();
        to_stream_order(&mut same, 2 * pins, 2, &order);
        assert_eq!(same, (0..16).collect::<Vec<u8>>());
    }
    assert_eq!(format_channels(48_000, 9, 16), None);
    assert_eq!(format_channels(48_000, 6, 32), Some(format_bits(48_000, 2, 32).unwrap() & !0xF | 5));
}

/// The card's read burst (audio-k239-k242-1): a card that reads 10 ms at
/// once every 10 ms (QEMU's codec on its audio backend's default timer)
/// is seen to, after the start's first 50 ms; the lead is made the burst
/// and twice the FIFO (2432 bytes), and the sound is played with no underrun
/// and no gap after the start. One that reads steadily - as often as it
/// is looked at - shows no burst, and keeps the wake's lead (1280). The
/// burst is the card's: the next stream starts with it; and the stream
/// after a steady one, without it.
#[test]
fn a_card_that_reads_in_bursts_gets_a_lead_past_them() {
    for (burst, lead, burst_ms) in [(4u32, 2432u32, 10u64), (1, 1280, 0)] {
        let sim = machine(qemu_output(), 1 + 16);
        sim.0.borrow_mut().parts = 4;
        sim.0.borrow_mut().burst = burst;
        let mut p = interrupting(&sim);
        p.start(format(48_000, 2).unwrap()).unwrap();
        assert_eq!(p.lead(), 1280);
        // A pause is 2.5 ms.
        let clock = |sim: &Sim| sim.0.borrow().time * 2_500_000;
        let sound: Vec<u8> = (0..192_000u32).map(|i| (i * 7 + i / 300) as u8 | 1).collect();
        // As the audio service with sound queued: the next block as soon
        // as the last is taken, until the lead is full; then a pause.
        let mut done = 0;
        while done < sound.len() {
            loop {
                p.at(clock(&sim));
                let n = p.feed(&sound[done..(done + 480).min(sound.len())]);
                p.at(clock(&sim));
                p.poll().unwrap();
                done += n;
                if n < 480 || done == sound.len() {
                    break;
                }
            }
            p.controller.bus().pause();
        }
        assert_eq!(p.burst_ns() / 1_000_000, burst_ms, "the burst seen, {burst} pause(s) a read");
        assert_eq!((p.lead(), p.underruns), (lead, 0), "{burst} pause(s) a read");
        p.begin();
        for _ in 0..20 {
            p.at(clock(&sim));
            p.poll().unwrap();
            p.controller.bus().pause();
        }
        // After the start's grace, no silence inside the sound.
        let played = sim.0.borrow().played.clone();
        let from = played.iter().position(|&b| b != 0).unwrap() + 19_200;
        let end = played.iter().rposition(|&b| b != 0).unwrap();
        let gaps = played[from..end].iter().filter(|&&b| b == 0).count();
        assert_eq!(gaps, 0, "{gaps} bytes of silence after the start, {burst} pause(s) a read");
        // The next stream starts with the card's burst.
        p.stop().unwrap();
        p.start(format(48_000, 2).unwrap()).unwrap();
        assert_eq!(p.lead(), lead);
        if burst == 1 {
            continue;
        }
        // That stream read steadily (QEMU's timer set shorter, or the
        // burst was the host's, once): the one after it starts with
        // the wake's lead again - a burst is not kept for ever.
        sim.0.borrow_mut().burst = 1;
        let steady = vec![0x11u8; 480];
        for _ in 0..200 {
            loop {
                p.at(clock(&sim));
                let n = p.feed(&steady);
                p.at(clock(&sim));
                p.poll().unwrap();
                if n < 480 {
                    break;
                }
            }
            p.controller.bus().pause();
        }
        assert_eq!(p.underruns, 0);
        p.stop().unwrap();
        p.start(format(48_000, 2).unwrap()).unwrap();
        assert_eq!((p.lead(), p.burst_ns()), (1280, 0), "the burst of two streams ago kept");
    }
}

/// Bug 9 (audio-k239-k242-1): the first sound on a card not measured
/// yet starts as if the card read 10 ms at once (QEMU's default timer):
/// a lead of 2432 bytes, so even such a card is not read past before
/// two of its bursts are seen; the next sound has the card's own lead.
#[test]
fn the_first_sound_on_a_card_not_measured_has_the_unknown_cards_lead() {
    for (burst, next) in [(4u32, 2432u32), (1, 1280)] {
        let sim = machine(qemu_output(), 1 + 16);
        sim.0.borrow_mut().parts = 4;
        sim.0.borrow_mut().burst = burst;
        let mut p = fresh_player(&sim).unwrap();
        p.controller.interrupts();
        p.start(format(48_000, 2).unwrap()).unwrap();
        assert_eq!(p.lead(), 2432, "{burst} pause(s) a read: the first sound");
        let clock = |sim: &Sim| sim.0.borrow().time * 2_500_000;
        let sound: Vec<u8> = (0..96_000u32).map(|i| (i * 7 + i / 300) as u8 | 1).collect();
        let mut done = 0;
        while done < sound.len() {
            loop {
                p.at(clock(&sim));
                let n = p.feed(&sound[done..(done + 480).min(sound.len())]);
                p.at(clock(&sim));
                p.poll().unwrap();
                done += n;
                if n < 480 || done == sound.len() {
                    break;
                }
            }
            p.controller.bus().pause();
        }
        assert_eq!(p.underruns, 0, "{burst} pause(s) a read: the first sound read past");
        p.stop().unwrap();
        p.start(format(48_000, 2).unwrap()).unwrap();
        // Its start lead is the unknown card's again (bug 12); its own,
        // after the grace, is the card's as measured.
        assert_eq!((p.lead(), p.shortest_lead()), (2432, next), "{burst} pause(s) a read: the next sound, the card measured");
    }
}

/// Bug 12 (audio-k239-k242-1): every stream starts with the lead of a
/// card whose bursts are not known, through its start grace - what the
/// device does at a start is not measured - and steps to its own when
/// the grace ends with no underrun; after an underrun in it, the lead
/// stays.
#[test]
fn a_stream_starts_with_the_unknown_cards_lead_and_steps_to_its_own() {
    let sim = machine(qemu_output(), 1 + 16);
    sim.0.borrow_mut().parts = 4;
    let mut p = interrupting(&sim);
    p.plain_start = false;
    p.start(format(48_000, 2).unwrap()).unwrap();
    assert_eq!(p.lead(), 2432, "in the start grace");
    let clock = |sim: &Sim| sim.0.borrow().time * 2_500_000;
    let piece = vec![0x11u8; 480];
    let mut leads = Vec::new();
    for _ in 0..200 {
        loop {
            p.at(clock(&sim));
            let n = p.feed(&piece);
            p.at(clock(&sim));
            p.poll().unwrap();
            if n < 480 {
                break;
            }
        }
        leads.push((p.ring().played, p.lead()));
        p.controller.bus().pause();
    }
    assert_eq!(p.underruns, 0);
    let grace = u64::from(bytes_for(START_GRACE_MS, 192_000));
    assert!(leads.iter().all(|&(played, lead)| played > grace || lead == 2432), "stepped down in the grace: {leads:?}");
    assert_eq!(p.lead(), 1280, "the stream's own after the grace");
    // The next stream starts so again.
    p.stop().unwrap();
    p.start(format(48_000, 2).unwrap()).unwrap();
    assert_eq!(p.lead(), 2432);
}

/// What is not a burst: a guest that stood still (a 20 ms jump in 20
/// ms), and the codec filling its own buffer at the start (QEMU's 8 KiB
/// at once: 43 ms).
#[test]
fn a_stall_is_not_a_burst() {
    let sim = machine(qemu_output(), 1 + 16);
    sim.0.borrow_mut().parts = 4;
    sim.0.borrow_mut().fill = 8192;
    let mut p = interrupting(&sim);
    p.start(format(48_000, 2).unwrap()).unwrap();
    let clock = |sim: &Sim| sim.0.borrow().time * 2_500_000;
    let block = vec![0x11u8; 480];
    for n in 0..200 {
        let mut done = 0;
        while done < block.len() {
            p.at(clock(&sim));
            done += p.feed(&block[done..]);
            p.at(clock(&sim));
            p.poll().unwrap();
            if done < block.len() {
                p.controller.bus().pause();
            }
        }
        p.controller.bus().pause();
        // Every 50th block, the guest stands still for 8 pauses (20 ms):
        // the card read on meanwhile, and the clock went on.
        if n % 50 == 49 {
            for _ in 0..8 {
                p.controller.bus().pause();
            }
        }
    }
    assert_eq!(p.burst_ns(), 0, "a stall or the start's fill was taken for a burst");
}

/// One burst alone is not the card's (audio-k239-k242-1, the third boot):
/// the card, read steadily, stands still for 100 ms once (the host held
/// QEMU up) and then reads it all at once. It is an underrun - what was
/// fed is read past - and the lead grows a step as for any; but not to
/// the 100 ms jump, which was seen once.
#[test]
fn a_burst_seen_once_is_not_the_cards() {
    let sim = machine(qemu_output(), 1 + 16);
    sim.0.borrow_mut().parts = 4;
    let mut p = interrupting(&sim);
    p.start(format(48_000, 2).unwrap()).unwrap();
    let clock = |sim: &Sim| sim.0.borrow().time * 2_500_000;
    let block = vec![0x11u8; 480];
    for n in 0..400 {
        // From block 200, the card holds its reading 40 pauses (100 ms),
        // then reads them all at once.
        sim.0.borrow_mut().burst = if (200..240).contains(&n) { 40 } else { 1 };
        loop {
            p.at(clock(&sim));
            let taken = p.feed(&block);
            p.at(clock(&sim));
            p.poll().unwrap();
            if taken < 480 {
                break;
            }
        }
        p.controller.bus().pause();
    }
    assert!(p.underruns >= 1, "the card was not held up");
    assert_eq!(p.burst_ns(), 0, "a jump seen once was taken for the card's burst");
    assert!(p.lead() < 4000, "the lead grew to {}", p.lead());
    // Nor is it handed to the next stream.
    p.stop().unwrap();
    p.start(format(48_000, 2).unwrap()).unwrap();
    assert_eq!((p.burst_ns(), p.lead()), (0, 1280));
}

/// A codec with a display pin (audio-rest-1): an HDMI converter (2,
/// eight channels, digital) and its pin (3), then, if `analog`, QEMU's
/// DAC (4) and line-out pin (5).
fn display_codec(analog: bool) -> Vec<Node> {
    let eight = 3 << 13 | 1;
    let mut nodes = vec![
        Node { children: (1, 1), ..Node::default() },
        Node { children: (2, if analog { 4 } else { 2 }), group_type: 1, ..Node::default() },
        Node { caps: caps(widget::OUTPUT, eight | crate::hdmi::WIDGET_DIGITAL), pcm: 0x000E_0060, ..Node::default() },
        Node {
            caps: caps(widget::PIN, eight | crate::hdmi::WIDGET_DIGITAL | 1 << 8 | 4),
            pin_caps: 1 << 4 | crate::hdmi::PIN_HDMI | crate::hdmi::PIN_PRESENCE,
            config: 0x1856_0010,
            connections: [2, 0, 0, 0],
            connection_count: 1,
            ..Node::default()
        },
    ];
    if analog {
        nodes.push(Node { caps: caps(widget::OUTPUT, 1 | 4), out_amp_caps: 0x4A, ..Node::default() });
        nodes.push(Node { caps: caps(widget::PIN, 1 << 8), pin_caps: 1 << 4, connections: [4, 0, 0, 0], connection_count: 1, ..Node::default() });
    }
    nodes
}

/// A TV's ELD: 7.1 LPCM at 32-192 kHz, 16/20/24 bits, every speaker.
fn tv_eld() -> Vec<u8> {
    // The baseline: 16 bytes, the name (2), one SAD (3): 6 dwords.
    let mut e = vec![2 << 3, 0, 6, 0, 0x62, 1 << 4, 0, 0x4F, 0, 0, 0, 0, 0, 0, 0, 0, 0x4D, 0xD9, 1, 2, b'T', b'V', 0x0F, 0x7F, 0x07];
    e.resize(4 + 6 * 4, 0);
    e
}

#[test]
fn a_display_pin_is_not_an_analog_way_out() {
    let sim = machine(display_codec(true), 32);
    sim.0.borrow_mut().eld = Some(tv_eld());
    let p = player(&sim).unwrap();
    assert_eq!((p.path.dac, p.path.pin, p.display.is_none()), (4, 5, true));
    assert_eq!(p.layout(), mix::Layout::STEREO);
}

#[test]
fn a_machine_with_only_a_display_plays_to_it() {
    let sim = machine(display_codec(false), 32);
    sim.0.borrow_mut().eld = Some(tv_eld());
    let mut p = player(&sim).unwrap();
    let d = p.display.clone().expect("the display");
    assert_eq!((p.path.dac, p.path.pin, d.pin), (2, 3, 3));
    assert_eq!(d.eld.as_ref().map(|e| e.name()), Some("TV"));
    assert_eq!(p.layout(), mix::Layout::SURROUND_71);
    assert!(p.plays(mix::Layout::SURROUND_51) && p.plays(mix::Layout::QUAD));
    assert_eq!(p.stream_order(), [0, 1, 2, 3, 4, 5, 6, 7]);
    sim.0.borrow_mut().commands.clear();
    let format = crate::format_channels(48_000, 6, 16).unwrap();
    p.start(format).unwrap();
    let s = sim.0.borrow();
    assert_eq!((s.nodes[2].stream, s.nodes[2].format, s.nodes[3].pin_control), (Some(TAG), Some(format), 0x40));
    let sent = |node: u32, which: u32| -> Vec<u8> { s.commands.iter().filter(|&&c| (c >> 20) & 0x7F == node && (c >> 8) & 0xFFF == which).map(|&c| c as u8).collect() };
    assert_eq!(sent(2, crate::hdmi::verbs::SET_DIGITAL_1), vec![1]);
    assert_eq!(sent(2, crate::hdmi::verbs::SET_CONVERTER_CHANNELS), vec![5]);
    assert_eq!(sent(3, crate::hdmi::verbs::SET_CHANNEL_SLOT), crate::hdmi::slot_map(0x0B).to_vec());
    assert_eq!(sent(3, crate::hdmi::verbs::SET_DIP_DATA), crate::hdmi::infoframe(crate::hdmi::Connection::Hdmi, 6, 0x0B));
    assert_eq!(sent(3, crate::hdmi::verbs::SET_DIP_XMIT), vec![0, 0xC0]);
}

#[test]
fn a_display_with_nothing_on_it_is_no_way_out() {
    let sim = machine(display_codec(false), 32);
    assert_eq!(player(&sim).err(), Some(Failure::NoOutput));
    // A sink that says only compressed sound: none either.
    let mut ac3 = tv_eld();
    ac3[22] = 0x15;
    sim.0.borrow_mut().eld = Some(ac3);
    assert_eq!(player(&sim).err(), Some(Failure::NoOutput));
}
