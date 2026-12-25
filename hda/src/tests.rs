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
            verb::SET_STREAM => n.stream = Some((payload >> 4) as u8),
            verb::SET_PIN_CONTROL => n.pin_control = payload as u8,
            verb::SET_EAPD => n.eapd = payload as u8,
            verb::GET_SUBSYSTEM_ID => {
                assert_eq!(n.group_type & 0xFF, 1, "a subsystem id asked of what is not the audio function group");
                return n.subsystem;
            }
            verb::SET_GPIO_MASK => n.gpio.0 = Some(payload as u8),
            verb::SET_GPIO_DIRECTION => n.gpio.1 = Some(payload as u8),
            verb::SET_GPIO_DATA => n.gpio.2 = Some(payload as u8),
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
        let bytes = rate * channels * 2 / 100 / self.parts;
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
    Player::with_input(sim.clone(), out, Some(input))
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

/// Fed as the driver feeds it (audio-r4-1): the mixer's 5 ms blocks
/// (960 bytes at 48 kHz stereo), each as room comes within the 10 ms
/// lead, the next one coming after the controller has read on - so
/// each piece is fed with the controller less than a segment behind
/// what was fed before. All of it is played as it was fed: no silence
/// between the pieces, no underrun. Before audio-r4-1 every piece was
/// moved a segment past the controller (64 bytes of silence before
/// each), and no underrun was counted: round 4's audio64-test heard
/// every tone about 8% longer and lower.
#[test]
fn blocks_fed_at_the_cards_pace_are_played_without_gaps() {
    let sim = machine(qemu_output(), 1 + 16);
    // 960 bytes (5 ms) played per pause: one of the mixer's blocks.
    sim.0.borrow_mut().parts = 2;
    let mut p = player(&sim).unwrap();
    p.start(format(48_000, 2).unwrap()).unwrap();
    assert_eq!(p.read_ahead(), u32::from(QEMU_FIFOS));
    let sound: Vec<u8> = (0..96_000u32).map(|i| (i * 7 + i / 300) as u8 | 1).collect();
    for block in sound.chunks(960) {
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
        sim.0.borrow_mut().parts = 2;
        let mut p = player(&sim).unwrap();
        p.start(format(48_000, 2).unwrap()).unwrap();
        let lead = p.lead();
        // Past the start's grace (100 ms), steadily.
        let steady = vec![0x11u8; 960];
        for _ in 0..40 {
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
        assert_eq!(p.pending(), 960);
        let more = vec![0x22u8; left as usize];
        assert_eq!(p.feed(&more), more.len());
        p.poll().unwrap();
        p.controller.bus().pause();
        p.poll().unwrap();
        assert_eq!(p.pending(), left);
        let fed_at = sim.0.borrow().played.len();
        let next = vec![0x33u8; 960];
        assert_eq!(p.feed(&next), 960);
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
        assert_eq!(at, AHEAD_OF_CONTROLLER as usize, "a segment past the controller");
        assert!(after[left..at].iter().all(|&b| b == 0), "silence between");
    }
}

/// A controller whose FIFOS says more than a segment is taken at a
/// segment (audio-r4-1), as before; one that says none, at none.
#[test]
fn the_fifo_is_read_at_start_and_kept_within_a_segment() {
    for (fifos, expected) in [(0u16, 0u32), (64, 64), (1024, 1024), (0xFFFF, AHEAD_OF_CONTROLLER)] {
        let sim = machine(qemu_output(), 1 + 16);
        sim.0.borrow_mut().fifos = fifos;
        let mut p = player(&sim).unwrap();
        assert_eq!(p.read_ahead(), AHEAD_OF_CONTROLLER, "a segment until the format is set");
        p.start(format(48_000, 2).unwrap()).unwrap();
        assert_eq!(p.read_ahead(), expected, "FIFOS {fifos:#x}");
    }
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

/// K239: no more is taken than the lead - 10 ms (k239-lead-1), 1764
/// bytes at 44.1 kHz stereo - and once that much is in, the stream
/// starts on its own.
#[test]
fn what_is_taken_is_bounded_by_the_lead_and_starts_the_stream() {
    let sim = machine(qemu_output(), 1 + 16);
    sim.0.borrow_mut().parts = 4;
    let mut p = player(&sim).unwrap();
    p.start(format(44_100, 2).unwrap()).unwrap();
    assert_eq!(p.lead(), 1764);
    let sound = vec![0x33u8; 20_000];
    assert_eq!(p.feed(&sound), 1764, "the lead and no more");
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
    let mut p = player(&sim).unwrap();
    p.start(format(44_100, 2).unwrap()).unwrap();
    let piece = vec![0x44u8; 1764];
    assert_eq!(p.feed(&piece), 1764);
    p.poll().unwrap();
    // Starved within the first 100 ms (two ticks played): the device
    // filling its own buffer, not counted.
    for _ in 0..2 {
        p.controller.bus().pause();
    }
    assert!(p.feed(&piece) > 0);
    assert_eq!((p.underruns, p.lead()), (0, 1764));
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
    assert_eq!(&leads[..3], &[3528, 5292, 7056], "10 ms more each time");
    assert_eq!(*leads.last().unwrap(), 17640, "100 ms at most");
    assert_eq!(p.lead_most, 17640);
}

/// k239-lead-1: a lead that grew steps back, 10 ms for each RELAX_MS
/// (5 s) of sound played with no underrun, to LEAD_MS and no shorter;
/// the longest it was stays in `lead_most`.
#[test]
fn a_lead_that_grew_steps_back_after_steady_playing() {
    let sim = machine(qemu_output(), 1 + 32);
    sim.0.borrow_mut().parts = 4;
    let mut p = player(&sim).unwrap();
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
    assert_eq!((p.underruns, p.lead()), (0, 1764));
    // Two stalls: 30 ms.
    for _ in 0..2 {
        for _ in 0..60 {
            p.controller.bus().pause();
        }
        step(&mut p, 1);
    }
    assert_eq!((p.underruns, p.lead()), (2, 5292));
    // Just short of 5 s steady (500 ticks, 2000 quarters): still 30 ms.
    step(&mut p, 1990);
    assert_eq!(p.lead(), 5292, "not yet");
    step(&mut p, 20);
    assert_eq!(p.lead(), 3528, "a step back after 5 s");
    step(&mut p, 2010);
    assert_eq!(p.lead(), 1764, "and another");
    step(&mut p, 4020);
    assert_eq!(p.lead(), 1764, "never shorter than LEAD_MS");
    assert_eq!((p.underruns, p.lead_most), (2, 5292));
    // The next sound starts anew: its own longest.
    p.start(format(44_100, 2).unwrap()).unwrap();
    assert_eq!((p.underruns, p.lead(), p.lead_most), (0, 1764, 1764));
}

/// K239: the output's BDL is in segments of a quarter page, each one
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
    assert_eq!(usize::from(s.lvi) + 1, 8 * PAGE / SEGMENT);
    for n in 0..=usize::from(s.lvi) {
        let at = (s.bdl - PHYSICAL) as usize + 16 * n;
        let words: Vec<u32> = (0..4).map(|w| u32::from_le_bytes(s.memory[at + 4 * w..at + 4 * w + 4].try_into().unwrap())).collect();
        assert_eq!(words[2], SEGMENT as u32);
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
