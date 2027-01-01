//! The older host controllers (K76): what EHCI (USB 2.0, `ehci`) and
//! UHCI (USB 1.1, `uhci`) have in common, and enumeration on them.
//!
//! xHCI gives each device a slot and does much of enumeration itself
//! (Address Device). The older ones do none of it: the driver sends
//! SET_ADDRESS itself, and talks to a device by its address, an endpoint
//! and the device's speed, through queues in memory the controller walks
//! (EHCI's queue heads and qTDs, UHCI's queue heads and TDs). `Host` is
//! that, for both: a control transfer to endpoint 0, the ports, and
//! "pipes" - an interrupt IN endpoint asked again and again, or a bulk
//! endpoint used one transfer at a time.
//!
//! What a class driver is handed is as on xHCI (`class::Device`): a
//! device's "slot" is its address here, and an endpoint's "DCI" is
//! xHCI's number for it (`dci`), so usbhid and usbstorage cannot tell
//! the controllers apart.
//!
//! Driven: boot keyboards and mice, and sticks (Bulk-Only), on the root
//! ports. Not here: hubs, report-protocol HID, the other classes (the
//! journal's Not done).

use crate::descriptor::{self, Configuration};
use crate::device::{self, Kind};
use crate::xhci::{Failure, Setup, Speed};

/// Devices on one controller: addresses 1 to `ADDRESSES`.
pub const ADDRESSES: u8 = 16;

/// A device's endpoint as the controller reaches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub address: u8,
    /// Its number and direction, as an endpoint descriptor gives them
    /// (0x81: endpoint 1, IN). Endpoint 0 is 0.
    pub endpoint: u8,
    pub speed: Speed,
    /// Its largest packet.
    pub packet: u16,
}

impl Target {
    pub const fn is_in(&self) -> bool {
        self.endpoint & 0x80 != 0
    }

    pub const fn number(&self) -> u8 {
        self.endpoint & 0x0F
    }
}

/// xHCI's number for an endpoint (its device context index): what the
/// class drivers name endpoints by.
pub const fn dci(endpoint: u8) -> u8 {
    (endpoint & 0x0F) * 2 + (endpoint >> 7)
}

/// What a port reset found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reset {
    /// A device, enabled, of this speed: this controller's.
    Device(Speed),
    /// A device this controller does not talk to - a full- or low-speed
    /// one on EHCI - handed to its companion controller (UHCI), whose
    /// port it now is.
    Companion(Speed),
}

/// An interrupt IN or bulk endpoint, opened on the controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pipe(pub u8);

/// An older host controller, started.
pub trait Host {
    /// Root ports, 1 to `ports()`.
    fn ports(&self) -> u8;
    fn connected(&mut self, port: u8) -> bool;
    /// Whether the port's connection changed since the last look (and
    /// forgets that it did).
    fn changed(&mut self, port: u8) -> bool;
    fn reset_port(&mut self, port: u8) -> Result<Reset, &'static str>;
    /// A control transfer on endpoint 0 of `target`'s device. `out`: the
    /// data of a request to the device. What one from the device
    /// brought is `control_data`. The bytes moved.
    fn control(&mut self, target: Target, setup: Setup, out: &[u8]) -> Result<usize, Failure>;
    fn control_data(&self, length: usize) -> &[u8];
    /// An interrupt IN endpoint polled every `interval` ms at most, or a
    /// bulk endpoint (`interval` None).
    fn open(&mut self, target: Target, interval: Option<u8>) -> Result<Pipe, &'static str>;
    /// Every pipe of the device at `address` closed: it is gone.
    fn close_device(&mut self, address: u8);
    /// An interrupt pipe asked for its next packet (at most `length`).
    fn queue_in(&mut self, pipe: Pipe, length: usize) -> Result<(), &'static str>;
    /// What an interrupt pipe's packet brought, once it came: the bytes,
    /// or why not (it is then asked no more until `queue_in`).
    fn poll(&mut self, pipe: Pipe) -> Option<Result<usize, Failure>>;
    fn in_data(&self, pipe: Pipe, length: usize) -> &[u8];
    /// A bulk transfer of `length` bytes at the physical address
    /// `start` (memory the caller checked), waited for. The bytes moved:
    /// fewer for an IN that ended short.
    fn bulk(&mut self, pipe: Pipe, start: u64, length: usize) -> Result<usize, Failure>;
    /// After CLEAR_FEATURE(ENDPOINT_HALT): the endpoint's next packet is
    /// DATA0 again, and a halted queue goes on.
    fn reset_toggle(&mut self, pipe: Pipe);
    /// Waits at least `ticks` whole ticks (10 ms each): a tick that is
    /// about to end does not count.
    fn pause_for(&mut self, ticks: u64);
    /// Whether the controller said something (an interrupt, a port
    /// change): taken, so the next can come.
    fn interrupt_seen(&mut self) -> bool;
    /// Queue heads given up for good: the controller never said it was
    /// done with them, so they are never written again (EHCI's
    /// async-advance doorbell unanswered). For the log.
    fn leaked(&self) -> u32 {
        0
    }
}

/// A keyboard or mouse found: its interface and interrupt IN endpoint
/// (address, packet, bInterval).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Function {
    pub kind: Kind,
    pub interface: u8,
    pub endpoint: (u8, u16, u8),
}

/// A stick found: its interface and bulk endpoints (address, packet).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stick {
    pub interface: u8,
    pub out: (u8, u16),
    pub inward: (u8, u16),
}

/// A device, enumerated and - if it is driven - configured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub address: u8,
    pub speed: Speed,
    pub packet0: u16,
    pub vendor: u16,
    pub product: u16,
    /// The first interface's class (the device's if none).
    pub class: u8,
    pub functions: [Option<Function>; 2],
    pub stick: Option<Stick>,
    /// Not driven: why.
    pub problem: Option<&'static str>,
}

impl Found {
    pub fn target(&self, endpoint: u8, packet: u16) -> Target {
        Target { address: self.address, endpoint, speed: self.speed, packet }
    }

    pub fn control(&self) -> Target {
        self.target(0, self.packet0)
    }
}

/// SET_ADDRESS (USB 2.0, 9.4.6).
pub const fn set_address(address: u8) -> Setup {
    Setup { request_type: 0, request: 5, value: address as u16, index: 0, length: 0 }
}

/// The most of a configuration read: the control buffer's page.
pub const CONFIGURATION_MAX: u16 = 4096;

/// Enumerates the device just reset on a port: its address `address`
/// given, its descriptors read, and - a boot keyboard or mouse, or a
/// stick - configured (the boot protocol set, SET_IDLE asked). Its
/// endpoints are not opened here: `Host::open` with what it found.
pub fn enumerate<H: Host>(host: &mut H, speed: Speed, address: u8) -> Result<Found, &'static str> {
    if !(1..=ADDRESSES).contains(&address) {
        return Err("no address left on this controller");
    }
    let zero = Target { address: 0, endpoint: 0, speed, packet: speed.default_packet() };
    // Endpoint 0's packet size, from the first 8 bytes - all a device
    // with 8-byte packets sends at first (USB 2.0, 9.6.1).
    let n = host.control(zero, descriptor::get_descriptor(descriptor::DEVICE, 8), &[]).map_err(|_| "the device would not give a descriptor")?;
    if n < 8 {
        return Err("the device descriptor is too short");
    }
    let packet0 = host.control_data(8)[7];
    // USB 2.0 asks 64 of a high-speed device; 8 to 64 are taken from
    // one, as the xHCI driver takes them (`device::set_up`).
    let allowed = match speed {
        Speed::Low => packet0 == 8,
        _ => matches!(packet0, 8 | 16 | 32 | 64),
    };
    if !allowed {
        return Err("the device's endpoint 0 packet size is not one USB allows at its speed");
    }
    host.control(Target { packet: u16::from(packet0), ..zero }, set_address(address), &[]).map_err(|_| "the device would not take an address")?;
    // The set-address recovery interval: 2 ms (USB 2.0, 9.2.6.3).
    host.pause_for(1);
    let control = Target { address, endpoint: 0, speed, packet: u16::from(packet0) };
    let read = |host: &mut H, kind: u8, length: u16| -> Result<usize, &'static str> {
        host.control(control, descriptor::get_descriptor(kind, length), &[]).map_err(|_| "the device would not give a descriptor")
    };
    let n = read(host, descriptor::DEVICE, 18)?;
    let device = descriptor::device(host.control_data(n)).ok_or("the device descriptor is not one")?;
    let n = read(host, descriptor::CONFIGURATION, 9)?;
    let total = descriptor::configuration_length(host.control_data(n)).ok_or("the configuration descriptor is not one")?;
    let n = read(host, descriptor::CONFIGURATION, total.min(CONFIGURATION_MAX))?;
    let config = descriptor::configuration(host.control_data(n)).ok_or("the configuration descriptor is not one")?;
    let mut found = Found {
        address,
        speed,
        packet0: u16::from(packet0),
        vendor: device.vendor,
        product: device.product,
        class: config.interfaces[0].map_or(device.class, |i| i.class),
        functions: [None; 2],
        stick: None,
        problem: None,
    };
    if device.class == descriptor::CLASS_HUB || found.class == descriptor::CLASS_HUB {
        found.problem = Some("hubs are not driven on this controller yet");
        return Ok(found);
    }
    let wanted = boot(&config);
    if wanted.iter().any(Option::is_some) {
        host.control(control, descriptor::set_configuration(config.value), &[]).map_err(|_| "the device would not take its configuration")?;
        for (n, (kind, interface)) in wanted.iter().flatten().enumerate() {
            host.control(control, descriptor::set_boot_protocol(interface.number), &[]).map_err(|_| "the device would not switch to the boot protocol")?;
            // Some refuse SET_IDLE (a stall): they report as they please.
            let _ = host.control(control, descriptor::set_idle(interface.number), &[]);
            let endpoint = interface.interrupt_in.ok_or("a boot interface without its endpoint")?;
            found.functions[n] = Some(Function { kind: *kind, interface: interface.number, endpoint });
        }
        return Ok(found);
    }
    if let Some(interface) = device::storage_interface(&config) {
        let (Some(inward), Some(out)) = (interface.bulk_in, interface.bulk_out) else {
            found.problem = Some("no bulk endpoints");
            return Ok(found);
        };
        host.control(control, descriptor::set_configuration(config.value), &[]).map_err(|_| "the device would not take its configuration")?;
        found.stick = Some(Stick { interface: interface.number, out, inward });
        return Ok(found);
    }
    found.problem = Some(match found.class {
        descriptor::CLASS_HID => "an input device without the boot protocol: not driven on this controller yet",
        _ => "a class not driven on this controller",
    });
    Ok(found)
}

/// The boot keyboards and mice of a configuration (`device::boot_functions`
/// without its report-protocol devices, which need their descriptors
/// read and lent - not done on these controllers yet).
pub fn boot(config: &Configuration) -> [Option<(Kind, descriptor::Interface)>; 2] {
    let mut found = device::boot_functions(config);
    for f in found.iter_mut() {
        if matches!(f, Some((Kind::Report, _))) {
            *f = None;
        }
    }
    found
}

/// The largest packet of an endpoint descriptor's wMaxPacketSize: its
/// low 11 bits (the high ones are extra transactions a microframe).
pub const fn packet_of(w_max_packet: u16) -> u16 {
    w_max_packet & 0x7FF
}
