//! The xHCI driver and enumeration, against `sim`.

mod dbc;
mod ehci;
mod sim;
mod net;
mod ncm;
mod rndis;
mod serial;
mod storage;

use crate::descriptor;
use crate::device::{self, Kind};
use crate::xhci::{self, layout, trb, Controller, Dma, Event, Speed};
use sim::{make, Sim, PHYSICAL};
use std::vec::Vec;

fn start(sim: &Sim) -> Result<Controller<Sim>, &'static str> {
    let (base, size) = {
        let mut s = sim.0.borrow_mut();
        (s.memory.base(), s.memory.len())
    };
    // SAFETY: the simulator's memory, which lives as long as `sim`.
    let dma = unsafe { Dma::new(base, PHYSICAL, size) };
    Controller::start(sim.clone(), dma, true)
}

/// Every event now waiting.
fn events(controller: &mut Controller<Sim>) -> Vec<Event> {
    std::iter::from_fn(|| controller.next_event()).collect()
}

/// The reports that came from `slot`, each asked for again - until no
/// more come (asking again may bring the next one at once).
fn reports(controller: &mut Controller<Sim>, attached: &device::Attached) -> Vec<(Kind, Vec<u8>)> {
    let mut out = Vec::new();
    while let Some(event) = controller.next_event() {
        if let Event::Transfer { slot, endpoint, code, remaining, .. } = event {
            assert_eq!(slot, attached.slot);
            assert!(code == xhci::code::SUCCESS || code == xhci::code::SHORT_PACKET, "code {code}");
            let f = attached.function(endpoint).expect("a report from an endpoint set up");
            let length = usize::from(f.packet) - remaining as usize;
            out.push((f.kind, controller.endpoint_data(slot, endpoint, length).to_vec()));
            controller.queue_in(slot, endpoint, usize::from(f.packet)).unwrap();
        }
    }
    out
}

#[test]
fn the_controller_is_taken_from_the_firmware_reset_and_started() {
    let sim = Sim::new(4, 2);
    sim.bios_owns(5);
    sim.0.borrow_mut().scratchpads = 4;
    let mut controller = start(&sim).expect("it starts");
    let s = sim.0.borrow();
    assert_eq!(s.resets, 1);
    assert_eq!(s.legacy_control & 0xE01F, 0x0000, "the BIOS's SMIs switched off");
    assert_eq!(s.legacy_control >> 29, 0x7, "and its SMI events cleared");
    drop(s);
    assert_eq!(controller.ports, 4);
    assert_eq!(controller.scratchpads, 4);
    controller.noop().expect("the command ring works");
    // 300 commands: round the 256-TRB ring, through its Link TRB.
    for _ in 0..300 {
        controller.noop().unwrap();
    }
    assert_eq!(sim.0.borrow().commands.len(), 301);
}

/// review of k76-devmgr-2, bug 2: ports are said 50 apart per
/// controller (class::controllers::PORTS), so a controller with a 51st
/// root port would say it as the next controller's first - and a stick
/// without a serial number (disks::Identity::same_stick, by port) could
/// be taken for another. Such a controller is refused, plainly.
#[test]
fn a_controller_with_more_root_ports_than_are_said_apart_is_refused() {
    let sim = Sim::new(usize::from(crate::class::controllers::PORTS) + 1, 2);
    assert_eq!(start(&sim).err(), Some("the controller has more than 50 root ports: they would be said as the next controller's"));
    let sim = Sim::new(usize::from(crate::class::controllers::PORTS), 2);
    assert!(start(&sim).is_ok(), "50 are said apart");
}

#[test]
fn a_controller_that_will_not_be_had_is_refused() {
    let sim = Sim::new(4, 2);
    sim.bios_owns(u64::MAX);
    assert_eq!(start(&sim).err(), Some("the firmware would not give the controller up"));
    let sim = Sim::new(4, 2);
    sim.0.borrow_mut().scratchpads = 40;
    assert_eq!(start(&sim).err(), Some("the controller asks for more scratchpad pages than this driver has"));
}

#[test]
fn registers_cut_short_are_refused() {
    // The kernel keeps an MSI-X table that shares the BAR: what is left
    // must hold every register used. The sim's doorbells are at 0x2000.
    let sim = Sim::new(4, 2);
    sim.0.borrow_mut().registers_size = 0x2000;
    assert_eq!(start(&sim).err(), Some("some of its registers are beyond the memory given for them"));
    let sim = Sim::new(4, 2);
    sim.0.borrow_mut().registers_size = 0x2000 + 4 * (usize::from(xhci::SLOTS) + 1);
    assert!(start(&sim).is_ok(), "enough for a doorbell per slot");
}

#[test]
fn a_keyboard_on_a_usb2_port_is_enumerated_and_reports() {
    let sim = Sim::new(4, 2);
    let kbd = sim.plug(1, make::keyboard(1));
    let mut controller = start(&sim).unwrap();
    assert_eq!(events(&mut controller), [Event::Port { port: 1 }]);
    let attached = device::attach(&mut controller, 1).expect("the keyboard attaches");
    assert_eq!((attached.slot, attached.port, attached.speed), (1, 1, Speed::Full));
    assert_eq!((attached.vendor, attached.product), (0x0627, 0x0001));
    let f = attached.functions[0].expect("a keyboard");
    assert_eq!((f.kind, f.interface, f.dci, f.packet), (Kind::Keyboard, 0, 3, 8));
    assert_eq!(attached.functions[1], None);
    {
        let s = sim.0.borrow();
        assert_eq!(s.ports[0].resets, 1, "a USB 2 port is reset");
        let d = &s.devices[kbd];
        assert_eq!(d.configured, Some(1));
        assert_eq!(d.protocol.get(&0), Some(&0), "the boot protocol");
        assert_eq!(d.idles, 1);
        let asked: Vec<(u8, u16)> = d.requests.iter().map(|r| (r.request, r.length)).collect();
        assert_eq!(asked, [(6, 8), (6, 18), (6, 9), (6, d.config.len() as u16), (9, 0), (0x0B, 0), (0x0A, 0)]);
    }
    // Keys.
    sim.report(kbd, 0x81, &[0x02, 0, 0x04, 0, 0, 0, 0, 0]);
    sim.report(kbd, 0x81, &[0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(
        reports(&mut controller, &attached),
        [(Kind::Keyboard, std::vec![0x02, 0, 0x04, 0, 0, 0, 0, 0]), (Kind::Keyboard, std::vec![0; 8])]
    );
}

#[test]
fn hundreds_of_reports_go_round_every_ring() {
    let sim = Sim::new(2, 2);
    let kbd = sim.plug(2, make::keyboard(1));
    let mut controller = start(&sim).unwrap();
    events(&mut controller);
    let attached = device::attach(&mut controller, 2).unwrap();
    // 300: the endpoint's 32-TRB ring nine times, the event ring once.
    let mut got = Vec::new();
    for n in 0..300u32 {
        sim.report(kbd, 0x81, &[0, 0, (n % 200) as u8 + 4, 0, 0, 0, 0, 0]);
        got.extend(reports(&mut controller, &attached));
    }
    assert_eq!(got.len(), 300);
    assert!(got.iter().enumerate().all(|(n, (_, r))| r[2] == (n % 200) as u8 + 4), "in order, none lost");
}

#[test]
fn a_device_with_bigger_packets_gets_endpoint_0_resized() {
    // A full-speed mouse whose endpoint 0 takes 64 bytes: without the
    // Evaluate Context, reading its 18-byte descriptor is babble.
    let sim = Sim::new(2, 2);
    let mouse = sim.plug(1, make::mouse(1, 64));
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).expect("the mouse attaches");
    assert_eq!(attached.functions[0].map(|f| (f.kind, f.packet)), Some((Kind::Mouse, 4)));
    assert!(sim.0.borrow().commands.iter().any(|&(kind, _)| kind == trb::EVALUATE_CONTEXT));
    // A three-byte report into a four-byte request: a short packet.
    sim.report(mouse, 0x81, &[1, 5, 0xFB]);
    assert_eq!(reports(&mut controller, &attached), [(Kind::Mouse, std::vec![1, 5, 0xFB])]);
}

#[test]
fn usb3_ports_and_64_byte_contexts() {
    let sim = Sim::new(4, 2);
    sim.0.borrow_mut().context_size = 64;
    let kbd = sim.plug(3, make::keyboard(4));
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 3).unwrap();
    assert_eq!(attached.speed, Speed::Super);
    assert_eq!(sim.0.borrow().ports[2].resets, 0, "a USB 3 port is not reset");
    sim.report(kbd, 0x81, &[0, 0, 0x05, 0, 0, 0, 0, 0]);
    assert_eq!(reports(&mut controller, &attached)[0].1[2], 0x05);
}

#[test]
fn a_keyboard_and_mouse_in_one_device_are_both_used() {
    // A wireless receiver: two interfaces, two endpoints.
    let sim = Sim::new(2, 2);
    let combo = sim::Device {
        speed: 1,
        descriptor: make::device(8, 0x046D, 0xC52B),
        config: make::config(1, &[(3, 1, 1, Some((0x81, 8))), (3, 1, 2, Some((0x82, 8)))]),
        ..sim::Device::default()
    };
    let d = sim.plug(1, combo);
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    let kinds: Vec<(Kind, u8)> = attached.functions.iter().flatten().map(|f| (f.kind, f.dci)).collect();
    assert_eq!(kinds, [(Kind::Keyboard, 3), (Kind::Mouse, 5)]);
    let configures = sim.0.borrow().commands.iter().filter(|&&(kind, _)| kind == trb::CONFIGURE_ENDPOINT).count();
    assert_eq!(configures, 1, "both endpoints in one command");
    sim.report(d, 0x82, &[2, 1, 1]);
    sim.report(d, 0x81, &[0, 0, 0x06, 0, 0, 0, 0, 0]);
    let mut got = reports(&mut controller, &attached);
    got.sort_by_key(|(kind, _)| *kind == Kind::Mouse);
    assert_eq!(got, [(Kind::Keyboard, std::vec![0, 0, 0x06, 0, 0, 0, 0, 0]), (Kind::Mouse, std::vec![2, 1, 1])]);
}

#[test]
fn a_bluetooth_radio_is_configured_and_its_event_endpoint_asked() {
    // Wireless / RF / Bluetooth on interface 0: events on 0x81 (16 bytes,
    // as most radios' are), ACL on bulk 0x82 IN and 0x02 OUT (bt-3); the
    // second interface (the audio's) is not touched.
    let sim = Sim::new(2, 2);
    let d = sim.plug(1, make::radio());
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    let radio = attached.radio.expect("a radio");
    assert_eq!((radio.interface, radio.dci, radio.packet), (0, 3, 16));
    assert_eq!((radio.acl_in_dci, radio.acl_out_dci, radio.acl_out_packet), (5, 4, 64));
    assert_eq!(attached.class, descriptor::CLASS_WIRELESS);
    assert!(attached.functions.iter().all(Option::is_none) && attached.storage.is_none());
    assert_eq!(sim.0.borrow().devices[d].configured, Some(1));
    // An event (Command Complete for Reset), in one packet, comes through.
    sim.report(d, 0x81, &[0x0E, 4, 1, 0x03, 0x0C, 0]);
    let event = events(&mut controller).into_iter().find(|e| matches!(e, Event::Transfer { endpoint: 3, .. })).expect("a transfer event");
    let Event::Transfer { remaining, .. } = event else { unreachable!() };
    assert_eq!(controller.endpoint_data(attached.slot, 3, 16 - remaining as usize), [0x0E, 4, 1, 0x03, 0x0C, 0]);
}

#[test]
fn a_radios_acl_data_comes_in_and_goes_out_on_its_bulk_endpoints() {
    // bt-3: an ACL packet from the radio (handle 0x0040, a start, 5
    // bytes) arrives in the piece the bus asked for; one to it goes out
    // of the bulk OUT whole.
    let sim = Sim::new(2, 2);
    let d = sim.plug(1, make::radio());
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    let radio = attached.radio.expect("a radio");
    let acl = [0x40, 0x20, 5, 0, 1, 0, 1, 0, 0xAA];
    sim.frame(d, &acl);
    let event = events(&mut controller).into_iter().find(|e| matches!(e, Event::Transfer { endpoint: 5, .. })).expect("the ACL piece");
    let Event::Transfer { remaining, .. } = event else { unreachable!() };
    assert_eq!(controller.endpoint_data(attached.slot, radio.acl_in_dci, crate::class::ACL_PIECE - remaining as usize), acl);
    let out = [0x40, 0x00, 4, 0, 0, 0, 1, 0];
    assert_eq!(controller.bulk_out_frame(attached.slot, radio.acl_out_dci, &out, false), Ok(out.len()));
    assert_eq!(sim.0.borrow().devices[d].network.as_ref().unwrap().sent, [out.to_vec()]);
}

#[test]
fn a_radio_without_acl_endpoints_is_not_driven() {
    // Only an event endpoint (as bt-2's simulated radio had): refused,
    // said why, and not configured.
    let sim = Sim::new(2, 2);
    let radio = sim::Device {
        speed: 2,
        descriptor: make::device(64, 0x8087, 0x0a2b),
        config: make::config(1, &[(0xE0, 1, 1, Some((0x81, 16))), (0xE0, 1, 1, None)]),
        ..sim::Device::default()
    };
    let d = sim.plug(1, radio);
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    assert_eq!(attached.radio, None);
    assert_eq!(attached.storage_problem, Some("the radio has no ACL endpoints"));
    assert_eq!(sim.0.borrow().devices[d].configured, None);
}

#[test]
fn a_device_that_is_not_a_keyboard_or_mouse_is_left_alone() {
    let sim = Sim::new(2, 2);
    let disk = sim::Device {
        speed: 3,
        descriptor: make::device(64, 0x0781, 0x5567),
        config: make::config(1, &[(8, 6, 0x50, None)]),
        ..sim::Device::default()
    };
    let d = sim.plug(1, disk);
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    assert_eq!(attached.class, descriptor::CLASS_STORAGE);
    assert!(attached.functions.iter().all(Option::is_none));
    assert_eq!(sim.0.borrow().devices[d].configured, None, "not configured");
    controller.disable_slot(attached.slot);
    assert!(sim.0.borrow().commands.contains(&(trb::DISABLE_SLOT, attached.slot)));
}

#[test]
fn an_undriven_devices_port_is_suspended_once() {
    // usb-suspend-1: a device nobody drives (an audio device here), its
    // slot given back as the bus driver does, then its root port's link
    // put into U3 - written with the strobe, PED not written.
    let sim = Sim::new(2, 2);
    let audio = sim::Device { speed: 3, descriptor: make::device(64, 0x0d8c, 0x0014), config: make::config(1, &[(1, 1, 0, None)]), ..sim::Device::default() };
    sim.plug(1, audio);
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    assert!(attached.functions.iter().all(Option::is_none) && attached.storage.is_none());
    controller.disable_slot(attached.slot);
    controller.port_seen(1);
    assert!(controller.suspend_port(1));
    let portsc = controller.portsc(1);
    assert_eq!(crate::suspend::link_state(portsc), crate::suspend::U3);
    assert!(sim.0.borrow().ports[0].enabled, "still enabled: PED was not written 1");
    assert!(portsc & crate::suspend::LINK_CHANGE != 0, "the link's change is said");
    // Not again; and not a port with nothing on it.
    assert!(!controller.suspend_port(1));
    assert!(!controller.suspend_port(2));
}

#[test]
fn a_refused_request_halts_endpoint_0_and_it_is_recovered() {
    let sim = Sim::new(2, 2);
    let mut kbd = make::keyboard(1);
    kbd.idle_stall = true;
    let d = sim.plug(1, kbd);
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).expect("SET_IDLE refused is not fatal");
    let commands = sim.0.borrow().commands.clone();
    assert!(commands.contains(&(trb::RESET_ENDPOINT, attached.slot)) && commands.contains(&(trb::SET_DEQUEUE, attached.slot)));
    // Endpoint 0 works again.
    let n = controller.control(attached.slot, descriptor::get_descriptor(descriptor::DEVICE, 18), &[]).expect("a request after the stall");
    assert_eq!(descriptor::device(controller.control_data(n)).map(|d| d.product), Some(0x0001));
    sim.report(d, 0x81, &[0, 0, 0x07, 0, 0, 0, 0, 0]);
    assert_eq!(reports(&mut controller, &attached).len(), 1);
}

#[test]
fn devices_come_and_go() {
    let sim = Sim::new(2, 2);
    let mut controller = start(&sim).unwrap();
    assert!(events(&mut controller).is_empty());
    let kbd = sim.plug(2, make::keyboard(2)); // low speed
    assert_eq!(events(&mut controller), [Event::Port { port: 2 }]);
    let attached = device::attach(&mut controller, 2).unwrap();
    assert_eq!(attached.speed, Speed::Low);
    sim.report(kbd, 0x81, &[0, 0, 0x08, 0, 0, 0, 0, 0]);
    assert_eq!(reports(&mut controller, &attached).len(), 1);
    sim.unplug(2);
    assert_eq!(events(&mut controller), [Event::Port { port: 2 }]);
    assert!(!controller.port_status(2).connected);
    controller.port_seen(2);
    controller.disable_slot(attached.slot);
    // Plugged in again: a slot again (the same number, free once more).
    sim.plug(2, make::keyboard(1));
    events(&mut controller);
    let again = device::attach(&mut controller, 2).unwrap();
    assert_eq!(again.slot, attached.slot);
}

#[test]
fn events_that_come_while_waiting_are_kept() {
    let sim = Sim::new(2, 2);
    let kbd = sim.plug(1, make::keyboard(1));
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    // A report arrives, then a second device is plugged in: its
    // enumeration's commands wait past the report's event.
    sim.report(kbd, 0x81, &[0, 0, 0x09, 0, 0, 0, 0, 0]);
    sim.plug(2, make::mouse(1, 8));
    let second = device::attach(&mut controller, 2).unwrap();
    assert_eq!(second.slot, 2);
    let kept: Vec<Event> = events(&mut controller);
    assert!(kept.iter().any(|e| matches!(e, Event::Transfer { slot: 1, endpoint: 3, .. })), "the report's event was kept: {kept:?}");
    assert!(kept.contains(&Event::Port { port: 2 }));
    let _ = attached;
}

#[test]
fn configurations_are_read_carefully() {
    let good = make::config(2, &[(3, 1, 1, Some((0x81, 8))), (8, 6, 0x50, None)]);
    let c = descriptor::configuration(&good).unwrap();
    assert_eq!(c.value, 2);
    assert_eq!(c.interfaces[0].unwrap().interrupt_in, Some((0x81, 8, 10)));
    assert_eq!(c.interfaces[1].unwrap().class, 8);
    // A zero-length descriptor in the middle ends the walk; it does not loop.
    let mut bad = good.clone();
    bad[9] = 0;
    assert!(descriptor::configuration(&bad).unwrap().interfaces.iter().all(Option::is_none));
    // A descriptor running past the end is not read.
    let mut cut = good.clone();
    cut.truncate(20);
    let c = descriptor::configuration(&cut).unwrap();
    assert_eq!(c.interfaces[0].unwrap().interrupt_in, None);
    // An alternate setting's endpoints are not the interface's; an OUT
    // endpoint is not an IN one.
    let mut alt = make::config(1, &[(3, 1, 1, None)]);
    alt.extend_from_slice(&[9, 4, 0, 1, 1, 3, 1, 1, 0, 7, 5, 0x81, 3, 8, 0, 10]);
    alt.extend_from_slice(&[]);
    let total = (alt.len() as u16).to_le_bytes();
    alt[2] = total[0];
    alt[3] = total[1];
    assert_eq!(descriptor::configuration(&alt).unwrap().interfaces[0].unwrap().interrupt_in, None);
    let out = make::config(1, &[(3, 1, 1, Some((0x01, 8)))]);
    assert_eq!(descriptor::configuration(&out).unwrap().interfaces[0].unwrap().interrupt_in, None);
    assert!(descriptor::configuration(&[9, 4, 0, 0, 0, 0, 0, 0, 0]).is_none(), "not a configuration");
}

#[test]
fn intervals_are_converted() {
    assert_eq!(xhci::xhci_interval(Speed::Full, 10), 6); // 10 ms -> 8 ms
    assert_eq!(xhci::xhci_interval(Speed::Low, 1), 3); // 1 ms
    assert_eq!(xhci::xhci_interval(Speed::Full, 255), 10); // the most
    assert_eq!(xhci::xhci_interval(Speed::High, 4), 3); // 1 ms
    assert_eq!(xhci::xhci_interval(Speed::High, 0), 0);
    assert_eq!(layout::device(1), layout::DEVICES);
}

/// K197: the fuzzer's smallest input - a configuration whose total
/// length (2) is under its own descriptor's 9 bytes. It panicked.
#[test]
fn a_configuration_shorter_than_its_own_descriptor_is_refused() {
    use crate::descriptor::configuration;
    assert!(configuration(&[0x09, 0x02, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]).is_none());
    assert!(configuration(&[0x09, 0x02, 0x08, 0x00, 0x01, 0x01, 0x00, 0x80, 0x32]).is_none());
    assert!(configuration(&[0x09, 0x02, 0x09, 0x00, 0x00, 0x01, 0x00, 0x80, 0x32]).is_some());
}

/// K2: a hub descriptor gives its ports, and route strings grow a
/// nibble a tier (xHCI 8.9), never past five tiers.
#[test]
fn hubs_say_their_ports_and_routes_grow_a_tier_at_a_time() {
    use crate::descriptor::{hub, route_below};
    // QEMU's usb-hub: 9 bytes, 8 ports, power on in 0 * 2 ms.
    assert_eq!(hub(&[0x09, 0x29, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff]), Some((8, 0, 0)));
    assert_eq!(hub(&[0x09, 0x02, 0x08, 0x00, 0x00, 0x00, 0x00]), None);
    assert_eq!(hub(&[0x09, 0x29]), None);
    assert_eq!(route_below(0, 3), Some(0x3));
    assert_eq!(route_below(0x3, 2), Some(0x23));
    assert_eq!(route_below(0x23, 20), Some(0xF23));
    assert_eq!(route_below(0x1_2345, 1), None, "five tiers is the most");
}

/// usb-hub-deep-1: the translator is the nearest high-speed hub's - a
/// full-speed device behind a full-speed hub behind a high-speed one
/// goes through the high-speed hub, on the port the full-speed hub is on.
#[test]
fn slow_devices_go_through_the_nearest_high_speed_hub() {
    use crate::device::translator_for;
    // On a high-speed hub (slot 4), port 2: that hub's translator.
    assert_eq!(translator_for(Speed::High, 4, 2, None, Speed::Full), Some((4, 2)));
    assert_eq!(translator_for(Speed::High, 4, 2, None, Speed::Low), Some((4, 2)));
    // A high-speed device on it needs none.
    assert_eq!(translator_for(Speed::High, 4, 2, None, Speed::High), None);
    // A full-speed hub (slot 5) on that hub's port 2 went through (4, 2):
    // a keyboard on its port 7 does too - not None, not (5, 7).
    assert_eq!(translator_for(Speed::Full, 5, 7, Some((4, 2)), Speed::Low), Some((4, 2)));
    assert_eq!(translator_for(Speed::Full, 5, 7, Some((4, 2)), Speed::Full), Some((4, 2)));
    // A full-speed hub on a root port (QEMU's usb-hub): none, at any depth.
    assert_eq!(translator_for(Speed::Full, 5, 7, None, Speed::Full), None);
    // Behind a USB 3 hub, SuperSpeed only: none.
    assert_eq!(translator_for(Speed::Super, 6, 1, None, Speed::Super), None);
}

/// usb-tt-1: a USB 2 hub descriptor's think time is wHubCharacteristics
/// bits 6:5 (USB 2.0, 11.23.2.1), other bits around it ignored; the
/// multi-TT interface is alternate setting 1 of class hub, protocol 2.
#[test]
fn hubs_say_their_think_time_and_multi_tt_setting() {
    use crate::descriptor::{hub, multi_tt_interface};
    for ttt in 0..4u8 {
        // Individual port power (bit 0), compound (bit 2), indicators
        // (bit 7) set around it.
        assert_eq!(hub(&[9, 0x29, 4, 0x85 | ttt << 5, 0, 50, 0, 0, 0xFF]), Some((4, 50, ttt)));
    }
    assert_eq!(multi_tt_interface(&hs_hub_config(true)), Some(0));
    assert_eq!(multi_tt_interface(&hs_hub_config(false)), None, "a single-TT hub's one setting");
    // Alternate setting 1 of another protocol is not the multi-TT one.
    let mut other = hs_hub_config(true);
    other[9 + 9 + 7 + 7] = 1;
    assert_eq!(multi_tt_interface(&other), None);
    // Cut short or broken: none, no panic.
    assert_eq!(multi_tt_interface(&hs_hub_config(true)[..20]), None);
    assert_eq!(multi_tt_interface(&[9, 2, 30, 0, 1, 1, 0, 0x80, 50, 0, 4]), None);
}

/// A high-speed hub's configuration: interface 0 (class hub, protocol
/// 1 for a multi-TT hub's single-TT default, 0 for a single-TT hub),
/// its status endpoint 0x81; a multi-TT hub's alternate setting 1 too,
/// protocol 2, the same endpoint (as USB 2.0, 11.23.1 lays it out).
fn hs_hub_config(multi: bool) -> Vec<u8> {
    let mut c = std::vec![9, 2, 0, 0, 1, 1, 0, 0xE0, 50];
    c.extend_from_slice(&[9, 4, 0, 0, 1, 9, 0, u8::from(multi), 0]);
    c.extend_from_slice(&[7, 5, 0x81, 3, 1, 0, 12]);
    if multi {
        c.extend_from_slice(&[9, 4, 0, 1, 1, 9, 0, 2, 0]);
        c.extend_from_slice(&[7, 5, 0x81, 3, 1, 0, 12]);
    }
    let total = (c.len() as u16).to_le_bytes();
    c[2] = total[0];
    c[3] = total[1];
    c
}

/// A high-speed hub of `ports` ports: device protocol 2 (a TT per port)
/// with its multi-TT setting if `multi`, else 1 (one TT); think time
/// `ttt` in its hub descriptor.
fn hs_hub(ports: usize, multi: bool, ttt: u16) -> sim::Device {
    let mut d = sim::make::hub(ports);
    d.speed = 3;
    d.descriptor[6] = if multi { 2 } else { 1 };
    d.descriptor[7] = 64;
    d.config = hs_hub_config(multi);
    d.hub_characteristics = ttt << 5;
    d
}

/// The SET_INTERFACEs a device was sent: (interface, setting).
fn set_interfaces(sim: &Sim, device: usize) -> Vec<(u16, u16)> {
    sim.0.borrow().devices[device].requests.iter().filter(|r| r.request_type == 0x01 && r.request == 11).map(|r| (r.index, r.value)).collect()
}

/// usb-tt-1: a high-speed hub's think time, 0 to 3, reaches its slot
/// context's TTT (dword 2 bits 17:16) when the controller is told it is
/// a hub; a single-TT hub is sent no SET_INTERFACE and has no MTT.
#[test]
fn a_high_speed_hubs_think_time_reaches_its_slot_context() {
    for ttt in 0..4u16 {
        let sim = Sim::new(4, 2);
        let hub = sim.plug(2, hs_hub(4, false, ttt));
        let mut controller = start(&sim).unwrap();
        events(&mut controller);
        let attached = device::attach(&mut controller, 2).expect("the hub attaches");
        assert_eq!((attached.speed, attached.hub_ports), (Speed::High, 4));
        let s = sim.0.borrow();
        let [s0, s1, s2] = *s.devices[hub].slot_contexts.last().expect("the hub's slot context");
        assert_eq!(s2 >> 16 & 0b11, u32::from(ttt), "TTT {ttt}");
        assert_eq!(s2 & 0xFFFF, 0, "a hub on a root port goes through no translator");
        assert_eq!((s0 >> 26 & 1, s0 >> 25 & 1, s1 >> 24), (1, 0, 4), "Hub, no MTT, 4 ports");
        drop(s);
        assert_eq!(set_interfaces(&sim, hub), [], "a single-TT hub keeps its one setting");
    }
}

/// usb-tt-1: a multi-TT hub is switched to its multi-TT setting
/// (SET_INTERFACE 0, 1) before the controller is told it is a hub with
/// MTT; a full-speed keyboard on it goes through its translator on its
/// own port with MTT set, and so does a low-speed mouse behind a
/// full-speed hub on it (the full-speed hub's port does not count: the
/// translator is the high-speed hub's port 3). The same hub claiming a
/// TT per port but offering no such setting stays single-TT.
#[test]
fn a_multi_tt_hub_is_used_with_a_translator_per_port() {
    let sim = Sim::new(4, 2);
    let hub = sim.plug(2, hs_hub(4, true, 2));
    let keyboard = sim.plug_below(hub, 2, sim::make::keyboard(1));
    let fs_hub = sim.plug_below(hub, 3, sim::make::hub(4));
    let mouse = sim.plug_below(fs_hub, 1, sim::make::mouse(2, 8));
    let mut controller = start(&sim).unwrap();
    events(&mut controller);
    let attached = device::attach(&mut controller, 2).expect("the hub attaches");
    assert_eq!(set_interfaces(&sim, hub), [(0, 1)], "the multi-TT setting chosen");
    {
        let s = sim.0.borrow();
        let [s0, _, s2] = *s.devices[hub].slot_contexts.last().unwrap();
        assert_eq!((s0 >> 25 & 1, s2 >> 16 & 0b11), (1, 2), "MTT and TTT 2");
    }
    let below = device::attach_below(&mut controller, &attached, 2).expect("the keyboard");
    assert_eq!(below.speed, Speed::Full);
    let fs = device::attach_below(&mut controller, &attached, 3).expect("the full-speed hub");
    let slow = device::attach_below(&mut controller, &fs, 1).expect("the mouse behind it");
    assert_eq!((slow.speed, slow.route), (Speed::Low, 0x13));
    let s = sim.0.borrow();
    let tt = |device: usize| {
        let [s0, _, s2] = s.devices[device].slot_contexts[0];
        (s0 >> 25 & 1, s2 & 0xFF, s2 >> 8 & 0xFF)
    };
    let hub_slot = u32::from(attached.slot);
    assert_eq!(tt(keyboard), (1, hub_slot, 2));
    assert_eq!(tt(fs_hub), (1, hub_slot, 3));
    assert_eq!(tt(mouse), (1, hub_slot, 3));
    // The full-speed hub's own Configure Endpoint keeps the MTT it
    // inherited, and has no TTT.
    let [s0, _, s2] = *s.devices[fs_hub].slot_contexts.last().unwrap();
    assert_eq!((s0 >> 25 & 1, s2 >> 16 & 0b11, s2 & 0xFFFF), (1, 0, hub_slot | 3 << 8));
    drop(s);

    // Protocol 2 in its device descriptor, but only one setting.
    let sim = Sim::new(4, 2);
    let mut odd = hs_hub(4, false, 0);
    odd.descriptor[6] = 2;
    let hub = sim.plug(2, odd);
    let keyboard = sim.plug_below(hub, 1, sim::make::keyboard(1));
    let mut controller = start(&sim).unwrap();
    events(&mut controller);
    let attached = device::attach(&mut controller, 2).expect("the hub attaches");
    device::attach_below(&mut controller, &attached, 1).expect("the keyboard");
    assert_eq!(set_interfaces(&sim, hub), []);
    let s = sim.0.borrow();
    assert_eq!(s.devices[hub].slot_contexts.last().unwrap()[0] >> 25 & 1, 0);
    assert_eq!(s.devices[keyboard].slot_contexts[0][0] >> 25 & 1, 0, "single-TT: no MTT below it");
}

/// K2: a hub on a root port is configured, told to the controller,
/// its ports powered; a keyboard on its third port is reset through it,
/// addressed with route string 3, and reports as one on a root port.
#[test]
fn a_keyboard_behind_a_hub_is_enumerated_through_it() {
    let sim = Sim::new(4, 2);
    let hub = sim.plug(1, sim::make::hub(4));
    let kbd = sim.plug_below(hub, 3, sim::make::keyboard(1));
    let mut controller = start(&sim).unwrap();
    events(&mut controller);
    let attached = device::attach(&mut controller, 1).expect("the hub attaches");
    assert_eq!((attached.hub_ports, attached.route), (4, 0));
    assert!(attached.functions.iter().all(Option::is_none));
    {
        let s = sim.0.borrow();
        assert!(s.devices[hub].hub.iter().all(|p| p.powered), "every port powered");
    }
    for empty in [1, 2, 4] {
        assert_eq!(device::attach_below(&mut controller, &attached, empty).err(), Some("nothing on the port"));
    }
    let below = device::attach_below(&mut controller, &attached, 3).expect("the keyboard behind it attaches");
    assert_eq!((below.port, below.route, below.speed), (1, 0x3, Speed::Full));
    assert_eq!(controller.place(below.slot), Some((1, 0x3)));
    assert_eq!(sim.0.borrow().devices[hub].hub[2].resets, 1, "the hub's port was reset");
    sim.report(kbd, 0x81, &[0, 0, 0x04, 0, 0, 0, 0, 0]);
    assert_eq!(reports(&mut controller, &below), [(Kind::Keyboard, std::vec![0, 0, 0x04, 0, 0, 0, 0, 0])]);
}

/// K2: a device plugged into a hub after the hub was enumerated. The
/// hub's status-change endpoint is set up and asked; its report names
/// the port; the port's change is read and cleared, the device behind it
/// enumerated - and when it is taken out, the next report and the port
/// say so.
#[test]
fn a_hub_reports_a_device_plugged_in_later_and_taken_out() {
    let sim = Sim::new(4, 2);
    let hub = sim.plug(1, sim::make::hub(4));
    let mut controller = start(&sim).unwrap();
    events(&mut controller);
    let attached = device::attach(&mut controller, 1).expect("the hub attaches");
    assert_ne!(attached.hub_status, 0, "the hub's status-change endpoint was set up");
    assert_eq!(device::hub_bitmap_bytes(4), 1);
    assert_eq!(device::hub_bitmap_bytes(8), 2, "bit 0 is the hub's own: 8 ports need a second byte");
    for port in 1..=4 {
        assert_eq!(device::hub_port_change(&mut controller, &attached, port), Ok((false, false)), "port {port}: nothing yet");
    }

    // Plugged in: the hub's report names port 2.
    let kbd = sim.plug_below(hub, 2, sim::make::keyboard(1));
    sim.report(hub, 0x81, &[1 << 2]);
    let changed: Vec<u8> = events(&mut controller)
        .into_iter()
        .filter_map(|e| match e {
            Event::Transfer { slot, endpoint, remaining, .. } if slot == attached.slot && endpoint == attached.hub_status => {
                let length = device::hub_bitmap_bytes(attached.hub_ports) - remaining as usize;
                Some(controller.endpoint_data(slot, endpoint, length).to_vec())
            }
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(changed, [1 << 2]);
    assert_eq!(device::hub_port_change(&mut controller, &attached, 2), Ok((true, true)));
    assert!(!sim.0.borrow().devices[hub].hub[1].changed, "the connection change was cleared");
    assert_eq!(device::hub_port_change(&mut controller, &attached, 2), Ok((true, false)), "seen once");
    let below = device::attach_below(&mut controller, &attached, 2).expect("the keyboard plugged in later attaches");
    assert_eq!((below.port, below.route), (1, 0x2));
    sim.report(kbd, 0x81, &[0, 0, 0x05, 0, 0, 0, 0, 0]);
    assert_eq!(reports(&mut controller, &below), [(Kind::Keyboard, std::vec![0, 0, 0x05, 0, 0, 0, 0, 0])]);

    // Asked again, the hub reports the next change: taken out.
    controller.queue_in(attached.slot, attached.hub_status, 1).unwrap();
    sim.unplug_below(hub, 2);
    sim.report(hub, 0x81, &[1 << 2]);
    assert!(events(&mut controller).iter().any(|e| matches!(e, Event::Transfer { slot, .. } if *slot == attached.slot)));
    assert_eq!(device::hub_port_change(&mut controller, &attached, 2), Ok((false, true)));
}

/// K2: behind a high-speed hub, a low-speed mouse goes through the
/// hub's translator and a high-speed keyboard does not; a device whose
/// descriptor is refused gives its slot back, and a port that a reset
/// never enables is given up on.
#[test]
fn behind_a_high_speed_hub_slow_devices_use_its_translator() {
    let sim = Sim::new(4, 2);
    let mut hub = sim::make::hub(4);
    hub.speed = 3;
    hub.descriptor[7] = 64;
    let hub = sim.plug(2, hub);
    sim.plug_below(hub, 1, sim::make::mouse(2, 8));
    sim.plug_below(hub, 2, sim::make::keyboard(3));
    // Endpoint 0 packets of 7 bytes: no size USB allows.
    sim.plug_below(hub, 3, sim::Device { speed: 1, descriptor: std::vec![18, 1, 0, 2, 0, 0, 0, 7], ..sim::Device::default() });
    sim.plug_below(hub, 4, sim::make::keyboard(1));
    sim.0.borrow_mut().devices[hub].hub[3].stuck = true;
    let mut controller = start(&sim).unwrap();
    events(&mut controller);
    let attached = device::attach(&mut controller, 2).expect("the hub attaches");
    assert_eq!(attached.speed, Speed::High);
    let mouse = device::attach_below(&mut controller, &attached, 1).expect("the mouse");
    assert_eq!((mouse.speed.name(), mouse.route), ("low speed", 1));
    let keyboard = device::attach_below(&mut controller, &attached, 2).expect("the keyboard");
    assert_eq!((keyboard.speed.name(), keyboard.route), ("high speed", 2));
    let slots = sim.0.borrow().commands.iter().filter(|c| c.0 == trb::ENABLE_SLOT).count();
    assert_eq!(
        device::attach_below(&mut controller, &attached, 3).err(),
        Some("the device's endpoint 0 packet size is not one USB allows")
    );
    assert_eq!(
        sim.0.borrow().commands.iter().filter(|c| c.0 == trb::DISABLE_SLOT).count(),
        1,
        "its slot given back"
    );
    assert_eq!(sim.0.borrow().commands.iter().filter(|c| c.0 == trb::ENABLE_SLOT).count(), slots + 1);
    assert_eq!(device::attach_below(&mut controller, &attached, 4).err(), Some("the port did not enable after its reset"));
    assert_eq!((Speed::Full.name(), Speed::Super.name(), Speed::Unknown(9).name()), ("full speed", "SuperSpeed", "unknown speed"));
}

/// A SuperSpeed stick: what goes on a USB 3 hub's port (K2).
fn ss_stick() -> sim::Device {
    let mut stick = make::stick(64);
    stick.speed = 4;
    stick.descriptor[7] = 9; // endpoint 0: 512 bytes
    stick
}

/// K2, USB 3: a SuperSpeed hub on a USB 3 root port. Its own descriptor
/// (0x2A) is asked for, it is told its depth (0) before its ports are
/// touched, and a stick on its second port is reset through it and
/// addressed as SuperSpeed, with route string 2 and no translator. The
/// simulator stalls a USB 2 hub descriptor asked of it, refuses USB 2's
/// port features, and powers a port at bit 9 - which a USB 2 hub's
/// reading would have taken for low speed.
#[test]
fn a_usb3_hub_is_told_its_depth_and_its_stick_is_superspeed() {
    let sim = Sim::new(4, 2);
    let hub = sim.plug(3, make::ss_hub(4));
    let stick = sim.plug_below(hub, 2, ss_stick());
    let mut controller = start(&sim).unwrap();
    events(&mut controller);
    let attached = device::attach(&mut controller, 3).expect("the USB 3 hub attaches");
    assert_eq!((attached.hub_ports, attached.speed), (4, Speed::Super));
    {
        let s = sim.0.borrow();
        assert_eq!(s.devices[hub].hub_depth, Some(0), "told it is on a root port");
        assert!(s.devices[hub].hub.iter().all(|p| p.powered), "every port powered");
    }
    for empty in [1, 3, 4] {
        assert_eq!(device::attach_below(&mut controller, &attached, empty).err(), Some("nothing on the port"));
    }
    // A change seen and cleared with USB 3's features only.
    assert_eq!(device::hub_port_change(&mut controller, &attached, 2), Ok((true, true)));
    let below = device::attach_below(&mut controller, &attached, 2).expect("the stick behind it attaches");
    assert_eq!((below.port, below.route, below.speed), (3, 0x2, Speed::Super));
    assert!(below.storage.is_some(), "configured, its bulk pipes ready");
    assert_eq!(sim.0.borrow().devices[hub].hub[1].resets, 1, "the hub's port was reset");
    assert!(sim.0.borrow().devices[stick].configured.is_some());
}

/// K2, USB 3: a hub behind a hub. The inner one is told depth 1, and the
/// stick on its third port gets route string 0x31 - the outer hub's port
/// in the low nibble.
#[test]
fn a_usb3_hub_behind_a_usb3_hub_is_one_tier_deeper() {
    let sim = Sim::new(4, 2);
    let outer = sim.plug(4, make::ss_hub(4));
    let inner = sim.plug_below(outer, 1, make::ss_hub(4));
    sim.plug_below(inner, 3, ss_stick());
    let mut controller = start(&sim).unwrap();
    events(&mut controller);
    let top = device::attach(&mut controller, 4).expect("the outer hub");
    let middle = device::attach_below(&mut controller, &top, 1).expect("the inner hub");
    assert_eq!((middle.hub_ports, middle.route), (4, 0x1));
    assert_eq!(sim.0.borrow().devices[inner].hub_depth, Some(1));
    let below = device::attach_below(&mut controller, &middle, 3).expect("the stick two hubs down");
    assert_eq!((below.port, below.route, below.speed), (4, 0x31, Speed::Super));
    assert_eq!(controller.place(below.slot), Some((4, 0x31)));
}

#[test]
fn hub_depth_is_the_route_strings_tiers() {
    assert_eq!(descriptor::tiers(0), 0);
    assert_eq!(descriptor::tiers(0x3), 1);
    assert_eq!(descriptor::tiers(0x31), 2);
    assert_eq!(descriptor::tiers(0x5_4321), 5);
    assert_eq!(descriptor::set_hub_depth(2).to_u64(), 0x20 | 12 << 8 | 2 << 16);
    assert_eq!(descriptor::hub(&[12, 0x2A, 7, 0, 0, 50, 0, 0, 0, 0, 0, 0]), Some((7, 50, 0)));
    // USB 3's wHubCharacteristics bits 6:5 are reserved: no think time.
    assert_eq!(descriptor::hub(&[12, 0x2A, 7, 0x60, 0, 50, 0, 0, 0, 0, 0, 0]), Some((7, 50, 0)));
}

/// QEMU's usb-tablet's report descriptor (hw/usb/dev-hid.c), as the
/// hid crate's tests have it: absolute X and Y, 0..0x7FFF.
const TABLET_REPORT: [u8; 74] = [
    0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03, 0x75,
    0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x01, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x00, 0x26, 0xFF, 0x7F, 0x35, 0x00, 0x46,
    0xFF, 0x7F, 0x75, 0x10, 0x95, 0x02, 0x81, 0x02, 0x05, 0x01, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7F, 0x35, 0x00, 0x45, 0x00, 0x75, 0x08, 0x95,
    0x01, 0x81, 0x06, 0xC0, 0xC0,
];

/// usb-hid-report-1: a HID device without the boot protocol is driven in
/// the report protocol - never switched to the boot one - and its report
/// descriptor can be read for its class driver; its reports come as a
/// boot device's do.
#[test]
fn a_tablet_is_driven_in_the_report_protocol() {
    let sim = Sim::new(2, 2);
    let tablet = sim.plug(1, make::tablet(TABLET_REPORT.to_vec(), TABLET_REPORT.len() as u16));
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).expect("the tablet attaches");
    let f = attached.functions[0].expect("a function");
    assert_eq!((f.kind, f.packet, f.report_length), (Kind::Report, 8, TABLET_REPORT.len() as u16));
    assert!(attached.functions[1].is_none());
    assert!(
        !sim.0.borrow().devices[0].requests.iter().any(|r| (r.request_type, r.request) == (0x21, descriptor::HID_SET_PROTOCOL)),
        "a report-protocol device is not switched to the boot protocol"
    );
    assert_eq!(device::report_descriptor(&mut controller, attached.slot, &f), Ok(&TABLET_REPORT[..]));
    sim.report(tablet, 0x81, &[1, 0x00, 0x40, 0xFF, 0x7F, 0]);
    assert_eq!(reports(&mut controller, &attached), [(Kind::Report, std::vec![1, 0x00, 0x40, 0xFF, 0x7F, 0])]);
}

/// A report descriptor the device says is longer than a page, or of no
/// length at all, is not asked for: the device is not driven.
#[test]
fn a_report_descriptor_too_long_or_missing_is_not_driven() {
    for said in [device::REPORT_DESCRIPTOR_MAX + 1, u16::MAX, 0] {
        let sim = Sim::new(2, 2);
        sim.plug(1, make::tablet(TABLET_REPORT.to_vec(), said));
        let mut controller = start(&sim).unwrap();
        let attached = device::attach(&mut controller, 1).expect("it attaches");
        assert!(attached.functions.iter().all(Option::is_none), "said {said}");
    }
    // A boot device has none to read.
    let sim = Sim::new(2, 2);
    sim.plug(1, make::keyboard(1));
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    assert!(device::report_descriptor(&mut controller, attached.slot, &attached.functions[0].unwrap()).is_err());
}

/// hub-suspend-1 (K83): a device nobody drives behind a hub is suspended
/// through the hub - a USB 2 hub's PORT_SUSPEND, a USB 3 hub's link put
/// into U3 - once; an empty port, or one suspended already, is not.
#[test]
fn an_undriven_device_behind_a_hub_is_suspended_through_it() {
    for usb3 in [false, true] {
        let sim = Sim::new(4, 2);
        let (hub, root) = if usb3 { (sim.plug(3, make::ss_hub(4)), 3) } else { (sim.plug(1, make::hub(4)), 1) };
        let mut audio = sim::Device { speed: 3, descriptor: make::device(64, 0x0d8c, 0x0014), config: make::config(1, &[(1, 1, 0, None)]), ..sim::Device::default() };
        if usb3 {
            audio.speed = 4;
            audio.descriptor[7] = 9;
        }
        sim.plug_below(hub, 2, audio);
        let mut controller = start(&sim).unwrap();
        events(&mut controller);
        let attached = device::attach(&mut controller, root).unwrap();
        let below = device::attach_below(&mut controller, &attached, 2).unwrap();
        assert!(below.functions.iter().all(Option::is_none) && below.storage.is_none());
        controller.disable_slot(below.slot);
        assert_eq!(device::suspend_below(&mut controller, &attached, 2), Ok(true), "USB 3: {usb3}");
        assert!(sim.0.borrow().devices[hub].hub[1].suspended);
        assert_eq!(device::suspend_below(&mut controller, &attached, 2), Ok(false), "not twice");
        assert_eq!(device::suspend_below(&mut controller, &attached, 1), Ok(false), "nothing there");
        // Unplugged: the suspension ends with it.
        sim.unplug_below(hub, 2);
        assert!(!sim.0.borrow().devices[hub].hub[1].suspended);
    }
}

/// hub-suspend-1, Track E's check: a device swapped on a hub's port
/// between two of its reports - unplugged, a keyboard plugged in - is
/// said as a connection change with a device there (true, true): the
/// bus forgets the undriven one kept for suspend and attaches the new
/// one. A suspend's own resume would say (true, false).
#[test]
fn a_device_swapped_on_a_hub_port_between_reports_is_a_connection_change() {
    let sim = Sim::new(4, 2);
    let hub = sim.plug(1, make::hub(4));
    let audio = sim::Device { speed: 3, descriptor: make::device(64, 0x0d8c, 0x0014), config: make::config(1, &[(1, 1, 0, None)]), ..sim::Device::default() };
    sim.plug_below(hub, 2, audio);
    let mut controller = start(&sim).unwrap();
    events(&mut controller);
    let attached = device::attach(&mut controller, 1).unwrap();
    let below = device::attach_below(&mut controller, &attached, 2).unwrap();
    controller.disable_slot(below.slot);
    assert_eq!(device::hub_port_change(&mut controller, &attached, 2), Ok((true, false)), "nothing new");
    assert_eq!(device::suspend_below(&mut controller, &attached, 2), Ok(true));
    sim.unplug_below(hub, 2);
    sim.plug_below(hub, 2, make::keyboard(1));
    assert_eq!(device::hub_port_change(&mut controller, &attached, 2), Ok((true, true)), "swapped: connected, and changed");
    let keyboard = device::attach_below(&mut controller, &attached, 2).expect("the new device attaches");
    assert!(keyboard.functions.iter().any(Option::is_some), "the keyboard, not the audio device");
}

mod disks {
    use crate::disks::{choose, choose_by_boot_disk, look_name, name, BootDisk, Choice, Identity, Names, Publication, NAMES};

    #[test]
    fn sticks_get_the_lowest_free_name_and_give_it_back_when_pulled_out() {
        let mut names = Names::new();
        assert_eq!(names.give(3), Some(0));
        assert_eq!(name(0), "usb.disk");
        assert_eq!(look_name(0), "usb.disk.look");
        assert_eq!(names.give(5), Some(1));
        assert_eq!(name(1), "usb.disk.2");
        assert_eq!(names.give(3), Some(0), "the same stick asking again keeps its name");
        // The first pulled out: its name withdrawn, the second keeps its own.
        assert_eq!(names.take_back(3), Some(0));
        assert_eq!(names.of(3), None);
        assert_eq!(names.of(5), Some(1));
        assert_eq!(names.take_back(3), None, "gone twice: nothing more to withdraw");
        // Put back (any slot): the lowest free name again.
        assert_eq!(names.give(9), Some(0));
        // Full: no name, and nothing taken from another.
        for slot in 20..20 + NAMES as u8 - 2 {
            assert!(names.give(slot).is_some());
        }
        assert_eq!(names.give(40), None);
        assert_eq!(names.of(9), Some(0));
        // usb started again: every name given up.
        let mut freed: std::vec::Vec<usize> = names.clear().collect();
        freed.sort();
        assert_eq!(freed, (0..NAMES).collect::<std::vec::Vec<_>>());
        assert_eq!(names, Names::new());
        assert_eq!(name(NAMES - 1), "usb.disk.7");
    }

    fn stick(serial: &[u8], port: u8) -> Identity {
        let mut id = Identity { vendor: 0x46F4, product: 0x0001, serial: [0; 32], serial_length: serial.len() as u8, port, route: 0 };
        id.serial[..serial.len()].copy_from_slice(serial);
        id
    }

    #[test]
    fn the_system_stick_is_found_by_what_it_is_never_by_order() {
        let a = stick(b"A1", 1);
        let b = stick(b"B2", 2);
        // One stick and nothing known: it.
        assert_eq!(choose(&[None, Some(a)], None), Choice::Stick(1));
        // Two and nothing to tell them by: neither - not the first found.
        assert_eq!(choose(&[Some(a), Some(b)], None), Choice::Ambiguous);
        // The one wanted, wherever it is found and whatever its order.
        assert_eq!(choose(&[Some(b), Some(a)], Some(&a)), Choice::Stick(1));
        assert_eq!(choose(&[Some(a), Some(b)], Some(&a)), Choice::Stick(0));
        // Put back in another port: still it, by its serial number.
        assert_eq!(choose(&[Some(b), Some(stick(b"A1", 5))], Some(&a)), Choice::Stick(1));
        // Gone: nothing - not the other stick.
        assert_eq!(choose(&[Some(b)], Some(&a)), Choice::Nothing);
        assert_eq!(choose(&[], None), Choice::Nothing);
        // Two of one make with one serial number: neither.
        assert_eq!(choose(&[Some(a), Some(stick(b"A1", 3))], Some(&a)), Choice::Ambiguous);
        // No serial number: told apart by the place.
        let (p1, p2) = (stick(b"", 1), stick(b"", 2));
        assert_eq!(choose(&[Some(p2), Some(p1)], Some(&p1)), Choice::Stick(1));
        assert!(!p1.same_stick(&p2));
        assert!(!p1.same_stick(&stick(b"X", 1)), "a serial number and none are not the same stick");
        let mut other_make = a;
        other_make.vendor = 0x1234;
        assert!(!a.same_stick(&other_make));
    }

    /// A disk's first two sectors: an MBR with `signature`, or (GPT) a
    /// protective one and a header with `guid`.
    fn start(signature: u32, guid: Option<[u8; 16]>) -> std::vec::Vec<u8> {
        let mut s = std::vec![0u8; 1024];
        s[510] = 0x55;
        s[511] = 0xAA;
        s[440..444].copy_from_slice(&signature.to_le_bytes());
        if let Some(guid) = guid {
            s[446 + 4] = 0xEE;
            s[512..520].copy_from_slice(b"EFI PART");
            s[512 + 56..512 + 72].copy_from_slice(&guid);
        }
        s
    }

    #[test]
    fn the_boot_disk_is_read_off_a_stick_as_the_loaders_read_it() {
        let mbr = BootDisk::of_disk(&start(0x1234_5678, None)).expect("an MBR's signature");
        assert_eq!((mbr.kind, mbr.length, &mbr.id[..5]), (crate::disks::BOOT_DISK_MBR, 4, &[0x78, 0x56, 0x34, 0x12, 0][..]));
        let gpt = BootDisk::of_disk(&start(0x1234_5678, Some([7; 16]))).expect("a GPT disk's GUID");
        assert_eq!((gpt.kind, gpt.length, gpt.id), (crate::disks::BOOT_DISK_GPT, 16, [7; 16]));
        // None: zeroes, no 55 AA, a protective MBR without a header, too short.
        assert_eq!(BootDisk::of_disk(&start(0, None)), None);
        let mut no_mark = start(1, None);
        no_mark[511] = 0;
        assert_eq!(BootDisk::of_disk(&no_mark), None);
        let mut no_header = start(1, Some([7; 16]));
        no_header[512] = b'X';
        assert_eq!(BootDisk::of_disk(&no_header), None, "a protective MBR is not taken by its signature");
        assert_eq!(BootDisk::of_disk(&start(1, None)[..512]), None);
        // As init lends it: kind, length, 16 bytes - and as read, equal.
        let mut lent = [0u8; crate::disks::BOOT_DISK_SIZE];
        lent[0] = crate::disks::BOOT_DISK_MBR;
        lent[1] = 4;
        lent[2..6].copy_from_slice(&0x1234_5678u32.to_le_bytes());
        assert_eq!(BootDisk::from_bytes(&lent), Some(mbr));
        assert_eq!(BootDisk::from_bytes(&[0; crate::disks::BOOT_DISK_SIZE]), None, "none known");
        lent[1] = 16;
        assert_eq!(BootDisk::from_bytes(&lent), None, "an MBR signature of 16 bytes makes no sense");
        assert_eq!(BootDisk::from_bytes(&lent[..10]), None);
    }

    #[test]
    fn the_system_stick_is_the_one_bearing_the_boot_disk() {
        let boot = BootDisk::of_disk(&start(0xAAAA_0001, None)).unwrap();
        let other = BootDisk::of_disk(&start(0xBBBB_0002, None)).unwrap();
        // The one bearing it, wherever it is.
        assert_eq!(choose_by_boot_disk(&[Some(Some(other)), None, Some(Some(boot))], &boot), Choice::Stick(2));
        // Not in (or not yet): nothing - never another stick.
        assert_eq!(choose_by_boot_disk(&[Some(Some(other))], &boot), Choice::Nothing);
        // A stick whose first sectors could not be read is never it.
        assert_eq!(choose_by_boot_disk(&[Some(None), Some(Some(other))], &boot), Choice::Nothing);
        assert_eq!(choose_by_boot_disk(&[Some(None), Some(Some(boot))], &boot), Choice::Stick(1));
        // A copy made with dd: two bear it - ambiguous (the caller falls
        // back to the stick's identity).
        assert_eq!(choose_by_boot_disk(&[Some(Some(boot)), Some(Some(boot))], &boot), Choice::Ambiguous);
    }

    #[test]
    fn what_usbstorage_tells_init_names_only_its_own() {
        for message in [Publication::Publish(0), Publication::Publish(NAMES - 1), Publication::Withdraw(3)] {
            let handles = if matches!(message, Publication::Publish(_)) { 2 } else { 0 };
            assert_eq!(Publication::decode(&message.encode(), handles), Some(message));
        }
        // A number past the names: none - the driver names nothing else.
        assert_eq!(Publication::decode(&[1, NAMES as u8], 2), None);
        assert_eq!(Publication::decode(&[2, 200], 0), None);
        // The wrong handles: a publication without its two channels, a
        // withdrawal with any.
        assert_eq!(Publication::decode(&[1, 0], 1), None);
        assert_eq!(Publication::decode(&[1, 0], 3), None);
        assert_eq!(Publication::decode(&[2, 0], 1), None);
        // Not one at all.
        assert_eq!(Publication::decode(&[], 0), None);
        assert_eq!(Publication::decode(&[1], 2), None);
        assert_eq!(Publication::decode(&[1, 0, 0], 2), None);
        assert_eq!(Publication::decode(&[9, 0], 0), None);
    }
}


/// A TaajFS superblock slot's first sector, as volid-1's tfstool writes
/// it: the id `fill`, `fill + 1`, ... (0: zeroes) and its CRC.
fn volume_slot(version: u32, generation: u32, features: u32, fill: u8) -> [u8; 512] {
    use crate::disks::volume;
    let mut s = [0u8; 512];
    for (n, word) in [volume::MAGIC, version, volume::BLOCK_SIZE, 1000, generation, 2, 0, features].iter().enumerate() {
        s[4 * n..4 * n + 4].copy_from_slice(&word.to_le_bytes());
    }
    for i in 0..16 {
        s[volume::ID_AT + i] = if fill == 0 { 0 } else { fill + i as u8 };
    }
    let crc = volume::crc32(&s[..volume::CHECK_AT]);
    s[volume::CHECK_AT..volume::CHECK_AT + 4].copy_from_slice(&crc.to_le_bytes());
    s
}

/// usb-volid-1: the volume id read as the loaders read it - the same
/// cases as TheBootloader's bootdisk_test.c.
#[test]
fn the_volume_id_is_read_from_the_slot_that_holds_with_the_higher_generation() {
    use crate::disks::volume::{self, id};
    assert_eq!(volume::crc32(b"123456789"), 0xCBF4_3926, "zlib's CRC-32");
    let ids = |fill: u8| -> [u8; 16] { core::array::from_fn(|i| fill + i as u8) };
    let mut a = volume_slot(20, 7, 0x10, 0x40);
    let mut b = volume_slot(20, 6, 0x10, 0x40);
    assert_eq!(id(Some(&a), Some(&b)), Some(ids(0x40)));
    b = volume_slot(20, 8, 0x10, 0x80);
    assert_eq!(id(Some(&a), Some(&b)), Some(ids(0x80)), "slot 1's higher generation");
    a = volume_slot(20, 9, 0x10, 0x20);
    assert_eq!(id(Some(&a), Some(&b)), Some(ids(0x20)), "slot 0's higher generation");
    // A bad CRC: the other slot, even with the lower generation.
    a[volume::ID_AT + 3] ^= 1;
    assert_eq!(id(Some(&a), Some(&b)), Some(ids(0x80)), "an id whose CRC fails");
    a = volume_slot(20, 9, 0x10, 0x20);
    a[16] ^= 0x40;
    assert_eq!(id(Some(&a), Some(&b)), Some(ids(0x80)), "a generation the CRC does not cover");
    b[volume::CHECK_AT] ^= 1;
    assert_eq!(id(Some(&a), Some(&b)), None, "neither holds");
    // No bit, an older version, zeroes, another block size, not TaajFS.
    assert_eq!(id(Some(&volume_slot(20, 1, 0, 0x40)), None), None);
    assert_eq!(id(Some(&volume_slot(19, 1, 0x10, 0x40)), None), None);
    assert_eq!(id(Some(&volume_slot(20, 1, 0x10, 0)), None), None);
    let mut c = volume_slot(20, 1, 0x10, 0x40);
    c[8..12].copy_from_slice(&8192u32.to_le_bytes());
    assert_eq!(id(Some(&c), None), None);
    c = volume_slot(20, 1, 0x10, 0x40);
    c[0] ^= 0xFF;
    assert_eq!(id(Some(&c), None), None);
    // One slot alone; later versions and other features kept.
    assert_eq!(id(None, Some(&volume_slot(21, 3, 0x18, 0x55))), Some(ids(0x55)));
    assert_eq!(id(None, None), None);
    // Short reads are none, never a panic.
    assert_eq!(id(Some(&a[..90]), Some(&[])), None);
}

/// A slot made by Python's zlib, not by this crate's CRC: the reader
/// agrees with the CRC volid-1's tfstool and the loaders compute.
#[test]
fn a_slot_checked_by_zlib_is_read() {
    let hex = "4a4146531400000000100000000800000500000002000000000000001000000000000000000000000000000000000000000000000000000000000000000000000000000000000000a0a1a2a3a4a5a6a7a8a9aaabacadaeaf8b291972";
    let mut slot = [0u8; 512];
    for (n, byte) in slot[..92].iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * n..2 * n + 2], 16).unwrap();
    }
    let id: [u8; 16] = core::array::from_fn(|i| 0xA0 + i as u8);
    assert_eq!(crate::disks::volume::id(Some(&slot), None), Some(id));
}

/// usb-volid-1: the volume found where the loaders find it, the record's
/// id read only when it is there, and the choice by it.
#[test]
fn the_volume_is_found_on_a_stick_and_the_system_stick_chosen_by_its_id() {
    use crate::disks::{self, volume};
    // A stick: the ISO's entry, then TaajFS (0x7F) at 20.
    let mut disk = std::vec![0u8; 64 * 512];
    disk[510] = 0x55;
    disk[511] = 0xAA;
    disk[446 + 4] = 0x17;
    disk[446 + 16 + 4] = 0x7F;
    disk[446 + 16 + 8] = 20;
    disk[446 + 16 + 12] = 40;
    disk[20 * 512..21 * 512].copy_from_slice(&volume_slot(20, 4, 0x10, 0x30));
    disk[28 * 512..29 * 512].copy_from_slice(&volume_slot(20, 5, 0x10, 0x60));
    let image = disk.clone();
    let mut read = |n: u64| -> Option<[u8; 512]> { image.get(n as usize * 512..(n as usize + 1) * 512).map(|s| s.try_into().unwrap()) };
    let ids = |fill: u8| -> [u8; 16] { core::array::from_fn(|i| fill + i as u8) };
    assert_eq!(volume::find(&disk[..1024], &mut read), Some(20));
    assert_eq!(volume::of_disk(&disk[..1024], &mut read), Some(ids(0x60)));
    // Too small a partition for two slots: passed over.
    let mut small = disk.clone();
    small[446 + 16 + 12] = 8;
    assert_eq!(volume::find(&small[..1024], &mut read), None);
    // A whole-disk volume.
    let whole = volume_slot(20, 1, 0x10, 0x11);
    let mut both = std::vec![0u8; 1024];
    both[..512].copy_from_slice(&whole);
    assert_eq!(volume::find(&both, &mut read), Some(0));
    // A GPT: TaajFS's entry the sixth, on the entries' second sector.
    let mut gpt = std::vec![0u8; 64 * 512];
    gpt[510] = 0x55;
    gpt[511] = 0xAA;
    gpt[446 + 4] = 0xEE;
    gpt[512..520].copy_from_slice(b"EFI PART");
    gpt[512 + 72] = 2;
    gpt[512 + 80] = 128;
    gpt[512 + 84] = 128;
    let e = 2 * 512 + 128 * 5;
    gpt[e..e + 16].copy_from_slice(&volume::GPT_TYPE);
    gpt[e + 32] = 40;
    gpt[e + 40] = 63;
    gpt[40 * 512..41 * 512].copy_from_slice(&volume_slot(20, 1, 0x10, 0x77));
    let image = gpt.clone();
    let mut read = |n: u64| -> Option<[u8; 512]> { image.get(n as usize * 512..(n as usize + 1) * 512).map(|s| s.try_into().unwrap()) };
    assert_eq!(volume::of_disk(&gpt[..1024], &mut read), Some(ids(0x77)), "slot 1 unread (zeroes): slot 0's");
    gpt[512 + 84] = 100;
    assert_eq!(volume::find(&gpt[..1024], &mut read), None, "entries of 100 bytes");

    // The record: the id after the disk's 18 bytes, only with its length.
    let mut record = [0u8; 35];
    record[18] = 16;
    record[19..].copy_from_slice(&ids(0x60));
    assert_eq!(volume::of_record(&record), Some(ids(0x60)));
    assert_eq!(volume::of_record(&record[..18]), None, "a kernel of before: 18 bytes");
    assert_eq!(volume::of_record(&record[..34]), None, "cut short");
    record[18] = 4;
    assert_eq!(volume::of_record(&record), None, "a length not 16");
    record[18] = 16;
    record[19..].fill(0);
    assert_eq!(volume::of_record(&record), None, "zeroes");

    // The choice.
    let boot = ids(0x60);
    let other = ids(0x10);
    let mut keep = [true; 4];
    assert_eq!(disks::choose_by_volume(&[Some(Some(other)), None, Some(Some(boot)), Some(None)], &boot, &mut keep), Some(2));
    // Two bearing it: only they kept.
    let mut keep = [true; 4];
    assert_eq!(disks::choose_by_volume(&[Some(Some(boot)), Some(None), Some(Some(boot)), Some(Some(other))], &boot, &mut keep), None);
    assert_eq!(keep, [true, false, true, false]);
    // None bearing it: another volume's sticks out, the unread ones in.
    let mut keep = [true; 4];
    assert_eq!(disks::choose_by_volume(&[Some(Some(other)), Some(None), None, Some(Some(other))], &boot, &mut keep), None);
    assert_eq!(keep, [false, true, true, false]);
}

#[test]
fn a_pin_is_let_down_when_seen_and_a_shared_wake_is_left_alone() {
    // usb-pin-1 (K14): an xHCI with neither MSI nor MSI-X interrupts on
    // its pin, level, possibly shared with another device.
    let sim = Sim::new(4, 2);
    let mut controller = start(&sim).expect("it starts");
    controller.interrupt_seen();
    while controller.next_event().is_some() {}
    assert!(!sim.0.borrow().pin(), "nothing pending once seen");
    // The other device's interrupt: the line woke usb, but nothing here
    // is pending. Two reads, no write, and not ours.
    let writes = sim.0.borrow().writes;
    assert!(!controller.interrupt_seen(), "another device's wake");
    assert_eq!(sim.0.borrow().writes, writes, "a shared wake costs no write");
    // A keyboard plugged in: a port event, the pin raised and kept up
    // until it is seen - whatever is read of the ring meanwhile.
    sim.plug(1, make::keyboard(3));
    assert!(sim.0.borrow().pin());
    let _ = events(&mut controller);
    assert!(sim.0.borrow().pin(), "reading the ring does not let the pin down");
    assert!(controller.interrupt_seen(), "ours");
    assert!(!sim.0.borrow().pin(), "seen: the pin is down");
    // EINT cleared too: the next wake with nothing new is not ours.
    let writes = sim.0.borrow().writes;
    assert!(!controller.interrupt_seen());
    assert_eq!(sim.0.borrow().writes, writes);
}

/// K240: a speaker (QEMU's usb-audio) is set up - configured, its
/// endpoint an isochronous OUT one, its streaming interface in its
/// playing setting - and packets queued on it arrive whole, in order,
/// with one event for each batch: its last packet's.
#[test]
fn a_speaker_is_set_up_and_played_to() {
    let sim = Sim::new(4, 2);
    let n = sim.plug(1, make::speaker());
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).expect("enumerated");
    let playing = attached.speaker.expect("a speaker set up");
    assert_eq!(attached.speaker_problem, None);
    assert_eq!((playing.dci, playing.rate, playing.feedback_dci), (2, 48_000, 0), "QEMU's has no feedback");
    assert_eq!(sim.0.borrow().devices[n].alternates.get(&1), Some(&1), "interface 1 in alternate 1");
    // QEMU's says it takes no SET_CUR of its rate: none asked.
    assert!(!sim.0.borrow().devices[n].requests.iter().any(|r| r.request_type == 0x22));
    let _ = events(&mut controller);

    // 80 batches of five 1 ms packets (192 bytes each) - round the
    // 64-TRB ring six times - each batch from its own page.
    let base = layout::STORAGE_DATA; // the sticks' data: unused here
    let mut sent = Vec::new();
    for batch in 0..80u32 {
        let bytes: Vec<u8> = (0..5 * 192).map(|i| (batch as usize * 7 + i) as u8).collect();
        let at = base + (batch as usize % 2) * layout::PAGE;
        controller_write(&sim, at, &bytes);
        let last = controller.queue_isoch(attached.slot, playing.dci, PHYSICAL + at as u64, &[192; 5]).unwrap();
        let got = events(&mut controller);
        assert_eq!(got, std::vec![Event::Transfer { trb: last, code: 1, remaining: 0, slot: attached.slot, endpoint: 2 }]);
        sent.extend_from_slice(&bytes);
    }
    let s = sim.0.borrow();
    assert_eq!(s.devices[n].packets, std::vec![192; 400]);
    assert!(s.devices[n].played.as_ref().unwrap() == &sent, "every byte, in order");
}

/// k240-uac2-1: a UAC2 DAC at high speed is set up - configured, its
/// clock asked for its rates (RANGE) and set to 48 kHz (CUR, four
/// bytes) before its streaming setting (16 bits: alternate 2) - and
/// plays a batch of 125 us packets; a clock that answers no RANGE is
/// read with CUR and played at that rate (set to it, as it is
/// programmable); a clock that says no rate is no speaker.
#[test]
fn a_uac2_speaker_is_set_up_by_its_clock() {
    let sim = Sim::new(4, 2);
    let n = sim.plug(1, make::uac2_speaker());
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).expect("enumerated");
    let playing = attached.speaker.expect("a speaker set up");
    assert_eq!(attached.speaker_problem, None);
    assert_eq!((playing.rate, playing.speaker.version, playing.speaker.alternate), (48_000, 2, 2));
    {
        let s = sim.0.borrow();
        let d = &s.devices[n];
        assert_eq!(d.clock_set, Some(48_000));
        assert_eq!(d.alternates.get(&1), Some(&2));
        let asked: Vec<(u8, u8)> = d.requests.iter().map(|r| (r.request_type, r.request)).filter(|r| r.0 & 0x60 == 0x20).collect();
        assert_eq!(asked, std::vec![(0xA1, 2), (0x21, 1)], "RANGE, then CUR set; no endpoint SET_CUR");
    }
    let _ = events(&mut controller);
    // Eight packets of six frames (24 bytes) each: a millisecond.
    let bytes: Vec<u8> = (0..8 * 24).map(|i| i as u8).collect();
    controller_write(&sim, layout::STORAGE_DATA, &bytes);
    let last = controller.queue_isoch(attached.slot, playing.dci, PHYSICAL + layout::STORAGE_DATA as u64, &[24; 8]).unwrap();
    assert_eq!(events(&mut controller), std::vec![Event::Transfer { trb: last, code: 1, remaining: 0, slot: attached.slot, endpoint: playing.dci }]);
    assert!(sim.0.borrow().devices[n].played.as_ref().unwrap() == &bytes);
    // Its feedback endpoint (k240-feedback-1), IN 0x81: DCI 3, with the
    // OUT one; read once, it says 6 frames a microframe in 16.16.
    assert_eq!(playing.feedback_dci, 3);
    let trb = controller.queue_feedback(attached.slot, 3, 4).unwrap();
    assert_eq!(events(&mut controller), std::vec![Event::Transfer { trb, code: 1, remaining: 0, slot: attached.slot, endpoint: 3 }]);
    assert_eq!(controller.feedback(attached.slot, 4), &(6u32 << 16).to_le_bytes());
    assert_eq!(crate::audio::feedback_rate(controller.feedback(attached.slot, 4), true, 48_000), Some(48_000_000));
    assert_eq!(sim.0.borrow().devices[n].feedback_reads, 1);
    // A read of an OUT endpoint is refused, and so is a feedback
    // endpoint that is not IN.
    assert!(controller.queue_feedback(attached.slot, 2, 4).is_err());
    assert_eq!(controller.configure_isoch(attached.slot, (0x01, 32, 1), Some((0x02, 4, 4))), Err("a feedback endpoint that is not IN"));

    // No RANGE: CUR read - 44.1 kHz, the one rate.
    let sim = Sim::new(4, 2);
    let mut dac = make::uac2_speaker();
    dac.clock_ranges = None;
    let n = sim.plug(1, dac);
    let mut controller = start(&sim).unwrap();
    let playing = device::attach(&mut controller, 1).expect("enumerated").speaker.expect("a speaker set up");
    assert_eq!(playing.rate, 44_100);
    assert_eq!(sim.0.borrow().devices[n].clock_set, Some(44_100), "a programmable clock is set to the rate it said");

    // A clock with no rate at all: not a speaker, said why.
    let sim = Sim::new(4, 2);
    let mut dac = make::uac2_speaker();
    dac.clock_ranges = Some(crate::audio::tests::range_answer(&[]));
    dac.clock_rate = 0;
    sim.plug(1, dac);
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).expect("enumerated");
    assert!(attached.speaker.is_none());
    assert_eq!(attached.speaker_problem, Some("its clock said no rate"));

    // A fixed clock: its rates asked, its rate not set.
    let sim = Sim::new(4, 2);
    let mut dac = make::uac2_speaker();
    let at = dac.config.windows(4).position(|w| w == [8, 0x24, 0x0A, 0x29]).unwrap();
    dac.config[at + 4] = 0x01; // internal fixed
    dac.config[at + 5] = 0x05; // its frequency read only, its validity read
    let n = sim.plug(1, dac);
    let mut controller = start(&sim).unwrap();
    let playing = device::attach(&mut controller, 1).expect("enumerated").speaker.expect("a speaker set up");
    assert_eq!(playing.rate, 48_000);
    assert_eq!(sim.0.borrow().devices[n].clock_set, None, "a fixed clock is not set");
}

fn controller_write(sim: &Sim, at: usize, bytes: &[u8]) {
    sim.0.borrow_mut().memory[at..at + bytes.len()].copy_from_slice(bytes);
}

#[test]
fn isochronous_intervals_are_xhcis() {
    // Full speed: bInterval 1 is a frame, 8 microframes: 2^3.
    assert_eq!(xhci::isoch_interval(Speed::Full, 1), 3);
    assert_eq!(xhci::isoch_interval(Speed::Full, 4), 6);
    // High speed: 2^(bInterval-1) microframes.
    assert_eq!(xhci::isoch_interval(Speed::High, 1), 0);
    assert_eq!(xhci::isoch_interval(Speed::High, 4), 3);
    assert_eq!(xhci::isoch_interval(Speed::High, 0), 0, "0 is no interval: taken as 1");
    assert_eq!(xhci::isoch_interval(Speed::Full, 16), 15);
}

/// A disk started from (`MBR 7`) or another's, with or without TaajFS.
fn internal(signature: u8, taajfs: bool, volume: Option<u8>) -> crate::disks::Internal {
    use crate::disks::{BootDisk, Internal, BOOT_DISK_MBR};
    let mut id = [0; 16];
    id[0] = signature;
    let disk = (signature != 0).then_some(BootDisk { kind: BOOT_DISK_MBR, length: 4, id });
    Internal::Read { disk, taajfs, volume: volume.map(|v| [v; 16]) }
}

#[test]
fn the_system_is_on_the_disk_booted_from_not_on_the_first_found() {
    use crate::disks::{choose_system, BootDisk, Internal, System, BOOT_DISK_MBR};
    let mut id = [0; 16];
    id[0] = 7;
    let boot = BootDisk { kind: BOOT_DISK_MBR, length: 4, id };
    let volume = [9u8; 16];
    let by_id = |disks: &[Internal]| choose_system(disks, Some(&boot), Some(&volume));
    let by_disk = |disks: &[Internal]| choose_system(disks, Some(&boot), None);
    let empty = internal(0, false, None);
    let windows = internal(3, false, None);
    let other_taaj = internal(4, true, Some(5));

    // A loader that knew nothing (a CD): the first, as before.
    assert_eq!(choose_system(&[empty, windows], None, None), System::First);
    // Started from a stick, beside an empty disk, another system's,
    // another TheTaaJ's, and a controller with no disk: the stick.
    assert_eq!(by_id(&[empty]), System::Stick);
    assert_eq!(by_id(&[windows, other_taaj, Internal::Silent]), System::Stick);
    assert_eq!(by_disk(&[windows, empty, Internal::Silent]), System::Stick);
    // Started from the second of two.
    assert_eq!(by_id(&[other_taaj, internal(7, true, Some(9))]), System::Disk(1));
    assert_eq!(by_disk(&[windows, internal(7, true, None)]), System::Disk(1));
    // The same volume twice: the one that is the boot disk.
    assert_eq!(by_id(&[internal(4, true, Some(9)), internal(7, true, Some(9))]), System::Disk(1));
    assert_eq!(by_id(&[internal(4, true, Some(9)), windows]), System::Disk(0));
    // The volume's id says another disk than the disk's identity does.
    assert_eq!(by_id(&[internal(7, true, Some(5))]), System::Stick);
    // No id, and a TaajFS disk that is not the boot disk: it stays.
    assert_eq!(by_disk(&[other_taaj]), System::First);
    // One that could not be asked may be it - unless another is.
    assert_eq!(by_id(&[Internal::NotAsked, empty]), System::First);
    assert_eq!(by_id(&[Internal::NotAsked, internal(7, true, Some(9))]), System::Disk(1));
    // Sure, and the rest need not be asked: both the id and the identity
    // are the boot disk's. Less, or nothing known of one, is not sure.
    let surely = |disk: Internal, boot: Option<&BootDisk>, id: Option<&[u8; 16]>| disk.is_surely(boot, id);
    assert!(surely(internal(7, true, Some(9)), Some(&boot), Some(&volume)));
    assert!(!surely(internal(7, true, Some(5)), Some(&boot), Some(&volume)));
    assert!(!surely(internal(4, true, Some(9)), Some(&boot), Some(&volume)));
    assert!(!surely(internal(7, true, None), Some(&boot), None));
    assert!(!surely(internal(0, true, Some(9)), None, Some(&volume)));
    assert!(!surely(Internal::Silent, Some(&boot), Some(&volume)) && !surely(Internal::NotAsked, None, None));
}

#[test]
fn an_internal_disk_is_read_as_the_loaders_read_it() {
    use crate::disks::{volume, Internal};
    assert_eq!(Internal::of(None, &mut |_| None), Internal::Silent);
    let empty = Internal::Read { disk: None, taajfs: false, volume: None };
    assert_eq!(Internal::of(None, &mut |_| Some([0; 512])), empty);
    // An MBR with a signature and a TaajFS partition at sector 64,
    // whose slots cannot be read: TaajFS, without an id.
    let mut mbr = [0u8; 512];
    mbr[440] = 7;
    mbr[446 + 4] = volume::MBR_TYPE;
    mbr[446 + 8] = 64;
    mbr[446 + 13] = 1;
    mbr[510..].copy_from_slice(&[0x55, 0xAA]);
    assert_eq!(Internal::of(None, &mut |sector| (sector == 0).then_some(mbr)), internal(7, true, None));
}

#[test]
fn a_disk_started_from_under_uefi_is_known_by_its_partition() {
    use crate::disks::{volume, BootDisk, Internal, BOOT_DISK_GPT};
    // A GPT: the disk's GUID all 1, an EFI system partition's all 2, a
    // TaajFS partition's all 3 at sector 100.
    let mut sectors = [[0u8; 512]; 3];
    sectors[0][446 + 4] = 0xEE;
    sectors[0][510..].copy_from_slice(&[0x55, 0xAA]);
    sectors[1][..8].copy_from_slice(b"EFI PART");
    sectors[1][56..72].fill(1);
    sectors[1][72] = 2;
    sectors[1][80] = 4;
    sectors[1][84] = 128;
    sectors[2][..16].fill(9);
    sectors[2][16..32].fill(2);
    sectors[2][128..144].copy_from_slice(&volume::GPT_TYPE);
    sectors[2][144..160].fill(3);
    sectors[2][160] = 100;
    sectors[2][168] = 200;
    let boot = |n: u8| BootDisk { kind: BOOT_DISK_GPT, length: 16, id: [n; 16] };
    let found = |asked: Option<&BootDisk>| Internal::of(asked, &mut |sector| sectors.get(sector as usize).copied());
    let is = |disk: BootDisk| Internal::Read { disk: Some(disk), taajfs: true, volume: None };
    // By the disk's own GUID (the BIOS loader), or a partition's (UEFI's).
    assert_eq!(found(Some(&boot(1))), is(boot(1)));
    assert_eq!(found(Some(&boot(2))), is(boot(2)));
    // Another disk's: this one is itself, not the one asked for. Nor is
    // an empty entry (its GUID zeroes) anything's.
    assert_eq!(found(Some(&boot(7))), is(boot(1)));
    assert_eq!(found(Some(&boot(0))), is(boot(1)));
    assert_eq!(found(None), is(boot(1)));
}

/// Every message with a slot, and those without one.
fn messages(slot: u8) -> (std::vec::Vec<crate::class::Message>, std::vec::Vec<crate::class::Message>) {
    use crate::class::{Device, Message, What, ACL_OUT_MAX, ACL_PIECE, HCI_COMMAND_MAX, REPORT_MAX, SERIAL_OUT_MAX};
    let device = Device { slot, port: 3, route: 0x21, speed: 3, vendor: 1, product: 2, what: What::Keyboard { dci: 3, packet: 8 } };
    let with = std::vec![
        Message::Attached(device),
        Message::Detached { slot },
        Message::Report { slot, dci: 3, length: 8, data: [0; REPORT_MAX] },
        Message::Bulk { seq: 1, slot, dci: 3, at: 0, length: 512 },
        Message::ClearStall { seq: 1, slot, dci: 3 },
        Message::Reset { seq: 1, slot },
        Message::Iso { seq: 1, slot, dci: 2, at: 0, frames: 48, frame: 4, packets: 1 },
        Message::SerialOut { seq: 1, slot, length: 1, data: [0; SERIAL_OUT_MAX] },
        Message::NetIn { slot, lost: false, length: 1, data: [0; crate::net::PIECE] },
        Message::NetOut { seq: 1, slot, length: 1, data: [0; crate::net::NTB_OUT_MAX] },
        Message::NetDropped { slot },
        Message::Command { seq: 1, slot, length: 1, data: [0; HCI_COMMAND_MAX] },
        Message::AclIn { slot, lost: false, length: 1, data: [0; ACL_PIECE] },
        Message::AclOut { seq: 1, slot, length: 1, data: [0; ACL_OUT_MAX] },
    ];
    let without = std::vec![Message::Hello { nonce: 7 }, Message::Welcome { nonce: 7 }, Message::Done { seq: 1, result: Ok(5) }, Message::Dump];
    (with, without)
}

#[test]
fn two_controllers_devices_are_told_apart() {
    use crate::class::{controllers, Message};
    let (first, plain) = messages(5);
    let (second, _) = messages(5 + controllers::SLOTS);
    for (message, moved) in first.iter().zip(&second) {
        // The first controller's are as they came; the second's move up,
        // and a device's port with them.
        assert_eq!(message.from_controller(0), Some(*message));
        let got = message.from_controller(1).expect("a slot that is right");
        let mut expected = *moved;
        if let Message::Attached(device) = &mut expected {
            device.port += controllers::PORTS;
        }
        assert_eq!(got, expected);
        // And back, for the bus driver: its own slot.
        if !matches!(message, Message::Attached(_)) {
            assert_eq!(got.for_controller(), *message);
            assert_eq!(message.for_controller(), *message);
        }
    }
    for message in plain {
        assert_eq!((message.from_controller(1), message.for_controller()), (Some(message), message));
    }
    // A slot no controller gives would be another's device: refused. So
    // is a controller there is none of.
    for slot in [0, controllers::SLOTS + 1, u8::MAX] {
        for message in messages(slot).0 {
            assert_eq!(message.from_controller(0), None, "slot {slot}");
            assert_eq!(message.from_controller(1), None, "slot {slot}");
        }
    }
    assert_eq!(Message::Dump.from_controller(controllers::MOST), None);
    // Which controller a slot is on, at each end of each's.
    for (slot, number) in [(0, 0), (1, 0), (32, 0), (33, 1), (64, 1), (65, 2), (96, 2), (97, 3), (128, 3), (129, 3), (u8::MAX, 3)] {
        assert_eq!(controllers::of(slot), number, "slot {slot}");
    }
    // A port past 105 on the fourth stays a port.
    let Message::Attached(mut device) = messages(1).0[0] else { panic!("the first is a device") };
    device.port = 106;
    assert!(matches!(Message::Attached(device).from_controller(3), Some(Message::Attached(d)) if d.port == u8::MAX));
}

#[test]
fn every_controllers_devices_are_told_apart() {
    // K76 step 2: up to controllers::MOST, each its slots and ports moved
    // up by its number, and back for its own bus driver.
    use crate::class::{controllers, Message};
    assert_eq!(controllers::MOST, 4);
    for number in 0..controllers::MOST {
        let (theirs, _) = messages(7);
        let (ours, _) = messages(7 + number as u8 * controllers::SLOTS);
        for (message, moved) in theirs.iter().zip(&ours) {
            let got = message.from_controller(number).expect("a slot that is right");
            let mut expected = *moved;
            if let Message::Attached(device) = &mut expected {
                device.port += number as u8 * controllers::PORTS;
            }
            assert_eq!(got, expected, "controller {number}");
            assert_eq!(controllers::of(7 + number as u8 * controllers::SLOTS), number);
            if !matches!(message, Message::Attached(_)) {
                assert_eq!(got.for_controller(), *message, "controller {number}, back");
            }
        }
    }
    // Ports as said: the fourth's port 3 is 153, never another's.
    let Message::Attached(device) = messages(1).0[0] else { panic!("the first is a device") };
    let said: Vec<u8> = (0..controllers::MOST)
        .map(|n| match Message::Attached(device).from_controller(n) {
            Some(Message::Attached(d)) => d.port,
            _ => 0,
        })
        .collect();
    assert_eq!(said, [device.port, device.port + 50, device.port + 100, device.port + 150]);
}

/// usb-mic-1: what a microphone's events brought, as its class driver
/// reads it - the `Heard`s, each packet's bytes from its place in the
/// sound buffer (`base` in DMA memory: the sticks' data, unused here,
/// standing for it).
#[derive(Default)]
struct Recorded {
    /// Each packet told of: its number and length.
    packets: Vec<(u32, u16)>,
    bytes: Vec<u8>,
    /// Whether the last event drained a stopped recording.
    drained: bool,
}

/// Takes the microphone's events until `packets` have been told of (or
/// no more come), each answered by the listener as the bus driver
/// answers them; drops the `skip`-th event (counting from 0) as if the
/// controller never sent it.
fn record(controller: &mut Controller<Sim>, sim: &Sim, listener: &mut crate::mic::Listener, base: usize, packets: usize, skip: Option<usize>) -> Recorded {
    let mut got = Recorded::default();
    let mut seen = 0;
    while got.packets.len() < packets {
        let Some(event) = controller.next_event() else { break };
        let Event::Transfer { slot, endpoint, trb, code, remaining } = event else { continue };
        assert_eq!((slot, endpoint), (listener.slot, listener.dci));
        seen += 1;
        if skip == Some(seen - 1) {
            continue;
        }
        let mut told = Vec::new();
        got.drained = listener.event(controller, PHYSICAL + base as u64, trb, code, remaining, &mut |m| told.push(m));
        for m in told {
            let crate::class::Message::Heard { slot, packet, count, lengths } = m else { panic!("{m:?}") };
            assert_eq!(slot, listener.slot);
            for n in 0..usize::from(count) {
                let number = packet.wrapping_add(n as u32);
                let length = usize::from(lengths[n]);
                assert!(length <= listener.packet);
                let at = base + crate::audio::record_place(number, listener.packet).unwrap();
                got.bytes.extend_from_slice(&sim.0.borrow().memory[at..at + length]);
                got.packets.push((number, lengths[n]));
            }
        }
    }
    got
}

/// usb-mic-1: a CM108 microphone (its descriptors as lsusb shows a real
/// one) is set up - configured, its isochronous IN endpoint added, its
/// buttons' HID interface passed over so its sound is driven, its
/// streaming interface left in alternate 0 - and, recording, chooses
/// its setting and rate, and every packet it sends is told of in order
/// with its own length (47, 48 or 49 frames), its bytes read whole from
/// its place, round the 48-TRB ring and the places many times.
#[test]
fn a_microphone_is_set_up_and_recorded() {
    let sim = Sim::new(4, 2);
    let n = sim.plug(1, make::cm108_microphone());
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).expect("enumerated");
    assert!(attached.functions.iter().all(Option::is_none), "its buttons are not taken as a HID device");
    assert_eq!((attached.speaker, attached.speaker_problem, attached.microphone_problem), (None, None, None));
    let mic = attached.microphone.expect("a microphone set up");
    assert_eq!((mic.dci, mic.rate, mic.packet), (5, 48_000, 100));
    assert!(sim.0.borrow().devices[n].alternates.get(&1).is_none_or(|&a| a == 0), "no bandwidth until it records");
    let _ = events(&mut controller);

    let mut listener = crate::mic::Listener::of(attached.slot, &mic, 1000).unwrap();
    device::listen(&mut controller, attached.slot, &mic, true).unwrap();
    {
        let s = sim.0.borrow();
        let m = s.devices[n].microphone.as_ref().unwrap();
        assert_eq!(s.devices[n].alternates.get(&1), Some(&1));
        assert_eq!(m.rate_set, Some(48_000), "its rate set on its endpoint, after its setting");
    }
    let base = layout::STORAGE_DATA;
    assert_eq!(listener.start(&mut controller, PHYSICAL + base as u64), Ok(0));
    assert_eq!(listener.queued(), 16, "16 ms asked for");
    let got = record(&mut controller, &sim, &mut listener, base, 1000, None);
    assert_eq!(got.packets.len(), 1000);
    let pattern = [48u16, 48, 49, 48, 47, 48, 48, 48, 48];
    for (k, &(number, length)) in got.packets.iter().enumerate() {
        assert_eq!(number, k as u32, "in order, from 0");
        assert_eq!(length, 2 * pattern[k % pattern.len()], "packet {k}'s own length");
    }
    let sent = sim.0.borrow().devices[n].microphone.as_ref().unwrap().sent.clone();
    assert!(got.bytes == sent[..got.bytes.len()], "every byte, in order");
    assert_eq!(listener.queued(), 16, "each packet heard is followed by the next asked for");
    assert_eq!((listener.heard, listener.missed), (1000, 0));

    // Three more heard, not yet said (eight are said at a time).
    for _ in 0..3 {
        let Some(Event::Transfer { trb, code, remaining, .. }) = controller.next_event() else { panic!("an event") };
        let mut told = Vec::new();
        listener.event(&mut controller, PHYSICAL + base as u64, trb, code, remaining, &mut |m| told.push(m));
        assert!(told.is_empty());
    }
    // Stopped: nothing more asked for; what was asked comes, then the
    // setting is left - and the three, with the last ones, are said.
    assert!(!listener.stop());
    let rest = record(&mut controller, &sim, &mut listener, base, 100, None);
    assert_eq!(rest.packets.iter().map(|p| p.0).collect::<Vec<u32>>(), (1000..1019).collect::<Vec<u32>>());
    assert!(rest.drained, "drained once the last came");
    assert_eq!(listener.queued(), 0);
    device::listen(&mut controller, attached.slot, &mic, false).unwrap();
    assert_eq!(sim.0.borrow().devices[n].alternates.get(&1), Some(&0));
    assert!(events(&mut controller).is_empty(), "nothing asked for");

    // Again: its numbers go on from where they were.
    device::listen(&mut controller, attached.slot, &mic, true).unwrap();
    assert_eq!(listener.start(&mut controller, PHYSICAL + base as u64), Ok(1019));
    let again = record(&mut controller, &sim, &mut listener, base, 50, None);
    assert_eq!(again.packets.first().map(|p| p.0), Some(1019));
}

/// usb-mic-1: a packet the controller could not read in its interval
/// (Missed Service) is told of as 0 bytes, and one whose event never
/// came is told of as 0 bytes once a later one's comes - the numbers
/// stay whole, so the recording keeps its time; an event for a TRB not
/// asked for changes nothing.
#[test]
fn a_microphones_missed_packets_are_told_of_as_nothing() {
    let sim = Sim::new(4, 2);
    let n = sim.plug(1, make::cm108_microphone());
    sim.0.borrow_mut().devices[n].microphone.as_mut().unwrap().missed = std::vec![5, 6, 40];
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    let mic = attached.microphone.unwrap();
    let _ = events(&mut controller);
    let mut listener = crate::mic::Listener::of(attached.slot, &mic, 1000).unwrap();
    device::listen(&mut controller, attached.slot, &mic, true).unwrap();
    let base = layout::STORAGE_DATA;
    listener.start(&mut controller, PHYSICAL + base as u64).unwrap();
    // The 20th event is lost.
    let got = record(&mut controller, &sim, &mut listener, base, 100, Some(20));
    let numbers: Vec<u32> = got.packets.iter().map(|p| p.0).collect();
    assert_eq!(numbers, (0..numbers.len() as u32).collect::<Vec<u32>>(), "every number, in order");
    assert!(numbers.len() >= 100);
    for (k, &(_, length)) in got.packets.iter().enumerate() {
        assert_eq!(length == 0, [5, 6, 20, 40].contains(&k), "packet {k}: {length}");
    }
    assert_eq!(listener.missed, 4);
    // What did come is every byte the device sent but the lost event's.
    let sent = sim.0.borrow().devices[n].microphone.as_ref().unwrap().sent.clone();
    let before_20: usize = got.packets[..20].iter().map(|p| usize::from(p.1)).sum();
    let lost = 2 * [48usize, 48, 49, 48, 47, 48, 48, 48, 48][20 % 9];
    assert!(got.bytes[..before_20] == sent[..before_20]);
    assert!(got.bytes[before_20..] == sent[before_20 + lost..before_20 + lost + got.bytes.len() - before_20]);
    // An event naming a TRB not asked for: nothing told, nothing changed.
    let queued = listener.queued();
    let mut told = Vec::new();
    assert!(!listener.event(&mut controller, PHYSICAL + base as u64, 0xDEAD_0000, 23, 0, &mut |m| told.push(m)));
    assert!(told.is_empty());
    assert_eq!(listener.queued(), queued);
}

/// usb-mic-1: a C-Media headset (lsusb's descriptors) - its speaker and
/// its microphone both set up in the one slot, its buttons passed over;
/// configuring the microphone's endpoint leaves the speaker's as it was:
/// it plays while the microphone records.
#[test]
fn a_headset_plays_and_records_at_once() {
    let sim = Sim::new(4, 2);
    let n = sim.plug(1, make::cmedia_headset());
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).expect("enumerated");
    assert!(attached.functions.iter().all(Option::is_none));
    let playing = attached.speaker.expect("its speaker");
    let mic = attached.microphone.expect("its microphone");
    assert_eq!((playing.dci, mic.dci, mic.packet), (2, 5, 100));
    assert_eq!(sim.0.borrow().devices[n].alternates.get(&1), Some(&1), "the speaker's setting");
    assert!(sim.0.borrow().devices[n].alternates.get(&2).is_none(), "the microphone's not yet");
    // Configured once.
    assert_eq!(sim.0.borrow().devices[n].requests.iter().filter(|r| r.request == 9 && r.request_type == 0).count(), 1);
    let _ = events(&mut controller);
    let mut listener = crate::mic::Listener::of(attached.slot, &mic, 1000).unwrap();
    device::listen(&mut controller, attached.slot, &mic, true).unwrap();
    let base = layout::STORAGE_DATA;
    listener.start(&mut controller, PHYSICAL + base as u64).unwrap();
    // A speaker's batch between the microphone's packets.
    let out: Vec<u8> = (0..960).map(|i| (i * 3) as u8).collect();
    controller_write(&sim, base, &out);
    let last = controller.queue_isoch(attached.slot, playing.dci, PHYSICAL + base as u64, &[192; 5]).unwrap();
    let mut spoke = false;
    let mut heard = 0;
    while let Some(event) = controller.next_event() {
        match event {
            Event::Transfer { endpoint: 2, trb, code, .. } => {
                assert_eq!((trb, code), (last, 1));
                spoke = true;
            }
            Event::Transfer { endpoint: 5, trb, code, remaining, .. } => {
                if heard < 64 {
                    listener.event(&mut controller, PHYSICAL + base as u64, trb, code, remaining, &mut |_| ());
                }
                heard += 1;
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(spoke && heard >= 64);
    assert!(sim.0.borrow().devices[n].played.as_ref().unwrap() == &out);
    assert_eq!(listener.heard, 64);
}

/// usb-mic-1: a UAC2 headset at high speed whose microphone runs from
/// the speaker's clock: the clock is set once (the speaker's 48 kHz),
/// the microphone records at that rate - 24-bit samples in four bytes,
/// six frames a microframe, asked for in packets of its largest (32
/// bytes: under two intervals' 48) - and its 125 us packets are kept
/// 6 ms ahead, the ring's most.
#[test]
fn a_uac2_microphone_records_at_its_clocks_rate() {
    let sim = Sim::new(4, 2);
    let n = sim.plug(1, make::uac2_headset());
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).expect("enumerated");
    let mic = attached.microphone.expect("its microphone");
    assert_eq!(attached.microphone_problem, None);
    assert_eq!((mic.rate, mic.packet, mic.setting.clock), (48_000, 32, 0x29));
    assert_eq!(sim.0.borrow().devices[n].clock_set, Some(48_000));
    // The speaker's feedback endpoint (IN 0x81) is not the microphone's
    // to take; nor is an OUT endpoint, or endpoint 0.
    assert_eq!(controller.configure_isoch_in(attached.slot, 0x81, 4, 1), Err("an endpoint configured already"));
    assert_eq!(controller.configure_isoch_in(attached.slot, 0x02, 32, 1), Err("not an IN endpoint, or endpoint 0"));
    assert_eq!(controller.configure_isoch_in(attached.slot, 0x80, 32, 1), Err("not an IN endpoint, or endpoint 0"));
    let _ = events(&mut controller);
    let mut listener = crate::mic::Listener::of(attached.slot, &mic, 125).unwrap();
    device::listen(&mut controller, attached.slot, &mic, true).unwrap();
    assert_eq!(sim.0.borrow().devices[n].microphone.as_ref().unwrap().rate_set, None, "UAC2: no endpoint rate");
    let base = layout::STORAGE_DATA;
    listener.start(&mut controller, PHYSICAL + base as u64).unwrap();
    assert_eq!(listener.queued(), crate::audio::RECORD_QUEUED_MAX);
    let got = record(&mut controller, &sim, &mut listener, base, 400, None);
    assert!(got.packets.iter().all(|p| p.1 == 24));
    let sent = sim.0.borrow().devices[n].microphone.as_ref().unwrap().sent.clone();
    assert!(got.bytes == sent[..got.bytes.len()]);
}
