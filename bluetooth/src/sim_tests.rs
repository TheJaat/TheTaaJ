//! The simulated radio, and through it the host's whole LE keyboard
//! path as btd runs it (bt-sim-1): the controller started over it,
//! `policy`, `l2cap::Engine`, `le::Central` pairing and reconnecting,
//! `hogp::Client`, and its reports made keys as btd makes them - the
//! Report Map's `hid::report::keyboard`, `BootKeyboard`, the PS/2
//! decoder, terminal bytes. `Host` follows btd's `drive` and `act` step
//! by step; what it cannot share with btd (a program's loop, its
//! channels, the ACL credits) it leaves out.
//!
//! The classic keyboards' path too (bt-classic-hid-1): `classic::Pairer`
//! pairing with Secure Simple Pairing, then `hidp::Client` on the link's
//! channels, as btd's `act_classic`, `classic_out` and `Keyboards`.
//!
//! And the headset's (k219-a2dp-1): a device whose class says audio
//! paired with Just Works, then `a2dp::Source` on its AVDTP channels and
//! a tone sent through `a2dp::Streamer`, as btd's `Speakers`; the
//! headset decodes what it hears.

use super::*;
use crate::a2dp;
use crate::classic::{self, Pairer};
use crate::hidp;
use crate::hogp;
use crate::l2cap::{Engine, Out as L2Out, Policy};
use crate::le::{self, Central, Do, Why};
use crate::policy::{self, Act};
use crate::{found_in, Controller, Event, Info, Transport};
use hid::report::{self as hid_report, Descriptor};
use input::usb::{BootKeyboard, Repeat};
use input::{evdev, terminal_bytes, Decoder};
use std::boxed::Box;
use std::collections::VecDeque;
use std::format;
use std::string::String;
use std::vec;
use std::vec::Vec;

struct Random(u64);

impl Random {
    fn fill(&mut self, bytes: &mut [u8]) {
        for byte in bytes {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            *byte = (self.0 >> 32) as u8;
        }
    }
}

/// The air between host and radio: what the radio said, in order, not
/// yet read (true: an event); its ACL packets read while looking for
/// events, kept (as `link::Host` keeps them); what its keyboards did;
/// the time (ms).
struct Air {
    radio: Radio,
    incoming: VecDeque<(bool, Vec<u8>)>,
    acl: VecDeque<Vec<u8>>,
    notes: Vec<Note>,
    now: u64,
    random: Random,
    /// ACL packets the host sent, and those Number of Completed Packets
    /// gave back.
    sent: u32,
    completed: u32,
}

impl Air {
    fn new(radio: Radio) -> Air {
        Air { radio, incoming: VecDeque::new(), acl: VecDeque::new(), notes: Vec::new(), now: 0, random: Random(0x5EED_0000_B751_0001), sent: 0, completed: 0 }
    }

    fn with(&mut self, f: impl FnOnce(&mut Radio, u64, &mut dyn FnMut(&mut [u8]), &mut dyn FnMut(Out))) {
        let Air { radio, incoming, notes, now, random, completed, .. } = self;
        let mut fill = |b: &mut [u8]| random.fill(b);
        f(radio, *now, &mut fill, &mut |o| match o {
            Out::Event(e) => {
                assert!(e.len() >= 2 && usize::from(e[1]) == e.len() - 2, "an event's length");
                if e[0] == ev::NUMBER_OF_COMPLETED_PACKETS {
                    *completed += u32::from(u16::from_le_bytes([e[5], e[6]]));
                }
                incoming.push_back((true, e.to_vec()));
            }
            Out::Acl(p) => {
                assert!(p.len() <= 4 + FRAGMENT, "an ACL packet longer than the radio sends");
                incoming.push_back((false, p.to_vec()));
            }
            Out::Note(n) => notes.push(n),
        });
    }

    /// The host's ACL packet to the radio.
    fn send_acl(&mut self, packet: &[u8]) {
        let packet = packet.to_vec();
        self.sent += 1;
        self.with(|r, now, random, out| r.acl(&packet, now, random, out));
    }
}

impl Transport for Air {
    fn command(&mut self, bytes: &[u8]) -> bool {
        let bytes = bytes.to_vec();
        self.with(|r, now, random, out| r.command(&bytes, now, random, out));
        true
    }
    fn event(&mut self, into: &mut [u8; EVENT_MAX]) -> Option<usize> {
        while let Some((is_event, bytes)) = self.incoming.pop_front() {
            if is_event {
                into[..bytes.len()].copy_from_slice(&bytes);
                return Some(bytes.len());
            }
            self.acl.push_back(bytes);
        }
        None
    }
    fn pause(&mut self) {
        self.now += 10;
        self.with(|r, now, _, out| r.tick(now, out));
    }
    fn ticks(&mut self) -> u64 {
        self.now / 10
    }
}

/// What the central asked, owned (it lends its slices).
#[derive(Clone, Debug, PartialEq)]
enum Said {
    Command(u16, Vec<u8>),
    Smp(u16, Vec<u8>),
    Allow(u16, bool),
    Security(u16, Security),
    Show(u32),
    Ask,
    Compare(u32),
    Connected(u16, Address),
    Paired(u16, Address, smp::Bond),
    Secured(u16, Address, bool),
    Failed(Address, Why),
}

fn owned(d: Do) -> Said {
    match d {
        Do::Command { opcode, parameters } => Said::Command(opcode, parameters.to_vec()),
        Do::Smp { handle, pdu } => Said::Smp(handle, pdu.to_vec()),
        Do::AllowPairing { handle, on } => Said::Allow(handle, on),
        Do::Security { handle, security } => Said::Security(handle, security),
        Do::Show(v) => Said::Show(v),
        Do::Ask => Said::Ask,
        Do::Compare(v) => Said::Compare(v),
        Do::Connected { handle, peer } => Said::Connected(handle, peer),
        Do::Paired { handle, peer, bond } => Said::Paired(handle, peer, bond),
        Do::Secured { handle, peer, authenticated } => Said::Secured(handle, peer, authenticated),
        Do::Failed { peer, why } => Said::Failed(peer, why),
    }
}

/// What the classic pairer asked, owned.
#[derive(Clone, Debug, PartialEq)]
enum ClassicSaid {
    Command(u16, Vec<u8>),
    Security(u16, Security),
    Show(u32),
    Ask,
    Compare(u32),
    Connected(u16, crate::Address),
    Back(u16, crate::Address),
    /// The link, the device, authenticated, its class of device.
    Paired(u16, crate::Address, bool, u32),
    Secured(u16, crate::Address, bool, u32),
    Failed(crate::Address, classic::Why),
}

fn classic_owned(d: classic::Do) -> ClassicSaid {
    match d {
        classic::Do::Command { opcode, parameters } => ClassicSaid::Command(opcode, parameters.to_vec()),
        classic::Do::Security { handle, security } => ClassicSaid::Security(handle, security),
        classic::Do::Show(v) => ClassicSaid::Show(v),
        classic::Do::Ask => ClassicSaid::Ask,
        classic::Do::Compare(v) => ClassicSaid::Compare(v),
        classic::Do::Connected { handle, peer } => ClassicSaid::Connected(handle, peer),
        classic::Do::Back { handle, peer } => ClassicSaid::Back(handle, peer),
        classic::Do::Paired { handle, peer, authenticated, class } => ClassicSaid::Paired(handle, peer, authenticated, class),
        classic::Do::Secured { handle, peer, authenticated, class } => ClassicSaid::Secured(handle, peer, authenticated, class),
        classic::Do::Failed { peer, why } => ClassicSaid::Failed(peer, why),
    }
}

/// What a classic keyboard's HID profile asked, owned.
#[derive(Debug)]
enum HidSaid {
    Connect(u16),
    Send(u16, Vec<u8>),
    Disconnect(u16),
    NeedsSecurity,
    Ready { boot: bool, descriptor: Vec<u8>, fallback: Option<hidp::Fallback> },
    Report(Vec<u8>),
    Unplugged,
    Failed(hidp::Why),
}

fn hid_owned(o: hidp::Out) -> HidSaid {
    match o {
        hidp::Out::Connect(psm) => HidSaid::Connect(psm),
        hidp::Out::Send { cid, payload } => HidSaid::Send(cid, payload.to_vec()),
        hidp::Out::Disconnect(cid) => HidSaid::Disconnect(cid),
        hidp::Out::NeedsSecurity(_) => HidSaid::NeedsSecurity,
        hidp::Out::Ready(k) => HidSaid::Ready { boot: k.boot, descriptor: k.descriptor.to_vec(), fallback: k.fallback },
        hidp::Out::Report(r) => HidSaid::Report(r.to_vec()),
        hidp::Out::Unplugged => HidSaid::Unplugged,
        hidp::Out::Failed(why) => HidSaid::Failed(why),
    }
}

/// btd's classic `Board`.
struct ClassicBoard {
    handle: u16,
    peer: crate::Address,
    client: Box<hidp::Client>,
    map: Option<Box<Descriptor>>,
    boot: bool,
    keyboard: BootKeyboard,
    decoder: Decoder,
}

/// A classic link's channel opened or closed (btd's `ChannelNote`).
enum ChannelNote {
    Opened { handle: u16, cid: u16, psm: u16, mtu: u16 },
    Closed { handle: u16, cid: u16, psm: u16 },
}

/// What a keyboard's client asked, owned.
enum BoardSaid {
    Send(Vec<u8>),
    NeedsSecurity(Security),
    Ready { boot: bool, map: Vec<u8> },
    Report(Vec<u8>),
    Failed(att::Failure),
}

fn board_owned(o: hogp::Out) -> BoardSaid {
    match o {
        hogp::Out::Send(pdu) => BoardSaid::Send(pdu.to_vec()),
        hogp::Out::NeedsSecurity(s) => BoardSaid::NeedsSecurity(s),
        hogp::Out::Ready(k) => BoardSaid::Ready { boot: k.boot, map: k.report_map.to_vec() },
        hogp::Out::Report(r) => BoardSaid::Report(r.to_vec()),
        hogp::Out::Failed(why) => BoardSaid::Failed(why),
    }
}

/// btd's `Board` and `Typing`.
struct Board {
    handle: u16,
    peer: Address,
    client: hogp::Client,
    map: Option<Box<Descriptor>>,
    boot: bool,
    keyboard: BootKeyboard,
    decoder: Decoder,
    repeat: Repeat,
    security: Security,
}

fn text(a: &Address) -> String {
    format!("{}{}", crate::Address(a.bytes), if a.random { " random" } else { "" })
}

/// btd's L2CAP policy: the HID channels served, on authenticated links
/// only (a keyboard back opens them itself).
fn hid_served() -> Policy {
    let mut policy = Policy::none();
    assert!(policy.serve(l2cap::PSM_HID_CONTROL, Security::Authenticated));
    assert!(policy.serve(l2cap::PSM_HID_INTERRUPT, Security::Authenticated));
    policy
}

/// The host: btd's drive, over the simulated radio.
struct Host {
    controller: Controller<Air>,
    info: Info,
    engine: Engine,
    central: Central,
    boards: Vec<Board>,
    queue: VecDeque<Vec<u8>>,
    random: Random,
    /// btd's log lines (those this test reads), and the radio's notes.
    log: Vec<String>,
    notes: Vec<Note>,
    /// What `bt pair` was answered.
    answers: Vec<Said>,
    /// A Pair request open (btd's `pairing`).
    pairing: bool,
    /// The user was asked for the passkey and has not answered.
    asked: bool,
    /// What the user types when asked: None, what the keyboard shows.
    types: Option<u32>,
    /// The keys' bytes, as the shell reads them, and their codes.
    screen: Vec<u8>,
    codes: Vec<(u16, bool)>,
    next_tick: u64,
    /// What the host's HID client asks of a link (btd: Authenticated);
    /// None: no client is started.
    needs: Option<Security>,
    /// Classic links, their pairing and keyboards (bt-classic-hid-1).
    classic: Pairer,
    classic_links: Vec<u16>,
    classic_boards: Vec<ClassicBoard>,
    /// What `bt pair ADDRESS classic` was answered.
    classic_answers: Vec<ClassicSaid>,
    /// A bonded classic device back: its link (bt-classic-again-1); the
    /// report descriptors its pairings read (btd keeps them in memory);
    /// whether the radio page scans.
    back: Option<u16>,
    descriptors: Vec<(crate::Address, Vec<u8>)>,
    page_scan: bool,
    /// Classic devices whose class a search said is audio (btd reads it
    /// from what it found), and the headsets driven (k219-a2dp-1).
    audio: Vec<crate::Address>,
    speakers: Vec<Speaker>,
}

/// A headset on a link: its source, and once it is ready, the tone's
/// streamer and how far into the tone it is.
struct Speaker {
    handle: u16,
    source: a2dp::Source,
    streamer: Option<a2dp::Streamer>,
    sent: usize,
    said: Vec<String>,
}

impl Host {
    fn new() -> Host {
        Host::with(ALL)
    }

    fn with(devices: [Device; DEVICES]) -> Host {
        Host::with_classic(devices, CLASSIC_ALL)
    }

    fn with_classic(devices: [Device; DEVICES], classic: [ClassicDevice; CLASSIC_DEVICES]) -> Host {
        Host::on(Air::new(Radio::with_classic(devices, classic)))
    }

    /// btd started again (k219-reconnect-1): a new host on this one's
    /// radio, which it resets, with the classic bonds this one had, as
    /// btd's file gives them back (bonds.rs's table, encoded and
    /// decoded); no search since.
    fn restarted(mut self) -> Host {
        let classic: Vec<classic::Bond> = self.classic.bonds().copied().collect();
        let mut blob = [0u8; crate::bonds::ENCODED_MAX];
        let n = crate::bonds::encode(&[], &classic, &mut blob).unwrap();
        let air = core::mem::replace(self.air(), Air::new(Radio::default()));
        Host::with_bonds(air, &blob[..n])
    }

    /// A new host on `air` with the classic bonds of bond table `blob`.
    fn with_bonds(air: Air, blob: &[u8]) -> Host {
        let mut le_table = [None; le::BONDS];
        let mut classic_table = [None; classic::BONDS];
        crate::bonds::decode(blob, &mut le_table, &mut classic_table).expect("btd's table read back");
        let mut host = Host::on(air);
        for bond in classic_table.iter().flatten() {
            assert!(host.classic.add_bond(*bond));
        }
        host
    }

    fn on(air: Air) -> Host {
        let mut controller = Controller::start(air).expect("the simulated radio starts");
        policy::start(&mut controller).expect("its defaults are taken");
        let info = controller.info;
        let central = Central::new(Address { bytes: info.address.0, random: false }, Central::host_config());
        let mut host = Host {
            controller,
            info,
            engine: Engine::new(hid_served()),
            central,
            boards: Vec::new(),
            queue: VecDeque::new(),
            random: Random(0x0123_4567_89AB_CDEF),
            log: Vec::new(),
            notes: Vec::new(),
            answers: Vec::new(),
            pairing: false,
            asked: false,
            types: None,
            screen: Vec::new(),
            codes: Vec::new(),
            next_tick: 0,
            needs: Some(Security::Authenticated),
            classic: Pairer::new(),
            classic_links: Vec::new(),
            classic_boards: Vec::new(),
            classic_answers: Vec::new(),
            back: None,
            descriptors: Vec::new(),
            page_scan: false,
            audio: Vec::new(),
            speakers: Vec::new(),
        };
        // btd: bonded devices reconnected when they advertise.
        let mut said = Vec::new();
        host.central.watch(true, &mut |d| said.push(owned(d)));
        host.acts(said);
        host
    }

    fn now(&mut self) -> u64 {
        self.controller.transport().now
    }

    fn air(&mut self) -> &mut Air {
        self.controller.transport()
    }

    fn said(&self, text: &str) -> bool {
        self.log.iter().any(|l| l.contains(text))
    }

    fn noted(&self, f: impl Fn(&Note) -> bool) -> bool {
        self.notes.iter().any(f)
    }

    fn passkey(&self, device: usize) -> Option<u32> {
        self.notes.iter().rev().find_map(|n| match n {
            Note::Passkey { device: d, value } if *d == device => Some(*value),
            _ => None,
        })
    }

    fn passkeys(&self) -> usize {
        self.notes.iter().filter(|n| matches!(n, Note::Passkey { .. })).count()
    }

    /// The radio's notes, read.
    fn take_notes(&mut self) {
        let notes = core::mem::take(&mut self.air().notes);
        self.notes.extend(notes);
    }

    /// `bt pair ADDRESS random`: btd's admin Pair.
    fn pair(&mut self, peer: Address) -> Result<(), Why> {
        if self.pairing || self.central.is_busy() {
            return Err(Why::Busy);
        }
        let now = self.now();
        let mut said = Vec::new();
        let result = self.central.connect(peer, now, &mut |d| said.push(owned(d)));
        if result.is_ok() {
            self.pairing = true;
        }
        self.acts(said);
        result
    }

    fn acts(&mut self, said: Vec<Said>) {
        for s in said {
            self.act(s);
        }
    }

    /// `bt pair ADDRESS classic`.
    fn pair_classic(&mut self, peer: crate::Address) -> Result<(), classic::Why> {
        if self.pairing || self.classic.is_busy() {
            return Err(classic::Why::Busy);
        }
        let now = self.now();
        let mut said = Vec::new();
        // btd's: the class a search found, given to the pairer.
        let class = if self.audio.contains(&peer) { CLASS_HEADSET } else { 0 };
        let result = self.classic.connect_with_class(peer, class, now, &mut |d| said.push(classic_owned(d)));
        if result.is_ok() {
            self.pairing = true;
        }
        self.classic_acts(said);
        result
    }

    fn classic_acts(&mut self, said: Vec<ClassicSaid>) {
        for s in said {
            self.act_classic(s);
        }
    }

    /// btd's `act_classic`.
    fn act_classic(&mut self, said: ClassicSaid) {
        let now = self.now();
        let info = self.info;
        match said {
            ClassicSaid::Command(opcode, p) => self.controller.send(opcode, &p).unwrap(),
            ClassicSaid::Security(handle, security) => {
                let queue = &mut self.queue;
                self.engine.set_security(handle, security, now / 10, &mut |o| Self::put(queue, &info, o));
                if security == Security::None {
                    self.end_classic(handle);
                } else {
                    self.hid(handle, |c, o| c.security(security, o));
                }
            }
            ClassicSaid::Show(_) | ClassicSaid::Ask | ClassicSaid::Compare(_) => self.classic_answers.push(said),
            ClassicSaid::Connected(handle, peer) => self.log.push(format!("link {handle:#x} to {peer} (classic): connected, as asked; securing it")),
            ClassicSaid::Back(handle, peer) => {
                self.back = Some(handle);
                self.log.push(format!("link {handle:#x} to {peer} (classic): a bonded device is back; securing it with its bond"));
            }
            ClassicSaid::Paired(handle, peer, authenticated, class) | ClassicSaid::Secured(handle, peer, authenticated, class) => {
                let paired = matches!(said, ClassicSaid::Paired(..));
                self.log.push(format!("link {handle:#x}: {} {peer} classic (authenticated {authenticated})", if paired { "paired with" } else { "secured" }));
                if self.pairing {
                    self.classic_answers.push(said);
                }
                self.pairing = false;
                let security = if authenticated { Security::Authenticated } else { Security::Encrypted };
                // btd's: the class the pairer says (a search's given at
                // connect, the device's page's, or its bond's).
                if a2dp::is_audio_class(class) {
                    return self.start_speaker(handle);
                }
                self.start_classic(handle, peer, security);
            }
            ClassicSaid::Failed(peer, why) => {
                self.log.push(format!("{peer} classic: failed: {why:?}"));
                self.back = None;
                if self.pairing {
                    self.classic_answers.push(said);
                }
                self.pairing = false;
            }
        }
    }

    /// btd's `Speakers::start`: a headset's source started (k219-a2dp-1).
    fn start_speaker(&mut self, handle: u16) {
        if self.speakers.iter().any(|s| s.handle == handle) {
            return;
        }
        self.speakers.push(Speaker { handle, source: a2dp::Source::new(), streamer: None, sent: 0, said: Vec::new() });
        let now = self.now();
        self.speaker(handle, &mut |s, o| s.start(now, o));
    }

    /// btd's `Speakers::call`: the source called, what it says done.
    fn speaker(&mut self, handle: u16, call: &mut dyn FnMut(&mut a2dp::Source, &mut dyn FnMut(a2dp::Out))) {
        let now = self.now();
        let info = self.info;
        let Some(speaker) = self.speakers.iter_mut().find(|s| s.handle == handle) else { return };
        let mut refused = Vec::new();
        let mut close = false;
        let mut ready = None;
        let (engine, queue) = (&mut self.engine, &mut self.queue);
        call(&mut speaker.source, &mut |o| match o {
            a2dp::Out::Connect(psm) => {
                if engine.connect(handle, psm, now / 10, &mut |o| Self::put(queue, &info, o)).is_err() {
                    refused.push(psm);
                }
            }
            a2dp::Out::Send { cid, payload } => engine.send(handle, cid, payload, &mut |o| Self::put(queue, &info, o)).unwrap(),
            a2dp::Out::Disconnect(cid) => engine.disconnect(handle, cid, now / 10, &mut |o| Self::put(queue, &info, o)),
            a2dp::Out::Ready(r) => ready = Some(r),
            a2dp::Out::Started => speaker.said.push(String::from("started")),
            a2dp::Out::Suspended => speaker.said.push(String::from("suspended")),
            a2dp::Out::Closed => {
                speaker.said.push(String::from("closed"));
                close = true;
            }
            a2dp::Out::Failed(why) => {
                speaker.said.push(format!("failed: {why:?}"));
                close = true;
            }
        });
        if let Some(r) = ready {
            speaker.said.push(format!("ready: {} Hz, bitpool {}, MTU {}", r.config.rate, r.config.bitpool, r.mtu));
        }
        for psm in refused {
            self.speaker(handle, &mut |s, o| s.closed(0, psm, now, o));
        }
        if close {
            self.speakers.retain(|s| s.handle != handle);
            self.disconnect(handle, classic::TERMINATED);
        }
    }

    /// The tone sent to each streaming headset (btd's card's samples).
    fn play_tone(&mut self) {
        let now = self.now();
        let info = self.info;
        for speaker in self.speakers.iter_mut() {
            if speaker.streamer.is_none() {
                if let Some((cid, ready)) = speaker.source.stream() {
                    speaker.streamer = a2dp::Streamer::new(cid, ready);
                }
            }
            let (Some(streamer), true) = (speaker.streamer.as_mut(), speaker.source.is_streaming()) else { continue };
            let rate = streamer.config().rate as f64;
            let (engine, queue, sent, handle) = (&mut self.engine, &mut self.queue, &mut speaker.sent, speaker.handle);
            streamer.pump(now, false, &mut |pcm| {
                for frame in pcm.chunks_exact_mut(2) {
                    let v = ((*sent as f64) * 2.0 * std::f64::consts::PI * 440.0 / rate).sin() * 8000.0;
                    frame[0] = v as i16;
                    frame[1] = v as i16;
                    *sent += 1;
                }
                128
            }, &mut |_| true, &mut |cid, packet| engine.send(handle, cid, packet, &mut |o| Self::put(queue, &info, o)).is_ok());
        }
    }

    /// btd's `Keyboards::start_classic`.
    fn start_classic(&mut self, handle: u16, peer: crate::Address, security: Security) {
        if self.classic_boards.iter().any(|b| b.handle == handle) {
            return self.hid(handle, |c, o| c.security(security, o));
        }
        if self.needs.is_none() {
            return;
        }
        let back = self.back.take() == Some(handle);
        self.classic_boards.push(ClassicBoard {
            handle,
            peer,
            client: Box::new(hidp::Client::new(security)),
            map: None,
            boot: false,
            keyboard: BootKeyboard::new(),
            decoder: Decoder::new(),
        });
        let now = self.now();
        if back {
            let kept = self.descriptors.iter().find(|(p, _)| *p == peer).map(|(_, d)| d.clone());
            self.log.push(format!("link {handle:#x}: a keyboard back, its channels awaited ({})", if kept.is_some() { "its descriptor kept" } else { "no descriptor kept" }));
            self.hid(handle, |c, o| c.again(kept.as_deref(), now, o));
        } else {
            self.hid(handle, |c, o| c.start(now, o));
        }
    }

    /// btd's `Keyboards::classic`: the client called, what it says done
    /// (`classic_out`); a channel L2CAP would not ask for told to it as
    /// refused; the link closed if it is to be.
    fn hid(&mut self, handle: u16, call: impl FnOnce(&mut hidp::Client, &mut dyn FnMut(hidp::Out))) {
        let Some(board) = self.classic_boards.iter_mut().find(|b| b.handle == handle) else { return };
        let mut said = VecDeque::new();
        call(&mut board.client, &mut |o| said.push_back(hid_owned(o)));
        let mut close = None;
        let info = self.info;
        let now = self.now();
        while let Some(s) = said.pop_front() {
            let Some(board) = self.classic_boards.iter_mut().find(|b| b.handle == handle) else { return };
            let queue = &mut self.queue;
            match s {
                HidSaid::Connect(psm) => {
                    if self.engine.connect(handle, psm, now / 10, &mut |o| Self::put(queue, &info, o)).is_err() {
                        self.log.push(format!("link {handle:#x}: a channel to PSM {psm:#x} not asked for"));
                        board.client.closed(0, psm, now, &mut |o| said.push_back(hid_owned(o)));
                    }
                }
                HidSaid::Send(cid, payload) => {
                    self.engine.send(handle, cid, &payload, &mut |o| Self::put(queue, &info, o)).unwrap();
                }
                HidSaid::Disconnect(cid) => self.engine.disconnect(handle, cid, now / 10, &mut |o| Self::put(queue, &info, o)),
                HidSaid::NeedsSecurity => {
                    self.log.push(format!("link {handle:#x}: a keyboard must be paired with a passkey; this one was not: closed, and its bond forgotten (bt pair it again, with a passkey)"));
                    close = Some(classic::AUTHENTICATION_FAILURE);
                }
                HidSaid::Ready { boot: true, fallback, .. } => {
                    board.boot = true;
                    self.log.push(format!("link {handle:#x}: a classic keyboard (the boot protocol: {fallback:?}), typing"));
                }
                HidSaid::Ready { descriptor, .. } => match Descriptor::parse(&descriptor) {
                    Ok(d) if d.applications().any(|a| a == hid_report::KEYBOARD) => {
                        self.log.push(format!("link {handle:#x}: a classic keyboard ({} bytes of report descriptor), typing", descriptor.len()));
                        board.map = Some(Box::new(d));
                        let peer = board.peer;
                        self.descriptors.retain(|(p, _)| *p != peer);
                        self.descriptors.push((peer, descriptor));
                    }
                    _ => close = Some(classic::TERMINATED),
                },
                HidSaid::Report(report) => {
                    let boot = if board.boot {
                        report.get(..8).map(|r| r.try_into().unwrap())
                    } else {
                        board.map.as_deref().and_then(|d| hid_report::keyboard(d, &report))
                    };
                    let Some(boot) = boot else { continue };
                    let (screen, codes) = (&mut self.screen, &mut self.codes);
                    let ClassicBoard { keyboard, decoder, .. } = board;
                    keyboard.feed(&boot, |code, pressed| press(decoder, screen, codes, true, code, pressed));
                }
                HidSaid::Unplugged => {
                    self.log.push(format!("link {handle:#x}: the device unplugged its virtual cable: closed"));
                    close = Some(classic::TERMINATED);
                }
                HidSaid::Failed(why) => {
                    self.log.push(format!("link {handle:#x}: the HID profile failed ({why:?}): closed"));
                    close = Some(classic::TERMINATED);
                }
            }
        }
        if let Some(reason) = close {
            if reason == classic::AUTHENTICATION_FAILURE {
                if let Some(peer) = self.classic_boards.iter().find(|b| b.handle == handle).map(|b| b.peer) {
                    if self.classic.forget(&peer) {
                        self.log.push(format!("{peer} classic: its Just Works bond forgotten"));
                    }
                    self.descriptors.retain(|(p, _)| *p != peer);
                }
            }
            self.end_classic(handle);
            self.disconnect(handle, reason);
        }
    }

    fn end_classic(&mut self, handle: u16) {
        let Some(at) = self.classic_boards.iter().position(|b| b.handle == handle) else { return };
        let mut board = self.classic_boards.remove(at);
        let (screen, codes) = (&mut self.screen, &mut self.codes);
        let ClassicBoard { keyboard, decoder, .. } = &mut board;
        keyboard.let_go(|code, pressed| press(decoder, screen, codes, true, code, pressed));
    }

    fn channel(&mut self, note: ChannelNote) {
        let now = self.now();
        let speaker = |h: &u16| self.speakers.iter().any(|s| s.handle == *h);
        match note {
            ChannelNote::Opened { handle, cid, psm, mtu } if speaker(&handle) => self.speaker(handle, &mut |s, o| s.opened(cid, psm, mtu, now, o)),
            ChannelNote::Closed { handle, cid, psm } if speaker(&handle) => self.speaker(handle, &mut |s, o| s.closed(cid, psm, now, o)),
            // A channel the device opened on a link without a keyboard:
            // closed (btd).
            ChannelNote::Opened { handle, cid, .. } if !self.classic_boards.iter().any(|b| b.handle == handle) => {
                let (queue, info) = (&mut self.queue, self.info);
                self.engine.disconnect(handle, cid, now / 10, &mut |o| Self::put(queue, &info, o));
            }
            ChannelNote::Opened { handle, cid, psm, mtu } => self.hid(handle, |c, o| c.opened(cid, psm, mtu, now, o)),
            ChannelNote::Closed { handle, cid, psm } => self.hid(handle, |c, o| c.closed(cid, psm, now, o)),
        }
    }

    /// L2CAP's frames, cut to the radio's LE ACL size (btd's `put`).
    fn put(queue: &mut VecDeque<Vec<u8>>, info: &Info, o: L2Out) {
        if let L2Out::Frame { handle, frame } = o {
            let size = if info.le_acl_length > 0 { info.le_acl_length } else { info.acl_length };
            l2cap::fragment(handle, frame, usize::from(size.max(1)), |p| queue.push_back(p.to_vec()));
        }
    }

    fn disconnect(&mut self, handle: u16, reason: u8) {
        let [h0, h1] = handle.to_le_bytes();
        self.controller.send(op::DISCONNECT, &[h0, h1, reason]).unwrap();
    }

    /// btd's `act`.
    fn act(&mut self, said: Said) {
        let now = self.now();
        let info = self.info;
        match said {
            Said::Command(opcode, p) => self.controller.send(opcode, &p).unwrap(),
            Said::Smp(handle, pdu) => {
                let queue = &mut self.queue;
                self.engine.send_fixed(handle, CID_SMP, &pdu, &mut |o| Self::put(queue, &info, o));
            }
            Said::Allow(handle, on) => {
                self.engine.allow_pairing(handle, on);
            }
            Said::Security(handle, security) => {
                let queue = &mut self.queue;
                self.engine.set_security(handle, security, now / 10, &mut |o| Self::put(queue, &info, o));
                if security == Security::None {
                    self.end(handle);
                } else {
                    self.board_security(handle, security);
                }
            }
            Said::Show(_) | Said::Compare(_) => self.answers.push(said),
            Said::Ask => {
                self.answers.push(said);
                self.asked = true;
            }
            Said::Connected(handle, peer) => self.log.push(format!("link {handle:#x} to {}: connected, as asked; securing it", text(&peer))),
            Said::Paired(handle, peer, bond) => {
                self.log.push(format!("link {handle:#x}: paired with {} ({:?}){}", text(&peer), bond.method, if bond.bonding { "; bonded" } else { "" }));
                if self.pairing {
                    self.answers.push(said);
                }
                self.pairing = false;
                let security = if bond.authenticated { Security::Authenticated } else { Security::Encrypted };
                self.start_board(handle, peer, security);
            }
            Said::Secured(handle, peer, authenticated) => {
                self.log.push(format!("link {handle:#x}: {} connected, encrypted with its bond (authenticated {authenticated})", text(&peer)));
                if self.pairing {
                    self.answers.push(said);
                }
                self.pairing = false;
                let security = if authenticated { Security::Authenticated } else { Security::Encrypted };
                self.start_board(handle, peer, security);
            }
            Said::Failed(peer, why) => {
                self.log.push(format!("{}: failed: {why:?}", text(&peer)));
                if self.pairing {
                    self.answers.push(said);
                }
                self.pairing = false;
            }
        }
    }

    /// btd's `Keyboards::start`.
    fn start_board(&mut self, handle: u16, peer: Address, security: Security) {
        if let Some(board) = self.boards.iter_mut().find(|b| b.handle == handle) {
            board.security = security;
            return self.board_security(handle, security);
        }
        let Some(needs) = self.needs else { return };
        if !self.engine.att_client(handle, true) {
            return;
        }
        let config = hogp::Config { mtu: att::MTU_MAX, needs };
        self.boards.push(Board {
            handle,
            peer,
            client: hogp::Client::new(config, security),
            map: None,
            boot: false,
            keyboard: BootKeyboard::new(),
            decoder: Decoder::new(),
            repeat: Repeat::new(),
            security,
        });
        let now = self.now();
        let mut said = Vec::new();
        self.boards.last_mut().unwrap().client.start(now, &mut |o| said.push(board_owned(o)));
        self.board_said(handle, said);
    }

    fn board_security(&mut self, handle: u16, security: Security) {
        let now = self.now();
        let Some(board) = self.boards.iter_mut().find(|b| b.handle == handle) else { return };
        board.security = security;
        let mut said = Vec::new();
        board.client.security(security, now, &mut |o| said.push(board_owned(o)));
        self.board_said(handle, said);
    }

    /// btd's `board_out`, for each thing said; then the link closed if
    /// one of them said so.
    fn board_said(&mut self, handle: u16, said: Vec<BoardSaid>) {
        let mut close = None;
        let info = self.info;
        let now = self.controller.transport().now;
        for s in said {
            let Some(board) = self.boards.iter_mut().find(|b| b.handle == handle) else { return };
            match s {
                BoardSaid::Send(pdu) => {
                    let queue = &mut self.queue;
                    self.engine.send_fixed(handle, CID_ATT, &pdu, &mut |o| Self::put(queue, &info, o));
                }
                BoardSaid::NeedsSecurity(wanted) if board.security < wanted => {
                    self.log.push(format!("link {handle:#x}: a keyboard must be paired with a passkey; this one was not: closed, and its bond forgotten (bt pair it again, with a passkey)"));
                    close = Some(le::AUTHENTICATION_FAILURE);
                }
                BoardSaid::NeedsSecurity(_) => {}
                BoardSaid::Ready { boot: true, .. } => {
                    board.boot = true;
                    self.log.push(format!("link {handle:#x}: a keyboard (the boot protocol), typing"));
                }
                BoardSaid::Ready { map, .. } => match Descriptor::parse(&map) {
                    Ok(d) if d.applications().any(|a| a == hid_report::KEYBOARD) => {
                        self.log.push(format!("link {handle:#x}: a keyboard ({} bytes of Report Map), typing", map.len()));
                        board.map = Some(Box::new(d));
                    }
                    other => {
                        self.log.push(format!("link {handle:#x}: not a keyboard ({}): closed", other.is_ok()));
                        close = Some(le::TERMINATED);
                    }
                },
                BoardSaid::Report(report) => {
                    let boot = if board.boot {
                        report.get(..8).map(|r| r.try_into().unwrap())
                    } else {
                        board.map.as_deref().and_then(|d| hid_report::keyboard(d, &report))
                    };
                    let Some(boot) = boot else { continue };
                    let (screen, codes) = (&mut self.screen, &mut self.codes);
                    let Board { keyboard, decoder, repeat, .. } = board;
                    keyboard.feed(&boot, |code, pressed| press(decoder, screen, codes, true, code, pressed));
                    repeat.held(keyboard.held(), now / 10);
                }
                BoardSaid::Failed(why) => {
                    self.log.push(format!("link {handle:#x}: HID over GATT failed ({why:?}): closed"));
                    close = Some(le::TERMINATED);
                }
            }
        }
        if let Some(reason) = close {
            // btd's `note_refused`, then its drive loop: a Just Works
            // keyboard's bond forgotten (bt-classic-1's fix of bt-sim-1's
            // bug).
            if reason == le::AUTHENTICATION_FAILURE {
                if let Some(peer) = self.boards.iter().find(|b| b.handle == handle).map(|b| b.peer) {
                    if self.central.forget(&peer) {
                        self.log.push(format!("{}: its Just Works bond forgotten", text(&peer)));
                    }
                }
            }
            self.end(handle);
            self.disconnect(handle, reason);
        }
    }

    /// btd's `Keyboards::end`.
    fn end(&mut self, handle: u16) {
        let Some(at) = self.boards.iter().position(|b| b.handle == handle) else { return };
        let mut board = self.boards.remove(at);
        let (screen, codes) = (&mut self.screen, &mut self.codes);
        let Board { keyboard, decoder, .. } = &mut board;
        keyboard.let_go(|code, pressed| press(decoder, screen, codes, true, code, pressed));
        self.engine.att_client(handle, false);
    }

    /// One turn of btd's drive loop, then 10 ms.
    fn step(&mut self) {
        self.take_notes();
        let now = self.now();
        let mut bytes = [0u8; EVENT_MAX];
        while let Some(n) = self.controller.next_event(&mut bytes) {
            let Some(event) = Event::parse(&bytes[..n]) else { continue };
            let mut said = Vec::new();
            if self.central.is_scanning() && event.code == ev::LE_META {
                for report in found_in(&event).into_iter().flatten().filter(|r| r.le) {
                    let address = Address { bytes: report.address.0, random: report.random };
                    if self.central.advertised(address, report.connectable, now, &mut |d| said.push(owned(d))) {
                        self.log.push(format!("a bonded device is back, at {}: reconnecting", text(&address)));
                    }
                }
            }
            let mut classic_said = Vec::new();
            if self.classic.on_event(&event, now, &mut |d| classic_said.push(classic_owned(d))) {
                self.acts(said);
                self.classic_acts(classic_said);
                continue;
            }
            match policy::on_event(&mut self.controller, &event) {
                Act::LinkUp { handle, address, le: true, random, central: is_central } if !self.central.accepts(&address, random, is_central) => {
                    self.log.push(format!("link {handle:#x} to {address}: not asked for, closed"));
                    self.disconnect(handle, le::TERMINATED);
                }
                Act::LinkUp { handle, address, le: false, .. } if !self.classic.accepts(&address) => {
                    self.log.push(format!("link {handle:#x} to {address} (classic): not asked for, closed"));
                    self.disconnect(handle, classic::TERMINATED);
                }
                Act::LinkUp { handle, address, le: false, .. } => {
                    assert!(self.engine.link_up(handle, false));
                    self.classic_links.push(handle);
                    self.log.push(format!("link {handle:#x} to {address} up"));
                    self.classic.start(handle, &address, now, &mut |d| classic_said.push(classic_owned(d)));
                }
                Act::LinkUp { handle, address, le, random, .. } => {
                    assert!(le && self.engine.link_up(handle, le));
                    self.log.push(format!("link {handle:#x} to {address} up"));
                    self.central.start(handle, &address, random, now, &mut |d| said.push(owned(d)));
                }
                Act::ConnectFailed { status } => self.central.connect_failed(status, &mut |d| said.push(owned(d))),
                Act::ClassicFailed { address, status } => self.classic.connect_failed(&address, status, &mut |d| classic_said.push(classic_owned(d))),
                Act::LinkDown { handle, reason } => {
                    self.end(handle);
                    self.end_classic(handle);
                    self.speakers.retain(|s| s.handle != handle);
                    self.classic_links.retain(|&h| h != handle);
                    let (queue, info) = (&mut self.queue, self.info);
                    self.engine.link_down(handle, &mut |o| Self::put(queue, &info, o));
                    self.central.link_down(handle, &mut |d| said.push(owned(d)));
                    self.classic.link_down(handle, &mut |d| classic_said.push(classic_owned(d)));
                    self.log.push(format!("link {handle:#x} down ({reason:#x})"));
                }
                Act::Encryption { handle, on, enabled } if self.classic_links.contains(&handle) => {
                    if enabled != policy::REFRESHED {
                        self.classic.encryption(handle, if on { 0 } else { 1 }, enabled, &mut |d| classic_said.push(classic_owned(d)));
                    }
                    if !on || (enabled != classic::AES_CCM && enabled != policy::REFRESHED) {
                        let (queue, info) = (&mut self.queue, self.info);
                        self.engine.set_security(handle, Security::None, now / 10, &mut |o| Self::put(queue, &info, o));
                        self.end_classic(handle);
                    }
                }
                Act::Encryption { handle, on, .. } => self.central.encryption(handle, on, &mut |d| said.push(owned(d))),
                Act::Refused { what, address } => self.log.push(format!("refused {what} from {address:?}")),
                _ => {}
            }
            self.acts(said);
            self.classic_acts(classic_said);
        }
        // Page scan while a classic bond exists (btd).
        if self.classic.page_scan() != self.page_scan {
            self.page_scan = !self.page_scan;
            self.controller.send(op::WRITE_SCAN_ENABLE, &[if self.page_scan { 2 } else { 0 }]).unwrap();
            self.log.push(format!("page scan {}", if self.page_scan { "on" } else { "off" }));
        }
        // Its ACL packets, to L2CAP.
        while let Some(packet) = self.air().acl.pop_front() {
            let mut mine = None;
            let mut data = None;
            let mut notes = Vec::new();
            let (queue, info) = (&mut self.queue, self.info);
            self.engine.receive(&packet, now / 10, &mut |o| match o {
                L2Out::Fixed { handle, cid, payload } => mine = Some((handle, cid, payload.to_vec())),
                L2Out::Data { handle, cid, payload } => data = Some((handle, cid, payload.to_vec())),
                L2Out::Opened { handle, cid, psm, mtu } => notes.push(ChannelNote::Opened { handle, cid, psm, mtu }),
                L2Out::Closed { handle, cid, psm } => notes.push(ChannelNote::Closed { handle, cid, psm }),
                o => Self::put(queue, &info, o),
            });
            for note in notes {
                self.channel(note);
            }
            if let Some((handle, cid, payload)) = data {
                if self.speakers.iter().any(|s| s.handle == handle) {
                    self.speaker(handle, &mut |s, o| s.data(cid, &payload, now, o));
                } else {
                    self.hid(handle, |c, o| c.data(cid, &payload, now, o));
                }
            }
            match mine {
                Some((handle, CID_SMP, pdu)) => {
                    let mut said = Vec::new();
                    let random = &mut self.random;
                    self.central.smp(handle, &pdu, now, &mut |b| random.fill(b), &mut |d| said.push(owned(d)));
                    self.acts(said);
                }
                Some((handle, CID_ATT, pdu)) => {
                    let Some(board) = self.boards.iter_mut().find(|b| b.handle == handle) else { continue };
                    let mut said = Vec::new();
                    board.client.receive(&pdu, now, &mut |o| said.push(board_owned(o)));
                    self.board_said(handle, said);
                }
                _ => {}
            }
        }
        // Keyboards' timeouts and repeats.
        for handle in self.boards.iter().map(|b| b.handle).collect::<Vec<_>>() {
            let Some(board) = self.boards.iter_mut().find(|b| b.handle == handle) else { continue };
            let mut said = Vec::new();
            board.client.tick(now, &mut |o| said.push(board_owned(o)));
            if let Some(code) = board.repeat.due(now / 10) {
                press(&mut board.decoder, &mut self.screen, &mut self.codes, false, code, true);
            }
            self.board_said(handle, said);
        }
        for handle in self.classic_boards.iter().map(|b| b.handle).collect::<Vec<_>>() {
            self.hid(handle, |c, o| c.tick(now, o));
        }
        for handle in self.speakers.iter().map(|s| s.handle).collect::<Vec<_>>() {
            self.speaker(handle, &mut |s, o| s.tick(now, o));
        }
        self.play_tone();
        if now >= self.next_tick {
            let mut said = Vec::new();
            let mut classic_said = Vec::new();
            let mut notes = Vec::new();
            self.central.tick(now, &mut |d| said.push(owned(d)));
            self.classic.tick(now, &mut |d| classic_said.push(classic_owned(d)));
            let (queue, info) = (&mut self.queue, self.info);
            self.engine.tick(now / 10, &mut |o| {
                if let L2Out::Closed { handle, cid, psm } = o {
                    notes.push(ChannelNote::Closed { handle, cid, psm });
                }
                Self::put(queue, &info, o)
            });
            self.acts(said);
            self.classic_acts(classic_said);
            for note in notes {
                self.channel(note);
            }
            self.next_tick = now + 500;
        }
        // The user, reading what the keyboard shows (a person: once the
        // digits are there, and ASK has come).
        self.take_notes();
        if self.asked {
            let shown = self.passkey(A).or(self.passkey(JW));
            if let Some(value) = self.types.or(shown) {
                self.asked = false;
                let mut said = Vec::new();
                let random = &mut self.random;
                assert!(self.central.passkey(Some(value), &mut |b| random.fill(b), &mut |d| said.push(owned(d))));
                self.acts(said);
            }
        }
        while let Some(packet) = self.queue.pop_front() {
            self.air().send_acl(&packet);
        }
        self.controller.transport().pause();
        self.take_notes();
    }

    /// Steps until `done`, for at most `ms`.
    fn run_until(&mut self, ms: u64, mut done: impl FnMut(&Host) -> bool) -> bool {
        let end = self.now() + ms;
        while self.now() < end {
            if done(self) {
                return true;
            }
            self.step();
        }
        done(self)
    }

    fn run(&mut self, ms: u64) {
        self.run_until(ms, |_| false);
    }
}

/// btd's `press`: one key down or up, through the PS/2 decoder, out as
/// terminal bytes and (not a repeat) its code.
fn press(decoder: &mut Decoder, screen: &mut Vec<u8>, codes: &mut Vec<(u16, bool)>, events: bool, code: u16, pressed: bool) {
    let Some((bytes, length)) = evdev::scancode(code, pressed) else { return };
    for &byte in &bytes[..length] {
        let Some(event) = decoder.feed(byte) else { continue };
        if events {
            codes.push((code, event.pressed));
        }
        if let Some(text) = terminal_bytes(event, decoder.control_held(), decoder.alt_held()) {
            screen.extend_from_slice(text.as_bytes());
        }
    }
}

const A: usize = 0;
const JW: usize = 1;

#[test]
fn the_radio_starts_as_a_controller_and_finds_its_keyboards() {
    let mut host = Host::new();
    assert_eq!(host.info.address.0, RADIO_ADDRESS);
    assert!(host.info.le);
    assert_eq!((host.info.le_acl_length, host.info.le_acl_packets), (u16::from(LE_ACL_LENGTH), LE_ACL_PACKETS));
    assert_eq!((host.info.hci_version, host.info.manufacturer), (HCI_VERSION, MANUFACTURER));
    // A search: both keyboards, named, connectable, keyboards.
    host.controller.scan(1).unwrap();
    let mut found = [None; 5];
    while host.controller.next_found(&mut found).is_some() {}
    let mut names: Vec<_> =
        found.iter().flatten().map(|f| (f.address.0, f.random, f.connectable, f.kind(), String::from_utf8_lossy(f.name()).into_owned())).collect();
    names.sort();
    assert_eq!(names.len(), 5, "{names:?}");
    assert_eq!(names[0].0, PASSKEY_KEYBOARD.address.bytes);
    assert_eq!(names[0].4, "TaaJ sim keyboard");
    assert_eq!(names[1].4, "TaaJ JW keyboard");
    assert!(names[..2].iter().all(|n| n.1 && n.2 && n.3 == Some("keyboard")), "{names:?}");
    // The classic ones, by inquiry (bt-classic-hid-1): public addresses,
    // their class a keyboard's, their names in the extended response.
    assert_eq!(names[2].0, CLASSIC_KEYBOARD.address.0);
    assert_eq!(names[2].4, "TaaJ classic keyboard");
    assert_eq!(names[3].4, "TaaJ classic JW keyboard");
    assert!(names[2..4].iter().all(|n| !n.1 && n.3 == Some("keyboard")), "{names:?}");
    // And the headset (k219-a2dp-1): its class an audio device's.
    assert_eq!((names[4].0, names[4].3, names[4].4.as_str()), (CLASSIC_HEADSET.address.0, Some("headset"), "TaaJ headset"));
    assert!(found.iter().flatten().filter(|f| !f.le).all(|f| f.class == Some(if f.address == CLASSIC_HEADSET.address { CLASS_HEADSET } else { CLASS_KEYBOARD })));
    assert!(found.iter().flatten().filter(|f| !f.le).all(|f| a2dp::is_audio_class(f.class.unwrap()) == (f.address == CLASSIC_HEADSET.address)));
    host.controller.stop_scan().unwrap();
}

#[test]
fn the_passkey_keyboard_pairs_types_goes_away_comes_back_and_types_again() {
    let mut host = Host::new();
    host.pair(PASSKEY_KEYBOARD.address).unwrap();
    assert!(host.run_until(10_000, |h| h.said("paired with")), "{:?}", host.log);
    // The keyboard showed six digits, the host asked for them.
    let shown = host.passkey(A).expect("the keyboard shows a passkey");
    assert!(shown <= smp::PASSKEY_MAX);
    assert_eq!(host.answers[0], Said::Ask, "the host's user types: the keyboard only shows");
    assert!(matches!(host.answers[1], Said::Paired(_, _, b) if b.authenticated && b.bonding), "{:?}", host.answers);
    assert!(host.said("paired with C2:54:61:61:4A:01 random (Passkey"), "{:?}", host.log);
    assert!(host.run_until(10_000, |h| h.screen.ends_with(b"\n")), "{:?}", host.log);
    assert_eq!(String::from_utf8_lossy(&host.screen), "echo bt-typed-ok\n");
    // (Enter's up comes a report later.)
    host.run(2 * REPORT_GAP_MS);
    assert!(host.said(&format!("a keyboard ({} bytes of Report Map), typing", REPORT_MAP.len())), "{:?}", host.log);
    // Each key down then up, in order; nothing repeated.
    assert_eq!(host.codes.len(), 2 * TYPED.len());
    assert!(host.codes.chunks(2).all(|c| c[0].1 && !c[1].1 && c[0].0 == c[1].0));
    assert!(host.noted(|n| matches!(n, Note::Notifications { device: A, on: true })));
    assert!(!host.noted(|n| matches!(n, Note::Insecure { .. })), "nothing refused for want of security");
    // It goes away; the host scans for it, and it comes back without a
    // pairing.
    let passkeys = host.passkeys();
    assert!(host.run_until(10_000, |h| h.said("a bonded device is back, at C2:54:61:61:4A:01 random: reconnecting")), "{:?}", host.log);
    assert!(host.said(&format!("down ({DROP_REASON:#x})")));
    assert!(host.run_until(10_000, |h| h.said("encrypted with its bond (authenticated true)")), "{:?}", host.log);
    assert!(host.run_until(10_000, |h| h.screen.ends_with(b"echo bt-again-ok\n")), "{:?} {:?}", host.log, String::from_utf8_lossy(&host.screen));
    assert_eq!(String::from_utf8_lossy(&host.screen), "echo bt-typed-ok\necho bt-again-ok\n");
    assert_eq!(host.passkeys(), passkeys, "no pairing on the way back");
    assert!(host.noted(|n| matches!(n, Note::Encrypted { device: A, bonded: true })));
    // And it stays.
    host.run(10_000);
    assert_eq!(String::from_utf8_lossy(&host.screen), "echo bt-typed-ok\necho bt-again-ok\n");
    assert!(host.air().radio.linked(A));
    assert_eq!(host.central.bonds().count(), 1);
    // Every packet the host sent was given back.
    let air = host.air();
    assert!(air.sent > 50);
    assert_eq!(air.completed, air.sent);
}

#[test]
fn the_passkey_keyboard_types_only_once_asked_for_its_reports() {
    // A host that pairs and never reads the HID service.
    let mut host = Host::new();
    host.needs = None;
    host.pair(PASSKEY_KEYBOARD.address).unwrap();
    assert!(host.run_until(10_000, |h| h.said("paired with")));
    host.run(10_000);
    assert!(!host.noted(|n| matches!(n, Note::Typing { .. })), "{:?}", host.notes);
}

#[test]
fn a_keyboard_that_is_not_pushy_types_nothing_on_a_just_works_link() {
    // Just Works, and a host that takes an encrypted link: notifications
    // on, and still the keyboard waits for a passkey's link.
    let polite = Device { io: smp::io::NO_INPUT_NO_OUTPUT, mitm: false, needs: Security::Encrypted, ..PASSKEY_KEYBOARD };
    let mut host = Host::with([polite, JUST_WORKS_KEYBOARD]);
    host.needs = Some(Security::Encrypted);
    host.pair(polite.address).unwrap();
    assert!(host.run_until(10_000, |h| h.noted(|n| matches!(n, Note::Notifications { device: A, on: true }))), "{:?}", host.log);
    host.run(10_000);
    assert!(!host.noted(|n| matches!(n, Note::Typing { .. })), "{:?}", host.notes);
    assert!(host.screen.is_empty());
}

#[test]
fn each_keyboard_without_a_link_is_reported_once_a_scan() {
    let mut radio = Radio::default();
    let mut reported = Vec::new();
    let scan = |radio: &mut Radio, on: u8, now: u64, reported: &mut Vec<usize>| {
        radio.command(&[0x0C, 0x20, 2, on, 1], now, &mut |_| {}, &mut |o| {
            if let Out::Note(Note::Advertised { device }) = o {
                reported.push(device);
            }
        });
    };
    scan(&mut radio, 1, 0, &mut reported);
    assert_eq!(reported, [A, JW]);
    for now in [10, 1000, 60_000] {
        radio.tick(now, &mut |o| assert!(!matches!(o, Out::Note(Note::Advertised { .. }))));
    }
    // A, connected: not reported by the next scan.
    let mut p = [0u8; 25];
    p[5] = 1;
    p[6..12].copy_from_slice(&PASSKEY_KEYBOARD.address.bytes);
    radio.command(&[&[0x0D, 0x20, 25][..], &p].concat(), 0, &mut |_| {}, &mut |_| {});
    assert!(radio.linked(A));
    reported.clear();
    scan(&mut radio, 0, 70_000, &mut reported);
    scan(&mut radio, 1, 70_000, &mut reported);
    assert_eq!(reported, [JW]);
}

#[test]
fn the_just_works_keyboard_is_bonded_but_closed_and_never_types() {
    let mut host = Host::new();
    host.pair(JUST_WORKS_KEYBOARD.address).unwrap();
    assert!(host.run_until(10_000, |h| h.said("a keyboard must be paired with a passkey")), "{:?}", host.log);
    assert!(matches!(host.answers[..], [Said::Paired(_, _, b)] if !b.authenticated), "no passkey asked or shown: {:?}", host.answers);
    assert!(host.said("(JustWorks); bonded"), "{:?}", host.log);
    // It typed (pushy), and none of it was taken.
    assert!(host.run_until(5_000, |h| h.noted(|n| matches!(n, Note::Disconnected { device: JW, reason: le::AUTHENTICATION_FAILURE }))));
    assert!(host.noted(|n| matches!(n, Note::Typing { device: JW })), "the keyboard tried to type");
    assert!(host.screen.is_empty() && host.codes.is_empty(), "{:?}", String::from_utf8_lossy(&host.screen));
    // Its bond forgotten: of no use, and kept it would be reconnected
    // each time it advertises (below).
    assert!(host.said("its Just Works bond forgotten"), "{:?}", host.log);
    assert_eq!(host.central.bonds().count(), 0);
    // What the host does with it after, for a minute: nothing typed,
    // ever - however often it comes back (below).
    host.run(60_000);
    assert!(host.screen.is_empty() && host.codes.is_empty());
}

/// bt-sim-1's bug, fixed in bt-classic-1: a Just Works keyboard closed
/// for want of a passkey kept its bond, so whenever it advertised it was
/// reconnected, encrypted with that bond - a success for the central,
/// whose wait started over - read, and closed again: 400 times a minute
/// against this radio. Its bond is now forgotten when it is closed.
#[test]
fn a_just_works_keyboard_closed_for_its_pairing_is_not_reconnected_over_and_over() {
    let mut host = Host::new();
    host.pair(JUST_WORKS_KEYBOARD.address).unwrap();
    assert!(host.run_until(10_000, |h| h.said("a keyboard must be paired with a passkey")));
    host.run(60_000);
    let back = host.log.iter().filter(|l| l.contains("a bonded device is back")).count();
    assert_eq!(back, 0, "reconnected {back} times in a minute");
}

#[test]
fn a_wrong_passkey_fails_and_nothing_is_typed_or_kept() {
    let mut host = Host::new();
    host.types = Some(999_999);
    host.pair(PASSKEY_KEYBOARD.address).unwrap();
    assert!(host.run_until(10_000, |h| h.said("failed")), "{:?}", host.log);
    assert!(matches!(host.answers.last(), Some(Said::Failed(_, Why::Pairing { .. }))), "{:?}", host.answers);
    host.run(5_000);
    assert!(host.noted(|n| matches!(n, Note::PairingFailed { device: A, .. })));
    assert!(!host.air().radio.bonded(A));
    assert_eq!(host.central.bonds().count(), 0);
    assert!(host.screen.is_empty());
}

#[test]
fn an_address_nobody_has_waits_until_the_connection_times_out() {
    let mut host = Host::new();
    let nobody = Address { bytes: [9, 9, 9, 9, 9, 0xC9], random: true };
    host.pair(nobody).unwrap();
    assert!(host.run_until(le::CONNECT_TIMEOUT_MS + 2_000, |h| h.said("failed")), "{:?}", host.log);
    assert!(matches!(host.answers.last(), Some(Said::Failed(_, Why::TimedOut))), "{:?}", host.answers);
    assert!(host.noted(|n| matches!(n, Note::NobodyThere { address } if *address == nobody)));
    // The radio takes the next connection.
    host.pair(PASSKEY_KEYBOARD.address).unwrap();
    assert!(host.run_until(10_000, |h| h.said("paired with")), "{:?}", host.log);
}

#[test]
fn both_keyboards_one_after_the_other_as_the_boot_test_does() {
    let mut host = Host::new();
    host.pair(PASSKEY_KEYBOARD.address).unwrap();
    assert!(host.run_until(10_000, |h| h.screen.ends_with(b"\n")));
    host.pair(JUST_WORKS_KEYBOARD.address).unwrap();
    assert!(host.run_until(10_000, |h| h.said("a keyboard must be paired with a passkey")), "{:?}", host.log);
    assert!(host.run_until(15_000, |h| h.screen.ends_with(b"echo bt-again-ok\n")), "{:?}", host.log);
    host.run(5_000);
    assert_eq!(String::from_utf8_lossy(&host.screen), "echo bt-typed-ok\necho bt-again-ok\n", "nothing of the Just Works keyboard's");
    let mut bonds: Vec<_> = host.central.bonds().map(|b| (b.peer.bytes, b.bond.authenticated)).collect();
    bonds.sort();
    // The Just Works keyboard's bond forgotten when it was closed.
    assert_eq!(bonds, [(PASSKEY_KEYBOARD.address.bytes, true)]);
}

/// The server alone: answers as GATT says.
fn ask(radio: &mut Radio, handle: u16, pdu: &[u8]) -> Vec<u8> {
    let mut frame = Vec::from(l2cap::header(pdu.len() as u16, CID_ATT));
    frame.extend_from_slice(pdu);
    let mut packet = Vec::from(crate::acl_header(handle, 2, frame.len() as u16));
    packet.extend_from_slice(&frame);
    let mut acl = Vec::new();
    radio.acl(&packet, 0, &mut |_| {}, &mut |o| {
        if let Out::Acl(p) = o {
            acl.push(p.to_vec());
        }
    });
    let mut reassembler = Reassembler::new();
    for p in acl {
        if let Some((_, whole)) = reassembler.push(&p) {
            let (cid, payload) = l2cap::parse(whole).unwrap();
            assert_eq!(cid, CID_ATT);
            return payload.to_vec();
        }
    }
    Vec::new()
}

fn connected(device: Address) -> (Radio, u16) {
    let mut radio = Radio::default();
    let mut p = [0u8; 25];
    p[5] = 1;
    p[6..12].copy_from_slice(&device.bytes);
    let mut command = vec![0x0D, 0x20, 25];
    command.extend_from_slice(&p);
    let mut handle = None;
    radio.command(&command, 0, &mut |_| {}, &mut |o| {
        if let Out::Note(Note::Connected { handle: h, .. }) = o {
            handle = Some(h);
        }
    });
    (radio, handle.expect("connected"))
}

#[test]
fn the_hid_service_is_closed_to_an_unencrypted_link_and_the_rest_open() {
    let (mut radio, h) = connected(PASSKEY_KEYBOARD.address);
    // The services, all three, in one answer at 23 bytes.
    assert_eq!(
        ask(&mut radio, h, &att::read_by_group_type_request(1, 0xFFFF, uuid::PRIMARY_SERVICE)),
        [0x11, 6, 1, 0, 3, 0, 0x00, 0x18, 4, 0, 19, 0, 0x12, 0x18, 20, 0, 22, 0, 0x0F, 0x18]
    );
    assert_eq!(ask(&mut radio, h, &att::read_by_group_type_request(23, 0xFFFF, uuid::PRIMARY_SERVICE)), [0x01, 0x10, 23, 0, att_error::ATTRIBUTE_NOT_FOUND]);
    // Characteristics: three at a time.
    let characteristics = ask(&mut radio, h, &att::read_by_type_request(4, 19, uuid::CHARACTERISTIC));
    assert_eq!(characteristics[..2], [0x09, 7]);
    assert_eq!(characteristics.len(), 2 + 3 * 7);
    // The name is anyone's; the Report Map, the CCCD are not.
    assert_eq!(ask(&mut radio, h, &att::read_request(3)), [&[0x0B][..], b"TaaJ sim keyboard"].concat());
    assert_eq!(ask(&mut radio, h, &att::read_request(8)), [0x01, 0x0A, 8, 0, att_error::INSUFFICIENT_AUTHENTICATION]);
    let mut write = [0u8; 8];
    let n = att::write(att_op::WRITE_REQUEST, 15, &[1, 0], &mut write).unwrap();
    assert_eq!(ask(&mut radio, h, &write[..n]), [0x01, 0x12, 15, 0, att_error::INSUFFICIENT_AUTHENTICATION]);
    // Descriptors.
    assert_eq!(ask(&mut radio, h, &att::find_information_request(15, 16)), [0x05, 1, 15, 0, 0x02, 0x29, 16, 0, 0x08, 0x29]);
    // All of them: as many as 23 bytes hold, five.
    assert_eq!(ask(&mut radio, h, &att::find_information_request(1, 0xFFFF)).len(), 2 + 5 * 4);
    assert_eq!(ask(&mut radio, h, &att::find_information_request(23, 30)), [0x01, 0x04, 23, 0, att_error::ATTRIBUTE_NOT_FOUND]);
    // Not served: errors, never silence.
    assert_eq!(ask(&mut radio, h, &[0x0E, 1, 0, 3, 0]), [0x01, 0x0E, 0, 0, att_error::REQUEST_NOT_SUPPORTED]);
    assert_eq!(ask(&mut radio, h, &att::read_request(99)), [0x01, 0x0A, 99, 0, att_error::INVALID_HANDLE]);
    assert_eq!(ask(&mut radio, h, &att::read_blob_request(3, 200)), [0x01, 0x0C, 3, 0, att_error::INVALID_OFFSET]);
    assert_eq!(ask(&mut radio, h, &att::read_by_type_request(5, 3, uuid::CHARACTERISTIC)), [0x01, 0x08, 5, 0, att_error::INVALID_HANDLE]);
}

#[test]
fn encryption_with_a_key_the_keyboard_does_not_have_is_refused() {
    let (mut radio, h) = connected(PASSKEY_KEYBOARD.address);
    let mut command = vec![0x19, 0x20, 28];
    command.extend_from_slice(&h.to_le_bytes());
    command.extend_from_slice(&[0; 10]);
    command.extend_from_slice(&[0xAB; 16]);
    let mut events = Vec::new();
    let mut notes = Vec::new();
    radio.command(&command, 0, &mut |_| {}, &mut |o| match o {
        Out::Event(e) => events.push(e.to_vec()),
        Out::Note(n) => notes.push(n),
        _ => {}
    });
    let [h0, h1] = h.to_le_bytes();
    assert_eq!(events, [vec![ev::COMMAND_STATUS, 4, 0, 1, 0x19, 0x20], vec![ev::ENCRYPTION_CHANGE, 4, 0x06, h0, h1, 0]]);
    assert_eq!(notes, [Note::WrongKey { device: A }]);
}

#[test]
fn every_character_the_keyboards_type_has_a_key() {
    for line in [TYPED, AGAIN, JUST_WORKS_TYPED] {
        assert!(line.iter().all(|&c| usage(c).is_some()), "{:?}", String::from_utf8_lossy(line));
        // No key twice in a row: the same key's up then down again is a
        // new press, but this keyboard sends no key between them.
        assert!(line.windows(2).all(|w| w[0] != w[1]));
    }
    // The classic lines' "ss" is typed (every key up between: a new
    // press), as the classic tests' screens show.
    for line in [CLASSIC_TYPED, CLASSIC_JUST_WORKS_TYPED] {
        assert!(line.iter().all(|&c| usage(c).is_some()), "{:?}", String::from_utf8_lossy(line));
    }
    assert_eq!(report(TYPED, 0), [0, 0, 0x08, 0, 0, 0, 0, 0]);
    assert_eq!(report(TYPED, 1), [0; 8]);
}

// The classic keyboards (bt-classic-hid-1).

const C: usize = 0;
const CJW: usize = 1;

#[test]
fn the_classic_keyboard_pairs_with_the_passkey_shown_and_types_in_the_report_protocol() {
    // One that stays (does not go away and come back).
    let stays = ClassicDevice { again: None, ..CLASSIC_KEYBOARD };
    let mut host = Host::with_classic(ALL, [stays, CLASSIC_JUST_WORKS, CLASSIC_HEADSET]);
    host.pair_classic(CLASSIC_KEYBOARD.address).unwrap();
    assert!(host.run_until(10_000, |h| h.said("paired with")), "{:?}", host.log);
    // The host showed six digits; the keyboard's user typed them.
    let [ClassicSaid::Show(shown), ClassicSaid::Paired(_, peer, true, _)] = host.classic_answers[..] else { panic!("{:?}", host.classic_answers) };
    assert_eq!(peer, CLASSIC_KEYBOARD.address);
    assert!(host.noted(|n| matches!(n, Note::ClassicPasskey { device: C, value } if *value == shown)));
    assert!(host.noted(|n| matches!(n, Note::ClassicPaired { device: C, authenticated: true })));
    assert!(host.noted(|n| matches!(n, Note::ClassicEncrypted { device: C })));
    let bond = *host.classic.bonds().next().unwrap();
    assert!(bond.authenticated && bond.peer == CLASSIC_KEYBOARD.address);
    // SDP in pieces; the HID channels after it, both granted.
    assert!(host.run_until(10_000, |h| h.screen.ends_with(b"\n")), "{:?}", host.log);
    host.run(2 * REPORT_GAP_MS);
    assert_eq!(String::from_utf8_lossy(&host.screen), "echo bt-classic-ok\n");
    assert!(host.noted(|n| matches!(n, Note::ClassicSdp { device: C, offset: SDP_PIECE })), "{:?}", host.notes);
    for psm in [l2cap::PSM_SDP, l2cap::PSM_HID_CONTROL, l2cap::PSM_HID_INTERRUPT] {
        assert!(host.noted(|n| matches!(n, Note::ClassicChannel { device: C, psm: p, result: 0 } if *p == psm)), "{psm:#x}");
    }
    assert!(host.noted(|n| matches!(n, Note::ClassicClosed { device: C, psm: l2cap::PSM_SDP })), "SDP's channel closed after");
    assert!(host.said(&format!("a classic keyboard ({} bytes of report descriptor), typing", REPORT_MAP.len())), "{:?}", host.log);
    assert!(!host.noted(|n| matches!(n, Note::ClassicProtocol { .. })), "the report protocol: nothing set");
    assert_eq!(host.codes.len(), 2 * CLASSIC_TYPED.len());
    assert!(host.codes.chunks(2).all(|c| c[0].1 && !c[1].1 && c[0].0 == c[1].0));
    // It stays, typing nothing more.
    host.run(10_000);
    assert_eq!(String::from_utf8_lossy(&host.screen), "echo bt-classic-ok\n");
    assert!(host.air().radio.classic_linked(C));
    let air = host.air();
    assert_eq!(air.completed, air.sent);
}

#[test]
fn a_classic_keyboard_without_sdp_types_in_the_boot_protocol() {
    let mute = ClassicDevice { sdp: false, ..CLASSIC_KEYBOARD };
    let mut host = Host::with_classic(ALL, [mute, CLASSIC_JUST_WORKS, CLASSIC_HEADSET]);
    host.pair_classic(mute.address).unwrap();
    assert!(host.run_until(15_000, |h| h.screen.ends_with(b"\n")), "{:?}", host.log);
    host.run(2 * REPORT_GAP_MS);
    assert_eq!(String::from_utf8_lossy(&host.screen), "echo bt-classic-ok\n");
    assert!(host.noted(|n| matches!(n, Note::ClassicChannel { device: C, psm: l2cap::PSM_SDP, result: 2 })));
    assert!(host.said("a classic keyboard (the boot protocol: Some(Closed)), typing"), "{:?}", host.log);
    assert!(host.noted(|n| matches!(n, Note::ClassicProtocol { device: C, boot: true })));
}

#[test]
fn the_classic_just_works_keyboard_is_closed_its_bond_forgotten_and_its_own_channel_refused() {
    let mut host = Host::new();
    host.pair_classic(CLASSIC_JUST_WORKS.address).unwrap();
    assert!(host.run_until(10_000, |h| h.said("a keyboard must be paired with a passkey")), "{:?}", host.log);
    assert!(matches!(host.classic_answers[..], [ClassicSaid::Paired(_, _, false, _)]), "nothing shown or asked: {:?}", host.classic_answers);
    assert!(host.said("its Just Works bond forgotten"), "{:?}", host.log);
    assert_eq!(host.classic.bonds().count(), 0);
    assert!(host.run_until(5_000, |h| h.noted(|n| matches!(n, Note::ClassicDisconnected { device: CJW, reason: classic::AUTHENTICATION_FAILURE }))));
    // SDP was read; no HID channel was asked for.
    assert!(host.noted(|n| matches!(n, Note::ClassicChannel { device: CJW, psm: l2cap::PSM_SDP, result: 0 })));
    assert!(!host.noted(|n| matches!(n, Note::ClassicChannel { psm: l2cap::PSM_HID_CONTROL | l2cap::PSM_HID_INTERRUPT, .. })));
    // It asked for its own interrupt channel and typed: refused, dropped.
    assert!(host.noted(|n| matches!(n, Note::ClassicRefused { device: CJW, psm: l2cap::PSM_HID_INTERRUPT, result: l2cap::RESULT_SECURITY_BLOCK })), "{:?}", host.notes);
    assert!(host.noted(|n| matches!(n, Note::ClassicTyping { device: CJW })));
    assert!(host.engine.counts.dropped > 0);
    host.run(10_000);
    assert!(host.screen.is_empty() && host.codes.is_empty(), "{:?}", String::from_utf8_lossy(&host.screen));
}

#[test]
fn le_keyboards_then_the_classic_one_as_the_boot_test_does() {
    let mut host = Host::new();
    host.pair(PASSKEY_KEYBOARD.address).unwrap();
    assert!(host.run_until(10_000, |h| h.screen.ends_with(b"\n")));
    assert!(host.run_until(15_000, |h| h.screen.ends_with(b"echo bt-again-ok\n")), "{:?}", host.log);
    host.pair(JUST_WORKS_KEYBOARD.address).unwrap();
    assert!(host.run_until(10_000, |h| h.said("its Just Works bond forgotten")), "{:?}", host.log);
    host.run(2_000);
    host.pair_classic(CLASSIC_KEYBOARD.address).unwrap();
    assert!(host.run_until(15_000, |h| h.screen.ends_with(b"echo bt-classic-ok\n")), "{:?} {:?}", host.log, String::from_utf8_lossy(&host.screen));
    assert!(host.run_until(15_000, |h| h.screen.ends_with(b"echo bt-classic-again-ok\n")), "{:?} {:?}", host.log, String::from_utf8_lossy(&host.screen));
    host.run(5_000);
    assert_eq!(String::from_utf8_lossy(&host.screen), "echo bt-typed-ok\necho bt-again-ok\necho bt-classic-ok\necho bt-classic-again-ok\n");
    assert_eq!(host.central.bonds().count(), 1);
    assert_eq!(host.classic.bonds().count(), 1);
}

#[test]
fn a_classic_address_nobody_has_is_paged_until_the_pairer_gives_up() {
    let mut host = Host::new();
    let nobody = crate::Address([9, 9, 9, 9, 9, 9]);
    host.pair_classic(nobody).unwrap();
    assert!(host.run_until(classic::TIMEOUT_MS + 2_000, |h| h.said("failed")), "{:?}", host.log);
    assert!(matches!(host.classic_answers.last(), Some(ClassicSaid::Failed(_, classic::Why::TimedOut))), "{:?}", host.classic_answers);
    host.pair_classic(CLASSIC_KEYBOARD.address).unwrap();
    assert!(host.run_until(10_000, |h| h.said("paired with")), "{:?}", host.log);
}

#[test]
fn the_hid_record_is_read_as_a_keyboards() {
    let mut record = [0u8; 256];
    let n = hid_record(&CLASSIC_KEYBOARD, &mut record);
    let hid = crate::sdp::HidRecord::find(&record[..n]).unwrap().unwrap();
    assert_eq!((hid.control, hid.interrupt), (Some(l2cap::PSM_HID_CONTROL), Some(l2cap::PSM_HID_INTERRUPT)));
    assert_eq!(hid.descriptor, Some(REPORT_MAP));
    assert!(hid.boot_device && hid.virtual_cable && hid.reconnect_initiate && hid.offers_keyboard());
    assert_eq!(hid.name, Some(&b"TaaJ classic keyboard"[..]));
    assert!(n > SDP_PIECE, "answered in more than one piece");
}

// A classic keyboard that comes back (bt-classic-again-1).

#[test]
fn the_classic_keyboard_goes_away_pages_the_host_and_types_again_with_its_bond() {
    let mut host = Host::new();
    assert!(!host.said("page scan on"), "no bond yet: not page scanning");
    host.pair_classic(CLASSIC_KEYBOARD.address).unwrap();
    assert!(host.run_until(15_000, |h| h.screen.ends_with(b"echo bt-classic-ok\n")), "{:?}", host.log);
    assert!(host.said("page scan on"), "{:?}", host.log);
    assert!(host.run_until(20_000, |h| h.screen.ends_with(b"echo bt-classic-again-ok\n")), "{:?} {:?}", host.log, host.notes);
    host.run(2 * REPORT_GAP_MS);
    assert_eq!(String::from_utf8_lossy(&host.screen), "echo bt-classic-ok\necho bt-classic-again-ok\n");
    assert!(host.noted(|n| matches!(n, Note::ClassicGoesAway { device: C, .. })));
    assert!(host.noted(|n| matches!(n, Note::ClassicPages { device: C, scanning: true })));
    assert!(host.noted(|n| matches!(n, Note::ClassicBack { device: C, .. })));
    assert!(host.air().radio.classic_back(C) && host.air().radio.classic_linked(C));
    // Never paired again: one passkey, shown once.
    assert_eq!(host.notes.iter().filter(|n| matches!(n, Note::ClassicPasskey { .. })).count(), 1);
    assert_eq!(host.classic_answers.iter().filter(|a| matches!(a, ClassicSaid::Show(_))).count(), 1);
    assert!(host.said("a bonded device is back; securing it with its bond"), "{:?}", host.log);
    assert!(host.said("secured 00:54:61:61:4A:03 classic (authenticated true)"), "{:?}", host.log);
    // SDP read once (at pairing); its channels its own, control first.
    assert_eq!(host.notes.iter().filter(|n| matches!(n, Note::ClassicChannel { psm: l2cap::PSM_SDP, .. })).count(), 1);
    let asks: Vec<u16> = host.notes.iter().filter_map(|n| if let Note::ClassicAsks { device: C, psm } = n { Some(*psm) } else { None }).collect();
    assert_eq!(asks, [l2cap::PSM_HID_CONTROL, l2cap::PSM_HID_INTERRUPT]);
    assert_eq!(host.notes.iter().filter(|n| matches!(n, Note::ClassicChannel { psm: l2cap::PSM_HID_CONTROL | l2cap::PSM_HID_INTERRUPT, .. })).count(), 2, "the host asked only at pairing");
    assert!(!host.noted(|n| matches!(n, Note::ClassicRefused { device: C, .. })));
    assert!(host.said("a keyboard back, its channels awaited (its descriptor kept)"), "{:?}", host.log);
    assert!(host.said(&format!("a classic keyboard ({} bytes of report descriptor), typing", REPORT_MAP.len())));
    assert_eq!(host.classic.wait_of(&CLASSIC_KEYBOARD.address), None);
    assert_eq!(host.classic.bonds().count(), 1);
}

#[test]
fn an_unbonded_classic_keyboard_paging_is_rejected_at_once_and_nothing_is_kept() {
    let mut host = Host::new();
    host.pair_classic(CLASSIC_KEYBOARD.address).unwrap();
    assert!(host.run_until(15_000, |h| h.screen.ends_with(b"echo bt-classic-ok\n")), "{:?}", host.log);
    // The host forgets it (the keyboard keeps its key); another bond
    // keeps the page scan on.
    assert!(host.classic.forget(&CLASSIC_KEYBOARD.address));
    assert!(host.classic.add_bond(classic::Bond { peer: crate::Address([7; 6]), key: crate::smp::Secret([1; 16]), authenticated: true, class: 0 }));
    assert!(host.run_until(20_000, |h| h.notes.iter().filter(|n| matches!(n, Note::ClassicRejected { device: C, .. })).count() >= 3), "{:?}", host.notes);
    assert!(host.noted(|n| matches!(n, Note::ClassicRejected { device: C, reason: policy::REJECT_REASON })));
    assert!(!host.noted(|n| matches!(n, Note::ClassicRejected { device: C, reason: r } if *r != policy::REJECT_REASON)));
    assert!(host.said("refused a connection it did not ask for"), "{:?}", host.log);
    assert!(!host.classic.is_busy());
    assert_eq!(host.classic.wait_of(&CLASSIC_KEYBOARD.address), None, "no state kept for it");
    assert!(!host.noted(|n| matches!(n, Note::ClassicBack { .. })));
    assert_eq!(String::from_utf8_lossy(&host.screen), "echo bt-classic-ok\n");
}

#[test]
fn without_a_classic_bond_the_host_does_not_page_scan_and_nobody_gets_in() {
    let mut host = Host::new();
    host.pair_classic(CLASSIC_KEYBOARD.address).unwrap();
    assert!(host.run_until(15_000, |h| h.screen.ends_with(b"echo bt-classic-ok\n")), "{:?}", host.log);
    assert!(host.classic.forget(&CLASSIC_KEYBOARD.address));
    assert!(host.run_until(5_000, |h| h.noted(|n| matches!(n, Note::ClassicPages { device: C, scanning: false }))), "{:?}", host.notes);
    assert!(host.said("page scan off"));
    host.run(5_000);
    assert!(!host.noted(|n| matches!(n, Note::ClassicPages { device: C, scanning: true } | Note::ClassicRejected { .. } | Note::ClassicBack { .. })));
}

#[test]
fn a_classic_keyboard_back_with_the_wrong_key_is_refused_and_waits_longer_each_time() {
    let mut host = Host::new();
    host.pair_classic(CLASSIC_KEYBOARD.address).unwrap();
    assert!(host.run_until(15_000, |h| h.screen.ends_with(b"echo bt-classic-ok\n")), "{:?}", host.log);
    // The host's bond now has another key: the keyboard's is not it.
    assert!(host.classic.forget(&CLASSIC_KEYBOARD.address));
    assert!(host.classic.add_bond(classic::Bond { peer: CLASSIC_KEYBOARD.address, key: crate::smp::Secret([0xEE; 16]), authenticated: true, class: 0 }));
    assert!(host.run_until(20_000, |h| h.noted(|n| matches!(n, Note::ClassicPairingFailed { device: C, reason: 0x18 }))), "{:?} {:?}", host.log, host.notes);
    assert!(host.said("failed: Pairing(24)"), "{:?}", host.log);
    let (failures, _) = host.classic.wait_of(&CLASSIC_KEYBOARD.address).unwrap();
    assert_eq!(failures, 1);
    // Its next pages, a second later: rejected for now (0x0D), then taken
    // after five seconds, failing again: ten seconds.
    assert!(host.run_until(3_000, |h| h.noted(|n| matches!(n, Note::ClassicRejected { device: C, reason: classic::LIMITED_RESOURCES }))));
    assert!(host.run_until(8_000, |h| h.classic.wait_of(&CLASSIC_KEYBOARD.address).is_some_and(|(f, _)| f == 2)), "{:?}", host.notes);
    assert_eq!(host.classic.bonds().count(), 1, "its bond kept");
    assert_eq!(host.notes.iter().filter(|n| matches!(n, Note::ClassicPasskey { .. })).count(), 1, "never paired again");
    assert!(!host.noted(|n| matches!(n, Note::ClassicBack { .. })));
    assert_eq!(String::from_utf8_lossy(&host.screen), "echo bt-classic-ok\n");
}

const HS: usize = 2;

#[test]
fn the_headset_pairs_with_just_works_and_hears_a_tone() {
    let mut host = Host::new();
    host.audio.push(CLASSIC_HEADSET.address);
    host.pair_classic(CLASSIC_HEADSET.address).unwrap();
    assert!(host.run_until(10_000, |h| h.speakers.first().is_some_and(|s| s.source.is_ready())), "{:?} {:?}", host.log, host.notes);
    // Just Works, a type 7 key: encrypted, which AVDTP needs; the bond
    // kept (a headset is no keyboard: nothing typed through it).
    assert!(matches!(host.classic_answers[..], [ClassicSaid::Paired(_, _, false, CLASS_HEADSET)]), "{:?}", host.classic_answers);
    assert_eq!(host.classic.bonds().next().map(|b| b.class), Some(CLASS_HEADSET), "its class kept with its bond");
    assert_eq!(host.classic.bonds().count(), 1);
    assert_eq!(host.speakers[0].said, ["ready: 48000 Hz, bitpool 53, MTU 672"]);
    assert!(host.noted(|n| matches!(n, Note::Audio { device: HS, event: crate::avdtp::Event::Configured(c) } if *c == crate::sbc::Config::high_quality(48_000))));
    assert!(host.noted(|n| matches!(n, Note::Audio { device: HS, event: crate::avdtp::Event::Opened })));
    // Played: two seconds of a 440 Hz tone, heard whole, at its level.
    let handle = host.speakers[0].handle;
    let now = host.now();
    host.speaker(handle, &mut |s, o| assert!(s.play(now, o)));
    assert!(host.run_until(3_000, |h| h.noted(|n| matches!(n, Note::Heard { device: HS, frames, .. } if *frames >= 2 * HEARD_EVERY))), "{:?}", host.notes);
    let heard: Vec<_> = host.notes.iter().filter_map(|n| match n { Note::Heard { frames, lost, bad, level, .. } => Some((*frames, *lost, *bad, *level)), _ => None }).collect();
    assert_eq!(heard[0].0, 1, "its first frame said");
    for &(frames, lost, bad, level) in &heard[1..] {
        assert_eq!((lost, bad), (0, 0), "{heard:?}");
        // A sine of amplitude 8000: an RMS of 5657.
        assert!((5400..5900).contains(&level), "{frames}: level {level}");
    }
    assert_eq!(host.speakers[0].said[1], "started");
    // Its pace: about the clock's, a lead ahead.
    let sent = host.speakers[0].streamer.as_ref().unwrap().frames;
    assert!((2 * HEARD_EVERY..2 * HEARD_EVERY + 60).contains(&sent), "{sent}");
    // Paused, then closed: both channels gone, the link kept (closed by
    // btd after).
    let now = host.now();
    host.speaker(handle, &mut |s, o| s.pause(now, o));
    host.run(200);
    assert!(host.noted(|n| matches!(n, Note::Audio { device: HS, event: crate::avdtp::Event::Suspended })));
    let now = host.now();
    host.speaker(handle, &mut |s, o| s.stop(now, o));
    assert!(host.run_until(2_000, |h| h.noted(|n| matches!(n, Note::ClassicDisconnected { device: HS, .. }))), "{:?}", host.notes);
    assert!(host.noted(|n| matches!(n, Note::Audio { device: HS, event: crate::avdtp::Event::Closed })));
    let air = host.air();
    assert_eq!(air.completed, air.sent);
}

#[test]
fn a_headset_not_known_as_audio_is_taken_for_a_keyboard_and_closed() {
    // Without its class (no search), btd takes it for a keyboard: Just
    // Works, closed, its bond forgotten - as before A2DP.
    let mut host = Host::new();
    host.pair_classic(CLASSIC_HEADSET.address).unwrap();
    assert!(host.run_until(10_000, |h| h.said("a keyboard must be paired with a passkey")), "{:?}", host.log);
    assert!(host.speakers.is_empty());
    assert!(!host.noted(|n| matches!(n, Note::ClassicChannel { psm: l2cap::PSM_AVDTP, .. })));
}

#[test]
fn the_keyboards_refuse_avdtp_and_the_headset_hid() {
    let (mut radio, handle) = connected_classic(C);
    let refused = ask_channel(&mut radio, handle, l2cap::PSM_AVDTP);
    assert_eq!(refused, 2, "PSM not supported");
    let (mut radio, handle) = connected_classic(HS);
    assert_eq!(ask_channel(&mut radio, handle, l2cap::PSM_AVDTP), 3, "not before encryption");
    assert_eq!(ask_channel(&mut radio, handle, l2cap::PSM_HID_CONTROL), 3);
}

/// A classic device's link, not paired.
fn connected_classic(device: usize) -> (Radio, u16) {
    let mut radio = Radio::default();
    let mut command = vec![0x05, 0x04, 13];
    command.extend_from_slice(&CLASSIC_ALL[device].address.0);
    command.extend_from_slice(&[0; 7]);
    let mut handle = None;
    radio.command(&command, 0, &mut |_| {}, &mut |o| {
        if let Out::Note(Note::ClassicConnected { handle: h, .. }) = o {
            handle = Some(h);
        }
    });
    (radio, handle.expect("connected"))
}

/// The result of a channel asked of the radio's device on `handle`.
fn ask_channel(radio: &mut Radio, handle: u16, psm: u16) -> u16 {
    let mut signal = [0u8; 8];
    let n = l2cap::Signal::write(l2cap::code::CONNECTION_REQUEST, 1, &l2cap::connection_request(psm, 0x40), &mut signal);
    let mut frame = Vec::from(l2cap::header(n as u16, l2cap::CID_SIGNALLING));
    frame.extend_from_slice(&signal[..n]);
    let mut packet = Vec::from(crate::acl_header(handle, 2, frame.len() as u16));
    packet.extend_from_slice(&frame);
    let mut result = None;
    radio.acl(&packet, 0, &mut |_| {}, &mut |o| {
        if let Out::Note(Note::ClassicChannel { result: r, .. }) = o {
            result = Some(r);
        }
    });
    result.expect("answered")
}

/// The headset paired, its stream ready (k219-a2dp-1's first steps).
fn headset_paired() -> Host {
    let mut host = Host::new();
    host.audio.push(CLASSIC_HEADSET.address);
    host.pair_classic(CLASSIC_HEADSET.address).unwrap();
    assert!(host.run_until(10_000, |h| h.speakers.first().is_some_and(|s| s.source.is_ready())), "{:?} {:?}", host.log, host.notes);
    host
}

/// The headset's stream ready on `host`, a tone played, and heard.
fn headset_plays(host: &mut Host) {
    assert!(host.run_until(10_000, |h| h.speakers.first().is_some_and(|s| s.source.is_ready())), "{:?} {:?}", host.log, host.notes);
    assert!(host.classic_boards.is_empty(), "never taken for a keyboard");
    assert!(!host.said("a keyboard must be paired with a passkey"));
    let handle = host.speakers[0].handle;
    let before = host.notes.iter().filter(|n| matches!(n, Note::Heard { frames, .. } if *frames == HEARD_EVERY)).count();
    let now = host.now();
    host.speaker(handle, &mut |s, o| assert!(s.play(now, o)));
    assert!(
        host.run_until(3_000, |h| h.notes.iter().filter(|n| matches!(n, Note::Heard { frames, lost: 0, bad: 0, .. } if *frames == HEARD_EVERY)).count() > before),
        "{:?}",
        host.notes
    );
}

#[test]
fn a_bonded_headset_paging_a_restarted_host_is_a_headset_with_no_search() {
    // k219-reconnect-1: before, btd knew a headset only from a search;
    // started again, it took the headset back for a keyboard (closed,
    // its Just Works bond forgotten).
    let host = headset_paired();
    let mut host = host.restarted();
    assert!(host.audio.is_empty(), "no search since");
    // The headset pages the host (a reset took its link), its class
    // audio: taken, secured with its bond, A2DP's source on it.
    headset_plays(&mut host);
    assert!(host.noted(|n| matches!(n, Note::ClassicPages { device: HS, scanning: true })));
    assert!(host.noted(|n| matches!(n, Note::ClassicBack { device: HS, .. })));
    assert!(host.classic_answers.is_empty(), "nobody asked: it came back by itself");
    assert_eq!(host.passkeys(), 0);
    assert_eq!(host.classic.bonds().map(|b| (b.peer, b.class)).collect::<Vec<_>>(), [(CLASSIC_HEADSET.address, CLASS_HEADSET)]);
    // Its own channels: none (the host's source opened AVDTP's).
    assert!(!host.noted(|n| matches!(n, Note::ClassicAsks { device: HS, .. })));
}

#[test]
fn a_bonded_headset_connected_to_by_a_restarted_host_is_a_headset_with_no_search() {
    // `bt pair` (a bond's link) at once, before the headset pages: the
    // class kept with its bond says audio.
    let mut host = headset_paired().restarted();
    host.pair_classic(CLASSIC_HEADSET.address).unwrap();
    headset_plays(&mut host);
    assert!(matches!(host.classic_answers[..], [ClassicSaid::Secured(_, _, false, CLASS_HEADSET)]), "{:?}", host.classic_answers);
    assert!(!host.noted(|n| matches!(n, Note::ClassicBack { device: HS, .. })), "connected to, not back");
}

#[test]
fn a_headsets_bond_of_format_2_is_learnt_audio_from_its_page() {
    // A bond read from a version 2 file (every btd's before): no class.
    let host = headset_paired();
    let bond = *host.classic.bonds().next().unwrap();
    let mut old = std::vec![b'T', b'B', b'B', 2, 0, 1, 0, 0];
    old.extend_from_slice(&bond.peer.0);
    old.extend_from_slice(&[u8::from(bond.authenticated), 0]);
    old.extend_from_slice(&bond.key.0);
    let mut host = host;
    let air = core::mem::replace(host.air(), Air::new(Radio::default()));
    let mut host = Host::with_bonds(air, &old);
    assert_eq!(host.classic.bonds().next().map(|b| b.class), Some(0));
    // Its page carries its class: a headset, and its bond learns it.
    headset_plays(&mut host);
    assert_eq!(host.classic.bonds().next().map(|b| b.class), Some(CLASS_HEADSET));
}
