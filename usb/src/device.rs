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
//! A device that has none of these keeps its slot and address (it
//! answers, and can be told about), but nothing more: the caller may
//! give the slot back.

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
}

/// A network adapter, set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Network {
    pub ecm: crate::net::Ecm,
    /// An NCM adapter's blocks, as agreed (usbnet-2); None for ECM.
    pub ntb: Option<crate::net::NtbLayout>,
    pub out_dci: u8,
    pub in_dci: u8,
    /// Its notification endpoint's DCI; 0 if it has none.
    pub notify_dci: u8,
    pub address: [u8; 6],
}

impl Network {
    /// The most bytes one send takes: a frame (ECM) or a block (NCM).
    pub fn out_max(&self) -> usize {
        self.ntb.map_or(crate::net::FRAME_MAX, |ntb| usize::from(ntb.out_max))
    }

    /// Whether a send of `length` bytes is followed by a zero-length
    /// packet (ECM120 3.3.1; NCM10 3.8.2: not a block of the largest size).
    pub fn zero_length_after(&self, length: usize) -> bool {
        let packet = self.ecm.bulk_out.1;
        match self.ntb {
            None => crate::net::zero_length_after(length, packet),
            Some(ntb) => crate::net::ntb_zero_length_after(length, packet, ntb.out_max),
        }
    }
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
    // A network adapter (usbnet-1): in this configuration, or - an
    // adapter with several, RNDIS's first, as QEMU's usb-net and many
    // phones have - in another. NCM is taken before ECM where a device
    // offers both (usbnet-2): it moves more frames a transfer.
    let mut ecm = crate::net::ecm(controller.control_data(n));
    for index in 1..device.configurations.min(NETWORK_CONFIGURATIONS) {
        if network_rank(&ecm) == 3 {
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
    };
    if device.class == descriptor::CLASS_HUB || attached.class == descriptor::CLASS_HUB {
        let status = config.interfaces.iter().flatten().find(|i| i.class == descriptor::CLASS_HUB).and_then(|i| i.interrupt_in);
        (attached.hub_ports, attached.hub_status) = set_up_hub(controller, slot, config.value, status, (speed, route))?;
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
    let wanted = boot_functions(&config);
    if wanted.iter().all(Option::is_none) {
        if let Some(interface) = storage_interface(&config) {
            match set_up_storage(controller, slot, config.value, &interface) {
                Ok(storage) => attached.storage = Some(storage),
                Err(why) => attached.storage_problem = Some(why),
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
/// ECM one, then one refused (so the log says why), then none.
fn network_rank(found: &Option<Result<crate::net::Ecm, crate::net::Refusal>>) -> u8 {
    match found {
        Some(Ok(e)) if matches!(e.protocol, crate::net::Protocol::Ncm { .. }) => 3,
        Some(Ok(_)) => 2,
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
    const ADDRESS_STRING: u16 = 2 + 12 * 2;
    let n = controller
        .control(slot, descriptor::get_string(ecm.address_string, ADDRESS_STRING), &[])
        .map_err(|_| "the adapter would not give its address")?;
    let address = crate::net::address(controller.control_data(n)).map_err(crate::net::BadAddress::describe)?;
    controller
        .control(slot, descriptor::set_configuration(ecm.configuration), &[])
        .map_err(|_| "the device would not take its configuration")?;
    let (out_dci, in_dci, notify_dci) = controller.configure_bulk_and_notify(slot, ecm.bulk_out, ecm.bulk_in, ecm.notify)?;
    let ntb = match ecm.protocol {
        crate::net::Protocol::Ecm => None,
        crate::net::Protocol::Ncm { capabilities } => Some(set_up_ntb(controller, slot, ecm.control, capabilities)?),
    };
    controller
        .control(slot, descriptor::set_interface(ecm.data, ecm.alternate), &[])
        .map_err(|_| "the adapter would not turn its data interface on")?;
    let _ = controller.control(slot, descriptor::class_to_interface(crate::net::SET_ETHERNET_PACKET_FILTER, crate::net::FILTER, ecm.control), &[]);
    controller.queue_in(slot, in_dci, crate::net::PIECE)?;
    if let Some((_, packet, _)) = ecm.notify {
        controller.queue_in(slot, notify_dci, usize::from(packet & 0x7FF).min(REPORT_MAX))?;
    }
    Ok(Network { ecm, ntb, out_dci, in_dci, notify_dci, address })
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
fn set_up_hub<B: Bus>(
    controller: &mut Controller<B>,
    slot: u8,
    configuration: u8,
    status: Option<(u8, u16, u8)>,
    (speed, route): (Speed, u32),
) -> Result<(u8, u8), &'static str> {
    controller
        .control(slot, descriptor::set_configuration(configuration), &[])
        .map_err(|_| "the hub would not take its configuration")?;
    let superspeed = matches!(speed, Speed::Super);
    let asked = if superspeed { descriptor::get_ss_hub_descriptor(12) } else { descriptor::get_hub_descriptor(9) };
    let n = controller.control(slot, asked, &[]).map_err(|_| "the hub would not give its descriptor")?;
    let (ports, power_on) = descriptor::hub(controller.control_data(n)).ok_or("the hub descriptor is not one")?;
    let ports = ports.min(15);
    if superspeed {
        controller
            .control(slot, descriptor::set_hub_depth(descriptor::tiers(route)), &[])
            .map_err(|_| "the USB 3 hub would not take its depth")?;
    }
    controller.make_hub(slot, ports)?;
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
    // A slower device behind a high-speed hub goes through the hub's
    // translator; behind a full-speed hub (QEMU's) it needs none.
    let translator = (matches!(hub.speed, Speed::High) && matches!(speed, Speed::Low | Speed::Full)).then_some((hub.slot, port));
    let slot = controller.enable_slot()?;
    match set_up(controller, slot, (hub.port, route, translator), speed) {
        Ok(attached) => Ok(attached),
        Err(why) => {
            controller.disable_slot(slot);
            Err(why)
        }
    }
}
