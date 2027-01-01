//! What a USB device says about itself: its descriptors, and the
//! standard requests that fetch them.
//!
//! The device descriptor (18 bytes) says who it is: its USB version,
//! endpoint 0's packet size, vendor and product. The configuration
//! descriptor comes with everything under it, one after another, each
//! with its length first and its kind second:
//!
//! ```text
//!   configuration (9): total length, its number
//!     interface (9): number, class, subclass, protocol
//!       (a class's own descriptors - HID's, say)
//!       endpoint (7): address (bit 7: IN), kind, packet size, interval
//!     interface ...
//! ```

use crate::xhci::Setup;

/// Descriptor kinds.
pub const DEVICE: u8 = 1;
pub const CONFIGURATION: u8 = 2;
pub const INTERFACE: u8 = 4;
pub const ENDPOINT: u8 = 5;
pub const STRING: u8 = 3;

/// Standard requests.
pub const GET_DESCRIPTOR: u8 = 6;
pub const SET_CONFIGURATION: u8 = 9;
pub const SET_INTERFACE: u8 = 11;
pub const CLEAR_FEATURE: u8 = 1;
/// CLEAR_FEATURE's feature for an endpoint: its halt (stall).
pub const ENDPOINT_HALT: u16 = 0;
/// Mass storage class request: the Bulk-Only Mass Storage Reset.
pub const BULK_ONLY_RESET: u8 = 0xFF;
/// HID class requests.
pub const HID_SET_IDLE: u8 = 0x0A;
pub const HID_SET_PROTOCOL: u8 = 0x0B;

/// Interface classes, as far as this driver cares.
pub const CLASS_HID: u8 = 3;
pub const CLASS_HUB: u8 = 9;
/// Wireless controllers (E0), radio frequency (01), Bluetooth (01): a
/// Bluetooth radio speaking HCI over USB (K219).
pub const CLASS_WIRELESS: u8 = 0xE0;
pub const WIRELESS_RF: u8 = 0x01;
pub const RF_BLUETOOTH: u8 = 0x01;
pub const CLASS_STORAGE: u8 = 8;
/// HID: the boot subclass, and its two protocols.
pub const HID_BOOT: u8 = 1;
/// The HID class descriptor (in the configuration, after its
/// interface), and the report descriptor it gives the length of.
pub const HID: u8 = 0x21;
pub const HID_REPORT: u8 = 0x22;
pub const HID_KEYBOARD: u8 = 1;
pub const HID_MOUSE: u8 = 2;
/// Mass storage: SCSI commands (the subclass), carried by the Bulk-Only
/// Transport (the protocol) - what every USB stick says it is.
pub const STORAGE_SCSI: u8 = 0x06;
pub const STORAGE_BULK_ONLY: u8 = 0x50;

/// "Give me descriptor `kind`, `length` bytes of it."
pub const fn get_descriptor(kind: u8, length: u16) -> Setup {
    Setup { request_type: 0x80, request: GET_DESCRIPTOR, value: (kind as u16) << 8, index: 0, length }
}

/// The `index`-th descriptor of `kind`: a device with several
/// configurations (an ECM adapter's is often its second, after RNDIS's;
/// usbnet-1).
pub const fn get_descriptor_at(kind: u8, index: u8, length: u16) -> Setup {
    Setup { request_type: 0x80, request: GET_DESCRIPTOR, value: (kind as u16) << 8 | index as u16, index: 0, length }
}

/// String descriptor `index`, in US English (0x0409) - the language
/// every device that has strings has.
pub const fn get_string(index: u8, length: u16) -> Setup {
    Setup { request_type: 0x80, request: GET_DESCRIPTOR, value: (STRING as u16) << 8 | index as u16, index: 0x0409, length }
}

/// Puts `interface` in its alternate setting `setting` (an ECM data
/// interface's setting 1: the one with the bulk endpoints).
pub const fn set_interface(interface: u8, setting: u8) -> Setup {
    Setup { request_type: 0x01, request: SET_INTERFACE, value: setting as u16, index: interface as u16, length: 0 }
}

/// A class request asking `interface` for `length` bytes (NCM's NTB
/// parameters; usbnet-2).
pub const fn class_from_interface(request: u8, interface: u8, length: u16) -> Setup {
    Setup { request_type: 0xA1, request, value: 0, index: interface as u16, length }
}

/// A class request giving `interface` `length` bytes (NCM's NTB input
/// size; usbnet-2).
pub const fn class_to_interface_data(request: u8, interface: u8, length: u16) -> Setup {
    Setup { request_type: 0x21, request, value: 0, index: interface as u16, length }
}

/// A class request with no data, to `interface` (ECM's packet filter).
pub const fn class_to_interface(request: u8, value: u16, interface: u8) -> Setup {
    Setup { request_type: 0x21, request, value, index: interface as u16, length: 0 }
}

pub const fn set_configuration(value: u8) -> Setup {
    Setup { request_type: 0x00, request: SET_CONFIGURATION, value: value as u16, index: 0, length: 0 }
}

/// HID: report in the boot protocol (0), not the report protocol.
pub const fn set_boot_protocol(interface: u8) -> Setup {
    Setup { request_type: 0x21, request: HID_SET_PROTOCOL, value: 0, index: interface as u16, length: 0 }
}

/// HID: the report descriptor of `interface`, `length` bytes (the HID
/// descriptor's wDescriptorLength) - asked of the interface, not the
/// device.
pub const fn get_report_descriptor(interface: u8, length: u16) -> Setup {
    Setup { request_type: 0x81, request: GET_DESCRIPTOR, value: (HID_REPORT as u16) << 8, index: interface as u16, length }
}

/// HID: report only when something changes (idle rate 0).
pub const fn set_idle(interface: u8) -> Setup {
    Setup { request_type: 0x21, request: HID_SET_IDLE, value: 0, index: interface as u16, length: 0 }
}

/// Hubs (K2, journal entry 260): the hub descriptor's kind, the class
/// requests to a hub's ports, and the port features they name (USB 2.0,
/// chapter 11.24).
pub const HUB_DESCRIPTOR: u8 = 0x29;
/// A USB 3 hub's descriptor (USB 3.2, 10.15.2.1): its own kind, 12 bytes,
/// the port count and power-on time where a USB 2 hub's are.
pub const SS_HUB_DESCRIPTOR: u8 = 0x2A;
/// SET_HUB_DEPTH (USB 3.2, 10.16.2.9): a USB 3 hub is told how many hubs
/// are above it before its ports are used - it reads its part of the
/// route string by it.
pub const SET_HUB_DEPTH: u8 = 12;
/// A USB 3 hub port's other change bits (USB 3.2, 10.16.2.6.2), cleared
/// as USB 2's are: its link state, a configuration error, a warm reset.
pub const C_PORT_LINK_STATE: u16 = 25;
pub const C_PORT_CONFIG_ERROR: u16 = 26;
pub const C_BH_PORT_RESET: u16 = 29;
pub const GET_STATUS: u8 = 0;
pub const SET_FEATURE: u8 = 3;
pub const PORT_RESET: u16 = 4;
/// Selective suspend below a hub (hub-suspend-1, K83): a USB 2 hub's
/// port suspended by SET_FEATURE(PORT_SUSPEND), and said so by its
/// status's bit 2; a USB 3 hub's link set by SET_FEATURE(PORT_LINK_STATE)
/// with the state in wIndex's high byte (USB 3.2, 10.16.2.10), and said
/// in its status's bits 8:5.
pub const PORT_SUSPEND: u16 = 2;
pub const PORT_LINK_STATE: u16 = 5;
pub const PORT_SUSPENDED: u16 = 1 << 2;
pub const PORT_LINK_SHIFT: u16 = 5;
pub const PORT_LINK_MASK: u16 = 0xF << PORT_LINK_SHIFT;
pub const PORT_POWER: u16 = 8;
pub const C_PORT_CONNECTION: u16 = 16;
/// The other change bits a hub port keeps (USB 2.0, 11.24.2.7.2): each
/// is cleared once seen, or the hub reports the port again and again.
pub const C_PORT_ENABLE: u16 = 17;
pub const C_PORT_SUSPEND: u16 = 18;
pub const C_PORT_OVER_CURRENT: u16 = 19;
pub const C_PORT_RESET: u16 = 20;
/// The bits of a hub port's status (wPortStatus).
pub const PORT_CONNECTED: u16 = 1 << 0;
pub const PORT_ENABLED: u16 = 1 << 1;
pub const PORT_IN_RESET: u16 = 1 << 4;
pub const PORT_LOW_SPEED: u16 = 1 << 9;
pub const PORT_HIGH_SPEED: u16 = 1 << 10;

/// "Give me your hub descriptor, `length` bytes of it" (a class request
/// to the device).
pub const fn get_hub_descriptor(length: u16) -> Setup {
    Setup { request_type: 0xA0, request: GET_DESCRIPTOR, value: (HUB_DESCRIPTOR as u16) << 8, index: 0, length }
}

/// A USB 3 hub's descriptor, `length` bytes of it (K2).
pub const fn get_ss_hub_descriptor(length: u16) -> Setup {
    Setup { request_type: 0xA0, request: GET_DESCRIPTOR, value: (SS_HUB_DESCRIPTOR as u16) << 8, index: 0, length }
}

/// "There are `depth` hubs above you" - 0 for one on a root port (K2).
pub const fn set_hub_depth(depth: u16) -> Setup {
    Setup { request_type: 0x20, request: SET_HUB_DEPTH, value: depth, index: 0, length: 0 }
}

/// How many hubs are above a device whose route string is `route`: a
/// nibble per tier.
pub fn tiers(route: u32) -> u16 {
    (0..5).take_while(|n| route >> (4 * n) & 0xF != 0).count() as u16
}

/// Sets (or clears) `feature` of the hub's port `port` (from 1).
pub const fn hub_port_feature(set: bool, port: u8, feature: u16) -> Setup {
    Setup { request_type: 0x23, request: if set { SET_FEATURE } else { CLEAR_FEATURE }, value: feature, index: port as u16, length: 0 }
}

/// A USB 3 hub's port `port`'s link put into `state` (U3: 3).
pub const fn hub_port_link_state(port: u8, state: u8) -> Setup {
    Setup { request_type: 0x23, request: SET_FEATURE, value: PORT_LINK_STATE, index: port as u16 | (state as u16) << 8, length: 0 }
}

/// The status of the hub's port `port`: four bytes, the status then
/// what changed.
pub const fn hub_port_status(port: u8) -> Setup {
    Setup { request_type: 0xA3, request: GET_STATUS, value: 0, index: port as u16, length: 4 }
}

/// A hub descriptor's port count, how long a port takes to power up
/// (in 2 ms units), and its transaction translator's think time: None if
/// it is not one.
///
/// The think time (usb-tt-1) is wHubCharacteristics' bits 6:5 (USB 2.0,
/// 11.23.2.1): how many full-speed bit times, 8 a step (0 = 8, 3 = 32),
/// the TT needs between two transactions it sends downstream. It is the
/// slot context's TTT as it stands (xHCI 6.2.2 has the same encoding),
/// and means something only for a high-speed hub; USB 3's descriptor
/// has those bits reserved, so it gives 0.
pub fn hub(bytes: &[u8]) -> Option<(u8, u8, u8)> {
    // USB 3's (K2) has the ports and power-on time where USB 2's has them.
    if bytes.len() < 7 || !matches!(bytes[1], HUB_DESCRIPTOR | SS_HUB_DESCRIPTOR) {
        return None;
    }
    let think_time = if bytes[1] == HUB_DESCRIPTOR { bytes[3] >> 5 & 0b11 } else { 0 };
    Some((bytes[2], bytes[5], think_time))
}

/// bDeviceProtocol of a high-speed hub with a transaction translator
/// per port (USB 2.0, 11.23.1): its interface's alternate setting 1, of
/// the same protocol, turns them on.
pub const HUB_MULTI_TT: u8 = 2;

/// The interface of a hub's configuration (`bytes`, the whole of it)
/// whose alternate setting 1 is the multi-TT one (class hub, protocol
/// 2; USB 2.0, 11.23.1), if it has one (usb-tt-1).
/// `configuration` skips alternate settings, so this reads them here.
pub fn multi_tt_interface(bytes: &[u8]) -> Option<u8> {
    let total = usize::from(configuration_length(bytes)?).min(bytes.len());
    let mut at = 0;
    while at + 2 <= total {
        let length = usize::from(bytes[at]);
        if length < 2 || at + length > total {
            return None;
        }
        let d = &bytes[at..at + length];
        if d[1] == INTERFACE && length >= 9 && d[3] == 1 && d[5] == CLASS_HUB && d[7] == HUB_MULTI_TT {
            return Some(d[2]);
        }
        at += length;
    }
    None
}

/// The route string of the device on port `port` of a hub whose own
/// route is `route`: a nibble per hub tier below the root port, the
/// first tier in the lowest (xHCI 8.9). A port above 15 is 15.
pub fn route_below(route: u32, port: u8) -> Option<u32> {
    let depth = (0..5).find(|tier| route >> (4 * tier) & 0xF == 0)?;
    Some(route | u32::from(port.min(15)) << (4 * depth))
}

/// "Endpoint `address` is no longer stalled": to the endpoint itself
/// (recipient 2), which also starts its packet sequence (DATA0/DATA1)
/// again.
pub const fn clear_halt(address: u8) -> Setup {
    Setup { request_type: 0x02, request: CLEAR_FEATURE, value: ENDPOINT_HALT, index: address as u16, length: 0 }
}

/// Mass storage: "forget the command you were in", to the interface.
pub const fn bulk_only_reset(interface: u8) -> Setup {
    Setup { request_type: 0x21, request: BULK_ONLY_RESET, value: 0, index: interface as u16, length: 0 }
}

/// The device descriptor's fields used here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Device {
    pub usb: u16,
    pub class: u8,
    /// bDeviceProtocol: for a hub (class 9), its transaction translators
    /// - 0 none (full speed), 1 one, 2 one per port, 3 a USB 3 hub.
    pub protocol: u8,
    /// Endpoint 0's packet size: bytes, or (USB 3) a power of two.
    pub packet0: u8,
    pub vendor: u16,
    pub product: u16,
    pub configurations: u8,
}

pub fn device(bytes: &[u8]) -> Option<Device> {
    if bytes.len() < 18 || bytes[1] != DEVICE {
        return None;
    }
    let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    Some(Device { usb: word(2), class: bytes[4], protocol: bytes[6], packet0: bytes[7], vendor: word(8), product: word(10), configurations: bytes[17] })
}

/// One interface of a configuration, and its first interrupt IN
/// endpoint and first bulk IN and OUT endpoints, if it has them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interface {
    pub number: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    /// (address, packet size, bInterval)
    pub interrupt_in: Option<(u8, u16, u8)>,
    /// (address, packet size)
    pub bulk_in: Option<(u8, u16)>,
    pub bulk_out: Option<(u8, u16)>,
    /// A HID interface's report descriptor's length, as its HID
    /// descriptor says (0: none said).
    pub report_length: u16,
}

/// A configuration: its number, and its interfaces (the first eight).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Configuration {
    pub value: u8,
    pub total: u16,
    pub interfaces: [Option<Interface>; 8],
}

/// The total length a configuration's first nine bytes give.
pub fn configuration_length(bytes: &[u8]) -> Option<u16> {
    (bytes.len() >= 9 && bytes[1] == CONFIGURATION).then(|| u16::from_le_bytes([bytes[2], bytes[3]]))
}

/// Walks a configuration and everything under it. A descriptor whose
/// length is 0 or runs past the end ends the walk - a device's mistake
/// must not become a loop or a read past the buffer.
pub fn configuration(bytes: &[u8]) -> Option<Configuration> {
    let total = configuration_length(bytes)?;
    // A total shorter than the configuration's own descriptor (9 bytes)
    // is refused: cut to it, byte 5 below was out of range, and the
    // driver panicked - again at every restart, for as long as the
    // device stayed plugged in (K197, found by `ci`'s fuzzing, entry
    // 162; journal entry 260).
    if total < 9 {
        return None;
    }
    let bytes = &bytes[..usize::from(total).min(bytes.len())];
    let mut config = Configuration { value: bytes[5], total, interfaces: [None; 8] };
    let mut current: Option<usize> = None;
    let mut count = 0;
    let mut at = 0;
    while at + 2 <= bytes.len() {
        let length = usize::from(bytes[at]);
        if length < 2 || at + length > bytes.len() {
            break;
        }
        let d = &bytes[at..at + length];
        match d[1] {
            INTERFACE if length >= 9 && count < config.interfaces.len() => {
                // An alternate setting (byte 3 non-zero) is not the
                // interface as configured: skipped.
                if d[3] == 0 {
                    config.interfaces[count] =
                        Some(Interface { number: d[2], class: d[5], subclass: d[6], protocol: d[7], interrupt_in: None, bulk_in: None, bulk_out: None, report_length: 0 });
                    current = Some(count);
                    count += 1;
                } else {
                    current = None;
                }
            }
            // A HID descriptor: its first class descriptor is the report
            // descriptor (HID 1.11, 6.2.1), and how long it is.
            HID if length >= 9 && d[6] == HID_REPORT => {
                if let Some(Some(interface)) = current.map(|n| &mut config.interfaces[n]) {
                    interface.report_length = u16::from_le_bytes([d[7], d[8]]);
                }
            }
            ENDPOINT if length >= 7 => {
                let interrupt = d[3] & 0x3 == 3;
                let bulk = d[3] & 0x3 == 2;
                let inward = d[2] & 0x80 != 0;
                let packet = u16::from_le_bytes([d[4], d[5]]);
                if let Some(Some(interface)) = current.map(|n| &mut config.interfaces[n]) {
                    if interrupt && inward && interface.interrupt_in.is_none() {
                        interface.interrupt_in = Some((d[2], packet, d[6]));
                    } else if bulk && inward && interface.bulk_in.is_none() {
                        interface.bulk_in = Some((d[2], packet));
                    } else if bulk && !inward && interface.bulk_out.is_none() {
                        interface.bulk_out = Some((d[2], packet));
                    }
                }
            }
            _ => {}
        }
        at += length;
    }
    Some(config)
}
