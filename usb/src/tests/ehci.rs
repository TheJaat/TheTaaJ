//! EHCI (K76): the driver and enumeration on it, against a simulated
//! controller that walks the same memory a real one does.
//!
//! The simulator follows EHCI 1.0 where a driver can go wrong, and
//! panics at the first rule broken:
//!   - HCRESET only while halted; the schedules' addresses aligned and
//!     set before they run;
//!   - every port the companions' until CONFIGFLAG is set; a port reset
//!     of at least 50 ms, and not before the connect's 100 ms debounce;
//!     a high-speed device never handed to a
//!     companion, a full- or low-speed one never enabled here;
//!   - the async schedule a ring back to its head, with one head (H);
//!     the periodic chain only QHs with an S-mask;
//!   - a QH's endpoint words never changed while the controller may hold
//!     a copy - from the first time it is seen in the ring until it is
//!     out of it and the async-advance doorbell has been rung (and the
//!     doorbell's ADVANCED not taken from before it was rung); a
//!     periodic QH's not within two whole frames of its last walk;
//!   - a qTD within its five pages, its pages but the first aligned;
//!     SETUP eight bytes on DATA0, control data and status on DATA1;
//!   - the data toggle in step with the device's on every bulk and
//!     interrupt endpoint (reset by SET_CONFIGURATION and
//!     CLEAR_FEATURE(ENDPOINT_HALT)).
//!
//! Devices are `sim::Device`s (descriptors, a stick's `Disk`, reports),
//! answered here at the level of packets.

use super::sim::{self, make, Memory, PHYSICAL};
use crate::descriptor;
use crate::device::Kind;
use crate::ehci::{self, layout, op, port, qh, Controller};
use crate::host::{self, Host, Pipe, Reset, Target};
use crate::storage::{self, Pipes, Storage, Transport, SECTOR};
use crate::xhci::{code, Bus, Dma, Failure, Setup, Speed};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::vec::Vec;

const CAPLENGTH: usize = 0x20;
/// Where a stick's buffer is, after the controller's memory.
const BUFFER_AT: usize = 0x10000;

#[derive(Default)]
struct Port {
    device: Option<usize>,
    companion: bool,
    enabled: bool,
    change: bool,
    power: bool,
    resetting: Option<u64>,
    /// The tick its device was connected (or routed here).
    connected_at: u64,
}

/// A device's side of the bus: its address, its control request in
/// progress, its endpoints' toggles and stalls.
#[derive(Default)]
pub struct Dev {
    pub d: sim::Device,
    pub address: u8,
    pending_address: Option<u8>,
    /// The tick its new address answers from: the set-address recovery
    /// interval (USB 2.0, 9.2.6.3) - before it, nothing answers there.
    address_from: u64,
    setup: Option<Setup>,
    answer: Option<Vec<u8>>,
    given: usize,
    refused: bool,
    toggles: HashMap<u8, bool>,
    stalled: HashSet<u8>,
}

enum Outcome {
    Data(Vec<u8>),
    Nak,
    Stall,
}

pub struct State {
    pub memory: Memory,
    ports: Vec<Port>,
    pub devices: Vec<Dev>,
    companions: u8,
    usbcmd: u32,
    usbsts: u32,
    usbintr: u32,
    frindex: u32,
    segment: u32,
    periodic: u32,
    asynclist: u32,
    configflag: u32,
    /// Time in frames (1 ms): one a `pause`. The driver's ticks are ten
    /// frames, so a tick may be about to end when a wait begins.
    ticks: u64,
    /// QHs the controller may hold a copy of: their endpoint words.
    cached: HashMap<u32, (u32, u32)>,
    pub doorbells: u32,
    /// The doorbell rung and never answered (a broken controller).
    pub deaf: bool,
    /// Periodic QHs walked: their endpoint words, and the frame.
    walked: HashMap<u32, (u32, u32, u32)>,
    /// Ports handed to the companion, in order.
    pub handed: Vec<u8>,
}

#[derive(Clone)]
pub struct Sim(pub Rc<RefCell<State>>);

impl Sim {
    pub fn new(ports: usize, companions: u8) -> Sim {
        let state = State {
            memory: Memory::new(BUFFER_AT + storage::BUFFER),
            ports: (0..ports).map(|_| Port { companion: true, ..Port::default() }).collect(),
            devices: Vec::new(),
            companions,
            usbcmd: 0,
            usbsts: op::HALTED,
            usbintr: 0,
            frindex: 0,
            segment: 0,
            periodic: 0,
            asynclist: 0,
            configflag: 0,
            ticks: 0,
            cached: HashMap::new(),
            doorbells: 0,
            deaf: false,
            walked: HashMap::new(),
            handed: Vec::new(),
        };
        Sim(Rc::new(RefCell::new(state)))
    }

    pub fn plug(&self, port: u8, device: sim::Device) -> usize {
        let mut s = self.0.borrow_mut();
        s.devices.push(Dev { d: device, ..Dev::default() });
        let n = s.devices.len() - 1;
        let ticks = s.ticks;
        let p = &mut s.ports[usize::from(port) - 1];
        p.connected_at = ticks;
        p.device = Some(n);
        p.change = true;
        p.enabled = false;
        s.usbsts |= op::PORT_CHANGE;
        n
    }

    pub fn unplug(&self, port: u8) {
        let mut s = self.0.borrow_mut();
        let p = &mut s.ports[usize::from(port) - 1];
        p.device = None;
        p.enabled = false;
        // A disconnect gives the port back to the EHCI controller.
        p.companion = false;
        p.change = true;
        s.usbsts |= op::PORT_CHANGE;
    }

    pub fn report(&self, device: usize, address: u8, bytes: &[u8]) {
        self.0.borrow_mut().devices[device].d.reports.push((address, bytes.to_vec()));
    }
}

impl State {
    fn offset(&self, physical: u64) -> usize {
        let at = physical.checked_sub(PHYSICAL).expect("an address below the memory") as usize;
        assert!(at < self.memory.len(), "an address past the memory: {physical:#x}");
        at
    }

    fn word(&self, physical: u32) -> u32 {
        let at = self.offset(u64::from(self.segment) << 32 | u64::from(physical));
        u32::from_le_bytes(self.memory[at..at + 4].try_into().unwrap())
    }

    fn set_word(&mut self, physical: u32, value: u32) {
        let at = self.offset(u64::from(self.segment) << 32 | u64::from(physical));
        self.memory[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn running(&self) -> bool {
        self.usbcmd & op::RUN != 0
    }

    fn portsc(&self, n: usize) -> u32 {
        let p = &self.ports[n];
        let speed = p.device.map(|d| self.devices[d].d.speed);
        let connected = speed.is_some() && !p.companion;
        let mut v = 0;
        if connected {
            v |= port::CONNECTED;
            if !p.enabled && p.resetting.is_none() {
                // Low speed idles in K, full and high in J.
                v |= if speed == Some(2) { 0b01 } else { 0b10 } << port::LINE_SHIFT;
            }
        }
        if p.change {
            v |= port::CONNECT_CHANGE;
        }
        if p.enabled {
            v |= port::ENABLED;
        }
        if p.resetting.is_some() {
            v |= port::RESET;
        }
        if p.power {
            v |= port::POWER;
        }
        if p.companion {
            v |= port::OWNER;
        }
        v
    }

    fn write_portsc(&mut self, n: usize, v: u32) {
        let ticks = self.ticks;
        let companions = self.companions;
        let speed = self.ports[n].device.map(|d| self.devices[d].d.speed);
        let p = &mut self.ports[n];
        if v & port::CONNECT_CHANGE != 0 {
            p.change = false;
        }
        p.power = v & port::POWER != 0;
        if v & port::OWNER != 0 && !p.companion {
            assert!(companions > 0, "a port handed to a companion the controller does not have");
            assert_ne!(speed, Some(3), "a high-speed device handed to the companion");
            p.companion = true;
            p.enabled = false;
            self.handed.push(n as u8 + 1);
            return;
        }
        if v & port::ENABLED == 0 {
            p.enabled = false;
        }
        match (v & port::RESET != 0, p.resetting) {
            (true, None) => {
                assert!(speed != Some(2), "a low-speed device reset on EHCI: it is the companion's");
                assert!(ticks - p.connected_at >= 100, "a port reset before the connect's 100 ms debounce");
                p.resetting = Some(ticks);
                p.enabled = false;
            }
            (false, Some(began)) => {
                assert!(ticks - began >= 50, "a port reset shorter than 50 ms");
                p.resetting = None;
                p.enabled = speed == Some(3);
            }
            _ => {}
        }
    }

    fn write(&mut self, register: usize, value: u32) {
        assert!(register >= CAPLENGTH, "a capability register written");
        let r = register - CAPLENGTH;
        match r {
            op::USBCMD => {
                if value & op::HCRESET != 0 {
                    assert!(self.usbsts & op::HALTED != 0, "HCRESET while running");
                    self.usbcmd = 0;
                    self.usbsts = op::HALTED;
                    self.configflag = 0;
                    for p in &mut self.ports {
                        p.companion = true;
                        p.enabled = false;
                    }
                    return;
                }
                if value & op::RUN != 0 {
                    if value & op::ASYNC != 0 {
                        assert!(self.asynclist != 0, "the async schedule run with no list");
                    }
                    if value & op::PERIODIC != 0 {
                        assert!(self.periodic != 0, "the periodic schedule run with no frame list");
                    }
                    self.usbsts &= !op::HALTED;
                    if value & op::ASYNC != 0 {
                        self.usbsts |= op::ASYNC_ON;
                    }
                } else {
                    self.usbsts |= op::HALTED;
                    self.usbsts &= !op::ASYNC_ON;
                }
                if value & op::DOORBELL != 0 && self.deaf {
                    self.doorbells += 1;
                } else if value & op::DOORBELL != 0 {
                    self.doorbells += 1;
                    // Done with every QH no longer in the ring.
                    let linked = self.async_ring();
                    self.cached.retain(|at, _| linked.contains(at));
                    self.usbsts |= op::ADVANCED;
                }
                self.usbcmd = value & !op::DOORBELL;
            }
            op::USBSTS => self.usbsts &= !(value & op::SAID),
            op::USBINTR => self.usbintr = value,
            op::FRINDEX => self.frindex = value,
            op::CTRLDSSEGMENT => self.segment = value,
            op::PERIODICLISTBASE => {
                assert_eq!(value & 0xFFF, 0, "the frame list not page-aligned");
                self.periodic = value;
            }
            op::ASYNCLISTADDR => {
                assert_eq!(value & 0x1F, 0, "the async list not aligned");
                self.asynclist = value;
            }
            op::CONFIGFLAG => {
                if value & 1 != 0 && self.configflag == 0 {
                    let ticks = self.ticks;
                    for p in &mut self.ports {
                        p.companion = false;
                        p.connected_at = ticks;
                        if p.device.is_some() {
                            p.change = true;
                        }
                    }
                }
                self.configflag = value & 1;
            }
            r if r >= 0x44 && (r - 0x44) / 4 < self.ports.len() => {
                assert!(self.configflag != 0, "a port written while the companions own them all");
                self.write_portsc((r - 0x44) / 4, value)
            }
            _ => panic!("register {register:#x} written"),
        }
    }

    fn read(&mut self, register: usize) -> u32 {
        match register {
            0 => CAPLENGTH as u32 | 0x0100 << 16,
            4 => self.ports.len() as u32 | ehci::cap::PPC | u32::from(self.companions) << ehci::cap::N_CC_SHIFT,
            8 => ehci::cap::ADDRESSES_64,
            r if r < CAPLENGTH => 0,
            r => match r - CAPLENGTH {
                op::USBCMD => self.usbcmd,
                op::USBSTS => self.usbsts,
                op::USBINTR => self.usbintr,
                op::FRINDEX => self.frindex,
                op::CONFIGFLAG => self.configflag,
                r if r >= 0x44 && (r - 0x44) / 4 < self.ports.len() => self.portsc((r - 0x44) / 4),
                _ => 0,
            },
        }
    }

    /// The QHs of the async ring, from its head round to it.
    fn async_ring(&self) -> Vec<u32> {
        let mut out = Vec::new();
        if self.asynclist == 0 {
            return out;
        }
        let mut at = self.asynclist;
        for _ in 0..80 {
            out.push(at);
            let link = self.word(at + qh::LINK as u32);
            assert_eq!(link & 0x7, qh::TYPE_QH, "a link in the async ring that is not to a QH");
            at = link & !0x1F;
            if at == self.asynclist {
                let heads = out.iter().filter(|&&q| self.word(q + qh::CHARACTERISTICS as u32) & qh::HEAD != 0).count();
                assert_eq!(heads, 1, "the async ring has {heads} heads");
                return out;
            }
        }
        panic!("the async ring does not come back to its head");
    }

    /// One frame: the async ring walked once, the frame's periodic chain.
    fn step(&mut self) {
        self.ticks += 1;
        if !self.running() {
            return;
        }
        if self.usbcmd & op::ASYNC != 0 {
            for at in self.async_ring() {
                self.queue_head(at, false);
            }
        }
        if self.usbcmd & op::PERIODIC != 0 {
            let frame = (self.frindex >> 3) % 1024;
            let mut link = self.word(self.periodic + 4 * frame);
            for _ in 0..80 {
                if link & qh::END != 0 {
                    break;
                }
                assert_eq!(link & 0x7, qh::TYPE_QH, "a periodic link that is not to a QH");
                let at = link & !0x1F;
                let words = (self.word(at + qh::CHARACTERISTICS as u32), self.word(at + qh::CAPABILITIES as u32));
                let frame = self.frindex >> 3;
                if let Some(&(a, b, last)) = self.walked.get(&at) {
                    let since = frame.wrapping_sub(last) & 0x7FF;
                    assert!((a, b) == words || since >= 3, "a periodic QH rewritten {since} frames after its last walk: the controller may still be in it");
                }
                self.walked.insert(at, (words.0, words.1, frame));
                self.queue_head(at, true);
                link = self.word(at + qh::LINK as u32);
            }
            self.frindex = self.frindex.wrapping_add(8) & 0x3FFF;
        }
    }

    fn queue_head(&mut self, at: u32, periodic: bool) {
        let characteristics = self.word(at + qh::CHARACTERISTICS as u32);
        let capabilities = self.word(at + qh::CAPABILITIES as u32);
        // (A periodic QH's rule is in `step`: two frames after its walk.)
        if !periodic {
            if let Some(&held) = self.cached.get(&at) {
                assert_eq!(held, (characteristics, capabilities), "a QH's endpoint words changed while the controller may hold a copy");
            }
            self.cached.insert(at, (characteristics, capabilities));
        }
        if periodic {
            assert_ne!(capabilities & 0xFF, 0, "a QH in the periodic schedule with no S-mask");
        }
        let overlay = at + qh::OVERLAY as u32;
        for _ in 0..8 {
            let token = self.word(overlay + qh::TOKEN as u32);
            if token & qh::HALTED != 0 {
                return;
            }
            if token & qh::ACTIVE == 0 {
                // Advance the queue (EHCI 1.0, 4.10.2).
                let alternate = self.word(overlay + qh::ALTERNATE as u32);
                let next = self.word(overlay + qh::NEXT as u32);
                let target = if qh::remaining(token) != 0 && alternate & qh::END == 0 { alternate } else { next };
                if target & qh::END != 0 {
                    return;
                }
                assert_eq!(target & 0x1F, 0, "a qTD not aligned to 32 bytes");
                for w in 0..8 {
                    let value = self.word(target + 4 * w);
                    let value = if w == 2 && characteristics & qh::TOGGLE_FROM_QTD == 0 { (value & !qh::TOGGLE) | (token & qh::TOGGLE) } else { value };
                    self.set_word(overlay + 4 * w, value);
                }
                self.set_word(at + qh::CURRENT as u32, target);
                continue;
            }
            match self.execute(at, characteristics, token) {
                None => return,
                Some((token, ended)) => {
                    self.set_word(overlay + qh::TOKEN as u32, token);
                    let current = self.word(at + qh::CURRENT as u32);
                    let theirs = self.word(current + qh::TOKEN as u32);
                    // The qTD's own token: its toggle stays what it was.
                    self.set_word(current + qh::TOKEN as u32, (token & !qh::TOGGLE) | (theirs & qh::TOGGLE));
                    if token & qh::IOC != 0 || token & qh::HALTED != 0 {
                        self.usbsts |= op::USBINT;
                    }
                    if ended {
                        return;
                    }
                }
            }
        }
    }

    /// Byte `n` of the overlay's buffer, as its page pointers place it.
    fn buffer_address(&self, overlay: u32, n: usize) -> u64 {
        let first = self.word(overlay + qh::BUFFER as u32);
        let place = (first as usize & 0xFFF) + n;
        let page = place / 4096;
        assert!(page < 5, "a qTD past its five pages");
        let base = if page == 0 { first & !0xFFF } else { self.word(overlay + (qh::BUFFER + 4 * page) as u32) };
        assert!(page == 0 || base & 0xFFF == 0, "a qTD's later page pointer not aligned");
        (u64::from(self.segment) << 32 | u64::from(base)) + (place % 4096) as u64
    }

    /// The overlay's transfer done: its new token, and whether the queue
    /// stops here (a halt). None: a NAK, tried again next frame.
    fn execute(&mut self, at: u32, characteristics: u32, token: u32) -> Option<(u32, bool)> {
        let overlay = at + qh::OVERLAY as u32;
        let address = (characteristics & 0x7F) as u8;
        let endpoint = ((characteristics >> qh::ENDPOINT_SHIFT) & 0xF) as u8;
        let packet = ((characteristics >> qh::PACKET_SHIFT) & 0x7FF) as usize;
        assert_eq!((characteristics >> qh::SPEED_SHIFT) & 3, qh::SPEED_HIGH, "a QH not at high speed on a root port");
        let pid = (token >> qh::PID_SHIFT) & 3;
        let bytes = qh::remaining(token);
        let toggle = token & qh::TOGGLE != 0;
        assert!((self.word(overlay + qh::BUFFER as u32) as usize & 0xFFF) + bytes <= 5 * 4096, "a qTD past its five pages");
        let device = self
            .ports
            .iter()
            .filter(|p| p.enabled && !p.companion)
            .filter_map(|p| p.device)
            .find(|&d| self.devices[d].address == address && (address == 0 || self.ticks >= self.devices[d].address_from));
        let Some(device) = device else {
            // No answer: three tries, then a transaction error.
            return Some(((token & !qh::ACTIVE) | qh::HALTED | qh::TRANSACTION, true));
        };
        let halted = |token: u32| Some(((token & !qh::ACTIVE) | qh::HALTED, true));
        let done = |token: u32, moved: usize, packets: usize| {
            let remaining = bytes - moved;
            let flipped = if packets % 2 == 1 { token ^ qh::TOGGLE } else { token };
            let token = (flipped & !qh::ACTIVE & !(qh::BYTES_MASK << qh::BYTES_SHIFT)) | (remaining as u32) << qh::BYTES_SHIFT;
            Some((token, false))
        };
        let packets_of = |n: usize| n.div_ceil(packet).max(1);
        let read = |s: &State, n: usize| -> Vec<u8> {
            (0..n)
                .map(|k| {
                    let a = s.buffer_address(overlay, k);
                    s.memory[s.offset(a)]
                })
                .collect()
        };
        match pid {
            qh::PID_SETUP => {
                assert_eq!(endpoint, 0, "SETUP to an endpoint other than 0");
                assert_eq!(bytes, 8, "a SETUP of other than 8 bytes");
                assert!(!toggle, "SETUP not on DATA0");
                let raw = read(self, 8);
                let setup = Setup::from_u64(u64::from_le_bytes(raw.try_into().unwrap()));
                self.devices[device].setup(setup);
                done(token, 8, 1)
            }
            qh::PID_IN => {
                let outcome = if endpoint == 0 {
                    assert!(toggle, "a control IN not on DATA1");
                    let ticks = self.ticks;
                    self.devices[device].control_in(bytes, ticks)
                } else {
                    self.devices[device].endpoint_in(endpoint, bytes, toggle)
                };
                match outcome {
                    Outcome::Nak => None,
                    Outcome::Stall => halted(token),
                    Outcome::Data(data) => {
                        assert!(data.len() <= bytes, "babble");
                        for (k, &b) in data.iter().enumerate() {
                            let a = self.buffer_address(overlay, k);
                            let o = self.offset(a);
                            self.memory[o] = b;
                        }
                        if endpoint != 0 {
                            self.devices[device].flip(0x80 | endpoint, packets_of(data.len()));
                        }
                        done(token, data.len(), packets_of(data.len()))
                    }
                }
            }
            _ => {
                let data = read(self, bytes);
                let outcome = if endpoint == 0 {
                    assert!(toggle, "a control OUT not on DATA1");
                    self.devices[device].control_out(&data)
                } else {
                    self.devices[device].endpoint_out(endpoint, &data, toggle)
                };
                match outcome {
                    Outcome::Nak => None,
                    Outcome::Stall => halted(token),
                    Outcome::Data(_) => {
                        if endpoint != 0 {
                            self.devices[device].flip(endpoint, packets_of(bytes));
                        }
                        done(token, bytes, packets_of(bytes))
                    }
                }
            }
        }
    }
}

impl Dev {
    fn setup(&mut self, s: Setup) {
        self.d.requests.push(s);
        self.setup = Some(s);
        self.given = 0;
        self.refused = false;
        self.answer = None;
        let refuse = |this: &mut Dev| this.refused = true;
        match (s.request_type, s.request) {
            (0x80, 6) => {
                let wanted = match (s.value >> 8) as u8 {
                    descriptor::DEVICE => Some(self.d.descriptor.clone()),
                    descriptor::CONFIGURATION => Some(self.d.config.clone()),
                    _ => None,
                };
                match wanted {
                    Some(mut bytes) => {
                        bytes.truncate(usize::from(s.length));
                        self.answer = Some(bytes);
                    }
                    None => refuse(self),
                }
            }
            (0x00, 5) => self.pending_address = Some(s.value as u8),
            (0x00, 9) => {
                assert!(self.address != 0, "SET_CONFIGURATION at address 0");
                self.d.configured = Some(s.value as u8);
                self.toggles.clear();
            }
            (0x21, descriptor::HID_SET_PROTOCOL) => {
                assert!(self.d.configured.is_some(), "SET_PROTOCOL before SET_CONFIGURATION");
                self.d.protocol.insert(s.index as u8, s.value);
            }
            (0x21, descriptor::HID_SET_IDLE) => {
                self.d.idles += 1;
                if self.d.idle_stall {
                    refuse(self);
                }
            }
            (0x02, descriptor::CLEAR_FEATURE) if s.value == descriptor::ENDPOINT_HALT => {
                let endpoint = s.index as u8;
                self.stalled.remove(&endpoint);
                self.toggles.insert(endpoint, false);
                if let Some(disk) = self.d.disk.as_mut() {
                    disk.halt_cleared();
                }
            }
            (0x21, descriptor::BULK_ONLY_RESET) => {
                if let Some(disk) = self.d.disk.as_mut() {
                    disk.reset();
                }
            }
            _ => refuse(self),
        }
    }

    fn control_in(&mut self, room: usize, ticks: u64) -> Outcome {
        let Some(s) = self.setup else { panic!("a control IN with no SETUP before it") };
        if self.refused {
            return Outcome::Stall;
        }
        if s.is_in() && s.length > 0 {
            let answer = self.answer.as_ref().unwrap();
            let n = room.min(answer.len() - self.given);
            let out = answer[self.given..self.given + n].to_vec();
            self.given += n;
            return Outcome::Data(out);
        }
        // The status stage of a request to the device: done, and an
        // address takes effect now (USB 2.0, 9.4.6).
        assert_eq!(room, 0, "a status stage with data");
        if let Some(address) = self.pending_address.take() {
            self.address = address;
            // Two frames after the status stage (USB 2.0, 9.2.6.3: 2 ms).
            self.address_from = ticks + 2;
        }
        self.setup = None;
        Outcome::Data(Vec::new())
    }

    fn control_out(&mut self, data: &[u8]) -> Outcome {
        let Some(s) = self.setup else { panic!("a control OUT with no SETUP before it") };
        if self.refused {
            return Outcome::Stall;
        }
        assert!(s.is_in() && data.is_empty(), "control data out, which no request here sends");
        self.setup = None;
        Outcome::Data(Vec::new())
    }

    fn check_toggle(&mut self, endpoint: u8, toggle: bool) {
        let expected = *self.toggles.get(&endpoint).unwrap_or(&false);
        assert_eq!(toggle, expected, "the data toggle of endpoint {endpoint:#x} out of step with the device's");
    }

    fn flip(&mut self, endpoint: u8, packets: usize) {
        let t = self.toggles.entry(endpoint).or_insert(false);
        if packets % 2 == 1 {
            *t = !*t;
        }
    }

    fn endpoint_in(&mut self, number: u8, room: usize, toggle: bool) -> Outcome {
        let endpoint = 0x80 | number;
        assert!(self.d.configured.is_some(), "an endpoint used before SET_CONFIGURATION");
        if self.stalled.contains(&endpoint) {
            return Outcome::Stall;
        }
        self.check_toggle(endpoint, toggle);
        if let Some(disk) = self.d.disk.as_mut() {
            return match disk.send(room) {
                None => Outcome::Nak,
                Some(Err(())) => {
                    self.stalled.insert(endpoint);
                    Outcome::Stall
                }
                Some(Ok(bytes)) => Outcome::Data(bytes),
            };
        }
        match self.d.reports.iter().position(|(a, _)| *a == endpoint) {
            Some(n) => {
                let (_, mut bytes) = self.d.reports.remove(n);
                bytes.truncate(room);
                Outcome::Data(bytes)
            }
            None => Outcome::Nak,
        }
    }

    fn endpoint_out(&mut self, number: u8, data: &[u8], toggle: bool) -> Outcome {
        assert!(self.d.configured.is_some(), "an endpoint used before SET_CONFIGURATION");
        if self.stalled.contains(&number) {
            return Outcome::Stall;
        }
        self.check_toggle(number, toggle);
        self.d.disk.as_mut().expect("bulk OUT to a device with no disk").receive(data);
        Outcome::Data(Vec::new())
    }
}

impl Bus for Sim {
    fn read(&mut self, register: usize) -> u32 {
        self.0.borrow_mut().read(register)
    }

    fn write(&mut self, register: usize, value: u32) {
        self.0.borrow_mut().write(register, value)
    }

    fn pause(&mut self) {
        self.0.borrow_mut().step();
    }

    fn ticks(&mut self) -> u64 {
        self.0.borrow().ticks / 10
    }

    fn size(&self) -> usize {
        0x100
    }
}

fn start(sim: &Sim) -> Result<Controller<Sim>, &'static str> {
    let base = sim.0.borrow().memory.base();
    // SAFETY: the simulator's memory, which lives as long as `sim`; the
    // buffer after `NEEDED` is not the controller's.
    let dma = unsafe { Dma::new(base, PHYSICAL, layout::NEEDED) };
    Controller::start(sim.clone(), dma, true)
}

/// A device on `port`, reset and enumerated at `address`.
fn enumerated(c: &mut Controller<Sim>, port: u8, address: u8) -> host::Found {
    assert!(c.connected(port));
    let Ok(Reset::Device(speed)) = c.reset_port(port) else { panic!("not a high-speed device") };
    host::enumerate(c, speed, address).expect("it enumerates")
}

#[test]
fn it_starts_with_its_schedules_and_every_port() {
    let sim = Sim::new(4, 2);
    let c = start(&sim).expect("it starts");
    assert_eq!((c.ports, c.companions, c.version), (4, 2, 0x0100));
    let s = sim.0.borrow();
    assert_eq!(s.usbcmd & (op::RUN | op::ASYNC | op::PERIODIC), op::RUN | op::ASYNC | op::PERIODIC);
    assert_eq!(s.configflag, 1, "the ports routed to EHCI");
    assert_eq!(u64::from(s.asynclist), PHYSICAL + layout::qh(layout::HEAD_QH) as u64);
    assert_eq!(u64::from(s.periodic), PHYSICAL + layout::FRAME_LIST as u64);
    assert!(s.ports.iter().all(|p| p.power && !p.companion));
    // Every frame empty, the head alone in its ring.
    assert!((0..1024).all(|n| s.word(s.periodic + 4 * n) == qh::END));
    assert_eq!(s.async_ring().len(), 1);
}

#[test]
fn a_keyboard_is_addressed_configured_and_read() {
    let sim = Sim::new(4, 0);
    let kb = sim.plug(2, make::keyboard(3));
    let mut c = start(&sim).expect("it starts");
    assert!(c.changed(2) && !c.changed(2), "the connect seen once");
    let found = enumerated(&mut c, 2, 1);
    assert_eq!((found.vendor, found.product, found.speed, found.packet0), (0x0627, 0x0001, Speed::High, 8));
    let f = found.functions[0].expect("a keyboard");
    assert_eq!((f.kind, f.endpoint), (Kind::Keyboard, (0x81, 8, 10)));
    {
        let s = sim.0.borrow();
        let d = &s.devices[kb];
        assert_eq!(d.address, 1);
        assert_eq!(d.d.configured, Some(1));
        assert_eq!(d.d.protocol.get(&0), Some(&0), "switched to the boot protocol");
        // Address 0 then address 1: the control QH changed between, so
        // the doorbell must have been rung after each transfer.
        assert!(s.doorbells >= 6, "{} doorbells", s.doorbells);
        assert_eq!(d.d.requests[0], descriptor::get_descriptor(descriptor::DEVICE, 8));
        assert_eq!(d.d.requests[1], host::set_address(1));
    }
    let pipe = c.open(found.target(0x81, 8), Some(10)).expect("opened");
    assert_eq!(host::dci(0x81), 3);
    c.queue_in(pipe, 8).unwrap();
    for _ in 0..3 {
        c.pause_for(1);
    }
    assert_eq!(c.poll(pipe), None, "nothing until a key");
    while c.interrupt_seen() {}
    // Three reports: each one asked for again, the toggle alternating
    // (the simulator checks it).
    for n in 1..=3u8 {
        sim.report(kb, 0x81, &[0, 0, 4 + n, 0, 0, 0, 0, 0]);
        let mut got = None;
        for _ in 0..5 {
            c.pause_for(1);
            if let Some(r) = c.poll(pipe) {
                got = Some(r);
                break;
            }
        }
        assert_eq!(got, Some(Ok(8)));
        assert!(c.interrupt_seen(), "the report raised the interrupt");
        assert_eq!(c.in_data(pipe, 8)[2], 4 + n);
        c.queue_in(pipe, 8).unwrap();
    }
    // A stall on the endpoint: said once, and asked again it goes on
    // from DATA0.
    sim.0.borrow_mut().devices[kb].stalled.insert(0x81);
    let mut got = None;
    for _ in 0..5 {
        c.pause_for(1);
        got = got.or(c.poll(pipe));
    }
    assert_eq!(got, Some(Err(Failure::Code(code::STALL))));
    {
        let mut s = sim.0.borrow_mut();
        s.devices[kb].stalled.clear();
        s.devices[kb].toggles.insert(0x81, false);
    }
    c.queue_in(pipe, 8).unwrap();
    sim.report(kb, 0x81, &[0, 0, 9, 0, 0, 0, 0, 0]);
    c.pause_for(2);
    assert_eq!(c.poll(pipe), Some(Ok(8)));
    assert_eq!(c.in_data(pipe, 8)[2], 9);
}

#[test]
fn a_mouse_and_a_keyboard_on_two_ports_share_the_frame_list() {
    let sim = Sim::new(4, 0);
    let kb = sim.plug(1, make::keyboard(3));
    let mouse = sim.plug(3, make::mouse(3, 64));
    let mut c = start(&sim).expect("it starts");
    let a = enumerated(&mut c, 1, 1);
    let b = enumerated(&mut c, 3, 2);
    assert_eq!(b.functions[0].map(|f| f.kind), Some(Kind::Mouse));
    let pa = c.open(a.target(0x81, 8), Some(10)).unwrap();
    let pb = c.open(b.target(0x81, 4), Some(10)).unwrap();
    c.queue_in(pa, 8).unwrap();
    c.queue_in(pb, 4).unwrap();
    sim.report(kb, 0x81, &[2, 0, 4, 0, 0, 0, 0, 0]);
    sim.report(mouse, 0x81, &[1, 5, 0xFB, 0]);
    c.pause_for(2);
    assert_eq!(c.poll(pa), Some(Ok(8)));
    assert_eq!(c.poll(pb), Some(Ok(4)));
    assert_eq!(c.in_data(pb, 4), &[1, 5, 0xFB, 0]);
    // The keyboard taken out: its QH out of the chain, the mouse's
    // still asked.
    sim.unplug(1);
    assert!(c.changed(1) && !c.connected(1));
    c.close_device(1);
    c.queue_in(pb, 4).unwrap();
    sim.report(mouse, 0x81, &[0, 1, 1, 0]);
    c.pause_for(2);
    assert_eq!(c.poll(pb), Some(Ok(4)));
    let s = sim.0.borrow();
    let first = s.word(s.periodic);
    assert_eq!(u64::from(first & !0x1F), PHYSICAL + layout::qh(pb.0 as usize) as u64, "the mouse's QH first");
    assert_eq!(s.word((first & !0x1F) + qh::LINK as u32), qh::END, "and alone");
}

#[test]
fn full_and_low_speed_devices_go_to_the_companion() {
    let sim = Sim::new(4, 1);
    sim.plug(1, make::keyboard(1));
    sim.plug(2, make::mouse(2, 8));
    let mut c = start(&sim).expect("it starts");
    assert_eq!(c.reset_port(1), Ok(Reset::Companion(Speed::Full)));
    assert_eq!(c.reset_port(2), Ok(Reset::Companion(Speed::Low)));
    assert!(!c.connected(1) && !c.connected(2), "the companion's now");
    assert_eq!(sim.0.borrow().handed, [1, 2]);
    // Unplugged, the port is EHCI's again.
    sim.unplug(1);
    assert!(c.changed(1));
    assert_eq!(c.portsc(1) & port::OWNER, 0);
}

#[test]
fn without_a_companion_a_full_speed_device_is_said_not_driven() {
    let sim = Sim::new(2, 0);
    sim.plug(1, make::keyboard(1));
    let mut c = start(&sim).expect("it starts");
    assert!(c.reset_port(1).is_err());
    assert!(sim.0.borrow().handed.is_empty());
}

#[test]
fn a_refused_request_is_a_stall_and_the_next_one_works() {
    let sim = Sim::new(1, 0);
    let mut kb = make::keyboard(3);
    kb.idle_stall = true;
    sim.plug(1, kb);
    let mut c = start(&sim).expect("it starts");
    // SET_IDLE refused: enumeration goes on.
    let found = enumerated(&mut c, 1, 5);
    let control = found.control();
    let refused = Setup { request_type: 0x80, request: 6, value: 0x0F00, index: 0, length: 5 };
    assert_eq!(c.control(control, refused, &[]), Err(Failure::Code(code::STALL)));
    assert_eq!(c.control(control, descriptor::get_descriptor(descriptor::DEVICE, 18), &[]), Ok(18));
    assert_eq!(c.control_data(18)[1], descriptor::DEVICE);
}

#[test]
fn no_device_at_the_address_is_a_transaction_error() {
    let sim = Sim::new(1, 0);
    let mut c = start(&sim).expect("it starts");
    let nobody = Target { address: 9, endpoint: 0, speed: Speed::High, packet: 64 };
    assert_eq!(c.control(nobody, descriptor::get_descriptor(descriptor::DEVICE, 8), &[]), Err(Failure::Code(code::TRANSACTION)));
}

/// A stick through `Host`, as usb serves usbstorage's requests: the
/// buffer after the controller's memory.
struct OnHost<'a> {
    c: &'a mut Controller<Sim>,
    sim: &'a Sim,
    control: Target,
    pipes: Pipes,
    out: Pipe,
    inward: Pipe,
}

impl Transport for OnHost<'_> {
    fn bulk(&mut self, dci: u8, at: usize, length: usize) -> Result<usize, Failure> {
        let pipe = if dci == self.pipes.in_dci { self.inward } else { self.out };
        self.c.bulk(pipe, PHYSICAL + (BUFFER_AT + at) as u64, length)
    }

    fn clear_stall(&mut self, dci: u8) -> Result<(), Failure> {
        let (pipe, address) = if dci == self.pipes.in_dci { (self.inward, self.pipes.in_address) } else { (self.out, self.pipes.out_address) };
        self.c.control(self.control, descriptor::clear_halt(address), &[])?;
        self.c.reset_toggle(pipe);
        Ok(())
    }

    fn reset(&mut self) -> Result<(), Failure> {
        self.c.control(self.control, descriptor::bulk_only_reset(self.pipes.interface), &[]).map(|_| ())
    }

    fn buffer(&mut self) -> &mut [u8] {
        let base = self.sim.0.borrow().memory.base();
        // SAFETY: the buffer's bytes of the simulator's memory, which
        // outlives this; the simulator touches them only in `pause`.
        unsafe { std::slice::from_raw_parts_mut(base.add(BUFFER_AT), storage::BUFFER) }
    }
}

fn stick_on(sim: &Sim, c: &mut Controller<Sim>) -> (Pipes, Pipe, Pipe, Target) {
    let found = enumerated(c, 1, 3);
    let stick = found.stick.expect("a stick");
    let out = c.open(found.target(stick.out.0, host::packet_of(stick.out.1)), None).unwrap();
    let inward = c.open(found.target(stick.inward.0, host::packet_of(stick.inward.1)), None).unwrap();
    let pipes = Pipes { slot: 3, interface: stick.interface, out_dci: host::dci(stick.out.0), in_dci: host::dci(stick.inward.0), out_address: stick.out.0, in_address: stick.inward.0 };
    assert_eq!(sim.0.borrow().async_ring().len(), 3, "the head and the two bulk QHs");
    (pipes, out, inward, found.control())
}

#[test]
fn a_stick_is_started_written_and_read_back() {
    let sim = Sim::new(2, 0);
    sim.plug(1, make::stick(4096));
    let mut c = start(&sim).expect("it starts");
    let (pipes, out, inward, control) = stick_on(&sim, &mut c);
    let mut t = OnHost { c: &mut c, sim: &sim, control, pipes, out, inward };
    let mut storage = Storage::start(&mut t, pipes).expect("driven");
    assert_eq!(storage.sectors, 4096);
    // 96 KiB: five qTDs of up to 20 KiB each, the toggle carried over.
    let count = 192u32;
    let pattern: Vec<u8> = (0..count as usize * SECTOR as usize).map(|n| (n * 7 % 251) as u8).collect();
    t.buffer()[storage::DATA..storage::DATA + pattern.len()].copy_from_slice(&pattern);
    storage.transfer(&mut t, true, 100, count).expect("written");
    t.buffer()[storage::DATA..storage::DATA + pattern.len()].fill(0);
    storage.transfer(&mut t, false, 100, count).expect("read");
    assert_eq!(&t.buffer()[storage::DATA..storage::DATA + pattern.len()], &pattern[..]);
}

#[test]
fn a_stalled_data_step_is_cleared_and_the_toggle_starts_again() {
    let sim = Sim::new(2, 0);
    sim.plug(1, make::stick(64));
    let mut c = start(&sim).expect("it starts");
    let (pipes, out, inward, control) = stick_on(&sim, &mut c);
    let mut t = OnHost { c: &mut c, sim: &sim, control, pipes, out, inward };
    let mut storage = Storage::start(&mut t, pipes).expect("driven");
    // Two sectors and the CSW: three packets, so the IN endpoint's
    // toggle is DATA1 when it stalls - clearing must make it DATA0.
    storage.transfer(&mut t, false, 0, 2).expect("read");
    sim.0.borrow_mut().devices[0].d.disk.as_mut().unwrap().stall_next_data = true;
    assert!(storage.transfer(&mut t, false, 0, 1).is_err(), "the stalled read fails");
    // Cleared: the next read goes, its toggle DATA0 on both sides.
    storage.transfer(&mut t, false, 1, 1).expect("the next read works");
    assert!(sim.0.borrow().devices[0].d.disk.as_ref().unwrap().clear_halts >= 1);
}

#[test]
fn a_bulk_transfer_that_never_ends_is_taken_back() {
    let sim = Sim::new(2, 0);
    sim.plug(1, make::stick(64));
    let mut c = start(&sim).expect("it starts");
    let (pipes, out, inward, control) = stick_on(&sim, &mut c);
    let mut t = OnHost { c: &mut c, sim: &sim, control, pipes, out, inward };
    let _storage = Storage::start(&mut t, pipes).expect("driven");
    // An IN with nothing to send: NAKed for ever.
    assert_eq!(c.bulk(inward, PHYSICAL + BUFFER_AT as u64, 512), Err(Failure::TimedOut));
    let s = sim.0.borrow();
    let at = layout::qtd(inward.0 as usize, 0);
    let token = u32::from_le_bytes(s.memory[at + qh::TOKEN..at + qh::TOKEN + 4].try_into().unwrap());
    assert_eq!(token & qh::ACTIVE, 0, "the qTD taken back");
    assert_eq!(s.async_ring().len(), 3, "the QH linked again");
}

#[test]
fn a_qtd_never_crosses_its_five_pages() {
    assert_eq!(qh::most(0x1000), 5 * 4096);
    assert_eq!(qh::most(0x1FFF), 4 * 4096 + 1);
    let t = qh::token(qh::PID_IN, 0x5000, true, true);
    assert_eq!(qh::remaining(t), 0x5000);
    assert_ne!(t & qh::ACTIVE, 0);
    assert_ne!(t & qh::TOGGLE, 0);
    assert_eq!((t >> qh::PID_SHIFT) & 3, qh::PID_IN);
    let c = qh::characteristics(5, 2, 512, false, false);
    assert_eq!(c & 0x7F, 5);
    assert_eq!((c >> qh::ENDPOINT_SHIFT) & 0xF, 2);
    assert_eq!((c >> qh::PACKET_SHIFT) & 0x7FF, 512);
    assert_eq!((c >> qh::SPEED_SHIFT) & 3, qh::SPEED_HIGH);
    assert_eq!(c & (qh::HEAD | qh::TOGGLE_FROM_QTD), 0);
    assert_eq!(ehci::failure_of(qh::HALTED), Failure::Code(code::STALL));
    assert_eq!(ehci::failure_of(qh::HALTED | qh::BABBLE), Failure::Code(code::BABBLE));
    assert_eq!(ehci::failure_of(qh::HALTED | qh::TRANSACTION), Failure::Code(code::TRANSACTION));
}

#[test]
fn a_hub_and_a_tablet_are_found_and_not_driven() {
    let sim = Sim::new(2, 0);
    let mut hub = make::hub(4);
    hub.speed = 3;
    sim.plug(1, hub);
    let mut c = start(&sim).expect("it starts");
    let found = enumerated(&mut c, 1, 1);
    assert!(found.problem.is_some() && found.functions.iter().all(Option::is_none) && found.stick.is_none());
}

/// A CBW (Bulk-Only 5.1): tag, data length, IN or OUT, a 6-byte command.
fn cbw(tag: u32, length: u32, inward: bool, command: &[u8]) -> Vec<u8> {
    let mut b = std::vec![0u8; 31];
    b[0..4].copy_from_slice(b"USBC");
    b[4..8].copy_from_slice(&tag.to_le_bytes());
    b[8..12].copy_from_slice(&length.to_le_bytes());
    b[12] = if inward { 0x80 } else { 0 };
    b[14] = command.len() as u8;
    b[15..15 + command.len()].copy_from_slice(command);
    b
}

fn put(sim: &Sim, at: usize, bytes: &[u8]) {
    sim.0.borrow_mut().memory[BUFFER_AT + at..BUFFER_AT + at + bytes.len()].copy_from_slice(bytes);
}

fn got(sim: &Sim, at: usize, length: usize) -> Vec<u8> {
    sim.0.borrow().memory[BUFFER_AT + at..BUFFER_AT + at + length].to_vec()
}

#[test]
fn a_short_data_step_ends_the_transfer_and_the_csw_comes_after() {
    let sim = Sim::new(2, 0);
    sim.plug(1, make::stick(64));
    let mut c = start(&sim).expect("it starts");
    let (_, out, inward, _) = stick_on(&sim, &mut c);
    // INQUIRY asked for 96 bytes; the device has 36: a short packet.
    put(&sim, 0, &cbw(7, 96, true, &[0x12, 0, 0, 0, 96, 0]));
    assert_eq!(c.bulk(out, PHYSICAL + BUFFER_AT as u64, 31), Ok(31));
    assert_eq!(c.bulk(inward, PHYSICAL + (BUFFER_AT + 0x1000) as u64, 96), Ok(36));
    assert_eq!(c.bulk(inward, PHYSICAL + (BUFFER_AT + 0x100) as u64, 13), Ok(13));
    let csw = got(&sim, 0x100, 13);
    assert_eq!(&csw[0..4], b"USBS");
    assert_eq!(u32::from_le_bytes(csw[4..8].try_into().unwrap()), 7);
}

#[test]
fn a_transfer_from_inside_a_page_crosses_into_the_next() {
    let sim = Sim::new(2, 0);
    sim.plug(1, make::stick(64));
    let mut c = start(&sim).expect("it starts");
    let (_, out, inward, _) = stick_on(&sim, &mut c);
    // The CBW's 31 bytes across a page boundary: the qTD's second page
    // pointer carries the rest (and must be page-aligned).
    put(&sim, 0xFF0, &cbw(9, 512, true, &[0x28, 0, 0, 0, 0, 0, 0, 0, 1, 0]));
    assert_eq!(c.bulk(out, PHYSICAL + (BUFFER_AT + 0xFF0) as u64, 31), Ok(31));
    // The sector into a buffer that crosses a page too.
    assert_eq!(c.bulk(inward, PHYSICAL + (BUFFER_AT + 0x1F00) as u64, 512), Ok(512));
    assert_eq!(c.bulk(inward, PHYSICAL + (BUFFER_AT + 0x100) as u64, 13), Ok(13));
    assert_eq!(&got(&sim, 0x100, 4), b"USBS");
}

#[test]
fn a_request_with_no_data_after_a_stalled_data_stage_works() {
    let sim = Sim::new(1, 0);
    sim.plug(1, make::keyboard(3));
    let mut c = start(&sim).expect("it starts");
    let found = enumerated(&mut c, 1, 5);
    let control = found.control();
    // Refused in its data stage: qTD 1 left halted.
    let refused = Setup { request_type: 0x80, request: 6, value: 0x0F00, index: 0, length: 5 };
    assert_eq!(c.control(control, refused, &[]), Err(Failure::Code(code::STALL)));
    // SET_CONFIGURATION has no data stage: the old qTD 1 is not its.
    assert_eq!(c.control(control, descriptor::set_configuration(1), &[]), Ok(0));
    assert_eq!(sim.0.borrow().devices[0].d.configured, Some(1));
}

#[test]
fn an_unanswered_doorbell_gives_the_queue_head_up() {
    let sim = Sim::new(2, 0);
    sim.plug(1, make::stick(64));
    let mut c = start(&sim).expect("it starts");
    let (pipes, out, inward, control) = stick_on(&sim, &mut c);
    // An ADVANCED left from before, and a doorbell never answered: the
    // stale bit must not be taken for this one.
    {
        let mut s = sim.0.borrow_mut();
        s.usbsts |= op::ADVANCED;
        s.deaf = true;
    }
    c.close_device(pipes.slot);
    assert_eq!(c.leaked(), 2, "both bulk QHs given up");
    // Never reused: the next pipes are other QHs.
    sim.0.borrow_mut().deaf = false;
    let again = c.open(control_target(&control, 0x81), None).expect("opened");
    assert!(again != out && again != inward, "a QH given up was used again");
    // A control transfer whose unlink is not answered: the next one
    // goes through another QH.
    sim.0.borrow_mut().deaf = true;
    assert_eq!(c.control(control, descriptor::get_descriptor(descriptor::DEVICE, 18), &[]), Err(Failure::TimedOut));
    assert_eq!(c.leaked(), 3);
    sim.0.borrow_mut().deaf = false;
    // Other endpoint words (packet 8): the simulator panics if they are
    // written into the QH the controller may still hold.
    let small = Target { packet: 8, ..control };
    assert_eq!(c.control(small, descriptor::get_descriptor(descriptor::DEVICE, 18), &[]), Ok(18));
    let more = c.open(control_target(&control, 0x02), None).expect("opened");
    assert!(more != out && more != inward && more != again);
}

fn control_target(control: &Target, endpoint: u8) -> Target {
    Target { address: control.address, endpoint, speed: Speed::High, packet: 512 }
}

#[test]
fn a_keyboard_let_go_waits_out_the_frames_before_its_queue_head_is_used_again() {
    let sim = Sim::new(2, 0);
    sim.plug(1, make::keyboard(3));
    sim.plug(2, make::mouse(3, 64));
    let mut c = start(&sim).expect("it starts");
    let found = enumerated(&mut c, 1, 1);
    let mouse = enumerated(&mut c, 2, 2);
    let pipe = c.open(found.target(0x81, 8), Some(10)).expect("opened");
    c.queue_in(pipe, 8).unwrap();
    c.pause_for(2);
    c.close_device(1);
    // At once the same QH, other endpoint words: the simulator panics
    // if it is walked again within two frames of the keyboard's last.
    let again = c.open(mouse.target(0x81, 4), Some(10)).expect("opened");
    assert_eq!(again, pipe, "the keyboard's QH, free again");
    c.queue_in(again, 4).unwrap();
    c.pause_for(2);
}

/// A function's configuration space with the legacy support capability
/// (and a debug port's before it), and a BIOS that lets go after
/// `lets_go` reads once asked (None: never).
struct Firmware {
    space: [u8; 256],
    writable: bool,
    lets_go: Option<u32>,
    asked: u32,
}

const EECP: u8 = 0x60;
const LEGSUP: u8 = 0x68;

impl Firmware {
    fn new(bios_owned: bool, lets_go: Option<u32>) -> Firmware {
        let mut space = [0u8; 256];
        // A debug port capability (id 0x0A) first, then USBLEGSUP.
        space[EECP as usize] = 0x0A;
        space[EECP as usize + 1] = LEGSUP;
        space[LEGSUP as usize] = ehci::firmware::LEGACY_SUPPORT;
        space[LEGSUP as usize + 2] = u8::from(bios_owned);
        // The BIOS's SMIs on, one of them said.
        space[LEGSUP as usize + 4] = 0x3F;
        space[LEGSUP as usize + 7] = 0x20;
        Firmware { space, writable: true, lets_go, asked: 0 }
    }

    fn word(&self, at: u8) -> u32 {
        u32::from_le_bytes(self.space[at as usize..at as usize + 4].try_into().unwrap())
    }
}

impl ehci::firmware::Config for Firmware {
    fn read32(&mut self, offset: u8) -> u32 {
        assert_eq!(offset % 4, 0);
        if self.space[LEGSUP as usize + 3] & 1 != 0 && self.space[LEGSUP as usize + 2] & 1 != 0 {
            self.asked += 1;
            if self.lets_go.is_some_and(|n| self.asked >= n) {
                self.space[LEGSUP as usize + 2] = 0;
            }
        }
        self.word(offset)
    }

    fn write8(&mut self, offset: u8, value: u8) -> bool {
        assert!(self.writable || offset >= 0x40);
        if !self.writable {
            return false;
        }
        assert!((LEGSUP..LEGSUP + 8).contains(&offset), "a write outside the capability");
        self.space[offset as usize] = value;
        true
    }

    fn write32(&mut self, offset: u8, value: u32) -> bool {
        if !self.writable {
            return false;
        }
        assert_eq!(offset, LEGSUP + ehci::firmware::CONTROL, "a word written outside USBLEGCTLSTS");
        // Status bits written 1 to clear; enables as written.
        let old = self.word(offset);
        let new = (value & 0xFFFF) | (old & !value & ehci::firmware::SMI_STATUS);
        self.space[offset as usize..offset as usize + 4].copy_from_slice(&new.to_le_bytes());
        true
    }
}

fn hand_off(f: &mut Firmware) -> (ehci::firmware::HandOff, u64) {
    let ticks = std::cell::Cell::new(0u64);
    let how = ehci::firmware::take(f, EECP, || ticks.get(), || ticks.set(ticks.get() + 1));
    (how, ticks.get())
}

#[test]
fn the_bios_lets_go_of_the_controller_when_asked() {
    use ehci::firmware::{HandOff, BIOS_OWNED, OS_OWNED};
    let mut f = Firmware::new(true, Some(5));
    let (how, waited) = hand_off(&mut f);
    assert_eq!(how, HandOff::Taken);
    assert!(waited >= 3 && waited < 100, "waited {waited} ticks");
    let legsup = f.word(LEGSUP);
    assert_eq!(legsup & (BIOS_OWNED | OS_OWNED), OS_OWNED);
    assert_eq!(f.word(LEGSUP + 4), 0, "its SMIs off and their status cleared");
}

#[test]
fn a_bios_that_never_lets_go_is_cleared_by_force_after_a_second() {
    use ehci::firmware::{HandOff, BIOS_OWNED, OS_OWNED};
    let mut f = Firmware::new(true, None);
    let (how, waited) = hand_off(&mut f);
    assert_eq!(how, HandOff::Forced);
    assert!(waited >= 100, "gave up after {waited} ticks: a second is 100");
    assert_eq!(f.word(LEGSUP) & (BIOS_OWNED | OS_OWNED), OS_OWNED);
    assert_eq!(f.word(LEGSUP + 4) & 0xFFFF, 0);
}

#[test]
fn without_a_bios_or_a_window_the_hand_off_says_so() {
    use ehci::firmware::HandOff;
    let mut f = Firmware::new(false, None);
    assert_eq!(hand_off(&mut f).0, HandOff::Ours);
    assert_eq!(f.word(LEGSUP + 4), 0);
    let mut f = Firmware::new(true, None);
    f.writable = false;
    assert_eq!(hand_off(&mut f).0, HandOff::NotWritten(true));
    let mut f = Firmware::new(true, None);
    f.space[LEGSUP as usize] = 0x0B;
    assert_eq!(hand_off(&mut f).0, HandOff::None, "no legacy support capability in the list");
    // A list that loops ends.
    let mut f = Firmware::new(true, None);
    f.space[LEGSUP as usize] = 0x0B;
    f.space[LEGSUP as usize + 1] = EECP;
    assert_eq!(hand_off(&mut f).0, HandOff::None);
}

#[test]
fn a_pause_is_whole_ticks_from_any_moment_of_one() {
    let sim = Sim::new(1, 0);
    let mut c = start(&sim).expect("it starts");
    for phase in 0..10 {
        let began = {
            let mut s = sim.0.borrow_mut();
            s.ticks = (s.ticks / 10 + 1) * 10 + phase;
            s.ticks
        };
        c.pause_for(5);
        let waited = sim.0.borrow().ticks - began;
        assert!(waited >= 50, "pause_for(5) from frame {phase} of a tick waited {waited} ms");
    }
}

/// Intel ICH's layout: power management at 0x50, the debug port at 0x58
/// (the last PCI capability), EECP pointing straight at the legacy
/// support capability at 0x68. A kernel from before big-usb-fault-1's
/// review refused the window there (the debug port taken to run to the
/// end of the space): the hand-off then says it could not write, and
/// with one, it takes the controller.
#[test]
fn an_ich_layout_hands_off_with_a_window_and_says_so_without_one() {
    use ehci::firmware::HandOff;
    let ich = |writable: bool| {
        let mut f = Firmware::new(true, Some(3));
        f.space[0x50..0x54].copy_from_slice(&0xC9C2_5801u32.to_le_bytes());
        f.space[0x58..0x5C].copy_from_slice(&0x20A0_000Au32.to_le_bytes());
        f.space[EECP as usize..EECP as usize + 4].fill(0);
        f.writable = writable;
        f
    };
    let mut refused = ich(false);
    let ticks = std::cell::Cell::new(0u64);
    assert_eq!(ehci::firmware::take(&mut refused, LEGSUP, || ticks.get(), || ticks.set(ticks.get() + 1)), HandOff::NotWritten(true));
    assert_eq!(refused.word(LEGSUP + 4) & 0xFFFF, 0x3F, "the BIOS's SMIs left as they were");
    let mut given = ich(true);
    assert_eq!(ehci::firmware::take(&mut given, LEGSUP, || ticks.get(), || ticks.set(ticks.get() + 1)), HandOff::Taken);
    assert_eq!(given.word(LEGSUP + 4), 0);
}
