//! The Debug Capability against a simulated one and the computer at the
//! other end of the cable: the extended capability found among others,
//! the context and strings as that computer reads them, nothing sent
//! until it has configured the device, chunks sent and received through
//! the rings, the cable pulled and plugged again.

use crate::dbc::{self, layout, reg, Dbc, State, Strings};
use crate::xhci::{cap, trb, Bus, Dma};
use std::vec::Vec;

const PHYSICAL: u64 = 0x4000_0000;
/// Where the simulated DbC's capability is: after a legacy-support
/// capability (ID 1) and a protocol one (ID 2).
const DBC_AT: usize = 0x700;

struct Sim {
    regs: Vec<u32>,
    memory: Vec<u64>,
    /// The other side's view: the next TRB it takes on each ring, and its
    /// cycle; the event ring's producer.
    out_at: u64,
    out_cycle: bool,
    in_at: u64,
    in_cycle: bool,
    event_index: usize,
    event_cycle: bool,
    /// What the other side has received.
    received: Vec<u8>,
    doorbells: Vec<u32>,
    time: u64,
}

impl Sim {
    fn new(with_dbc: bool) -> Sim {
        let mut sim = Sim {
            regs: vec![0; 0x800 / 4],
            memory: vec![0; layout::NEEDED / 8],
            out_at: 0,
            out_cycle: true,
            in_at: 0,
            in_cycle: true,
            event_index: 0,
            event_cycle: true,
            received: Vec::new(),
            doorbells: Vec::new(),
            time: 0,
        };
        // xECP at 0x500 (in words); 0x500 → 0x600 → 0x700.
        sim.regs[cap::HCCPARAMS1 / 4] = (0x500 / 4) << 16;
        sim.regs[0x500 / 4] = 1 | (0x100 / 4) << 8;
        sim.regs[0x600 / 4] = 2 | if with_dbc { (0x100 / 4) << 8 } else { 0 };
        if with_dbc {
            sim.regs[DBC_AT / 4] = dbc::ID;
            // A burst of 2 in DCCTRL's read-only field.
            sim.regs[(DBC_AT + reg::DCCTRL) / 4] = 2 << 16;
        }
        sim
    }

    fn reg(&self, offset: usize) -> u32 {
        self.regs[(DBC_AT + offset) / 4]
    }

    fn set(&mut self, offset: usize, value: u32) {
        self.regs[(DBC_AT + offset) / 4] = value;
    }

    fn reg64(&self, offset: usize) -> u64 {
        u64::from(self.reg(offset)) | u64::from(self.reg(offset + 4)) << 32
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: the vector's own bytes.
        unsafe { std::slice::from_raw_parts(self.memory.as_ptr().cast(), self.memory.len() * 8) }
    }

    fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as above.
        unsafe { std::slice::from_raw_parts_mut(self.memory.as_mut_ptr().cast(), self.memory.len() * 8) }
    }

    fn word(&self, address: u64) -> u32 {
        let at = (address - PHYSICAL) as usize;
        u32::from_le_bytes(self.bytes()[at..at + 4].try_into().unwrap())
    }

    fn word64(&self, address: u64) -> u64 {
        u64::from(self.word(address)) | u64::from(self.word(address + 4)) << 32
    }

    fn put(&mut self, address: u64, value: u32) {
        let at = (address - PHYSICAL) as usize;
        self.bytes_mut()[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    /// The string the other side reads for descriptor `n`.
    fn string(&self, n: usize) -> String {
        let context = self.reg64(reg::DCCP);
        let address = self.word64(context + 8 * n as u64);
        let length = (self.word(context + 32) >> (8 * n)) as u8 as usize;
        let at = (address - PHYSICAL) as usize;
        let bytes = &self.bytes()[at..at + length];
        assert_eq!(bytes[0] as usize, length);
        assert_eq!(bytes[1], 3, "not a string descriptor");
        bytes[2..].chunks(2).map(|c| char::from(c[0])).collect()
    }

    /// The cable plugged in and the other side configuring the device:
    /// the rings start where the context says.
    fn plug(&mut self) {
        let context = self.reg64(reg::DCCP);
        let out = self.word64(context + 64 + 8);
        let input = self.word64(context + 128 + 8);
        (self.out_at, self.out_cycle) = (out & !0xF, out & 1 != 0);
        (self.in_at, self.in_cycle) = (input & !0xF, input & 1 != 0);
        self.set(reg::DCPORTSC, reg::CONNECTED | reg::PORT_ENABLED | 1 << 17);
        let control = self.reg(reg::DCCTRL);
        self.set(reg::DCCTRL, control | reg::RUNNING | reg::RUN_CHANGED);
    }

    fn unplug(&mut self) {
        self.set(reg::DCPORTSC, 1 << 17);
        let control = self.reg(reg::DCCTRL) & !reg::RUNNING;
        self.set(reg::DCCTRL, control | reg::RUN_CHANGED);
    }

    fn event(&mut self, trb_address: u64, code: u8, remaining: u32, endpoint: u8) {
        let ring = self.word64(self.reg64(reg::DCERSTBA));
        let size = self.word(self.reg64(reg::DCERSTBA) + 8) as usize;
        let at = ring + 16 * self.event_index as u64;
        // A full ring: the driver has not read as far as here.
        let dequeue = self.reg64(reg::DCERDP);
        let next = ring + 16 * ((self.event_index + 1) % size) as u64;
        assert_ne!(next, dequeue & !0xF, "the event ring is full");
        self.put(at, trb_address as u32);
        self.put(at + 4, (trb_address >> 32) as u32);
        self.put(at + 8, u32::from(code) << 24 | remaining);
        self.put(at + 12, trb::TRANSFER_EVENT << 10 | u32::from(endpoint) << 16 | u32::from(self.event_cycle));
        self.event_index += 1;
        if self.event_index == size {
            self.event_index = 0;
            self.event_cycle = !self.event_cycle;
        }
    }

    /// The next TRB on a ring, if the driver has given it: its address,
    /// buffer and length. Follows Link TRBs.
    fn take(at: &mut u64, cycle: &mut bool, sim: &Sim) -> Option<(u64, u64, u32)> {
        loop {
            let control = sim.word(*at + 12);
            if (control & trb::CYCLE != 0) != *cycle {
                return None;
            }
            if trb::kind(control) == trb::LINK {
                if control & trb::TOGGLE != 0 {
                    *cycle = !*cycle;
                }
                *at = sim.word64(*at);
                continue;
            }
            assert_eq!(trb::kind(control), trb::NORMAL);
            let this = *at;
            *at += 16;
            return Some((this, sim.word64(this), sim.word(this + 8) & 0x1FFFF));
        }
    }

    /// The other side reads everything queued on OUT.
    fn host_reads(&mut self) {
        let (mut at, mut cycle) = (self.out_at, self.out_cycle);
        while let Some((trb_address, buffer, length)) = Sim::take(&mut at, &mut cycle, self) {
            let start = (buffer - PHYSICAL) as usize;
            let data = self.bytes()[start..start + length as usize].to_vec();
            self.received.extend_from_slice(&data);
            self.event(trb_address, 1, 0, dbc::ENDPOINT_OUT);
        }
        (self.out_at, self.out_cycle) = (at, cycle);
    }

    /// The other side sends `data`, into the next IN TRB: false if the
    /// driver has none queued.
    fn host_sends(&mut self, data: &[u8]) -> bool {
        let (mut at, mut cycle) = (self.in_at, self.in_cycle);
        let Some((trb_address, buffer, length)) = Sim::take(&mut at, &mut cycle, self) else {
            return false;
        };
        assert!(data.len() <= length as usize);
        let start = (buffer - PHYSICAL) as usize;
        self.bytes_mut()[start..start + data.len()].copy_from_slice(data);
        self.event(trb_address, if data.len() < length as usize { 13 } else { 1 }, length - data.len() as u32, dbc::ENDPOINT_IN);
        (self.in_at, self.in_cycle) = (at, cycle);
        true
    }
}

/// The DbC's registers through a shared simulator.
#[derive(Clone)]
struct Shared(std::rc::Rc<std::cell::RefCell<Sim>>);

impl Bus for Shared {
    fn read(&mut self, register: usize) -> u32 {
        self.0.borrow().regs[register / 4]
    }
    fn write(&mut self, register: usize, value: u32) {
        let mut sim = self.0.borrow_mut();
        let offset = register.wrapping_sub(DBC_AT);
        match offset {
            reg::DCCTRL => {
                // RUN_CHANGED is cleared by writing 1; RUNNING and the burst are the DbC's.
                let old = sim.reg(reg::DCCTRL);
                let mut new = (value & (reg::ENABLE | reg::LINK_EVENTS)) | (old & (reg::RUNNING | 0xFF << 16));
                if old & reg::RUN_CHANGED != 0 && value & reg::RUN_CHANGED == 0 {
                    new |= reg::RUN_CHANGED;
                }
                if value & reg::ENABLE == 0 {
                    new &= !(reg::RUNNING | reg::RUN_CHANGED);
                }
                sim.set(reg::DCCTRL, new);
            }
            reg::DCPORTSC => {
                let old = sim.reg(reg::DCPORTSC);
                let changes = old & reg::PORT_CHANGES & !value;
                sim.set(reg::DCPORTSC, (old & reg::CONNECTED) | (value & reg::PORT_ENABLED) | changes);
            }
            reg::DCDB => sim.doorbells.push(value),
            _ => sim.regs[register / 4] = value,
        }
    }
    fn pause(&mut self) {
        self.0.borrow_mut().time += 1;
    }
    fn ticks(&mut self) -> u64 {
        self.0.borrow().time
    }
    fn size(&self) -> usize {
        0x800
    }
}

const STRINGS: Strings = Strings { manufacturer: "TheTaaJ", product: "TheTaaJ debug port", serial: "0001" };

fn start(with_dbc: bool) -> (Shared, Option<Dbc<Shared>>) {
    let shared = Shared(std::rc::Rc::new(std::cell::RefCell::new(Sim::new(with_dbc))));
    let base = shared.0.borrow_mut().memory.as_mut_ptr().cast::<u8>();
    // SAFETY: the simulator's memory, which lives as long as `shared`.
    let dma = unsafe { Dma::new(base, PHYSICAL, layout::NEEDED) };
    let dbc = Dbc::start(shared.clone(), dma, &STRINGS);
    (shared, dbc)
}

#[test]
fn found_among_the_extended_capabilities_or_silently_absent() {
    let (shared, dbc) = start(true);
    assert_eq!(dbc::find(&mut shared.clone()), Some(DBC_AT));
    assert!(dbc.is_some());
    let (shared, dbc) = start(false);
    assert_eq!(dbc::find(&mut shared.clone()), None);
    assert!(dbc.is_none(), "no DbC: nothing, and nothing said");
    // A list that points at itself ends.
    let looping = Shared(std::rc::Rc::new(std::cell::RefCell::new(Sim::new(false))));
    looping.0.borrow_mut().regs[0x600 / 4] = 2 | (0x100 / 4) << 8;
    looping.0.borrow_mut().regs[0x700 / 4] = 3 | 0 << 8;
    assert_eq!(dbc::find(&mut looping.clone()), None);
}

#[test]
fn the_other_side_reads_linuxs_ids_and_our_strings() {
    let (shared, dbc) = start(true);
    let _dbc = dbc.unwrap();
    let sim = shared.0.borrow();
    assert_eq!(sim.reg(reg::DCDDI1) >> 16, 0x1d6b);
    assert_eq!(sim.reg(reg::DCDDI2) & 0xFFFF, 0x0010);
    assert_eq!(sim.reg(reg::DCCTRL) & reg::ENABLE, reg::ENABLE);
    assert_eq!(sim.string(1), "TheTaaJ");
    assert_eq!(sim.string(2), "TheTaaJ debug port");
    assert_eq!(sim.string(3), "0001");
    // Languages: US English.
    let context = sim.reg64(reg::DCCP);
    let languages = sim.word64(context);
    assert_eq!(sim.word(languages), 0x0409_0304);
    // The endpoints: bulk OUT (2) and IN (6), 1024-byte packets, the burst.
    assert_eq!(sim.word(context + 64 + 4), 3 << 1 | 2 << 3 | 2 << 8 | 1024 << 16);
    assert_eq!(sim.word(context + 128 + 4), 3 << 1 | 6 << 3 | 2 << 8 | 1024 << 16);
    assert_eq!(sim.reg(reg::DCERSTSZ), 1);
}

#[test]
fn nothing_is_sent_until_the_other_side_configures_it() {
    let (shared, dbc) = start(true);
    let mut dbc = dbc.unwrap();
    assert_eq!(dbc.write(b"early"), 0);
    dbc.write_or_drop(b"lost");
    assert_eq!(dbc.dropped, 4);
    assert_eq!(dbc.state, State::Waiting);
    assert!(shared.0.borrow().doorbells.is_empty(), "no doorbell before the other side is there");
    shared.0.borrow_mut().plug();
    assert_eq!(dbc.poll(), State::Running);
    assert_eq!(shared.0.borrow().reg(reg::DCCTRL) & reg::RUN_CHANGED, 0, "RUN_CHANGED cleared");
    assert_eq!(dbc.write(b"[kernel] hello\n"), 15);
    shared.0.borrow_mut().host_reads();
    assert_eq!(shared.0.borrow().received, b"[kernel] hello\n");
}

#[test]
fn a_long_log_goes_in_chunks_and_waits_for_none() {
    let (shared, dbc) = start(true);
    let mut dbc = dbc.unwrap();
    shared.0.borrow_mut().plug();
    let log: Vec<u8> = (0..20_000u32).map(|n| b'a' + (n % 26) as u8).collect();
    // The other side reads nothing yet: 8 chunks of 512 are taken, no more.
    let taken = dbc.write(&log);
    assert_eq!(taken, layout::CHUNKS * layout::CHUNK);
    assert_eq!(dbc.write(&log[taken..]), 0, "every chunk in flight: nothing more, at once");
    // It reads; the rest goes, round the rings several times.
    let mut sent = taken;
    while sent < log.len() {
        shared.0.borrow_mut().host_reads();
        let n = dbc.write(&log[sent..]);
        assert!(n > 0);
        sent += n;
    }
    shared.0.borrow_mut().host_reads();
    dbc.poll();
    assert_eq!(shared.0.borrow().received, log);
}

#[test]
fn what_the_other_side_sends_is_read_and_the_chunks_queued_again() {
    let (shared, dbc) = start(true);
    let mut dbc = dbc.unwrap();
    shared.0.borrow_mut().plug();
    dbc.poll();
    let mut got = Vec::new();
    for round in 0..40u8 {
        let message = [b'g', b'd', b'b', round];
        assert!(shared.0.borrow_mut().host_sends(&message), "round {round}: no IN chunk queued");
        let mut buffer = [0u8; 3];
        loop {
            let n = dbc.read(&mut buffer);
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buffer[..n]);
        }
    }
    let wanted: Vec<u8> = (0..40u8).flat_map(|round| [b'g', b'd', b'b', round]).collect();
    assert_eq!(got, wanted);
}

#[test]
fn the_cable_pulled_and_plugged_again() {
    let (shared, dbc) = start(true);
    let mut dbc = dbc.unwrap();
    shared.0.borrow_mut().plug();
    assert_eq!(dbc.write(b"one"), 3);
    shared.0.borrow_mut().unplug();
    assert_eq!(dbc.poll(), State::Waiting);
    assert_eq!(dbc.write(b"nobody"), 0);
    // Plugged again: the rings go on from where they were.
    {
        let mut sim = shared.0.borrow_mut();
        sim.set(reg::DCPORTSC, reg::CONNECTED | reg::PORT_ENABLED | 1 << 17);
        let control = sim.reg(reg::DCCTRL);
        sim.set(reg::DCCTRL, control | reg::RUNNING | reg::RUN_CHANGED);
    }
    assert_eq!(dbc.poll(), State::Running);
    assert_eq!(dbc.write(b"two"), 3);
    shared.0.borrow_mut().host_reads();
    assert_eq!(shared.0.borrow().received, b"onetwo");
    let (bus, _) = dbc.stop();
    assert_eq!(bus.0.borrow().reg(reg::DCCTRL) & reg::ENABLE, 0);
}
