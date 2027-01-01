//! Enumeration: from a device on a port to one in use.
//!
//! What `attach` does, in order (the module comment of `lib.rs` says
//! why each step is there):
//!
//!   1. reset the port if it is not enabled (a USB 2 port); a USB 3 port
//!      has enabled itself;
//!   2. a slot, and an address, with endpoint 0's packet size guessed
//!      from the speed;
//!   3. the device descriptor's first 8 bytes - all a guessed packet
//!      size is sure to allow - for the real packet size; then all 18;
//!   4. the configuration: first its 9 bytes for its length, then all
//!      of it;
//!   5. for each keyboard or mouse interface that speaks the boot
//!      protocol: its interrupt IN endpoint;
//!   6. the configuration chosen, the endpoints set up, each interface
//!      put in the boot protocol and told to report only changes;
//!   7. each endpoint asked for its first report.
//!
//! A device with neither but with a mass storage interface (SCSI over
//! the Bulk-Only Transport: every USB stick) is configured instead with
//! its two bulk endpoints; `storage::Storage::start`, in the stick's
//! class driver, asks it what it is (K78).
//!
//! A device with none of those but with a speaker (USB Audio Class 1,
//! K240: an AudioStreaming setting that plays PCM) is configured, its
//! streaming interface put in that setting, its rate set where it may
//! be, and its isochronous endpoint configured; its class driver,
//! `usbaudio`, sends the packets.
//!
//! A microphone (usb-mic-1: an AudioStreaming setting that records PCM
//! on an isochronous IN endpoint) is set up beside a speaker, or alone:
//! configured, its rate chosen (UAC2: asked of its clock, and set if the
//! clock is its own), its endpoint configured. Its streaming interface
//! stays in alternate 0 - no bandwidth used - until usbaudio records
//! (`mic::Listener`, `listen`).
//!
//! A device that has none of these keeps its slot and address (it
//! answers, and can be told about), but nothing more: the caller may
//! give the slot back.

use crate::audio::{self, Speaker};
use crate::descriptor::{self, Configuration, Interface};
use crate::storage::Pipes;
use crate::xhci::{Bus, Controller, Speed};

/// What a function of a device is, as this driver uses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Keyboard,
    Mouse,
    /// Any other HID interface with an interrupt IN endpoint: in the
    /// report protocol, its reports described by its report descriptor
    /// (a tablet, a touchscreen, a mouse without the boot protocol) -
    /// which the class driver reads and decides about.
    Report,
}

/// A keyboard or a mouse inside a device: its interface and the
/// endpoint its reports come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Function {
    pub kind: Kind,
    pub interface: u8,
    pub dci: u8,
    pub packet: u16,
    /// `Kind::Report`'s report descriptor's length (at most
    /// `REPORT_DESCRIPTOR_MAX`); 0 for the others.
    pub report_length: u16,
}

/// A device, attached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attached {
    pub slot: u8,
    /// The root port it is under: its own, or its hub's (K2).
    pub port: u8,
    /// Its route string below that port: a nibble per hub, 0 on the
    /// root port itself.
    pub route: u32,
    /// A hub: its number of ports, all powered. Its devices are
    /// enumerated one by one with `attach_below`.
    pub hub_ports: u8,
    /// A hub's status-change endpoint (its DCI), asked for a report: a
    /// bit per port whose state changed - a device plugged in or taken
    /// out after the hub was enumerated (K2). 0: the hub has none.
    pub hub_status: u8,
    pub speed: Speed,
    pub vendor: u16,
    pub product: u16,
    /// The first interface's class, for saying what a device is that is
    /// not driven.
    pub class: u8,
    pub functions: [Option<Function>; 2],
    /// A USB stick: configured, its bulk endpoints ready. Started - asked
    /// its names and size - by its class driver (`storage::Storage`),
    /// which is another program than this one (K78).
    pub storage: Option<Pipes>,
    /// A mass storage device that is not driven: why.
    pub storage_problem: Option<&'static str>,
    /// A serial adapter (`serial`): configured, set to 115200 8N1, its
    /// bulk endpoints ready - for `usbserial`, the class driver. Its kind
    /// and its bulk IN packet size with it.
    pub serial: Option<(Pipes, crate::serial::Flavour, u16)>,
    /// A network adapter (CDC-ECM, `net`; usbnet-1): configured, its data
    /// interface in the setting with the bulk endpoints, its address read
    /// and checked, its bulk IN (and notifications) asked for their first
    /// piece - for `usbnet`, the class driver.
    pub network: Option<Network>,
    /// A Bluetooth radio (K219): configured, its event endpoint asked
    /// for its first packet. Driven by `usbbt`.
    pub radio: Option<Radio>,
    /// A speaker (K240): set up, its endpoint ready for packets. Played
    /// to by its class driver, `usbaudio`.
    pub speaker: Option<Playing>,
    /// A speaker that is not driven: why.
    pub speaker_problem: Option<&'static str>,
    /// A microphone (usb-mic-1): set up, its endpoint configured, its
    /// streaming interface left in alternate 0 until it records.
    pub microphone: Option<Microphone>,
    /// A microphone that is not driven: why.
    pub microphone_problem: Option<&'static str>,
}

/// A microphone, set up (usb-mic-1): its setting, its endpoint's DCI,
/// the rate chosen, and the bytes asked for in each packet
/// (`audio::record_packet`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Microphone {
    pub setting: Speaker,
    pub dci: u8,
    pub rate: u32,
    pub packet: usize,
}

/// A Bluetooth radio's interface, its event endpoint (interrupt IN) and
/// its ACL endpoints (bulk IN and OUT; bt-3): HCI commands go to the
/// interface as class requests, events come from the interrupt endpoint,
/// ACL data both ways on the bulk ones (Core, volume 4, part B, 2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Radio {
    pub interface: u8,
    pub dci: u8,
    pub packet: u16,
    pub acl_in_dci: u8,
    pub acl_out_dci: u8,
    pub acl_out_packet: u16,
}

/// A network adapter, set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Network {
    /// Its slot (usbnet-3: RNDIS's messages are fetched by it).
    pub slot: u8,
    pub ecm: crate::net::Ecm,
    /// How its frames go: ECM's, NCM's blocks as agreed (usbnet-2), or
    /// RNDIS's packets (usbnet-3).
    pub framing: crate::net::Framing,
    pub out_dci: u8,
    pub in_dci: u8,
    /// Its notification endpoint's DCI; 0 if it has none.
    pub notify_dci: u8,
    pub address: [u8; 6],
}

impl Network {
    /// The most bytes one send takes: a frame (ECM) or a block (NCM).
    pub fn out_max(&self) -> usize {
        match self.framing {
            crate::net::Framing::Ecm => crate::net::FRAME_MAX,
            crate::net::Framing::Ncm(ntb) => usize::from(ntb.out_max),
            crate::net::Framing::Rndis => crate::rndis::OUT_MAX,
        }
    }

    /// Whether a send of `length` bytes is followed by a zero-length
    /// packet (ECM120 3.3.1; NCM10 3.8.2: not a block of the largest size).
    pub fn zero_length_after(&self, length: usize) -> bool {
        let packet = self.ecm.bulk_out.1;
        match self.framing {
            // RNDIS's messages never fill their last packet (packet_out
            // pads them inside), so this is false for them.
            crate::net::Framing::Ecm | crate::net::Framing::Rndis => crate::net::zero_length_after(length, packet),
            crate::net::Framing::Ncm(ntb) => crate::net::ntb_zero_length_after(length, packet, ntb.out_max),
        }
    }
}

/// A speaker, set up: its setting, its endpoint's DCI, the rate set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Playing {
    pub speaker: Speaker,
    pub dci: u8,
    pub rate: u32,
    /// Its feedback endpoint's DCI (k240-feedback-1), 0 if none.
    pub feedback_dci: u8,
}

impl Attached {
    pub fn function(&self, dci: u8) -> Option<Function> {
        self.functions.iter().flatten().find(|f| f.dci == dci).copied()
    }
}

/// The longest report descriptor asked for: one control transfer's page.
/// A device that says more is not driven (`hid::report::DESCRIPTOR_MAX`
/// is the same bound, on the reading side).
pub const REPORT_DESCRIPTOR_MAX: u16 = 4096;

/// `function`'s report descriptor, asked of the device again: what the
/// class driver is given. Only a `Kind::Report` function has one.
pub fn report_descriptor<'c, B: Bus>(controller: &'c mut Controller<B>, slot: u8, function: &Function) -> Result<&'c [u8], &'static str> {
    if function.kind != Kind::Report || function.report_length == 0 || function.report_length > REPORT_DESCRIPTOR_MAX {
        return Err("no report descriptor");
    }
    let n = controller
        .control(slot, descriptor::get_report_descriptor(function.interface, function.report_length), &[])
        .map_err(|_| "the device would not give its report descriptor")?;
    Ok(controller.control_data(n.min(usize::from(function.report_length))))
}

/// The most a report is asked for: a boot keyboard's is 8 bytes, a
/// mouse's 3 or 4; a device may say its endpoint moves more.
pub const REPORT_MAX: usize = 64;

/// Enumerates the device on `port`; see the module comment. Every stick
/// is configured (K78: each has its class driver's buffer, not one of
/// the controller's).
pub fn attach<B: Bus>(controller: &mut Controller<B>, port: u8) -> Result<Attached, &'static str> {
    let status = controller.port_status(port);
    if !status.connected {
        return Err("nothing on the port");
    }
    let speed = if status.enabled { status.speed } else { controller.reset_port(port)? };
    controller.port_seen(port);
    let slot = controller.enable_slot()?;
    match set_up(controller, slot, (port, 0, None), speed) {
        Ok(attached) => Ok(attached),
        Err(why) => {
            controller.disable_slot(slot);
            Err(why)
        }
    }
}

/// Where a device is: its root port, its route below it, and the
/// transaction translator it goes through (a low- or full-speed device
/// behind a high-speed hub).
type Place = (u8, u32, Option<(u8, u8)>);

fn set_up<B: Bus>(controller: &mut Controller<B>, slot: u8, place: Place, speed: Speed) -> Result<Attached, &'static str> {
    let (port, route, translator) = place;
    controller.address_device_behind(slot, port, route, translator, speed)?;

    let read = |controller: &mut Controller<B>, kind: u8, length: u16| -> Result<usize, &'static str> {
        controller.control(slot, descriptor::get_descriptor(kind, length), &[]).map_err(|_| "the device would not give a descriptor")
    };
    // The real packet size of endpoint 0 (USB 3: always 512).
    if read(controller, descriptor::DEVICE, 8)? < 8 {
        return Err("the device descriptor is too short");
    }
    let packet0 = controller.control_data(8)[7];
    if !matches!(speed, Speed::Super) {
        if !matches!(packet0, 8 | 16 | 32 | 64) {
            return Err("the device's endpoint 0 packet size is not one USB allows");
        }
        controller.set_ep0_packet(slot, u16::from(packet0))?;
    }
    let n = read(controller, descriptor::DEVICE, 18)?;
    let device = descriptor::device(controller.control_data(n)).ok_or("the device descriptor is not one")?;

    let n = read(controller, descriptor::CONFIGURATION, 9)?;
    let total = descriptor::configuration_length(controller.control_data(n)).ok_or("the configuration descriptor is not one")?;
    let n = read(controller, descriptor::CONFIGURATION, total.min(4096))?;
    let config = descriptor::configuration(controller.control_data(n)).ok_or("the configuration descriptor is not one")?;
    // Read from the same bytes, before the next request overwrites them.
    let found_speaker = audio::speaker(controller.control_data(n));
    let found_microphone = audio::microphone(controller.control_data(n));
    // A high-speed hub that says it has a translator per port (its
    // device protocol 2) and the interface setting that turns them on
    // (usb-tt-1; USB 2.0, 11.23.1).
    let multi_tt = (matches!(speed, Speed::High) && device.protocol == descriptor::HUB_MULTI_TT)
        .then(|| descriptor::multi_tt_interface(controller.control_data(n)))
        .flatten();
    // A network adapter (usbnet-1): in this configuration, or - an
    // adapter with several, RNDIS's first, as QEMU's usb-net and many
    // phones have - in another. NCM is taken before ECM where a device
    // offers both (usbnet-2): it moves more frames a transfer; RNDIS
    // only where neither is offered (usbnet-3: `crate::rndis`).
    let mut ecm = crate::net::ecm(controller.control_data(n));
    for index in 1..device.configurations.min(NETWORK_CONFIGURATIONS) {
        if network_rank(&ecm) == 4 {
            break;
        }
        let other = other_configuration(controller, slot, index).and_then(|n| crate::net::ecm(controller.control_data(n)));
        if network_rank(&other) > network_rank(&ecm) {
            ecm = other;
        }
    }

    let mut attached = Attached {
        slot,
        port,
        route,
        hub_ports: 0,
        hub_status: 0,
        speed,
        vendor: device.vendor,
        product: device.product,
        class: config.interfaces[0].map_or(device.class, |i| i.class),
        functions: [None; 2],
        storage: None,
        storage_problem: None,
        serial: None,
        network: None,
        radio: None,
        speaker: None,
        speaker_problem: None,
        microphone: None,
        microphone_problem: None,
    };
    if device.class == descriptor::CLASS_HUB || attached.class == descriptor::CLASS_HUB {
        let status = config.interfaces.iter().flatten().find(|i| i.class == descriptor::CLASS_HUB).and_then(|i| i.interrupt_in);
        (attached.hub_ports, attached.hub_status) = set_up_hub(controller, slot, (config.value, multi_tt), status, (speed, route))?;
        return Ok(attached);
    }
    if let Some(found) = ecm {
        // A network adapter: set up here, as a stick is, and handed to
        // `usbnet`. One that is refused - its descriptors or its address
        // not what ECM says - is not driven, and the log says why.
        attached.class = crate::net::CLASS_CDC;
        match found.map_err(crate::net::Refusal::describe).and_then(|ecm| set_up_network(controller, slot, ecm)) {
            Ok(network) => attached.network = Some(network),
            Err(why) => attached.storage_problem = Some(why),
        }
        return Ok(attached);
    }
    if let Some(found) = crate::serial::adapter(device.vendor, device.product, &config) {
        // A serial adapter: set up here, as a stick is, and handed to
        // `usbserial`. One that will not be set up is not driven.
        match set_up_serial(controller, slot, config.value, &found) {
            Ok(serial) => attached.serial = Some(serial),
            Err(why) => attached.storage_problem = Some(why),
        }
        return Ok(attached);
    }
    let mut wanted = boot_functions(&config);
    // A headset's or a microphone's buttons (usb-mic-1): most USB
    // headsets have a HID interface beside their audio ones - volume,
    // mute - in the report protocol. Taken as HID, the device's sound
    // was not driven at all; its audio comes first, and the buttons are
    // not driven (one class driver has a device). A boot keyboard or
    // mouse is still taken as one.
    let audio = found_speaker.is_some() || found_microphone.is_some();
    if audio && wanted.iter().flatten().all(|(kind, _)| *kind == Kind::Report) {
        wanted = [None; 2];
    }
    if wanted.iter().all(Option::is_none) {
        if let Some(interface) = storage_interface(&config) {
            match set_up_storage(controller, slot, config.value, &interface) {
                Ok(storage) => attached.storage = Some(storage),
                Err(why) => attached.storage_problem = Some(why),
            }
        } else if let Some(interface) = bluetooth_interface(&config) {
            // A radio that will not be set up is not driven, and the log
            // says why (as a stick's problem is said).
            match set_up_radio(controller, slot, config.value, &interface) {
                Ok(radio) => attached.radio = Some(radio),
                Err(why) => attached.storage_problem = Some(why),
            }
        } else if audio {
            // Configured once, for both a headset's speaker and its
            // microphone (usb-mic-1).
            if controller.control(slot, descriptor::set_configuration(config.value), &[]).is_err() {
                attached.speaker_problem = Some("the device would not take its configuration");
                return Ok(attached);
            }
            if let Some(speaker) = found_speaker {
                match set_up_speaker(controller, slot, speaker, speed) {
                    Ok(playing) => attached.speaker = Some(playing),
                    Err(why) => attached.speaker_problem = Some(why),
                }
            }
            if let Some(microphone) = found_microphone {
                match set_up_microphone(controller, slot, microphone, speed, attached.speaker.as_ref()) {
                    Ok(set_up) => attached.microphone = Some(set_up),
                    Err(why) => attached.microphone_problem = Some(why),
                }
            }
        }
        return Ok(attached); // nothing else here this driver uses
    }

    controller
        .control(slot, descriptor::set_configuration(config.value), &[])
        .map_err(|_| "the device would not take its configuration")?;
    let mut endpoints = [(0u8, 0u16, 0u8); 2];
    let mut count = 0;
    for (kind, interface) in wanted.iter().flatten() {
        endpoints[count] = interface.interrupt_in.expect("boot_functions takes only interfaces with one");
        let _ = kind;
        count += 1;
    }
    let dcis = controller.configure_interrupt_in(slot, &endpoints[..count])?;
    for (n, (kind, interface)) in wanted.iter().flatten().enumerate() {
        // A report-protocol device stays in it (its default once
        // configured); the boot ones are switched to the boot protocol.
        if *kind != Kind::Report {
            controller
                .control(slot, descriptor::set_boot_protocol(interface.number), &[])
                .map_err(|_| "the device would not switch to the boot protocol")?;
        }
        // Some devices refuse SET_IDLE (a stall); they report as they
        // please, which is fine.
        let _ = controller.control(slot, descriptor::set_idle(interface.number), &[]);
        let packet = endpoints[n].1 & 0x7FF;
        let report_length = if *kind == Kind::Report { interface.report_length } else { 0 };
        attached.functions[n] = Some(Function { kind: *kind, interface: interface.number, dci: dcis[n], packet, report_length });
        controller.queue_in(slot, dcis[n], usize::from(packet).min(REPORT_MAX))?;
    }
    Ok(attached)
}

/// The keyboards and mice in a configuration that speak the boot
/// protocol and have an interrupt IN endpoint - and, after them, any
/// other HID interface with one whose report descriptor is no longer
/// than `REPORT_DESCRIPTOR_MAX` (`Kind::Report`): at most two.
pub fn boot_functions(config: &Configuration) -> [Option<(Kind, descriptor::Interface)>; 2] {
    let mut found = [None; 2];
    let mut count = 0;
    let hid = |i: &&descriptor::Interface| i.class == descriptor::CLASS_HID && i.interrupt_in.is_some();
    let boot = |i: &descriptor::Interface| match (i.subclass, i.protocol) {
        (descriptor::HID_BOOT, descriptor::HID_KEYBOARD) => Some(Kind::Keyboard),
        (descriptor::HID_BOOT, descriptor::HID_MOUSE) => Some(Kind::Mouse),
        _ => None,
    };
    let boots = config.interfaces.iter().flatten().filter(hid).filter_map(|i| boot(i).map(|kind| (kind, *i)));
    let reports = config
        .interfaces
        .iter()
        .flatten()
        .filter(hid)
        .filter(|i| boot(i).is_none() && (1..=REPORT_DESCRIPTOR_MAX).contains(&i.report_length))
        .map(|i| (Kind::Report, *i));
    for function in boots.chain(reports) {
        if count < found.len() {
            found[count] = Some(function);
            count += 1;
        }
    }
    found
}

/// The interface of a Bluetooth radio: wireless, RF, Bluetooth, with
/// its event endpoint. (Interface 0, by the Bluetooth specification;
/// interface 1 is the isochronous audio, not used.)
pub fn bluetooth_interface(config: &Configuration) -> Option<Interface> {
    config.interfaces.iter().flatten().copied().find(|i| {
        (i.class, i.subclass, i.protocol) == (descriptor::CLASS_WIRELESS, descriptor::WIRELESS_RF, descriptor::RF_BLUETOOTH) && i.interrupt_in.is_some()
    })
}

/// Configures a radio - its event endpoint and its two ACL endpoints -
/// and asks the event endpoint for its first packet and the ACL bulk IN
/// for its first piece. A radio without both bulk endpoints is refused:
/// the specification gives every radio them, and without them nothing
/// but commands could be done.
fn set_up_radio<B: Bus>(controller: &mut Controller<B>, slot: u8, configuration: u8, interface: &Interface) -> Result<Radio, &'static str> {
    let events = interface.interrupt_in.ok_or("the radio has no event endpoint")?;
    let (Some(acl_in), Some(acl_out)) = (interface.bulk_in, interface.bulk_out) else {
        return Err("the radio has no ACL endpoints");
    };
    controller
        .control(slot, descriptor::set_configuration(configuration), &[])
        .map_err(|_| "the radio would not take its configuration")?;
    let (acl_out_dci, acl_in_dci, dci) = controller.configure_bulk_and_notify(slot, acl_out, acl_in, Some(events))?;
    let packet = events.1 & 0x7FF;
    controller.queue_in(slot, dci, usize::from(packet).min(REPORT_MAX))?;
    controller.queue_in(slot, acl_in_dci, crate::class::ACL_PIECE)?;
    Ok(Radio { interface: interface.number, dci, packet, acl_in_dci, acl_out_dci, acl_out_packet: acl_out.1 & 0x7FF })
}

/// The first interface that is a USB stick: mass storage, SCSI commands,
/// the Bulk-Only Transport, with a bulk endpoint each way.
pub fn storage_interface(config: &Configuration) -> Option<Interface> {
    config.interfaces.iter().flatten().copied().find(|i| {
        i.class == descriptor::CLASS_STORAGE
            && i.subclass == descriptor::STORAGE_SCSI
            && i.protocol == descriptor::STORAGE_BULK_ONLY
            && i.bulk_in.is_some()
            && i.bulk_out.is_some()
    })
}

fn set_up_storage<B: Bus>(controller: &mut Controller<B>, slot: u8, configuration: u8, interface: &Interface) -> Result<Pipes, &'static str> {
    let (Some(inward), Some(out)) = (interface.bulk_in, interface.bulk_out) else {
        return Err("no bulk endpoints");
    };
    controller
        .control(slot, descriptor::set_configuration(configuration), &[])
        .map_err(|_| "the device would not take its configuration")?;
    let (out_dci, in_dci) = controller.configure_bulk(slot, out, inward)?;
    Ok(Pipes { slot, interface: interface.number, out_dci, in_dci, out_address: out.0, in_address: inward.0 })
}

/// A serial adapter (`serial`): configured, its bulk endpoints set up,
/// and told 115200 8N1 with the requests `serial::setup` gives - the
/// class driver never names a control request.
fn set_up_serial<B: Bus>(controller: &mut Controller<B>, slot: u8, configuration: u8, found: &crate::serial::Found) -> Result<(Pipes, crate::serial::Flavour, u16), &'static str> {
    let interface = found.data;
    let (Some(inward), Some(out)) = (interface.bulk_in, interface.bulk_out) else {
        return Err("no bulk endpoints");
    };
    controller
        .control(slot, descriptor::set_configuration(configuration), &[])
        .map_err(|_| "the device would not take its configuration")?;
    let (out_dci, in_dci) = controller.configure_bulk(slot, out, inward)?;
    let coding = crate::serial::line_coding();
    for step in crate::serial::setup(found).into_iter().flatten() {
        controller.control(slot, step, &coding).map_err(|_| "the adapter would not take its line settings")?;
    }
    let pipes = Pipes { slot, interface: interface.number, out_dci, in_dci, out_address: out.0, in_address: inward.0 };
    Ok((pipes, found.flavour, inward.1 & 0x7FF))
}

/// Which of two adapters found is taken: a usable NCM one, then a usable
/// ECM one, then a usable RNDIS one, then one refused (so the log says
/// why), then none.
fn network_rank(found: &Option<Result<crate::net::Ecm, crate::net::Refusal>>) -> u8 {
    use crate::net::Protocol;
    match found {
        Some(Ok(e)) => match e.protocol {
            Protocol::Ncm { .. } => 4,
            Protocol::Ecm => 3,
            Protocol::Rndis => 2,
        },
        Some(Err(_)) => 1,
        None => 0,
    }
}

/// The most configurations looked through for a network adapter.
const NETWORK_CONFIGURATIONS: u8 = 4;

/// Configuration `index` (not the first) read whole into the control
/// data; its length, or None if it cannot be.
fn other_configuration<B: Bus>(controller: &mut Controller<B>, slot: u8, index: u8) -> Option<usize> {
    let n = controller.control(slot, descriptor::get_descriptor_at(descriptor::CONFIGURATION, index, 9), &[]).ok()?;
    let total = descriptor::configuration_length(controller.control_data(n))?;
    controller.control(slot, descriptor::get_descriptor_at(descriptor::CONFIGURATION, index, total.min(4096)), &[]).ok()
}

/// A network adapter (usbnet-1): its address read and checked first - an
/// adapter whose address is refused is not configured at all - then its
/// configuration chosen, its endpoints set up, its data interface put
/// in the setting with the bulk endpoints, its packet filter set (an
/// adapter that refuses keeps its own, which ECM says passes at least
/// what is sent to it and broadcasts), and the bulk IN and notification
/// endpoints asked for their first piece.
///
/// An NCM adapter (usbnet-2) is asked for its NTB parameters first,
/// while its data interface is still off (NCM10 6.2): checked
/// (`net::ntb_parameters`), then 16-bit blocks asked for if it offers
/// 32-bit ones too, and the largest block this driver takes set if its
/// own is larger. One that will not is not driven: it could send blocks
/// larger than the buffer.
fn set_up_network<B: Bus>(controller: &mut Controller<B>, slot: u8, ecm: crate::net::Ecm) -> Result<Network, &'static str> {
    if ecm.protocol == crate::net::Protocol::Rndis {
        return set_up_rndis(controller, slot, ecm);
    }
    const ADDRESS_STRING: u16 = 2 + 12 * 2;
    let n = controller
        .control(slot, descriptor::get_string(ecm.address_string, ADDRESS_STRING), &[])
        .map_err(|_| "the adapter would not give its address")?;
    let address = crate::net::address(controller.control_data(n)).map_err(crate::net::BadAddress::describe)?;
    controller
        .control(slot, descriptor::set_configuration(ecm.configuration), &[])
        .map_err(|_| "the device would not take its configuration")?;
    let (out_dci, in_dci, notify_dci) = controller.configure_bulk_and_notify(slot, ecm.bulk_out, ecm.bulk_in, ecm.notify)?;
    let framing = match ecm.protocol {
        crate::net::Protocol::Ncm { capabilities } => crate::net::Framing::Ncm(set_up_ntb(controller, slot, ecm.control, capabilities)?),
        crate::net::Protocol::Ecm | crate::net::Protocol::Rndis => crate::net::Framing::Ecm,
    };
    controller
        .control(slot, descriptor::set_interface(ecm.data, ecm.alternate), &[])
        .map_err(|_| "the adapter would not turn its data interface on")?;
    let _ = controller.control(slot, descriptor::class_to_interface(crate::net::SET_ETHERNET_PACKET_FILTER, crate::net::FILTER, ecm.control), &[]);
    controller.queue_in(slot, in_dci, crate::net::PIECE)?;
    if let Some((_, packet, _)) = ecm.notify {
        controller.queue_in(slot, notify_dci, usize::from(packet & 0x7FF).min(REPORT_MAX))?;
    }
    Ok(Network { slot, ecm, framing, out_dci, in_dci, notify_dci, address })
}

/// An RNDIS adapter (usbnet-3): configured, its endpoints set up (its
/// data interface has one setting: nothing to turn on), then initialized,
/// its address asked for and checked, its packet filter set - each
/// message's answer checked (`crate::rndis`: an allow-list), and a
/// device that will not, or whose answers are not ones taken, not driven.
fn set_up_rndis<B: Bus>(controller: &mut Controller<B>, slot: u8, ecm: crate::net::Ecm) -> Result<Network, &'static str> {
    use crate::rndis;
    controller
        .control(slot, descriptor::set_configuration(ecm.configuration), &[])
        .map_err(|_| "the device would not take its configuration")?;
    let (out_dci, in_dci, notify_dci) = controller.configure_bulk_and_notify(slot, ecm.bulk_out, ecm.bulk_in, ecm.notify)?;
    let n = rndis_call(controller, slot, ecm.control, &rndis::initialize(1), rndis::initialize_answer, 1)?;
    let _limits = rndis::initialized(controller.control_data(n)).map_err(crate::net::Refusal::describe)?;
    let n = rndis_call(controller, slot, ecm.control, &rndis::query_address(2), rndis::query_answer, 2)?;
    let address = rndis::queried_address(controller.control_data(n))?;
    // Without its filter an RNDIS device passes nothing (QEMU's does
    // not): one that refuses is not driven.
    let n = rndis_call(controller, slot, ecm.control, &rndis::set_filter(3), rndis::set_answer, 3)?;
    rndis::set_done(controller.control_data(n))?;
    controller.queue_in(slot, in_dci, crate::net::PIECE)?;
    if let Some((_, packet, _)) = ecm.notify {
        controller.queue_in(slot, notify_dci, usize::from(packet & 0x7FF).min(REPORT_MAX))?;
    }
    Ok(Network { slot, ecm, framing: crate::net::Framing::Rndis, out_dci, in_dci, notify_dci, address })
}

/// What an RNDIS adapter's waiting messages said (`rndis_responses`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RndisNews {
    /// The link's last state said, if any was.
    pub link: Option<bool>,
    /// Why it must be dropped, if it must.
    pub drop: Option<&'static str>,
}

/// The most messages fetched for one RESPONSE_AVAILABLE: a device that
/// keeps saying it has more is not let keep the bus busy.
const RNDIS_FETCHES: usize = 4;

/// An RNDIS adapter said, on its interrupt endpoint, that a message is
/// waiting (usbnet-3): the messages fetched (until it has none, at most
/// RNDIS_FETCHES), its keepalives answered, and what they said - only
/// what `rndis::said` takes. A device that halts or resets itself is to
/// be dropped; so is one that will not take a keepalive's answer.
pub fn rndis_responses<B: Bus>(controller: &mut Controller<B>, network: &Network) -> RndisNews {
    use crate::rndis::{self, Said};
    let (slot, control) = (network.slot, network.ecm.control);
    let mut news = RndisNews::default();
    for _ in 0..RNDIS_FETCHES {
        let Ok(n) = controller.control(slot, descriptor::class_from_interface(rndis::GET_ENCAPSULATED_RESPONSE, control, rndis::RESPONSE_MAX), &[]) else {
            news.drop = Some("it would not give its message");
            return news;
        };
        match rndis::said(controller.control_data(n)) {
            Said::Nothing if n < 8 => return news,
            Said::Nothing => {}
            Said::Link(up) => news.link = Some(up),
            Said::KeepAlive(request) => {
                let answer = rndis::keepalive_answer(request);
                let setup = descriptor::class_to_interface_data(rndis::SEND_ENCAPSULATED_COMMAND, control, answer.len() as u16);
                if controller.control(slot, setup, &answer).is_err() {
                    news.drop = Some("it would not take a keepalive's answer");
                    return news;
                }
            }
            Said::Drop(why) => {
                news.drop = Some(why);
                return news;
            }
        }
    }
    news
}

/// One RNDIS message sent, and its completion fetched (asked for again,
/// a little apart, while the device has none yet - or another message):
/// the completion's length, in the control data. A device that halts
/// or resets itself meanwhile is not driven.
fn rndis_call<B: Bus>(
    controller: &mut Controller<B>,
    slot: u8,
    control: u8,
    message: &[u8],
    sort: for<'a> fn(&'a [u8], u32) -> crate::rndis::Answer<'a>,
    request: u32,
) -> Result<usize, &'static str> {
    use crate::rndis::{self, Answer};
    controller
        .control(slot, descriptor::class_to_interface_data(rndis::SEND_ENCAPSULATED_COMMAND, control, message.len() as u16), message)
        .map_err(|_| "the adapter would not take an RNDIS message")?;
    for _ in 0..rndis::RESPONSE_TRIES {
        let n = controller
            .control(slot, descriptor::class_from_interface(rndis::GET_ENCAPSULATED_RESPONSE, control, rndis::RESPONSE_MAX), &[])
            .map_err(|_| "the adapter would not answer an RNDIS message")?;
        match sort(controller.control_data(n), request) {
            Answer::Completion(m) => return Ok(m.len()),
            Answer::Halted => return Err("it halted itself while being set up"),
            Answer::Again => controller.pause_for(rndis::RESPONSE_PAUSE),
        }
    }
    Err("the adapter did not answer an RNDIS message")
}

/// An NCM adapter's blocks agreed (usbnet-2): see `set_up_network`.
fn set_up_ntb<B: Bus>(controller: &mut Controller<B>, slot: u8, control: u8, capabilities: u8) -> Result<crate::net::NtbLayout, &'static str> {
    use crate::net;
    let n = controller
        .control(slot, descriptor::class_from_interface(net::GET_NTB_PARAMETERS, control, net::NTB_PARAMETERS_LENGTH), &[])
        .map_err(|_| "the adapter would not give its NTB parameters")?;
    let setup = net::ntb_parameters(controller.control_data(n), capabilities).map_err(net::Refusal::describe)?;
    if setup.set_format {
        controller
            .control(slot, descriptor::class_to_interface(net::SET_NTB_FORMAT, 0, control), &[])
            .map_err(|_| "the adapter would not take 16-bit NTBs")?;
    }
    if let Some((data, length)) = setup.input_size {
        controller
            .control(slot, descriptor::class_to_interface_data(net::SET_NTB_INPUT_SIZE, control, length), &data[..usize::from(length)])
            .map_err(|_| "the adapter would not take this driver's largest NTB")?;
    }
    Ok(setup.layout)
}

/// A speaker (K240): configured; its isochronous endpoint set up; its
/// streaming interface put in the setting chosen (`audio::speaker`) -
/// from alternate 0, which has no endpoint and uses no bandwidth; and
/// its rate set, if its endpoint takes that (a speaker of one rate need
/// not). Its rate: 48 kHz if it takes it (`Speaker::best_rate`).
///
/// UAC2 (k240-uac2-1): the rates are its clock's, asked once it is
/// configured - RANGE, or for a clock that answers none, CUR - and the
/// rate is set on the clock (CUR, four bytes) if the clock is
/// programmable, before the streaming setting is chosen.
///
/// The device is configured already (usb-mic-1: once, for a headset's
/// microphone too).
fn set_up_speaker<B: Bus>(controller: &mut Controller<B>, slot: u8, mut speaker: Speaker, speed: Speed) -> Result<Playing, &'static str> {
    let high_speed = matches!(speed, Speed::High | Speed::Super);
    if speaker.version == 1 && !speaker.fits(speaker.best_rate(), high_speed) {
        return Err("its largest packet does not hold an interval of its rate");
    }
    if speaker.version == 2 {
        let asked = controller.control(slot, audio::get_rate_range(speaker.clock, speaker.control_interface), &[]);
        let found = asked.is_ok_and(|n| audio::ranges(controller.control_data(n), &mut speaker))
            || controller
                .control(slot, audio::get_rate(speaker.clock, speaker.control_interface), &[])
                .is_ok_and(|n| audio::one_rate(controller.control_data(n), &mut speaker));
        if !found {
            return Err("its clock said no rate");
        }
        if !speaker.fits(speaker.best_rate(), high_speed) {
            return Err("its largest packet does not hold an interval of its rate");
        }
    }
    let rate = speaker.best_rate();
    if speaker.version == 2 && speaker.clock_programmable {
        controller
            .control(slot, audio::set_clock_rate(speaker.clock, speaker.control_interface), &rate.to_le_bytes())
            .map_err(|_| "its clock would not take its rate")?;
    }
    // Its feedback endpoint with it, if it has one (k240-feedback-1).
    let feedback = (speaker.feedback != 0).then_some((speaker.feedback, speaker.feedback_packet, speaker.feedback_interval));
    let (dci, feedback_dci) = controller.configure_isoch(slot, (speaker.endpoint, speaker.packet, speaker.interval), feedback)?;
    controller
        .control(slot, audio::set_interface(speaker.interface, speaker.alternate), &[])
        .map_err(|_| "the device would not take its streaming setting")?;
    if speaker.version == 1 && speaker.rate_control {
        controller
            .control(slot, audio::set_rate(speaker.endpoint), &audio::rate_bytes(rate))
            .map_err(|_| "the device would not take its rate")?;
    }
    Ok(Playing { speaker, dci, rate, feedback_dci })
}

/// A microphone (usb-mic-1), the device configured: its rate chosen -
/// 48 kHz if it takes it, else 44.1, else its highest
/// (`Speaker::best_rate`: the mixer's rate, so nothing is resampled
/// twice) - and its endpoint configured. Its streaming setting is chosen
/// only when it records (`listen`): alternate 0 until then, no
/// bandwidth used.
///
/// UAC2: its rates are its clock's, asked as a speaker's are. A
/// headset's microphone often runs from the speaker's clock: then it
/// records at the speaker's rate (the clock is set once, for both). Its
/// own clock, if
/// programmable, is set here.
fn set_up_microphone<B: Bus>(controller: &mut Controller<B>, slot: u8, mut microphone: Speaker, speed: Speed, speaker: Option<&Playing>) -> Result<Microphone, &'static str> {
    let high_speed = matches!(speed, Speed::High | Speed::Super);
    let shared = speaker.filter(|p| microphone.version == 2 && p.speaker.version == 2 && p.speaker.clock == microphone.clock);
    if microphone.version == 2 && shared.is_none() {
        let asked = controller.control(slot, audio::get_rate_range(microphone.clock, microphone.control_interface), &[]);
        let found = asked.is_ok_and(|n| audio::ranges(controller.control_data(n), &mut microphone))
            || controller
                .control(slot, audio::get_rate(microphone.clock, microphone.control_interface), &[])
                .is_ok_and(|n| audio::one_rate(controller.control_data(n), &mut microphone));
        if !found {
            return Err("its clock said no rate");
        }
    }
    let rate = match shared {
        Some(p) => p.rate,
        None => microphone.best_rate(),
    };
    if !microphone.fits(rate, high_speed) {
        return Err("its largest packet does not hold an interval of its rate");
    }
    if microphone.version == 2 && shared.is_none() && microphone.clock_programmable {
        controller
            .control(slot, audio::set_clock_rate(microphone.clock, microphone.control_interface), &rate.to_le_bytes())
            .map_err(|_| "its clock would not take its rate")?;
    }
    let packet = audio::record_packet(rate, microphone.interval_us(high_speed), microphone.frame_bytes(), microphone.packet);
    if audio::record_places(packet).is_none_or(|places| places < 4) {
        return Err("its packets are too long to be recorded here");
    }
    let dci = controller.configure_isoch_in(slot, microphone.endpoint, microphone.packet, microphone.interval)?;
    Ok(Microphone { setting: microphone, dci, rate, packet })
}

/// A microphone's streaming setting chosen to record (`on`) - its rate
/// then set on its endpoint, in UAC1, if the endpoint takes that (after
/// the setting, as the class has it: the endpoint is there only then)
/// - or alternate 0, which has no endpoint and uses no bandwidth
/// (usb-mic-1). A UAC2 microphone's clock was set when it was set up.
pub fn listen<B: Bus>(controller: &mut Controller<B>, slot: u8, microphone: &Microphone, on: bool) -> Result<(), &'static str> {
    let s = &microphone.setting;
    let alternate = if on { s.alternate } else { 0 };
    controller
        .control(slot, audio::set_interface(s.interface, alternate), &[])
        .map_err(|_| "the microphone would not take its streaming setting")?;
    if on && s.version == 1 && s.rate_control {
        controller
            .control(slot, audio::set_rate(s.endpoint), &audio::rate_bytes(microphone.rate))
            .map_err(|_| "the microphone would not take its rate")?;
    }
    Ok(())
}

/// A hub (K2, journal entry 260): configured, the controller told it is
/// one, and every port powered. Returns its number of ports, and its
/// status-change endpoint's DCI (0 if it has none), asked for its first
/// report. What is on the ports is enumerated by `attach_below`, a port
/// at a time.
///
/// A USB 3 hub - a SuperSpeed one, the USB 3 half of what is sold as a
/// USB 3 hub, whose USB 2 half is a hub of its own on the USB 2 root
/// port - has its own descriptor, is told its depth before its ports are
/// used, and has its own port status and change bits (K2).
///
/// A high-speed hub's translator (usb-tt-1): its think time goes in the
/// slot context; a multi-TT hub (`multi_tt`: the interface whose
/// alternate setting 1 is the multi-TT one) is switched to that
/// setting, and the controller told (MTT), as Linux's hub_configure
/// does. One that refuses the setting stays single-TT, as in Linux.
fn set_up_hub<B: Bus>(
    controller: &mut Controller<B>,
    slot: u8,
    (configuration, multi_tt): (u8, Option<u8>),
    status: Option<(u8, u16, u8)>,
    (speed, route): (Speed, u32),
) -> Result<(u8, u8), &'static str> {
    controller
        .control(slot, descriptor::set_configuration(configuration), &[])
        .map_err(|_| "the hub would not take its configuration")?;
    let superspeed = matches!(speed, Speed::Super);
    let asked = if superspeed { descriptor::get_ss_hub_descriptor(12) } else { descriptor::get_hub_descriptor(9) };
    let n = controller.control(slot, asked, &[]).map_err(|_| "the hub would not give its descriptor")?;
    let (ports, power_on, think_time) = descriptor::hub(controller.control_data(n)).ok_or("the hub descriptor is not one")?;
    let ports = ports.min(15);
    if superspeed {
        controller
            .control(slot, descriptor::set_hub_depth(descriptor::tiers(route)), &[])
            .map_err(|_| "the USB 3 hub would not take its depth")?;
    }
    // Before the controller is told: a multi-TT hub's other setting is
    // the one whose translators it is to schedule for (MTT). Only a
    // high-speed hub was given one (`set_up`).
    let multi_tt = match multi_tt {
        Some(interface) => controller.control(slot, descriptor::set_interface(interface, 1), &[]).is_ok(),
        None => false,
    };
    controller.make_hub(slot, ports, think_time, multi_tt)?;
    for port in 1..=ports {
        controller
            .control(slot, descriptor::hub_port_feature(true, port, descriptor::PORT_POWER), &[])
            .map_err(|_| "the hub would not power a port")?;
    }
    // Power on to power good: the hub says, in 2 ms units; at least
    // 100 ms more for a device to connect (USB 2.0, 7.1.7.3). Ticks are
    // 10 ms.
    controller.pause_for(u64::from(power_on) / 5 + 11);
    // The status-change endpoint (K2): a bitmap, bit N for port N (bit 0
    // the hub itself), sent whenever a port's state changes. Its first
    // report may name ports `attach_below` is about to enumerate anyway;
    // `hub_port_change` then finds nothing new.
    let dci = match status {
        Some(endpoint) => {
            let dci = controller.configure_interrupt_in(slot, &[endpoint])?[0];
            controller.queue_in(slot, dci, hub_bitmap_bytes(ports))?;
            dci
        }
        None => 0,
    };
    Ok((ports, dci))
}

/// The bytes of a hub's status-change bitmap: a bit for the hub and one
/// per port.
pub fn hub_bitmap_bytes(ports: u8) -> usize {
    usize::from(ports) / 8 + 1
}

/// What a hub's port is now, after its status-change bit was seen (K2):
/// whether a device is connected, and whether that changed since the
/// last look. The change bits are cleared, so the hub reports the port
/// again only when something new happens.
pub fn hub_port_change<B: Bus>(controller: &mut Controller<B>, hub: &Attached, port: u8) -> Result<(bool, bool), &'static str> {
    let (status, change) = hub_port_status(controller, hub.slot, port)?;
    // A USB 3 hub's port has no enable or suspend change (it would
    // refuse them), and three of its own (K2).
    let usb2 = [
        (0, descriptor::C_PORT_CONNECTION),
        (1, descriptor::C_PORT_ENABLE),
        (2, descriptor::C_PORT_SUSPEND),
        (3, descriptor::C_PORT_OVER_CURRENT),
        (4, descriptor::C_PORT_RESET),
    ];
    let usb3 = [
        (0, descriptor::C_PORT_CONNECTION),
        (3, descriptor::C_PORT_OVER_CURRENT),
        (4, descriptor::C_PORT_RESET),
        (5, descriptor::C_BH_PORT_RESET),
        (6, descriptor::C_PORT_LINK_STATE),
        (7, descriptor::C_PORT_CONFIG_ERROR),
    ];
    let bits: &[(u16, u16)] = if matches!(hub.speed, Speed::Super) { &usb3 } else { &usb2 };
    for &(bit, feature) in bits {
        if change & 1 << bit != 0 {
            let _ = controller.control(hub.slot, descriptor::hub_port_feature(false, port, feature), &[]);
        }
    }
    Ok((status & descriptor::PORT_CONNECTED != 0, change & 1 != 0))
}

/// Suspends the device on port `port` of `hub` (hub-suspend-1, K83): a
/// USB 2 hub's port by PORT_SUSPEND, a USB 3 hub's link put into U3.
/// Only when a device is there, the port enabled and not suspended
/// already (on USB 3: its link in U0). Whether the hub then says it is
/// suspended. Its change bits are not touched: the hub's own report
/// says a resume or an unplugging.
pub fn suspend_below<B: Bus>(controller: &mut Controller<B>, hub: &Attached, port: u8) -> Result<bool, &'static str> {
    let usb3 = matches!(hub.speed, Speed::Super);
    let suspended = |status: u16| {
        if usb3 {
            (status & descriptor::PORT_LINK_MASK) >> descriptor::PORT_LINK_SHIFT == crate::suspend::U3 as u16
        } else {
            status & descriptor::PORT_SUSPENDED != 0
        }
    };
    let (status, _) = hub_port_status(controller, hub.slot, port)?;
    let in_u0 = !usb3 || status & descriptor::PORT_LINK_MASK == 0;
    if status & descriptor::PORT_CONNECTED == 0 || status & descriptor::PORT_ENABLED == 0 || suspended(status) || !in_u0 {
        return Ok(false);
    }
    let request = if usb3 {
        descriptor::hub_port_link_state(port, crate::suspend::U3 as u8)
    } else {
        descriptor::hub_port_feature(true, port, descriptor::PORT_SUSPEND)
    };
    controller.control(hub.slot, request, &[]).map_err(|_| "the hub would not suspend the port")?;
    Ok(suspended(hub_port_status(controller, hub.slot, port)?.0))
}

/// The status of a hub's port: (status, what changed).
fn hub_port_status<B: Bus>(controller: &mut Controller<B>, hub: u8, port: u8) -> Result<(u16, u16), &'static str> {
    let n = controller.control(hub, descriptor::hub_port_status(port), &[]).map_err(|_| "the hub would not say how a port is")?;
    let data = controller.control_data(n);
    if data.len() < 4 {
        return Err("the hub's port status is short");
    }
    Ok((u16::from_le_bytes([data[0], data[1]]), u16::from_le_bytes([data[2], data[3]])))
}

/// The transaction translator a device of `speed` on port `port` of a
/// hub (`hub_speed`, in `hub_slot`, itself going through
/// `hub_translator`) goes through, as the slot context's TT Hub Slot ID
/// and TT Port Number (xHCI 6.2.2): only a low- or full-speed device has
/// one. Behind a high-speed hub it is that hub's, on that port. Behind a
/// full- or low-speed hub it is the one that hub goes through, since a
/// full-speed hub is no translator: the split transactions are the
/// nearest high-speed hub's, on the port that hub's branch hangs from.
/// A full-speed hub straight on a root port has none, nor does
/// anything behind it (usb-hub-deep-1: before, a full-speed device
/// behind a full-speed hub behind a high-speed one was given none, and
/// a real controller would not have reached it).
pub fn translator_for(hub_speed: Speed, hub_slot: u8, port: u8, hub_translator: Option<(u8, u8)>, speed: Speed) -> Option<(u8, u8)> {
    if !matches!(speed, Speed::Low | Speed::Full) {
        return None;
    }
    match hub_speed {
        Speed::High => Some((hub_slot, port)),
        Speed::Low | Speed::Full => hub_translator,
        _ => None,
    }
}

/// Enumerates the device on port `port` of `hub` (from 1): the port is
/// reset through the hub, which enables it, then the device is set up as
/// one on a root port is - with its route string, and through the hub's
/// transaction translator if it is slower than a high-speed hub.
pub fn attach_below<B: Bus>(controller: &mut Controller<B>, hub: &Attached, port: u8) -> Result<Attached, &'static str> {
    let (status, _) = hub_port_status(controller, hub.slot, port)?;
    if status & descriptor::PORT_CONNECTED == 0 {
        return Err("nothing on the port");
    }
    let route = descriptor::route_below(hub.route, port).ok_or("hubs more than five deep")?;
    let _ = controller.control(hub.slot, descriptor::hub_port_feature(false, port, descriptor::C_PORT_CONNECTION), &[]);
    controller
        .control(hub.slot, descriptor::hub_port_feature(true, port, descriptor::PORT_RESET), &[])
        .map_err(|_| "the hub would not reset the port")?;
    // A reset lasts 10 to 20 ms; it is over when the port is enabled
    // and no longer in reset. At most half a second.
    let mut status = 0;
    for _ in 0..50 {
        controller.pause_for(1);
        status = hub_port_status(controller, hub.slot, port)?.0;
        if status & descriptor::PORT_IN_RESET == 0 && status & descriptor::PORT_ENABLED != 0 {
            break;
        }
    }
    if status & descriptor::PORT_ENABLED == 0 {
        return Err("the port did not enable after its reset");
    }
    let _ = controller.control(hub.slot, descriptor::hub_port_feature(false, port, descriptor::C_PORT_RESET), &[]);
    // 10 ms for the device to recover from the reset (USB 2.0, 7.1.7.5).
    controller.pause_for(2);
    // Behind a USB 3 hub, only SuperSpeed (its bit 9 is the port's
    // power, not low speed, K2); behind a USB 2 one, as its bits say.
    let speed = if matches!(hub.speed, Speed::Super) {
        Speed::Super
    } else if status & descriptor::PORT_LOW_SPEED != 0 {
        Speed::Low
    } else if status & descriptor::PORT_HIGH_SPEED != 0 {
        Speed::High
    } else {
        Speed::Full
    };
    // A slower device goes through the translator of the nearest
    // high-speed hub above it - its own hub's, or the one its full-speed
    // hub hangs from (usb-hub-deep-1).
    let translator = translator_for(hub.speed, hub.slot, port, controller.translator(hub.slot), speed);
    let slot = controller.enable_slot()?;
    match set_up(controller, slot, (hub.port, route, translator), speed) {
        Ok(attached) => Ok(attached),
        Err(why) => {
            controller.disable_slot(slot);
            Err(why)
        }
    }
}
