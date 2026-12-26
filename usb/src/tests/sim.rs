//! A simulated xHCI controller, with simulated USB devices on its ports.
//!
//! The controller follows the specification where a driver can go
//! wrong, and panics at the first rule broken:
//!   - nothing but USBCMD/USBSTS is touched while a reset is going on;
//!   - running needs the device context array, the command ring and the
//!     event ring set up;
//!   - rings are read by their cycle bits and followed through Link
//!     TRBs, which flip the cycle when they say so;
//!   - writing a port's "enabled" bit as 1 disables it (as on real
//!     hardware), and the change bits clear only when written as 1;
//!   - Address Device needs the slot and endpoint 0 contexts flagged,
//!     filled in, and a device context in the array;
//!   - a device whose endpoint 0 sends bigger packets than its context
//!     says causes "babble", and the endpoint halts; so does a request
//!     the device refuses (a stall) - and a halted endpoint does nothing
//!     until Reset Endpoint and Set TR Dequeue Pointer;
//!   - an event written over one the driver has not read is an overflow.
//!
//! The devices answer GET_DESCRIPTOR, SET_CONFIGURATION, SET_PROTOCOL
//! and SET_IDLE, and send reports from their interrupt IN endpoints when
//! a test gives them one (`report`). A keyboard not switched to the boot
//! protocol sends report-protocol reports (with a report ID in front), so
//! a driver that forgets SET_PROTOCOL reads garbage.
//!
//! A device with a `disk` is a USB stick: its bulk endpoints carry the
//! Bulk-Only Transport to a simulated SCSI disk (`Disk`), which checks
//! each CBW, can stall a data step, garble a CSW, or have no medium.

use crate::xhci::{trb, Bus, Setup};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::vec::Vec;

pub const PHYSICAL: u64 = 0x0100_0000;
const OP: usize = 0x40;
const RT: usize = 0x1000;
const DB: usize = 0x2000;
const XECP: usize = 0x3000;

/// A device on a port.
#[derive(Clone, Default)]
pub struct Device {
    /// Speed ID: 1 full, 2 low, 3 high, 4 super.
    pub speed: u8,
    pub descriptor: Vec<u8>,
    pub config: Vec<u8>,
    pub configured: Option<u8>,
    /// Interface -> protocol set (0 boot, 1 report).
    pub protocol: HashMap<u8, u16>,
    pub idle_stall: bool,
    pub idles: u32,
    /// Reports waiting, by endpoint address.
    pub reports: Vec<(u8, Vec<u8>)>,
    /// Every request, in order.
    pub requests: Vec<Setup>,
    /// A USB stick's insides.
    pub disk: Option<Disk>,
    /// A hub (K2): what is on each of its ports, and each port's state.
    pub hub: Vec<HubPort>,
    /// A USB 3 hub's depth, once SET_HUB_DEPTH told it (K2).
    pub hub_depth: Option<u16>,
    /// A USB 2 hub's wHubCharacteristics (usb-tt-1: its TT think time in
    /// bits 6:5), as its hub descriptor gives it.
    pub hub_characteristics: u16,
    /// Dwords 0-2 of every slot context the controller was given for
    /// this device (Address Device, Configure Endpoint), in order
    /// (usb-tt-1).
    pub slot_contexts: Vec<[u32; 3]>,
    /// A HID device's report descriptor, asked of its interface.
    pub report_descriptor: Vec<u8>,
    /// A serial adapter (usbserial): it takes FTDI's vendor requests and
    /// CDC's line requests; one told to refuse a request stalls it.
    pub serial: bool,
    pub serial_refuses: Option<u8>,
    /// What a serial adapter sent out on its line.
    pub line: Vec<u8>,
    /// Configurations after the first (index 1, 2, ...): a network
    /// adapter's ECM one after RNDIS's (usbnet-1).
    pub configs: Vec<Vec<u8>>,
    /// String descriptors, by index (the whole descriptor).
    pub strings: HashMap<u8, Vec<u8>>,
    /// Interface -> alternate setting, as SET_INTERFACE left it.
    pub settings: HashMap<u8, u16>,
    /// A network adapter (usbnet-1).
    pub network: Option<Network>,
    /// The data of the last control request that had some going out
    /// (NCM's SET_NTB_INPUT_SIZE; usbnet-2).
    pub out_data: Vec<u8>,
    /// A speaker (K240): every byte its isochronous endpoint was sent,
    /// and each packet's length; its interfaces' alternate settings.
    pub played: Option<Vec<u8>>,
    pub packets: Vec<usize>,
    pub alternates: HashMap<u8, u16>,
    /// A UAC2 speaker's clock (k240-uac2-1): its id, its RANGE answer
    /// (None: it refuses RANGE), its rate as CUR reads it, and the rate
    /// the host set (CUR written).
    pub clock: Option<u8>,
    pub clock_ranges: Option<Vec<u8>>,
    pub clock_rate: u32,
    pub clock_set: Option<u32>,
    /// A speaker's feedback endpoint (k240-feedback-1): what it says
    /// when read, and how many times it was.
    pub feedback: Vec<u8>,
    pub feedback_reads: u32,
    /// A microphone (usb-mic-1): its endpoint, interface and frame, how
    /// long each packet it sends is (in frames, round and round), which
    /// packets it misses (Missed Service), the bytes it sent, and the
    /// rate SET_CUR set on its endpoint.
    pub microphone: Option<Mic>,
}

#[derive(Clone, Default)]
pub struct Mic {
    pub endpoint: u8,
    pub interface: u8,
    pub frame: usize,
    pub frames: Vec<usize>,
    pub missed: Vec<u64>,
    /// Packets asked for, and every byte sent, in order (a packet
    /// missed sends none).
    pub asked: u64,
    pub sent: Vec<u8>,
    pub rate_set: Option<u32>,
}

/// A simulated CDC-ECM adapter's wire: frames waiting to come in, and
/// what went out.
#[derive(Clone, Default)]
pub struct Network {
    pub in_address: u8,
    pub out_address: u8,
    /// Its bulk packet size: how it ends frames.
    pub packet: usize,
    /// Frames to send the host, the first perhaps partly sent.
    pub incoming: std::collections::VecDeque<Vec<u8>>,
    /// A frame that ended on the edge of a transfer and filled its last
    /// packet: a zero-length packet is owed.
    pub zero_owed: bool,
    /// The frame being sent to it, and every frame it has received.
    pub current: Vec<u8>,
    pub sent: Vec<Vec<u8>>,
    pub zero_length_packets: u32,
    /// The packet filter the host set (SET_ETHERNET_PACKET_FILTER).
    pub filter: Option<u16>,
    /// An NCM adapter (usbnet-2): its answer to GET_NTB_PARAMETERS, what
    /// the host set (the block format, the largest block in), and
    /// whether it refuses SET_NTB_INPUT_SIZE. A block of exactly the
    /// largest size either way ends by its size: no zero-length packet.
    pub ntb_parameters: Option<Vec<u8>>,
    pub ntb_format: Option<u16>,
    pub input_size: Option<Vec<u8>>,
    pub refuses_input_size: bool,
    pub in_max: Option<usize>,
    pub out_max: Option<usize>,
    /// How much of the first incoming frame or block has gone.
    pub sending: usize,
    /// An RNDIS adapter (usbnet-3).
    pub rndis: Option<Rndis>,
}

/// A simulated RNDIS device's control side (usbnet-3), as QEMU's
/// hw/usb/dev-network.c answers: each message sent with
/// SEND_ENCAPSULATED_COMMAND queues its completion, fetched with
/// GET_ENCAPSULATED_RESPONSE - one zero byte when there is none.
#[derive(Clone, Default)]
pub struct Rndis {
    pub address: [u8; 6],
    /// Messages waiting to be fetched.
    pub responses: std::collections::VecDeque<Vec<u8>>,
    /// Fetches answered "none yet" before each completion is there.
    pub not_ready: u32,
    pub not_ready_left: u32,
    /// An indication (media connected) queued before each completion.
    pub chatter: bool,
    /// Its answers, if not the usual ones: INITIALIZE's, QUERY's; SET's
    /// status.
    pub init_reply: Option<Vec<u8>>,
    pub query_reply: Option<Vec<u8>>,
    pub set_status: u32,
    /// What the host sent: each message's type, in order; the filter
    /// set; the keepalives answered (their request IDs).
    pub messages: Vec<u32>,
    pub filter: Option<u32>,
    pub keepalive_answers: Vec<u32>,
}

/// RNDIS messages as a device writes them (usbnet-3's tests).
pub mod rndis_wire {
    use std::vec::Vec;

    pub fn words(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// INITIALIZE's completion: status, version, medium, packets a
    /// transfer, largest transfer, alignment.
    pub fn init_cmplt(request: u32, status: u32, major: u32, medium: u32, packets: u32, transfer: u32, alignment: u32) -> Vec<u8> {
        words(&[0x8000_0002, 52, request, status, major, 0, 1, medium, packets, transfer, alignment, 0, 0])
    }

    /// QUERY's completion of an address: status, the information's
    /// length and offset (from byte 8), then the bytes.
    pub fn query_cmplt(request: u32, status: u32, length: u32, offset: u32, info: &[u8]) -> Vec<u8> {
        let mut m = words(&[0x8000_0004, 0, request, status, length, offset]);
        m.extend_from_slice(info);
        let total = (m.len() as u32).to_le_bytes();
        m[4..8].copy_from_slice(&total);
        m
    }

    pub fn indicate(status: u32) -> Vec<u8> {
        words(&[0x7, 20, status, 0, 0])
    }

    /// A PACKET message of `frame`: header, then the frame.
    pub fn packet(frame: &[u8]) -> Vec<u8> {
        let mut m = words(&[1, 44 + frame.len() as u32, 36, frame.len() as u32, 0, 0, 0, 0, 0, 0, 0]);
        m.extend_from_slice(frame);
        m
    }
}

/// One port of a simulated hub.
#[derive(Clone, Copy, Default)]
pub struct HubPort {
    pub device: Option<usize>,
    pub powered: bool,
    pub enabled: bool,
    pub resets: u32,
    /// A reset never enables it: a broken port, or device.
    pub stuck: bool,
    /// Its change bits (wPortChange): C_PORT_CONNECTION, set when a
    /// device comes or goes, until the driver clears it.
    pub changed: bool,
    /// Suspended (hub-suspend-1): USB 2's PORT_SUSPEND, a USB 3 port's
    /// link in U3. A reset or an unplugging ends it.
    pub suspended: bool,
}

#[derive(Clone, Copy, Default)]
pub struct Port {
    pub device: Option<usize>,
    pub usb3: bool,
    pub enabled: bool,
    pub changes: u32,
    pub resets: u32,
    /// The link state (PLS), written with LWS (usb-suspend-1).
    pub link: u32,
}

#[derive(Clone, Default)]
struct Endpoint {
    dequeue: u64,
    cycle: bool,
    packet: u32,
    halted: bool,
}

#[derive(Clone, Default)]
struct SlotState {
    device: usize,
    port: u8,
    endpoints: HashMap<u8, Endpoint>,
}

/// The DMA memory: bytes, page-aligned as real DMA memory is. The driver
/// reads and writes it in 32- and 64-bit words; in a `Vec<u8>` those were
/// at any address, and a misaligned word is undefined behaviour, which
/// Miri found (K187).
///
/// And one base pointer for everyone: the driver's `Dma` and the
/// simulator's slices both come from it. With the driver's pointer taken
/// through a `&mut [u8]`, each slice the simulator took afterwards was a
/// new exclusive borrow that made the driver's pointer invalid - Rust's
/// aliasing rules, which Miri checks: the simulator plays a device, which
/// on a real machine is outside Rust altogether.
pub struct Memory {
    pages: Vec<Page>,
    length: usize,
    base: *mut u8,
}

impl Default for Memory {
    fn default() -> Memory {
        Memory::new(0)
    }
}

#[derive(Clone, Copy)]
#[repr(C, align(4096))]
struct Page([u8; 4096]);

impl Memory {
    pub fn new(length: usize) -> Memory {
        let mut pages = std::vec![Page([0; 4096]); length.div_ceil(4096)];
        // From the Vec's buffer, with no reference in between; the pages
        // never move (the Vec is never grown).
        let base = pages.as_mut_ptr().cast();
        Memory { pages, length, base }
    }

    /// The memory's start, for the driver's `Dma`.
    pub fn base(&self) -> *mut u8 {
        self.base
    }
}

impl core::ops::Deref for Memory {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        // SAFETY: the pages are `length` bytes and more, one after another,
        // owned by `self`.
        unsafe { core::slice::from_raw_parts(self.base, self.length) }
    }
}

impl core::ops::DerefMut for Memory {
    fn deref_mut(&mut self) -> &mut [u8] {
        // SAFETY: as for `deref`, and borrowed mutably.
        unsafe { core::slice::from_raw_parts_mut(self.base, self.length) }
    }
}

#[derive(Default)]
pub struct State {
    pub memory: Memory,
    pub time: u64,
    /// How much of the register space the driver is given (Bus::size).
    pub registers_size: usize,
    pub context_size: usize,
    pub scratchpads: usize,
    /// The BIOS holds the controller until this many ticks after the OS
    /// asks; None: no legacy capability at all.
    pub bios_release: Option<u64>,
    bios_owned: bool,
    os_asked_at: Option<u64>,
    pub legacy_control: u32,
    usbcmd: u32,
    halted: bool,
    reset_until: Option<u64>,
    pub resets: u32,
    crcr: u64,
    dcbaap: u64,
    config: u32,
    iman: u32,
    erstsz: u32,
    erstba: u64,
    erdp: u64,
    halves: HashMap<usize, u32>,
    command_dequeue: u64,
    command_cycle: bool,
    event_index: usize,
    event_cycle: bool,
    pub event_interrupts: u32,
    /// USBSTS's Event Interrupt (EINT): set with IMAN's pending bit,
    /// cleared only when written as 1.
    event_interrupt: bool,
    /// Every register write the driver made, counted: a pin shared with
    /// another device must cost no write when the wake was not ours.
    pub writes: u32,
    pub ports: Vec<Port>,
    pub devices: Vec<Device>,
    slots: HashMap<u8, SlotState>,
    /// Commands run: (type, slot).
    pub commands: Vec<(u32, u8)>,
    pub stops: u32,
}

#[derive(Clone)]
pub struct Sim(pub Rc<RefCell<State>>);

impl Sim {
    pub fn new(ports: usize, usb3_from: usize) -> Sim {
        let mut state = State {
            memory: Memory::new(crate::xhci::layout::STORAGE_END),
            context_size: 32,
            registers_size: 0x4000,
            halted: true,
            ..State::default()
        };
        for n in 0..ports {
            state.ports.push(Port { usb3: n >= usb3_from, ..Port::default() });
        }
        Sim(Rc::new(RefCell::new(state)))
    }

    /// Plugs `device` into port `port` (from 1). If the controller runs,
    /// it says so with an event.
    /// Plugs `device` into port `port` (from 1) of the hub that is
    /// device `hub` (K2). The port's connection change is set; the hub's
    /// status-change report is the test's to send (`report`), as a real
    /// hub sends it when it next is asked.
    pub fn plug_below(&self, hub: usize, port: u8, device: Device) -> usize {
        let mut s = self.0.borrow_mut();
        // A USB 3 hub's ports carry SuperSpeed only (K2): a slower
        // device goes to its USB 2 half, a hub of its own.
        assert!(s.devices[hub].speed != 4 || device.speed == 4, "a device slower than SuperSpeed on a USB 3 hub's port");
        s.devices.push(device);
        let index = s.devices.len() - 1;
        let p = &mut s.devices[hub].hub[usize::from(port) - 1];
        p.device = Some(index);
        p.changed = true;
        index
    }

    /// Takes the device off a hub's port (K2): disconnected, disabled,
    /// its connection change set.
    pub fn unplug_below(&self, hub: usize, port: u8) {
        let mut s = self.0.borrow_mut();
        let p = &mut s.devices[hub].hub[usize::from(port) - 1];
        p.device = None;
        p.enabled = false;
        p.suspended = false;
        p.changed = true;
    }

    pub fn plug(&self, port: u8, device: Device) -> usize {
        let mut s = self.0.borrow_mut();
        s.devices.push(device);
        let index = s.devices.len() - 1;
        let p = &mut s.ports[usize::from(port) - 1];
        p.device = Some(index);
        p.changes |= 1 << 17;
        p.enabled = p.usb3; // a USB 3 port trains its link by itself
        if !s.halted {
            s.post_port(port);
        }
        index
    }

    pub fn unplug(&self, port: u8) {
        let mut s = self.0.borrow_mut();
        let p = &mut s.ports[usize::from(port) - 1];
        p.device = None;
        p.enabled = false;
        p.changes |= 1 << 17;
        if !s.halted {
            s.post_port(port);
        }
    }

    /// A network adapter receives `frame` from its wire, and sends it to
    /// the host when asked (usbnet-1).
    pub fn frame(&self, device: usize, frame: &[u8]) {
        let mut s = self.0.borrow_mut();
        let network = s.devices[device].network.as_mut().expect("a network adapter");
        network.incoming.push_back(frame.to_vec());
        let in_dci = 2 * (network.in_address & 0xF) + 1;
        let slot = s.slots.iter().find(|(_, d)| d.device == device).map(|(slot, _)| *slot);
        if let Some(slot) = slot {
            if s.slots[&slot].endpoints.contains_key(&in_dci) {
                s.net(slot, in_dci);
            }
        }
    }

    /// The device sends `bytes` from endpoint `address`, when the host
    /// next asks.
    pub fn report(&self, device: usize, address: u8, bytes: &[u8]) {
        let mut s = self.0.borrow_mut();
        s.devices[device].reports.push((address, bytes.to_vec()));
        s.pump();
    }
}

impl State {
    fn at(&mut self, physical: u64, length: usize) -> &mut [u8] {
        let start = physical.checked_sub(PHYSICAL).expect("an address below the DMA memory") as usize;
        assert!(start + length <= self.memory.len(), "an address past the DMA memory: {physical:#x}+{length}");
        &mut self.memory[start..start + length]
    }

    fn word(&mut self, physical: u64) -> u32 {
        u32::from_le_bytes(self.at(physical, 4).try_into().unwrap())
    }

    fn quad(&mut self, physical: u64) -> u64 {
        u64::from_le_bytes(self.at(physical, 8).try_into().unwrap())
    }

    fn trb(&mut self, physical: u64) -> (u64, u32, u32) {
        (self.quad(physical), self.word(physical + 8), self.word(physical + 12))
    }

    fn post(&mut self, parameter: u64, status: u32, control: u32) {
        let base = self.quad(self.erstba);
        let size = self.word(self.erstba + 8) as usize;
        let read_up_to = ((self.erdp & !0xF) - base) as usize / 16;
        assert!((self.event_index + 1) % size != read_up_to, "event ring overflow: the driver is not reading");
        let at = base + 16 * self.event_index as u64;
        self.at(at, 8).copy_from_slice(&parameter.to_le_bytes());
        self.at(at + 8, 4).copy_from_slice(&status.to_le_bytes());
        let control = (control & !1) | u32::from(self.event_cycle);
        self.at(at + 12, 4).copy_from_slice(&control.to_le_bytes());
        self.event_index += 1;
        if self.event_index == size {
            self.event_index = 0;
            self.event_cycle = !self.event_cycle;
        }
        if self.iman & 2 != 0 {
            if self.iman & 1 == 0 {
                self.event_interrupt = true;
            }
            self.iman |= 1;
            self.event_interrupts += 1;
        }
    }

    fn post_port(&mut self, port: u8) {
        self.post(u64::from(port) << 24, 1 << 24, trb::PORT_EVENT << 10);
    }

    fn complete_command(&mut self, at: u64, code: u8, slot: u8) {
        self.post(at, u32::from(code) << 24, trb::COMMAND_EVENT << 10 | u32::from(slot) << 24);
    }

    fn complete_transfer(&mut self, at: u64, code: u8, remaining: u32, slot: u8, dci: u8) {
        self.post(at, u32::from(code) << 24 | remaining, trb::TRANSFER_EVENT << 10 | u32::from(dci) << 16 | u32::from(slot) << 24);
    }

    fn reset(&mut self) {
        self.resets += 1;
        self.usbcmd = 0;
        self.halted = true;
        self.crcr = 0;
        self.dcbaap = 0;
        self.config = 0;
        self.iman = 0;
        self.event_interrupt = false;
        self.erstsz = 0;
        self.erstba = 0;
        self.erdp = 0;
        self.slots.clear();
        self.event_index = 0;
        self.event_cycle = true;
        for p in &mut self.ports {
            p.enabled = p.usb3 && p.device.is_some();
            if p.device.is_some() {
                p.changes |= 1 << 17;
            }
        }
        self.reset_until = Some(self.time + 3);
    }

    fn run(&mut self) {
        assert!(self.dcbaap != 0, "running without a device context array");
        assert!(self.crcr != 0, "running without a command ring");
        assert!(self.erstsz == 1 && self.erstba != 0 && self.erdp != 0, "running without an event ring");
        assert!(self.config >= 1, "running with no slots enabled");
        if self.scratchpads > 0 {
            let array = self.quad(self.dcbaap);
            assert!(array != 0, "the controller asked for scratchpad pages and got none");
            for n in 0..self.scratchpads as u64 {
                let page = self.quad(array + 8 * n);
                assert!(page != 0 && page.is_multiple_of(4096), "scratchpad page {n} missing or not a page");
            }
        }
        self.command_dequeue = self.crcr & !0x3F;
        self.command_cycle = self.crcr & 1 != 0;
        self.halted = false;
        let ports: Vec<u8> = (1..=self.ports.len() as u8).filter(|&n| self.ports[usize::from(n) - 1].device.is_some()).collect();
        for port in ports {
            self.post_port(port);
        }
    }

    fn portsc(&self, port: usize) -> u32 {
        let p = &self.ports[port];
        let speed = p.device.map_or(0, |d| u32::from(self.devices[d].speed));
        u32::from(p.device.is_some()) | u32::from(p.enabled) << 1 | p.link << 5 | 1 << 9 | speed << 10 | p.changes
    }

    fn write_portsc(&mut self, port: usize, value: u32) {
        let number = port as u8 + 1;
        let p = &mut self.ports[port];
        // Writing PED as 1 disables the port - a driver that writes the
        // register back as read does this by accident.
        if value & 2 != 0 {
            p.enabled = false;
        }
        p.changes &= !(value & (0x7F << 17));
        // The link state, only with the strobe (LWS); U3 only from U0 on
        // an enabled port, as xHCI 1.2 5.4.8 - and its change said (PLC).
        if value & (1 << 16) != 0 {
            let asked = (value >> 5) & 0xF;
            assert!(asked == 0 || asked == 3 || asked == 15, "PLS {asked} is not writable");
            assert!(asked != 3 || (p.enabled && p.link == 0), "U3 asked of a port not enabled or not in U0");
            p.link = asked;
            p.changes |= 1 << 22;
        }
        if value & (1 << 4) != 0 {
            p.resets += 1;
            if p.device.is_some() {
                p.enabled = true;
                p.changes |= 1 << 21;
                self.post_port(number);
            }
        }
    }

    fn input(&self, input: u64, index: usize) -> u64 {
        input + (index * self.context_size) as u64
    }

    /// Runs every command between the dequeue pointer and the first TRB
    /// whose cycle is not the controller's.
    fn commands(&mut self) {
        loop {
            let at = self.command_dequeue;
            let (parameter, _, control) = self.trb(at);
            if (control & 1 != 0) != self.command_cycle {
                return;
            }
            let kind = trb::kind(control);
            let slot = (control >> 24) as u8;
            if kind == trb::LINK {
                self.command_dequeue = parameter;
                if control & trb::TOGGLE != 0 {
                    self.command_cycle = !self.command_cycle;
                }
                continue;
            }
            self.command_dequeue += 16;
            self.commands.push((kind, slot));
            let (code, answer) = self.command(kind, parameter, control, slot);
            self.complete_command(at, code, answer);
        }
    }

    fn command(&mut self, kind: u32, parameter: u64, control: u32, slot: u8) -> (u8, u8) {
        match kind {
            trb::NOOP_COMMAND => (1, 0),
            trb::ENABLE_SLOT => {
                let free = (1..=self.config as u8).find(|n| !self.slots.contains_key(n));
                match free {
                    Some(n) => {
                        self.slots.insert(n, SlotState::default());
                        (1, n)
                    }
                    None => (9, 0), // no slots available
                }
            }
            trb::DISABLE_SLOT => {
                self.slots.remove(&slot);
                (1, slot)
            }
            trb::ADDRESS_DEVICE => {
                assert!(self.slots.contains_key(&slot), "Address Device for a slot not enabled");
                let output = self.quad(self.dcbaap + 8 * u64::from(slot));
                assert!(output != 0, "Address Device with no device context in the array");
                let add = self.word(parameter + 4);
                assert_eq!(add, 0b11, "Address Device must add the slot and endpoint 0 contexts, nothing else");
                let ctx = self.input(parameter, 1);
                let (s0, s1) = (self.word(ctx), self.word(ctx + 4));
                let port = (s1 >> 16) as u8;
                let p = self.ports[usize::from(port) - 1];
                assert!(p.enabled, "Address Device for a port that is not enabled");
                let mut device = p.device.expect("a device on the port");
                // Down the route string, a hub port a tier (K2): each
                // must be a hub's, powered and enabled by a reset.
                let mut route = s0 & 0xF_FFFF;
                let mut high_speed_hub = None;
                while route & 0xF != 0 {
                    let below = (route & 0xF) as usize;
                    let hub = &self.devices[device];
                    if hub.speed == 3 {
                        high_speed_hub = Some((device, below));
                    }
                    assert!(!hub.hub.is_empty(), "a route through a device that is not a hub");
                    let hp = hub.hub[below - 1];
                    assert!(hp.powered && hp.enabled, "Address Device behind a hub port not powered and reset");
                    device = hp.device.expect("a device on the hub's port");
                    route >>= 4;
                }
                // Low or full speed behind a high-speed hub: through its
                // transaction translator, named in dword 2 (xHCI 6.2.2) -
                // the nearest high-speed hub's, on the port its branch
                // hangs from, even behind full-speed hubs below it
                // (usb-hub-deep-1). MTT (dword 0 bit 25) says whether that
                // translator is a multi-TT hub's, as SET_INTERFACE left
                // it (usb-tt-1).
                let s2 = self.word(ctx + 8);
                let slow = matches!(self.devices[device].speed, 1 | 2);
                match high_speed_hub.filter(|_| slow) {
                    Some((hub, port)) => {
                        assert!(s2 & 0xFF != 0, "a slow device behind a high-speed hub without its translator");
                        assert_eq!((s2 >> 8) & 0xFF, port as u32, "the translator's port");
                        let multi = self.devices[hub].settings.get(&0) == Some(&1);
                        assert_eq!(s0 & 1 << 25 != 0, multi, "MTT: the translator is a multi-TT hub's");
                    }
                    None => {
                        assert_eq!(s2 & 0xFFFF, 0, "a translator where none is needed");
                        assert_eq!(s0 & 1 << 25, 0, "MTT with no translator");
                    }
                }
                assert_eq!(s2 >> 16 & 0b11, 0, "TTT for a device not yet a hub");
                self.devices[device].slot_contexts.push([s0, s1, s2]);
                assert_eq!((s0 >> 20) & 0xF, u32::from(self.devices[device].speed), "the slot context's speed");
                assert!(s0 >> 27 >= 1, "the slot context's context entries");
                let ep0 = self.input(parameter, 2);
                let (e1, dequeue) = (self.word(ep0 + 4), self.quad(ep0 + 8));
                assert_eq!((e1 >> 3) & 7, 4, "endpoint 0 is a control endpoint");
                assert!(dequeue & 1 == 1 && dequeue & !0xF != 0, "endpoint 0's ring, cycle 1");
                let endpoint = Endpoint { dequeue: dequeue & !0xF, cycle: true, packet: e1 >> 16, halted: false };
                let s = self.slots.get_mut(&slot).unwrap();
                s.device = device;
                s.port = port;
                s.endpoints.insert(1, endpoint);
                (1, slot)
            }
            trb::EVALUATE_CONTEXT => {
                let add = self.word(parameter + 4);
                assert_eq!(add & 0b10, 0b10, "Evaluate Context for endpoint 0");
                let ep0 = self.input(parameter, 2);
                let packet = self.word(ep0 + 4) >> 16;
                self.slots.get_mut(&slot).expect("a slot").endpoints.get_mut(&1).unwrap().packet = packet;
                (1, slot)
            }
            trb::CONFIGURE_ENDPOINT => {
                let device = self.slots.get(&slot).expect("a slot").device;
                assert!(self.devices[device].configured.is_some(), "endpoints configured before SET_CONFIGURATION");
                let add = self.word(parameter + 4);
                assert!(add & 1 == 1, "Configure Endpoint without the slot context");
                if !self.devices[device].hub.is_empty() {
                    let s1 = self.word(self.input(parameter, 1) + 4);
                    let s0 = self.word(self.input(parameter, 1));
                    let s2 = self.word(self.input(parameter, 1) + 8);
                    assert!(s0 & 1 << 26 != 0, "a hub's slot context says Hub");
                    assert_eq!((s1 >> 24) as usize, self.devices[device].hub.len(), "a hub's slot context gives its ports");
                    // A high-speed hub's translator (usb-tt-1): its think
                    // time, and MTT once its multi-TT setting is chosen.
                    let d = &self.devices[device];
                    if d.speed == 3 {
                        assert_eq!(s2 >> 16 & 0b11, u32::from(d.hub_characteristics >> 5 & 0b11), "a high-speed hub's TTT");
                        assert_eq!(s0 & 1 << 25 != 0, d.settings.get(&0) == Some(&1), "a high-speed hub's MTT");
                    } else {
                        assert_eq!(s2 >> 16 & 0b11, 0, "TTT for a hub that is not high speed");
                    }
                    self.devices[device].slot_contexts.push([s0, s1, s2]);
                }
                let entries = self.word(self.input(parameter, 1)) >> 27;
                for dci in 2..32u8 {
                    if add & (1 << dci) == 0 {
                        continue;
                    }
                    assert!(u32::from(dci) <= entries, "an endpoint past the slot context's context entries");
                    let ctx = self.input(parameter, 1 + usize::from(dci));
                    let (e1, dequeue) = (self.word(ctx + 4), self.quad(ctx + 8));
                    let kind = (e1 >> 3) & 7;
                    match kind {
                        7 | 6 => assert_eq!(dci % 2, 1, "an IN endpoint has an odd DCI"),
                        2 => assert_eq!(dci % 2, 0, "an OUT endpoint has an even DCI"),
                        5 => {
                            assert_eq!(dci % 2, 1, "an IN endpoint has an odd DCI");
                            assert_eq!((e1 >> 1) & 3, 0, "an isochronous endpoint with retries (CErr must be 0)");
                        }
                        1 => {
                            assert_eq!(dci % 2, 0, "an OUT endpoint has an even DCI");
                            assert_eq!((e1 >> 1) & 3, 0, "an isochronous endpoint with retries (CErr must be 0)");
                            let interval = (self.word(ctx) >> 16) & 0xFF;
                            let speed = self.devices[device].speed;
                            assert!(speed != 1 || interval >= 3, "a full-speed isochronous interval under a frame");
                        }
                        other => panic!("an endpoint of type {other}"),
                    }
                    assert!(dequeue & 1 == 1, "a ring starting with cycle 1");
                    let endpoint = Endpoint { dequeue: dequeue & !0xF, cycle: true, packet: e1 >> 16, halted: false };
                    self.slots.get_mut(&slot).unwrap().endpoints.insert(dci, endpoint);
                }
                (1, slot)
            }
            trb::RESET_ENDPOINT => {
                let dci = ((control >> 16) & 0x1F) as u8;
                let ep = self.slots.get_mut(&slot).and_then(|s| s.endpoints.get_mut(&dci)).expect("an endpoint");
                assert!(ep.halted, "Reset Endpoint on one that is not halted");
                ep.halted = false;
                (1, slot)
            }
            trb::STOP_ENDPOINT => {
                let dci = ((control >> 16) & 0x1F) as u8;
                let ep = self.slots.get_mut(&slot).and_then(|s| s.endpoints.get_mut(&dci)).expect("an endpoint");
                assert!(!ep.halted, "Stop Endpoint on a halted one (Reset Endpoint is for those)");
                self.stops += 1;
                (1, slot)
            }
            trb::SET_DEQUEUE => {
                let dci = ((control >> 16) & 0x1F) as u8;
                let ep = self.slots.get_mut(&slot).and_then(|s| s.endpoints.get_mut(&dci)).expect("an endpoint");
                assert!(!ep.halted, "Set TR Dequeue on a halted endpoint");
                ep.dequeue = parameter & !0xF;
                ep.cycle = parameter & 1 != 0;
                (1, slot)
            }
            other => panic!("a command the simulator does not know: {other}"),
        }
    }

    /// The next TRB on an endpoint's ring, following Link TRBs; None if
    /// the driver has not given one.
    fn next_trb(&mut self, slot: u8, dci: u8) -> Option<(u64, u64, u32, u32)> {
        loop {
            let ep = self.slots.get(&slot)?.endpoints.get(&dci)?.clone();
            if ep.halted {
                return None;
            }
            let (parameter, status, control) = self.trb(ep.dequeue);
            if (control & 1 != 0) != ep.cycle {
                return None;
            }
            let e = self.slots.get_mut(&slot).unwrap().endpoints.get_mut(&dci).unwrap();
            if trb::kind(control) == trb::LINK {
                e.dequeue = parameter;
                if control & trb::TOGGLE != 0 {
                    e.cycle = !e.cycle;
                }
                continue;
            }
            e.dequeue += 16;
            return Some((ep.dequeue, parameter, status, control));
        }
    }

    fn halt(&mut self, slot: u8, dci: u8) {
        self.slots.get_mut(&slot).unwrap().endpoints.get_mut(&dci).unwrap().halted = true;
    }

    /// Endpoint 0: Setup, perhaps Data, Status - each request whole.
    fn control(&mut self, slot: u8) {
        while let Some((at, parameter, status, control)) = self.next_trb(slot, 1) {
            assert_eq!(trb::kind(control), trb::SETUP, "a control transfer starts with a Setup TRB");
            assert!(control & trb::IMMEDIATE != 0 && status & 0x1FFFF == 8, "the setup packet is in the TRB, 8 bytes");
            let setup = Setup::from_u64(parameter);
            let _ = at;
            let mut data = None;
            let (status_trb, status_control) = loop {
                let (at, parameter, status, control) = self.next_trb(slot, 1).expect("a control transfer cut short");
                match trb::kind(control) {
                    trb::DATA => data = Some((at, parameter, status & 0x1FFFF, control)),
                    trb::STATUS => break (at, control),
                    other => panic!("TRB type {other} inside a control transfer"),
                }
            };
            let device = self.slots[&slot].device;
            self.devices[device].requests.push(setup);
            let wants_in = setup.request_type & 0x80 != 0;
            if let Some((_, _, length, control)) = data {
                assert_eq!(control & trb::IN != 0, wants_in, "the data stage's direction");
                assert_eq!(length, u32::from(setup.length), "the data stage's length");
            }
            assert_eq!(status_control & trb::IN != 0, !(wants_in && data.is_some()), "the status stage goes the other way");
            if let Some((_, buffer, length, _)) = data.filter(|_| !wants_in) {
                self.devices[device].out_data = self.at(buffer, length as usize).to_vec();
            }
            let answer = self.answer(device, setup);
            let Some(answer) = answer else {
                // Refused: a stall, and the endpoint halts.
                self.complete_transfer(data.map_or(status_trb, |d| d.0), 6, 0, slot, 1);
                self.halt(slot, 1);
                return;
            };
            if let Some((data_at, buffer, length, control)) = data {
                if wants_in {
                    let packet = self.slots[&slot].endpoints[&1].packet as usize;
                    let device_packet = usize::from(self.devices[device].descriptor[7]);
                    let first = answer.len().min(length as usize).min(device_packet);
                    if self.devices[device].speed != 4 && first > packet {
                        self.complete_transfer(data_at, 3, length, slot, 1); // babble
                        self.halt(slot, 1);
                        return;
                    }
                    let n = answer.len().min(length as usize);
                    self.at(buffer, n).copy_from_slice(&answer[..n]);
                    if n < length as usize && control & trb::SHORT_EVENT != 0 {
                        self.complete_transfer(data_at, 13, length - n as u32, slot, 1);
                    }
                }
            }
            if status_control & trb::DONE_EVENT != 0 {
                self.complete_transfer(status_trb, 1, 0, slot, 1);
            }
        }
    }

    /// What the device says to a request; None: it refuses (stalls).
    fn answer(&mut self, device: usize, setup: Setup) -> Option<Vec<u8>> {
        let d = &mut self.devices[device];
        match (setup.request_type, setup.request) {
            (0x80, 6) => match ((setup.value >> 8) as u8, (setup.value & 0xFF) as usize) {
                (1, _) => Some(d.descriptor.clone()),
                (2, 0) => Some(d.config.clone()),
                (2, n) => d.configs.get(n - 1).cloned(),
                (3, n) => {
                    if n != 0 {
                        assert_eq!(setup.index, 0x0409, "a string asked for in a language the device has not");
                    }
                    d.strings.get(&(n as u8)).cloned()
                }
                _ => None,
            },
            (0x01, 11) => {
                assert!(d.configured.is_some(), "SET_INTERFACE before SET_CONFIGURATION");
                d.settings.insert(setup.index as u8, setup.value);
                // A speaker's (K240), as its own tests look for them.
                d.alternates.insert(setup.index as u8, setup.value);
                Some(Vec::new())
            }
            (0x21, 0x43) if d.network.is_some() => {
                d.network.as_mut().unwrap().filter = Some(setup.value);
                Some(Vec::new())
            }
            // RNDIS's (usbnet-3): a message sent, its completion queued;
            // a fetch, the first waiting.
            (0x21, 0x00) if d.network.as_ref().is_some_and(|n| n.rndis.is_some()) => {
                let m = std::mem::take(&mut d.out_data);
                let r = d.network.as_mut().unwrap().rndis.as_mut().unwrap();
                let word = |at: usize| u32::from_le_bytes(m[at..at + 4].try_into().unwrap());
                assert_eq!(word(4) as usize, m.len(), "an RNDIS message's length is what was sent");
                let (kind, request) = (word(0), word(8));
                r.messages.push(kind);
                if r.chatter {
                    r.responses.push_back(rndis_wire::indicate(0x4001_000B));
                }
                r.not_ready_left = r.not_ready;
                let reply = match kind {
                    0x2 => Some(r.init_reply.clone().unwrap_or_else(|| rndis_wire::init_cmplt(request, 0, 1, 0, 1, 1580, 0))),
                    0x4 => {
                        assert_eq!(word(12), 0x0101_0101, "only the permanent address is asked for");
                        Some(r.query_reply.clone().unwrap_or_else(|| rndis_wire::query_cmplt(request, 0, 6, 16, &r.address)))
                    }
                    0x5 => {
                        assert_eq!((word(12), word(16), word(20)), (0x0001_010E, 4, 20), "only the packet filter is set");
                        r.filter = Some(word(28));
                        Some(rndis_wire::words(&[0x8000_0005, 16, request, r.set_status]))
                    }
                    0x8000_0008 => {
                        r.keepalive_answers.push(request);
                        None
                    }
                    other => panic!("the host sent RNDIS message {other:#x}"),
                };
                if let Some(reply) = reply {
                    r.responses.push_back(reply);
                }
                Some(Vec::new())
            }
            (0xA1, 0x01) if d.network.as_ref().is_some_and(|n| n.rndis.is_some()) => {
                let r = d.network.as_mut().unwrap().rndis.as_mut().unwrap();
                if r.not_ready_left > 0 {
                    r.not_ready_left -= 1;
                    return Some(std::vec![0]);
                }
                Some(r.responses.pop_front().unwrap_or_else(|| std::vec![0]))
            }
            // NCM's (usbnet-2): asked only while the data interface is
            // off (NCM10 6.2).
            (0xA1 | 0x21, 0x80 | 0x84 | 0x86) if d.network.as_ref().is_some_and(|n| n.ntb_parameters.is_some()) => {
                assert!(d.settings.values().all(|&v| v == 0), "an NTB request with the data interface on");
                let out = std::mem::take(&mut d.out_data);
                let n = d.network.as_mut().unwrap();
                match setup.request {
                    0x80 => n.ntb_parameters.clone(),
                    0x84 => {
                        n.ntb_format = Some(setup.value);
                        Some(Vec::new())
                    }
                    _ if n.refuses_input_size => None,
                    _ => {
                        n.in_max = Some(u32::from_le_bytes(out[..4].try_into().unwrap()) as usize);
                        n.input_size = Some(out);
                        Some(Vec::new())
                    }
                }
            }
            (0x81, 6) if setup.value >> 8 == 0x22 && !d.report_descriptor.is_empty() => Some(d.report_descriptor.clone()),
            (0x00, 9) => {
                assert!(
                    std::iter::once(&d.config).chain(&d.configs).any(|c| c[5] == setup.value as u8),
                    "SET_CONFIGURATION with a value the device does not have"
                );
                d.configured = Some(setup.value as u8);
                Some(Vec::new())
            }
            (0x21, 0x0B) => {
                d.protocol.insert(setup.index as u8, setup.value);
                Some(Vec::new())
            }
            (0x21, 0x0A) => {
                d.idles += 1;
                (!d.idle_stall).then(Vec::new)
            }
            (0x02, 1) if setup.value == 0 => {
                let disk = d.disk.as_mut()?;
                if setup.index & 0x80 != 0 {
                    disk.halt_cleared();
                } else {
                    disk.clear_halts += 1;
                }
                Some(Vec::new())
            }
            (0x21, 0xFF) => {
                d.disk.as_mut()?.reset();
                Some(Vec::new())
            }
            // A serial adapter's set-up: FTDI's vendor requests, CDC's
            // SET_LINE_CODING and SET_CONTROL_LINE_STATE.
            (0x40, 0..=4) | (0x21, 0x20 | 0x22) if d.serial => {
                assert!(d.configured.is_some(), "an adapter set up before SET_CONFIGURATION");
                (d.serial_refuses != Some(setup.request)).then(Vec::new)
            }
            // A speaker's (K240) SET_CUR of its rate. (Its SET_INTERFACE is
            // the general arm's above, which records `alternates` too.)
            (0x22, 1) if d.microphone.as_ref().is_some_and(|m| setup.index == u16::from(m.endpoint)) && setup.value == 0x0100 && setup.length == 3 => {
                // A microphone's (usb-mic-1): only in its streaming
                // setting, where its endpoint is.
                let m = d.microphone.as_mut().unwrap();
                assert!(d.alternates.get(&m.interface).is_some_and(|&a| a != 0), "a microphone's rate set before its streaming setting");
                m.rate_set = Some(u32::from_le_bytes([d.out_data[0], d.out_data[1], d.out_data[2], 0]));
                Some(Vec::new())
            }
            (0x22, 1) if d.played.is_some() && setup.value == 0x0100 && setup.length == 3 => Some(Vec::new()),
            // A UAC2 speaker's clock (k240-uac2-1): RANGE, CUR read and
            // written - asked of the AudioControl interface (0), the
            // clock in wIndex's high byte.
            (0xA1, 2) if d.clock.is_some_and(|c| setup.index == u16::from(c) << 8) && setup.value == 0x0100 => {
                assert!(d.configured.is_some(), "a clock asked before SET_CONFIGURATION");
                d.clock_ranges.clone()
            }
            (0xA1, 1) if d.clock.is_some_and(|c| setup.index == u16::from(c) << 8) && setup.value == 0x0100 && setup.length == 4 => {
                Some(d.clock_rate.to_le_bytes().to_vec())
            }
            (0x21, 1) if d.clock.is_some_and(|c| setup.index == u16::from(c) << 8) && setup.value == 0x0100 && setup.length == 4 => {
                assert!(d.alternates.get(&1).is_none_or(|&a| a == 0), "the clock set while streaming");
                d.clock_set = Some(u32::from_le_bytes(d.out_data[..4].try_into().unwrap()));
                Some(Vec::new())
            }
            // A hub's (K2): its descriptor, its ports' features, status.
            // A USB 2 hub's descriptor, or a USB 3 hub's (K2): each only
            // its own kind - the other is a stall.
            (0xA0, 6) if !d.hub.is_empty() && setup.value >> 8 == 0x29 && d.speed != 4 => {
                let c = d.hub_characteristics.to_le_bytes();
                Some(std::vec![9, 0x29, d.hub.len() as u8, c[0], c[1], 1, 0, 0, 0xFF])
            }
            (0xA0, 6) if !d.hub.is_empty() && setup.value >> 8 == 0x2A && d.speed == 4 => {
                Some(std::vec![12, 0x2A, d.hub.len() as u8, 0, 0, 1, 0, 0, 0, 0, 0, 0])
            }
            (0x20, 12) if !d.hub.is_empty() && d.speed == 4 => {
                assert!(d.configured.is_some(), "SET_HUB_DEPTH before SET_CONFIGURATION");
                d.hub_depth = Some(setup.value);
                Some(Vec::new())
            }
            (0x23, 3 | 1) if !d.hub.is_empty() => {
                assert!(d.configured.is_some(), "a hub's port touched before SET_CONFIGURATION");
                let usb3 = d.speed == 4;
                assert!(!usb3 || d.hub_depth.is_some(), "a USB 3 hub's port touched before SET_HUB_DEPTH");
                // PORT_LINK_STATE's state is wIndex's high byte.
                let port = d.hub.get_mut(usize::from(setup.index & 0xFF).checked_sub(1)?)?;
                match (setup.request, setup.value) {
                    (3, 8) => port.powered = true,
                    (3, 2) if !usb3 => {
                        assert!(port.enabled && !port.suspended, "PORT_SUSPEND on a port not enabled, or suspended already");
                        port.suspended = true;
                    }
                    (3, 5) if usb3 => {
                        assert_eq!(setup.index >> 8, 3, "only U3 is asked for");
                        assert!(port.enabled && !port.suspended, "U3 asked of a link not in U0");
                        port.suspended = true;
                    }
                    (3, 4) => {
                        assert!(port.powered, "a reset of a hub port without power");
                        port.resets += 1;
                        port.enabled = port.device.is_some() && !port.stuck;
                        port.suspended = false;
                    }
                    (1, 16) => port.changed = false,
                    (1, 19 | 20) => {}
                    (1, 17 | 18) if !usb3 => {}
                    (1, 25 | 26 | 29) if usb3 => {}
                    other => panic!("a hub port feature the simulator does not know (USB 3: {usb3}): {other:?}"),
                }
                Some(Vec::new())
            }
            (0xA3, 0) if !d.hub.is_empty() => {
                let port = *d.hub.get(usize::from(setup.index).checked_sub(1)?)?;
                let usb3 = d.speed == 4;
                let speed = port.device.map_or(0, |n| self.devices[n].speed);
                let connected = u16::from(port.device.is_some() && port.powered);
                let mut status = connected | u16::from(port.enabled) << 1;
                if usb3 {
                    // USB 3 (K2): power at bit 9; the link state in bits
                    // 5-8 - U0 when enabled, RxDetect when nothing is
                    // there, Polling between; the speed field 0 (5 Gb/s).
                    let link: u16 = if port.suspended { 3 } else if port.enabled { 0 } else if connected != 0 { 7 } else { 5 };
                    status |= link << 5 | u16::from(port.powered) << 9;
                } else {
                    status |= u16::from(port.powered) << 8 | u16::from(port.suspended) << 2;
                    status |= match speed {
                        2 => 1 << 9,
                        3 => 1 << 10,
                        _ => 0,
                    };
                }
                let mut answer = status.to_le_bytes().to_vec();
                answer.extend_from_slice(&u16::from(port.changed).to_le_bytes());
                Some(answer)
            }
            _ => None,
        }
    }

    /// Every interrupt IN endpoint with a TRB given and a report waiting.
    fn pump(&mut self) {
        let mut slots: Vec<u8> = self.slots.keys().copied().collect();
        slots.sort();
        for slot in slots {
            let mut dcis: Vec<u8> = self.slots[&slot].endpoints.keys().copied().filter(|&d| d > 1).collect();
            dcis.sort();
            for dci in dcis {
                loop {
                    let device = self.slots[&slot].device;
                    let address = 0x80 | ((dci - 1) / 2);
                    let Some(n) = self.devices[device].reports.iter().position(|(a, _)| *a == address) else { break };
                    let Some((at, buffer, status, control)) = self.next_trb(slot, dci) else { break };
                    assert_eq!(trb::kind(control), trb::NORMAL, "an interrupt endpoint is read with Normal TRBs");
                    let (_, mut bytes) = self.devices[device].reports.remove(n);
                    // A keyboard in the report protocol puts its report
                    // ID first. (A hub's status bitmap, K2, is no HID
                    // report: it has none; nor does a device sent its
                    // own report descriptor's reports, a tablet's; nor a
                    // network adapter's notifications; nor a Bluetooth
                    // radio's events.)
                    let interface = 0;
                    let hid = self.devices[device].hub.is_empty()
                        && self.devices[device].report_descriptor.is_empty()
                        && self.devices[device].network.is_none()
                        && has_hid_interface(&self.devices[device].config);
                    if hid && self.devices[device].protocol.get(&interface) != Some(&0) && address == 0x81 {
                        bytes.insert(0, 1);
                    }
                    let length = (status & 0x1FFFF) as usize;
                    let n = bytes.len().min(length);
                    self.at(buffer, n).copy_from_slice(&bytes[..n]);
                    let remaining = (length - n) as u32;
                    let code = if remaining > 0 && control & trb::SHORT_EVENT != 0 { 13 } else { 1 };
                    if code == 13 || control & trb::DONE_EVENT != 0 {
                        self.complete_transfer(at, code, remaining, slot, dci);
                    }
                }
            }
        }
    }

    /// A network adapter's bulk endpoints (usbnet-1). OUT: a transfer
    /// that is not a whole number of packets - a short packet, or a
    /// zero-length one - ends a frame. IN: each frame a transfer at a
    /// time, a transfer ending short where the frame does, and a
    /// zero-length packet after a frame that ended on a transfer's edge
    /// and filled its last packet.
    fn net(&mut self, slot: u8, dci: u8) {
        let device = self.slots[&slot].device;
        loop {
            if dci % 2 == 1 {
                let n = self.devices[device].network.as_ref().unwrap();
                if n.incoming.is_empty() && !n.zero_owed {
                    return;
                }
            }
            let Some((at, buffer, status, control)) = self.next_trb(slot, dci) else { return };
            assert_eq!(trb::kind(control), trb::NORMAL, "a bulk endpoint is used with Normal TRBs");
            let length = (status & 0x1FFFF) as usize;
            if dci % 2 == 0 {
                let bytes = if length == 0 { Vec::new() } else { self.at(buffer, length).to_vec() };
                let n = self.devices[device].network.as_mut().unwrap();
                if length == 0 {
                    n.zero_length_packets += 1;
                }
                n.current.extend_from_slice(&bytes);
                if length % n.packet != 0 || length == 0 || n.out_max == Some(n.current.len()) {
                    let frame = std::mem::take(&mut n.current);
                    n.sent.push(frame);
                }
                if control & trb::DONE_EVENT != 0 {
                    self.complete_transfer(at, 1, 0, slot, dci);
                }
                continue;
            }
            let n = self.devices[device].network.as_mut().unwrap();
            if n.zero_owed {
                n.zero_owed = false;
                self.complete_transfer(at, 13, length as u32, slot, dci);
                continue;
            }
            let packet = n.packet;
            let frame = n.incoming.front_mut().unwrap();
            let give = frame.len().min(length);
            // How long the frame (or block) was, for the largest's rule.
            let sent_whole = n.sending + give;
            let bytes: Vec<u8> = frame.drain(..give).collect();
            let ended = frame.is_empty();
            n.sending = if ended { 0 } else { sent_whole };
            if ended {
                n.incoming.pop_front();
                // Ended exactly on the transfer's edge, its last packet
                // full: the host cannot tell, so a zero-length one follows.
                n.zero_owed = give == length && give % packet == 0 && n.in_max != Some(sent_whole);
            }
            self.at(buffer, bytes.len()).copy_from_slice(&bytes);
            let remaining = (length - give) as u32;
            let code = if remaining > 0 && control & trb::SHORT_EVENT != 0 { 13 } else { 1 };
            if code == 13 || control & trb::DONE_EVENT != 0 {
                self.complete_transfer(at, code, remaining, slot, dci);
            }
        }
    }

    /// A stick's bulk endpoint: OUT TRBs carry a CBW or a write's data
    /// to the disk; IN TRBs take what the disk has to send, as long as
    /// it has some. (An IN TRB the disk has nothing for waits.)
    fn bulk(&mut self, slot: u8, dci: u8) {
        let device = self.slots[&slot].device;
        loop {
            let saved = self.slots[&slot].endpoints[&dci].clone();
            let Some((at, buffer, status, control)) = self.next_trb(slot, dci) else { return };
            assert_eq!(trb::kind(control), trb::NORMAL, "a bulk endpoint is used with Normal TRBs");
            let length = (status & 0x1FFFF) as usize;
            assert!(length <= 0x10000, "a TRB of more than 64 KiB");
            assert!(buffer / 0x10000 == (buffer + length as u64 - 1) / 0x10000, "a TRB crossing a 64 KiB boundary");
            if dci.is_multiple_of(2) {
                let bytes = self.at(buffer, length).to_vec();
                match self.devices[device].disk.as_mut() {
                    Some(disk) => disk.receive(&bytes),
                    // A serial adapter: what went out on its line.
                    None => self.devices[device].line.extend_from_slice(&bytes),
                }
                if control & trb::DONE_EVENT != 0 {
                    self.complete_transfer(at, 1, 0, slot, dci);
                }
                continue;
            }
            match self.devices[device].disk.as_mut().unwrap().send(length) {
                None => {
                    // Nothing yet: the TRB stays the controller's.
                    *self.slots.get_mut(&slot).unwrap().endpoints.get_mut(&dci).unwrap() = saved;
                    return;
                }
                Some(Err(())) => {
                    self.complete_transfer(at, 6, length as u32, slot, dci);
                    self.halt(slot, dci);
                    return;
                }
                Some(Ok(bytes)) => {
                    self.at(buffer, bytes.len()).copy_from_slice(&bytes);
                    let remaining = (length - bytes.len()) as u32;
                    let code = if remaining > 0 && control & trb::SHORT_EVENT != 0 { 13 } else { 1 };
                    if code == 13 || control & trb::DONE_EVENT != 0 {
                        self.complete_transfer(at, code, remaining, slot, dci);
                    }
                }
            }
        }
    }

    /// A speaker's isochronous endpoint (K240): each Isoch TRB a packet,
    /// played at once (the simulator keeps no time: what a real one
    /// plays an interval apart).
    fn isoch(&mut self, slot: u8, dci: u8) {
        let device = self.slots[&slot].device;
        let packet = self.slots[&slot].endpoints[&dci].packet as usize;
        if self.devices[device].microphone.as_ref().is_some_and(|m| dci == 2 * (m.endpoint & 0xF) + 1) {
            // A microphone (usb-mic-1): each TRB a packet of what it
            // heard - its length the frames it has for that interval -
            // with an event each, short or not; or a missed interval.
            while let Some((at, buffer, status, control)) = self.next_trb(slot, dci) {
                assert_eq!(trb::kind(control), trb::ISOCH, "an isochronous endpoint is sent Isoch TRBs");
                assert!(control & trb::SIA != 0, "a packet without its time or SIA");
                assert!(control & trb::DONE_EVENT != 0, "a microphone's packet with no event: its length would not be known");
                let length = (status & 0x1FFFF) as usize;
                assert!(length > 0 && length <= packet, "a read of {length} bytes on an endpoint of {packet}");
                assert!(buffer / 0x1000 == (buffer + length as u64 - 1) / 0x1000, "a packet across a page");
                let d = &mut self.devices[device];
                let m = d.microphone.as_mut().unwrap();
                assert!(d.alternates.get(&m.interface).is_some_and(|&a| a != 0), "packets asked for before SET_INTERFACE");
                let n = m.asked;
                m.asked += 1;
                if m.missed.contains(&n) {
                    self.complete_transfer(at, 23, length as u32, slot, dci);
                    continue;
                }
                let frames = m.frames[n as usize % m.frames.len()];
                let bytes: Vec<u8> = (0..frames * m.frame).map(|i| (m.sent.len() + i) as u8).collect();
                assert!(bytes.len() <= length, "the device sends {} bytes, asked for {length} (babble)", bytes.len());
                m.sent.extend_from_slice(&bytes);
                self.at(buffer, bytes.len()).copy_from_slice(&bytes);
                let code = if bytes.len() < length { 13 } else { 1 };
                self.complete_transfer(at, code, (length - bytes.len()) as u32, slot, dci);
            }
            return;
        }
        if dci % 2 == 1 {
            // Its feedback endpoint (k240-feedback-1): each TRB a read
            // of what it says, short if it says less.
            while let Some((at, buffer, status, control)) = self.next_trb(slot, dci) {
                assert_eq!(trb::kind(control), trb::ISOCH, "an isochronous endpoint is sent Isoch TRBs");
                let length = (status & 0x1FFFF) as usize;
                assert!(length <= packet, "a read of {length} bytes on an endpoint of {packet}");
                let said = self.devices[device].feedback.clone();
                let n = said.len().min(length);
                self.at(buffer, n).copy_from_slice(&said[..n]);
                self.devices[device].feedback_reads += 1;
                if control & trb::DONE_EVENT != 0 {
                    let code = if n < length { 13 } else { 1 };
                    self.complete_transfer(at, code, (length - n) as u32, slot, dci);
                }
            }
            return;
        }
        while let Some((at, buffer, status, control)) = self.next_trb(slot, dci) {
            assert_eq!(trb::kind(control), trb::ISOCH, "an isochronous endpoint is sent Isoch TRBs");
            assert!(control & trb::SIA != 0, "a packet without its time or SIA");
            let length = (status & 0x1FFFF) as usize;
            assert!(length <= packet, "a packet of {length} bytes on an endpoint of {packet}");
            assert!(length == 0 || buffer / 0x10000 == (buffer + length as u64 - 1) / 0x10000, "a TRB crossing a 64 KiB boundary");
            assert!(!self.devices[device].alternates.is_empty(), "packets before SET_INTERFACE: QEMU's usb-audio stalls them");
            let bytes = self.at(buffer, length).to_vec();
            let d = &mut self.devices[device];
            d.played.as_mut().unwrap().extend_from_slice(&bytes);
            d.packets.push(length);
            if control & trb::DONE_EVENT != 0 {
                self.complete_transfer(at, 1, 0, slot, dci);
            }
        }
    }

    fn write(&mut self, register: usize, value: u32) {
        if self.reset_until.is_some() {
            assert!(register == OP || register == OP + 4, "register {register:#x} written during the controller's reset");
        }
        self.writes += 1;
        match register {
            OP => {
                if value & 2 != 0 {
                    self.reset();
                    return;
                }
                let was_running = self.usbcmd & 1 != 0;
                self.usbcmd = value;
                if value & 1 != 0 && !was_running {
                    self.run();
                } else if value & 1 == 0 {
                    self.halted = true;
                }
            }
            // Status: write-1-to-clear bits only; EINT among them.
            r if r == OP + 4 => {
                if value & 1 << 3 != 0 {
                    self.event_interrupt = false;
                }
            }
            r if r == OP + 0x38 => self.config = value,
            r if (OP + 0x400..OP + 0x400 + 0x10 * self.ports.len()).contains(&r) && (r - OP - 0x400).is_multiple_of(0x10) => {
                self.write_portsc((r - OP - 0x400) / 0x10, value);
            }
            r if r == RT + 0x20 => self.iman = (self.iman & !2 | value & 2) & !(value & 1),
            r if r == RT + 0x24 => {}
            r if r == RT + 0x28 => self.erstsz = value,
            r if (DB..DB + 4 * 256).contains(&r) => {
                assert!(!self.halted, "a doorbell rung while the controller is stopped");
                let slot = ((r - DB) / 4) as u8;
                if slot == 0 {
                    self.commands();
                } else {
                    let dci = value as u8;
                    if dci == 1 {
                        self.control(slot);
                    } else if self.devices[self.slots[&slot].device].network.as_ref().is_some_and(|n| [2 * (n.in_address & 0xF) + 1, 2 * (n.out_address & 0xF)].contains(&dci)) {
                        self.net(slot, dci);
                    } else if self.devices[self.slots[&slot].device].disk.is_some() {
                        self.bulk(slot, dci);
                    } else if self.devices[self.slots[&slot].device].serial && dci.is_multiple_of(2) {
                        // An adapter's output; its input is never asked for here.
                        self.bulk(slot, dci);
                    } else if self.devices[self.slots[&slot].device].played.is_some() || self.devices[self.slots[&slot].device].microphone.is_some() {
                        self.isoch(slot, dci);
                    } else {
                        self.pump();
                    }
                }
            }
            r if r == XECP => {
                if value & (1 << 24) != 0 && self.os_asked_at.is_none() {
                    self.os_asked_at = Some(self.time);
                }
            }
            r if r == XECP + 4 => self.legacy_control = value,
            // 64-bit registers: kept until the high half comes.
            r if [OP + 0x18, OP + 0x30, RT + 0x30, RT + 0x38].contains(&r) => {
                self.halves.insert(r, value);
            }
            r if [OP + 0x1C, OP + 0x34, RT + 0x34, RT + 0x3C].contains(&r) => {
                let low = u64::from(self.halves.remove(&(r - 4)).expect("a 64-bit register's high half before its low half"));
                let full = low | u64::from(value) << 32;
                match r - 4 {
                    x if x == OP + 0x18 => self.crcr = full,
                    x if x == OP + 0x30 => self.dcbaap = full,
                    x if x == RT + 0x30 => self.erstba = full,
                    _ => self.erdp = full & !0xF,
                }
            }
            other => panic!("a write to register {other:#x}"),
        }
    }

    fn read(&mut self, register: usize) -> u32 {
        if self.reset_until.is_some_and(|until| self.time >= until) {
            self.reset_until = None;
        }
        if let (Some(at), Some(after)) = (self.os_asked_at, self.bios_release) {
            if self.time >= at + after {
                self.bios_owned = false;
            }
        }
        match register {
            0x00 => 0x40 | 0x0110 << 16,
            0x04 => 16 | 1 << 8 | (self.ports.len() as u32) << 24,
            0x08 => ((self.scratchpads >> 5) as u32) << 21 | ((self.scratchpads & 0x1F) as u32) << 27,
            0x10 => 1 | u32::from(self.context_size == 64) << 2 | if self.bios_release.is_some() { ((XECP / 4) as u32) << 16 } else { 0 },
            0x14 => DB as u32,
            0x18 => RT as u32,
            OP => self.usbcmd | if self.reset_until.is_some() { 2 } else { 0 },
            r if r == OP + 4 => u32::from(self.halted) | u32::from(self.event_interrupt) << 3 | if self.reset_until.is_some() { 1 << 11 } else { 0 },
            r if r == OP + 8 => 1,
            r if (OP + 0x400..OP + 0x400 + 0x10 * self.ports.len()).contains(&r) => self.portsc((r - OP - 0x400) / 0x10),
            r if r == RT + 0x20 => self.iman,
            r if r == XECP => 1 | u32::from(self.bios_owned) << 16 | u32::from(self.os_asked_at.is_some()) << 24,
            r if r == XECP + 4 => self.legacy_control,
            other => panic!("a read of register {other:#x}"),
        }
    }
}

impl State {
    /// The controller's pin, as a wired interrupt sees it: raised while
    /// an interrupt is pending and enabled (xHCI 4.17.2: level, INTx).
    pub fn pin(&self) -> bool {
        self.iman & 3 == 3
    }
}

impl Bus for Sim {
    fn read(&mut self, register: usize) -> u32 {
        self.0.borrow_mut().read(register)
    }

    fn write(&mut self, register: usize, value: u32) {
        self.0.borrow_mut().write(register, value);
    }

    fn pause(&mut self) {
        self.0.borrow_mut().time += 1;
    }

    fn ticks(&mut self) -> u64 {
        self.0.borrow().time
    }

    fn size(&self) -> usize {
        self.0.borrow().registers_size
    }
}

impl Sim {
    /// The BIOS owns the controller until asked, then lets go after
    /// `after` ticks.
    pub fn bios_owns(&self, after: u64) {
        let mut s = self.0.borrow_mut();
        s.bios_release = Some(after);
        s.bios_owned = true;
        s.legacy_control = 0x0000_E011; // SMIs on, as a BIOS leaves them
    }
}

/// A simulated USB stick's insides: a SCSI disk behind the Bulk-Only
/// Transport.
#[derive(Clone, Default)]
pub struct Disk {
    /// Sectors written so far; the rest read as zeroes.
    pub sectors: HashMap<u64, Vec<u8>>,
    /// How many sectors it says it has, and how big each is.
    pub count: u64,
    pub sector_size: u32,
    pub write_protected: bool,
    pub no_medium: bool,
    /// Its unit serial number (VPD page 0x80); None: it refuses the page.
    pub serial: Option<&'static [u8]>,
    /// It has a write cache, and knows SYNCHRONIZE CACHE; how many times
    /// it was told to empty it. Without one it calls the command invalid.
    pub cache: bool,
    pub synchronized: u32,
    /// TEST UNIT READY fails ("unit attention") this many more times.
    pub unit_attention: u32,
    /// The next data-in step stalls, and the command fails.
    pub stall_next_data: bool,
    /// The next CSW is not one (a wrong signature).
    pub garble_next_status: bool,
    /// The next data-in step never comes: the device has gone quiet.
    pub hang_next_data: bool,
    /// What it was asked: each command's opcode, in order.
    pub commands: Vec<u8>,
    pub bulk_resets: u32,
    pub clear_halts: u32,
    phase: Phase,
    /// (key, code, qualifier) for the next REQUEST SENSE.
    sense: (u8, u8, u8),
}

#[derive(Clone, Default)]
enum Phase {
    /// Waiting for a CBW.
    #[default]
    Command,
    /// Bytes to send in, then the CSW (tag, status, and the length the
    /// host asked for - for the residue).
    DataIn { bytes: Vec<u8>, sent: usize, asked: usize, tag: u32, status: u8 },
    /// Bytes expected out; what to do with them when all have come.
    DataOut { bytes: Vec<u8>, asked: usize, tag: u32, write: Option<u64> },
    /// The CSW, waiting for an IN TRB.
    Status(Vec<u8>),
    /// The data-in endpoint stalled; the CSW follows once it is cleared.
    Stalled { tag: u32, asked: usize },
    /// Silent until a Bulk-Only reset.
    Hung,
}

impl Disk {
    pub fn new(count: u64) -> Disk {
        Disk { count, sector_size: 512, unit_attention: 1, serial: Some(b"  TAAJ0001 "), ..Disk::default() }
    }

    fn csw(tag: u32, residue: usize, status: u8) -> Vec<u8> {
        let mut c = Vec::new();
        c.extend_from_slice(&0x5342_5355u32.to_le_bytes());
        c.extend_from_slice(&tag.to_le_bytes());
        c.extend_from_slice(&(residue as u32).to_le_bytes());
        c.push(status);
        c
    }

    fn fail(&mut self, key: u8, code: u8) -> u8 {
        self.sense = (key, code, 0);
        1
    }

    fn sector(&self, n: u64) -> Vec<u8> {
        self.sectors.get(&n).cloned().unwrap_or_else(|| std::vec![0; self.sector_size as usize])
    }

    /// A CBW arrived: what happens next.
    fn command(&mut self, cbw: &[u8]) {
        assert_eq!(cbw.len(), 31, "a CBW is 31 bytes");
        assert_eq!(&cbw[0..4], b"USBC", "a CBW starts with USBC");
        let tag = u32::from_le_bytes(cbw[4..8].try_into().unwrap());
        let asked = u32::from_le_bytes(cbw[8..12].try_into().unwrap()) as usize;
        let inward = cbw[12] & 0x80 != 0;
        let cdb = &cbw[15..15 + usize::from(cbw[14])];
        self.commands.push(cdb[0]);
        let be32 = |b: &[u8]| u32::from_be_bytes(b.try_into().unwrap());
        let be64 = |b: &[u8]| u64::from_be_bytes(b.try_into().unwrap());
        // (data to send in, status), or a write's (first sector, count).
        let mut data_in: Option<(Vec<u8>, u8)> = None;
        let mut write: Option<(u64, u64)> = None;
        let mut status = 0;
        match cdb[0] {
            0x12 if cdb[1] & 1 != 0 => match (cdb[2], self.serial) {
                (0x80, Some(serial)) => {
                    let mut a = std::vec![0x00, 0x80, 0, serial.len() as u8];
                    a.extend_from_slice(serial);
                    data_in = Some((a, 0));
                }
                _ => status = self.fail(0x5, 0x24), // invalid field in the CDB
            },
            0x12 => {
                let mut a = std::vec![0x00, 0x80, 0x04, 0x02, 31, 0, 0, 0];
                a.extend_from_slice(b"TaajSim Simulated stick 1.00");
                data_in = Some((a, 0));
            }
            0x00 => {
                if self.no_medium {
                    status = self.fail(0x2, 0x3A);
                } else if self.unit_attention > 0 {
                    self.unit_attention -= 1;
                    status = self.fail(0x6, 0x28);
                }
            }
            0x03 => {
                let (key, code, qualifier) = core::mem::take(&mut self.sense);
                let mut s = std::vec![0u8; 18];
                s[0] = 0x70;
                s[2] = key;
                s[7] = 10;
                s[12] = code;
                s[13] = qualifier;
                data_in = Some((s, 0));
            }
            0x25 => {
                let last = (self.count - 1).min(u64::from(u32::MAX)) as u32;
                let mut a = last.to_be_bytes().to_vec();
                a.extend_from_slice(&self.sector_size.to_be_bytes());
                data_in = Some((a, 0));
            }
            0x9E if cdb[1] & 0x1F == 0x10 => {
                let mut a = (self.count - 1).to_be_bytes().to_vec();
                a.extend_from_slice(&self.sector_size.to_be_bytes());
                a.resize(32, 0);
                data_in = Some((a, 0));
            }
            0x1A => data_in = Some((std::vec![3, 0, if self.write_protected { 0x80 } else { 0 }, 0], 0)),
            0x35 if self.cache => self.synchronized += 1,
            0x28 | 0x88 => {
                let (first, count) = if cdb[0] == 0x28 {
                    (u64::from(be32(&cdb[2..6])), u64::from(u16::from_be_bytes([cdb[7], cdb[8]])))
                } else {
                    (be64(&cdb[2..10]), u64::from(be32(&cdb[10..14])))
                };
                if first + count > self.count {
                    data_in = Some((Vec::new(), self.fail(0x5, 0x21)));
                } else {
                    let bytes = (first..first + count).flat_map(|n| self.sector(n)).collect();
                    data_in = Some((bytes, 0));
                }
            }
            0x2A | 0x8A => {
                let (first, count) = if cdb[0] == 0x2A {
                    (u64::from(be32(&cdb[2..6])), u64::from(u16::from_be_bytes([cdb[7], cdb[8]])))
                } else {
                    (be64(&cdb[2..10]), u64::from(be32(&cdb[10..14])))
                };
                write = Some((first, count));
            }
            _ => {
                status = self.fail(0x5, 0x20); // invalid command
            }
        }
        if let Some((first, count)) = write {
            assert!(!inward, "a WRITE with its data going in");
            assert_eq!(asked, (count * u64::from(self.sector_size)) as usize, "a WRITE's CBW length");
            let ok = !self.write_protected && first + count <= self.count;
            self.phase = Phase::DataOut { bytes: Vec::new(), asked, tag, write: ok.then_some(first) };
            if !ok {
                self.sense = if self.write_protected { (0x7, 0x27, 0) } else { (0x5, 0x21, 0) };
            }
            return;
        }
        match data_in {
            Some((bytes, status)) if asked > 0 => {
                assert!(inward, "a command that sends data in, with its CBW saying out");
                if self.stall_next_data {
                    self.stall_next_data = false;
                    self.sense = (0x3, 0x11, 0); // unrecovered read error
                    self.phase = Phase::Stalled { tag, asked };
                    return;
                }
                if self.hang_next_data {
                    self.hang_next_data = false;
                    self.phase = Phase::Hung;
                    return;
                }
                self.phase = Phase::DataIn { bytes, sent: 0, asked, tag, status };
            }
            _ => {
                assert_eq!(asked, 0, "a command without data, with a CBW asking for some");
                self.phase = Phase::Status(Disk::csw(tag, 0, status));
            }
        }
    }

    /// Bytes for an IN TRB of `room` bytes: data, or the CSW. None: nothing
    /// to send yet; Err: the endpoint stalls.
    pub(super) fn send(&mut self, room: usize) -> Option<Result<Vec<u8>, ()>> {
        match &mut self.phase {
            Phase::Command | Phase::DataOut { .. } | Phase::Hung => None,
            Phase::Stalled { .. } => Some(Err(())),
            Phase::DataIn { bytes, sent, asked, tag, status } => {
                let limit = (*asked).min(bytes.len());
                let n = room.min(limit - *sent);
                let out = bytes[*sent..*sent + n].to_vec();
                *sent += n;
                if *sent == limit {
                    let mut csw = Disk::csw(*tag, *asked - *sent, *status);
                    if self.garble_next_status {
                        self.garble_next_status = false;
                        csw[0] = b'X';
                    }
                    self.phase = Phase::Status(csw);
                }
                Some(Ok(out))
            }
            Phase::Status(csw) => {
                assert!(room >= 13, "the CSW read into fewer than 13 bytes");
                let out = core::mem::take(csw);
                self.phase = Phase::Command;
                Some(Ok(out))
            }
        }
    }

    /// Bytes from an OUT TRB: a CBW, or a write's data.
    pub(super) fn receive(&mut self, bytes: &[u8]) {
        match &mut self.phase {
            Phase::Command => self.command(bytes),
            Phase::DataOut { bytes: got, asked, tag, write } => {
                got.extend_from_slice(bytes);
                assert!(got.len() <= *asked, "more data out than the CBW said");
                if got.len() == *asked {
                    let (tag, data, write) = (*tag, core::mem::take(got), *write);
                    let status = match write {
                        Some(first) => {
                            for (n, sector) in data.chunks(self.sector_size as usize).enumerate() {
                                self.sectors.insert(first + n as u64, sector.to_vec());
                            }
                            0
                        }
                        None => 1,
                    };
                    self.phase = Phase::Status(Disk::csw(tag, 0, status));
                }
            }
            _ => panic!("bytes out while the device waits to send its status"),
        }
    }

    /// The host cleared the stalled endpoint: the CSW comes next.
    pub(super) fn halt_cleared(&mut self) {
        self.clear_halts += 1;
        if let Phase::Stalled { tag, asked } = self.phase {
            self.phase = Phase::Status(Disk::csw(tag, asked, 1));
        }
    }

    pub(super) fn reset(&mut self) {
        self.bulk_resets += 1;
        self.phase = Phase::Command;
    }
}

/// Whether a configuration descriptor has a HID interface (class 3).
fn has_hid_interface(config: &[u8]) -> bool {
    let mut at = 0;
    while at + 1 < config.len() && config[at] > 0 {
        if config[at + 1] == 4 && config.get(at + 5) == Some(&3) {
            return true;
        }
        at += usize::from(config[at]);
    }
    false
}

/// Descriptors for the simulated devices.
pub mod make {
    use std::vec::Vec;

    pub fn device(packet0: u8, vendor: u16, product: u16) -> Vec<u8> {
        let mut d = std::vec![18, 1, 0x00, 0x02, 0, 0, 0, packet0];
        d.extend_from_slice(&vendor.to_le_bytes());
        d.extend_from_slice(&product.to_le_bytes());
        d.extend_from_slice(&[0, 1, 1, 2, 3, 1]);
        d
    }

    /// An interface: class, subclass, protocol, and its interrupt IN
    /// endpoint's address and packet size, if it has one.
    pub type Interface = (u8, u8, u8, Option<(u8, u16)>);

    /// A configuration with these interfaces.
    pub fn config(value: u8, interfaces: &[Interface]) -> Vec<u8> {
        let mut c = std::vec![9, 2, 0, 0, interfaces.len() as u8, value, 0, 0xA0, 50];
        for (n, &(class, subclass, protocol, endpoint)) in interfaces.iter().enumerate() {
            c.extend_from_slice(&[9, 4, n as u8, 0, u8::from(endpoint.is_some()), class, subclass, protocol, 0]);
            if class == 3 {
                // HID's own descriptor: its report descriptor is 63 bytes
                // (read only for a device without the boot protocol).
                c.extend_from_slice(&[9, 0x21, 0x11, 0x01, 0, 1, 0x22, 63, 0]);
            }
            if let Some((address, packet)) = endpoint {
                let p = packet.to_le_bytes();
                c.extend_from_slice(&[7, 5, address, 3, p[0], p[1], 10]);
            }
        }
        let total = (c.len() as u16).to_le_bytes();
        c[2] = total[0];
        c[3] = total[1];
        c
    }

    pub fn keyboard(speed: u8) -> super::Device {
        super::Device {
            speed,
            descriptor: device(8, 0x0627, 0x0001),
            config: config(1, &[(3, 1, 1, Some((0x81, 8)))]),
            ..super::Device::default()
        }
    }

    /// QEMU's usb-serial: an FTDI FT232R, one vendor-specific
    /// interface, bulk IN 0x81 and OUT 0x02 of 64 bytes.
    pub fn ftdi() -> super::Device {
        let mut c = std::vec![9, 2, 0, 0, 1, 1, 0, 0x80, 100];
        c.extend_from_slice(&[9, 4, 0, 0, 2, 0xFF, 0xFF, 0xFF, 0]);
        c.extend_from_slice(&[7, 5, 0x81, 2, 64, 0, 0]);
        c.extend_from_slice(&[7, 5, 0x02, 2, 64, 0, 0]);
        let total = (c.len() as u16).to_le_bytes();
        c[2] = total[0];
        c[3] = total[1];
        super::Device { speed: 1, descriptor: device(8, 0x0403, 0x6001), config: c, serial: true, ..super::Device::default() }
    }

    /// A CDC-ACM adapter: the control interface (with its interrupt
    /// endpoint) and the data interface.
    pub fn acm() -> super::Device {
        let mut c = std::vec![9, 2, 0, 0, 2, 1, 0, 0x80, 100];
        c.extend_from_slice(&[9, 4, 0, 0, 1, 2, 2, 1, 0]);
        c.extend_from_slice(&[7, 5, 0x83, 3, 8, 0, 16]);
        c.extend_from_slice(&[9, 4, 1, 0, 2, 0x0A, 0, 0, 0]);
        c.extend_from_slice(&[7, 5, 0x81, 2, 0x00, 0x02, 0]);
        c.extend_from_slice(&[7, 5, 0x02, 2, 0x00, 0x02, 0]);
        let total = (c.len() as u16).to_le_bytes();
        c[2] = total[0];
        c[3] = total[1];
        super::Device { speed: 3, descriptor: device(64, 0x2E8A, 0x000A), config: c, serial: true, ..super::Device::default() }
    }

    /// A USB stick of `sectors` sectors: one interface, mass storage /
    /// SCSI / Bulk-Only, bulk IN 0x81 and bulk OUT 0x02, 512-byte packets.
    pub fn stick(sectors: u64) -> super::Device {
        let mut c = std::vec![9, 2, 0, 0, 1, 1, 0, 0x80, 100];
        c.extend_from_slice(&[9, 4, 0, 0, 2, 8, 6, 0x50, 0]);
        c.extend_from_slice(&[7, 5, 0x81, 2, 0x00, 0x02, 0]);
        c.extend_from_slice(&[7, 5, 0x02, 2, 0x00, 0x02, 0]);
        let total = (c.len() as u16).to_le_bytes();
        c[2] = total[0];
        c[3] = total[1];
        super::Device {
            speed: 3,
            descriptor: device(64, 0x46F4, 0x0001),
            config: c,
            disk: Some(super::Disk::new(sectors)),
            ..super::Device::default()
        }
    }

    /// A USB 3 hub of `ports` ports (K2): SuperSpeed, a hub's class and
    /// protocol 3, endpoint 0 of 512 bytes (2^9).
    pub fn ss_hub(ports: usize) -> super::Device {
        let mut d = device(9, 0x2109, 0x0817);
        d[2..4].copy_from_slice(&0x0300u16.to_le_bytes()); // USB 3.0
        d[4] = 9; // a hub
        d[6] = 3; // protocol: a USB 3 hub
        super::Device {
            speed: 4,
            descriptor: d,
            config: config(1, &[(9, 0, 0, Some((0x81, 2)))]),
            hub: std::vec![super::HubPort::default(); ports],
            ..super::Device::default()
        }
    }

    /// A full-speed hub of `ports` ports, as QEMU's usb-hub is.
    pub fn hub(ports: usize) -> super::Device {
        let mut d = device(8, 0x0409, 0x55AA);
        d[4] = 9; // the device's class: a hub
        super::Device {
            speed: 1,
            descriptor: d,
            config: config(1, &[(9, 0, 0, Some((0x81, 1)))]),
            hub: std::vec![super::HubPort::default(); ports],
            ..super::Device::default()
        }
    }

    /// QEMU's usb-tablet: one HID interface, no boot protocol (subclass
    /// and protocol 0), its report descriptor `report` (wDescriptorLength
    /// `said`, which a device may get wrong), reports of 6 bytes.
    pub fn tablet(report: Vec<u8>, said: u16) -> super::Device {
        let mut c = std::vec![9, 2, 0, 0, 1, 1, 0, 0xA0, 50];
        c.extend_from_slice(&[9, 4, 0, 0, 1, 3, 0, 0, 0]);
        let l = said.to_le_bytes();
        c.extend_from_slice(&[9, 0x21, 0x01, 0x00, 0, 1, 0x22, l[0], l[1]]);
        c.extend_from_slice(&[7, 5, 0x81, 3, 8, 0, 10]);
        let total = (c.len() as u16).to_le_bytes();
        c[2] = total[0];
        c[3] = total[1];
        super::Device { speed: 1, descriptor: device(8, 0x0627, 0x0001), config: c, report_descriptor: report, ..super::Device::default() }
    }

/// An address string descriptor (iMACAddress) of `text`.
    pub fn string(text: &str) -> Vec<u8> {
        let mut d = std::vec![(2 + 2 * text.len()) as u8, 3];
        for c in text.encode_utf16() {
            d.extend_from_slice(&c.to_le_bytes());
        }
        d
    }

    /// An ECM configuration, as QEMU's usb-net has its second one
    /// (hw/usb/dev-network.c): the control interface 0 with its header,
    /// union and Ethernet descriptors (the address string 7, frames of
    /// 1514) and an interrupt endpoint 0x81 of 16 bytes; the data
    /// interface 1, setting 0 empty, setting 1 with bulk 0x82 IN and 0x02
    /// OUT of `packet` bytes.
    pub fn ecm_config(value: u8, packet: u16) -> Vec<u8> {
        let p = packet.to_le_bytes();
        let mut c = std::vec![9, 2, 0, 0, 2, value, 0, 0xC0, 50];
        c.extend_from_slice(&[9, 4, 0, 0, 1, 0x02, 0x06, 0, 0]);
        c.extend_from_slice(&[5, 0x24, 0x00, 0x10, 0x01]);
        c.extend_from_slice(&[5, 0x24, 0x06, 0, 1]);
        c.extend_from_slice(&[13, 0x24, 0x0F, 7, 0, 0, 0, 0, 0xEA, 0x05, 0, 0, 0]);
        c.extend_from_slice(&[7, 5, 0x81, 3, 16, 0, 9]);
        c.extend_from_slice(&[9, 4, 1, 0, 0, 0x0A, 0, 0, 0]);
        c.extend_from_slice(&[9, 4, 1, 1, 2, 0x0A, 0, 0, 0]);
        c.extend_from_slice(&[7, 5, 0x82, 2, p[0], p[1], 0]);
        c.extend_from_slice(&[7, 5, 0x02, 2, p[0], p[1], 0]);
        let total = (c.len() as u16).to_le_bytes();
        c[2] = total[0];
        c[3] = total[1];
        c
    }

    /// QEMU's usb-net: RNDIS's configuration first (value 2, which this
    /// driver does not speak - a vendor-specific control interface
    /// here), then ECM's (value 1); the address 52:54:00:12:34:57.
    pub fn usb_net(speed: u8, packet: u16) -> super::Device {
        let mut descriptor = device(64, 0x0525, 0xA4A2);
        descriptor[4] = 0x02;
        descriptor[17] = 2;
        let mut d = super::Device {
            speed,
            descriptor,
            config: rndis_config(2, packet, (0x02, 0x02, 0xFF)),
            configs: std::vec![ecm_config(1, packet)],
            network: Some(super::Network {
                in_address: 0x82,
                out_address: 0x02,
                packet: usize::from(packet),
                rndis: Some(super::Rndis { address: [0x52, 0x54, 0, 0x12, 0x34, 0x57], ..Default::default() }),
                ..Default::default()
            }),
            ..super::Device::default()
        };
        d.strings.insert(7, string("525400123457"));
        d
    }

    /// An NCM configuration, as Linux's NCM gadget (a phone tethering) has
    /// it: the control interface 0 (CDC, NCM's subclass 0x0D) with header,
    /// union, Ethernet (address string 7, frames of 1514) and NCM
    /// (capabilities `capabilities`) descriptors and an interrupt endpoint;
    /// the data interface 1 (CDC Data, protocol NTB 0x01), setting 0 empty,
    /// setting 1 with bulk 0x82 IN and 0x02 OUT of 512 bytes.
    pub fn ncm_config(value: u8, capabilities: u8) -> Vec<u8> {
        let mut c = std::vec![9, 2, 0, 0, 2, value, 0, 0xC0, 50];
        c.extend_from_slice(&[9, 4, 0, 0, 1, 0x02, 0x0D, 0, 0]);
        c.extend_from_slice(&[5, 0x24, 0x00, 0x10, 0x01]);
        c.extend_from_slice(&[5, 0x24, 0x06, 0, 1]);
        c.extend_from_slice(&[13, 0x24, 0x0F, 7, 0, 0, 0, 0, 0xEA, 0x05, 0, 0, 0]);
        c.extend_from_slice(&[6, 0x24, 0x1A, 0x00, 0x01, capabilities]);
        c.extend_from_slice(&[7, 5, 0x81, 3, 16, 0, 9]);
        c.extend_from_slice(&[9, 4, 1, 0, 0, 0x0A, 0, 1, 0]);
        c.extend_from_slice(&[9, 4, 1, 1, 2, 0x0A, 0, 1, 0]);
        c.extend_from_slice(&[7, 5, 0x82, 2, 0, 2, 0]);
        c.extend_from_slice(&[7, 5, 0x02, 2, 0, 2, 0]);
        let total = (c.len() as u16).to_le_bytes();
        c[2] = total[0];
        c[3] = total[1];
        c
    }

    /// GET_NTB_PARAMETERS' answer: 16-bit (and `formats`' other bits), the
    /// largest blocks, the OUT alignments.
    pub fn ntb_answer(formats: u16, in_max: u32, out_max: u32, divisor: u16, remainder: u16, alignment: u16) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&28u16.to_le_bytes());
        b.extend_from_slice(&formats.to_le_bytes());
        b.extend_from_slice(&in_max.to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes()); // IN divisor
        b.extend_from_slice(&0u16.to_le_bytes()); // IN remainder
        b.extend_from_slice(&4u16.to_le_bytes()); // IN alignment
        b.extend_from_slice(&0u16.to_le_bytes());
        b.extend_from_slice(&out_max.to_le_bytes());
        b.extend_from_slice(&divisor.to_le_bytes());
        b.extend_from_slice(&remainder.to_le_bytes());
        b.extend_from_slice(&alignment.to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes()); // most datagrams: no limit
        b
    }

    /// An RNDIS configuration, as QEMU's usb-net has its first (value 2):
    /// the control interface 0 of class `control` (QEMU's: CDC, ACM's
    /// subclass, the vendor protocol) with CDC's header, call management,
    /// ACM and union descriptors and an interrupt endpoint 0x81 of 8
    /// bytes; the data interface 1, one setting, bulk 0x82 IN and 0x02
    /// OUT of `packet` bytes (usbnet-3).
    pub fn rndis_config(value: u8, packet: u16, control: (u8, u8, u8)) -> Vec<u8> {
        let p = packet.to_le_bytes();
        let mut c = std::vec![9, 2, 0, 0, 2, value, 0, 0xC0, 50];
        c.extend_from_slice(&[9, 4, 0, 0, 1, control.0, control.1, control.2, 0]);
        c.extend_from_slice(&[5, 0x24, 0x00, 0x10, 0x01]);
        c.extend_from_slice(&[5, 0x24, 0x01, 0x00, 0x01]);
        c.extend_from_slice(&[4, 0x24, 0x02, 0x00]);
        c.extend_from_slice(&[5, 0x24, 0x06, 0, 1]);
        c.extend_from_slice(&[7, 5, 0x81, 3, 8, 0, 8]);
        c.extend_from_slice(&[9, 4, 1, 0, 2, 0x0A, 0, 0, 0]);
        c.extend_from_slice(&[7, 5, 0x82, 2, p[0], p[1], 0]);
        c.extend_from_slice(&[7, 5, 0x02, 2, p[0], p[1], 0]);
        let total = (c.len() as u16).to_le_bytes();
        c[2] = total[0];
        c[3] = total[1];
        c
    }

    /// An older phone tethering over RNDIS only (usbnet-3): the wireless
    /// controller class's RNDIS interface, bulk packets of 512 (high
    /// speed), the address 02:aa:bb:cc:dd:ee.
    pub fn rndis_phone() -> super::Device {
        let mut descriptor = device(64, 0x18D1, 0x4EE3);
        descriptor[4] = 0xE0;
        super::Device {
            speed: 3,
            descriptor,
            config: rndis_config(1, 512, (0xE0, 0x01, 0x03)),
            network: Some(super::Network {
                in_address: 0x82,
                out_address: 0x02,
                packet: 512,
                rndis: Some(super::Rndis { address: [0x02, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE], ..Default::default() }),
                ..Default::default()
            }),
            ..super::Device::default()
        }
    }

    /// A phone tethering over NCM (usbnet-2): ECM's configuration first
    /// (value 1) and NCM's second (value 2), as a device offering both
    /// may - NCM is the one taken; the address 02:11:22:33:44:55; NTB
    /// parameters `answer`. Bulk packets of 512 (high speed).
    pub fn ncm_phone(answer: Vec<u8>) -> super::Device {
        let mut descriptor = device(64, 0x18D1, 0x4EEC);
        descriptor[4] = 0x02;
        descriptor[17] = 2;
        let mut d = super::Device {
            speed: 3,
            descriptor,
            config: ecm_config(1, 512),
            configs: std::vec![ncm_config(2, 0x20)],
            network: Some(super::Network { in_address: 0x82, out_address: 0x02, packet: 512, ntb_parameters: Some(answer), ..Default::default() }),
            ..super::Device::default()
        };
        d.strings.insert(7, string("021122334455"));
        d
    }

/// A USB Bluetooth radio (bt-3), as the specification lays one out:
    /// interface 0 wireless / RF / Bluetooth with its event endpoint
    /// (interrupt IN 0x81, 16 bytes) and its ACL endpoints (bulk IN 0x82
    /// and OUT 0x02, 64 bytes); interface 1 the audio's (isochronous,
    /// none of its endpoints described here: not used). Its bulk side is
    /// the simulator's network model - a stream of transfers each way.
    pub fn radio() -> super::Device {
        let mut c = std::vec![9, 2, 0, 0, 2, 1, 0, 0xE0, 50];
        c.extend_from_slice(&[9, 4, 0, 0, 3, 0xE0, 1, 1, 0]);
        c.extend_from_slice(&[7, 5, 0x81, 3, 16, 0, 1]);
        c.extend_from_slice(&[7, 5, 0x82, 2, 64, 0, 0]);
        c.extend_from_slice(&[7, 5, 0x02, 2, 64, 0, 0]);
        c.extend_from_slice(&[9, 4, 1, 0, 0, 0xE0, 1, 1, 0]);
        let total = (c.len() as u16).to_le_bytes();
        c[2] = total[0];
        c[3] = total[1];
        super::Device {
            speed: 2,
            descriptor: device(64, 0x8087, 0x0a2b),
            config: c,
            network: Some(super::Network { in_address: 0x82, out_address: 0x02, packet: 64, ..Default::default() }),
            ..super::Device::default()
        }
    }

    /// A UAC2 DAC (k240-uac2-1): high speed, `audio::tests::uac2_dac`'s
    /// descriptors, its clock 0x29 at 44.1 and 48 kHz.
    pub fn uac2_speaker() -> super::Device {
        super::Device {
            speed: 3,
            descriptor: device(64, 0x20B1, 0x3008),
            config: crate::audio::tests::uac2_dac(),
            played: Some(Vec::new()),
            clock: Some(0x29),
            clock_ranges: Some(crate::audio::tests::range_answer(&[(44_100, 44_100, 0), (48_000, 48_000, 0)])),
            clock_rate: 44_100,
            feedback: (6u32 << 16).to_le_bytes().to_vec(),
            ..super::Device::default()
        }
    }

    /// QEMU's `usb-audio` (K240): full speed, its descriptors as
    /// `audio::tests` has them.
    pub fn speaker() -> super::Device {
        super::Device {
            speed: 1,
            descriptor: device(8, 0x46F4, 0x0002),
            config: crate::audio::tests::qemu_usb_audio(),
            played: Some(Vec::new()),
            ..super::Device::default()
        }
    }

    /// A CM108 microphone adapter (usb-mic-1): full speed,
    /// `audio::tests::cm108_microphone`'s descriptors, 48 frames of 2
    /// bytes a millisecond, now and then 47 or 49 (an adaptive device's
    /// stream, as a host whose frames are not quite its clock's sees).
    pub fn cm108_microphone() -> super::Device {
        super::Device {
            speed: 1,
            descriptor: device(8, 0x0D8C, 0x013C),
            config: crate::audio::tests::cm108_microphone(),
            report_descriptor: std::vec![0; 50],
            microphone: Some(super::Mic { endpoint: 0x82, interface: 1, frame: 2, frames: std::vec![48, 48, 49, 48, 47, 48, 48, 48, 48], ..super::Mic::default() }),
            ..super::Device::default()
        }
    }

    /// A C-Media headset (usb-mic-1): `audio::tests::cmedia_headset`'s
    /// descriptors, its speaker played to, its microphone 44 or 45
    /// frames at 44.1 kHz... set by the host to 48: 48 of 2 bytes.
    pub fn cmedia_headset() -> super::Device {
        super::Device {
            speed: 1,
            descriptor: device(64, 0x0D8C, 0x000C),
            config: crate::audio::tests::cmedia_headset(),
            report_descriptor: std::vec![0; 50],
            played: Some(Vec::new()),
            microphone: Some(super::Mic { endpoint: 0x82, interface: 2, frame: 2, frames: std::vec![48], ..super::Mic::default() }),
            ..super::Device::default()
        }
    }

    /// A UAC2 headset at high speed (usb-mic-1): `uac2_speaker`'s clock
    /// and speaker, and a microphone of mono 24 bits in four bytes, six
    /// frames a microframe at 48 kHz.
    pub fn uac2_headset() -> super::Device {
        super::Device {
            config: crate::audio::tests::uac2_headset(),
            microphone: Some(super::Mic { endpoint: 0x82, interface: 2, frame: 4, frames: std::vec![6], ..super::Mic::default() }),
            ..uac2_speaker()
        }
    }

    pub fn mouse(speed: u8, packet0: u8) -> super::Device {
        super::Device {
            speed,
            descriptor: device(packet0, 0x0627, 0x0002),
            config: config(1, &[(3, 1, 2, Some((0x81, 4)))]),
            ..super::Device::default()
        }
    }
}
